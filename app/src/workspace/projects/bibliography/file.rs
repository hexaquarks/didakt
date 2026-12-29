use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::SystemTime,
};

use tempfile::NamedTempFile;

use super::destination::Storage;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

#[derive(Debug, PartialEq)]
pub(super) struct ExistingFile {
    destination: std::path::PathBuf,
    modified: SystemTime,
    size: u64,
    #[cfg(unix)]
    identity: (u64, u64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(not(unix))]
    created: SystemTime,
}

fn existing(path: &Path) -> io::Result<Option<ExistingFile>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };

    if !metadata.is_file() || metadata.permissions().readonly() {
        return Err(io::Error::other("Choose a writable regular file"));
    }

    Ok(Some(ExistingFile {
        destination: path.to_owned(),
        modified: metadata.modified()?,
        size: metadata.len(),
        #[cfg(unix)]
        identity: (metadata.dev(), metadata.ino()),
        #[cfg(unix)]
        changed: (metadata.ctime(), metadata.ctime_nsec()),
        #[cfg(not(unix))]
        created: metadata.created()?,
    }))
}

pub(super) fn is_source(path: &Path, source: &Path) -> bool {
    if path == source {
        return true;
    }

    if let (Ok(destination), Ok(original)) = (path.canonicalize(), source.canonicalize()) {
        return destination == original;
    }

    // A new draft may not have a file yet. Resolve directory aliases separately.
    let (Some(name), Some(original)) = (path.file_name(), source.file_name()) else {
        return false;
    };
    if !name.eq_ignore_ascii_case(original) {
        return false;
    }

    let directory = |file: &Path| {
        std::path::absolute(file)
            .ok()?
            .parent()?
            .canonicalize()
            .ok()
    };
    matches!((directory(path), directory(source)), (Some(a), Some(b)) if a == b)
}

#[derive(Debug, PartialEq)]
pub(super) enum SaveOutcome {
    Replace(ExistingFile),
    Saved(std::path::PathBuf),
}

pub(super) fn save(
    storage: &Storage,
    requested: &Path,
    contents: &str,
    confirmed: Option<&ExistingFile>,
) -> io::Result<SaveOutcome> {
    if requested.file_name().is_none() || contents.trim().is_empty() {
        return Err(io::Error::other("Missing file name or content"));
    }

    let destination = storage.destination(requested)?;
    let path = destination.as_path();
    let current = existing(path)?;
    if confirmed.is_some() && current.as_ref() != confirmed {
        return Err(io::Error::other("File changed during export"));
    }
    if confirmed.is_none()
        && let Some(existing) = current
    {
        return Ok(SaveOutcome::Replace(existing));
    }

    // Stage beside the destination so the completed file can be renamed atomically.
    let mut staged = NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    staged.write_all(contents.as_bytes())?;
    staged.as_file().sync_all()?;

    if storage.destination(requested)? != destination {
        return Err(io::Error::other("Folder changed during export"));
    }

    if current.is_none() {
        staged.persist_noclobber(path)?;
    } else {
        if existing(path)? != current {
            return Err(io::Error::other("File changed during export"));
        }
        staged.persist(path)?;
    }

    Ok(SaveOutcome::Saved(destination))
}

#[cfg(test)]
pub(super) fn save_and_check_destination(
    storage: &Storage,
    path: &Path,
    contents: &str,
    confirmed: Option<&ExistingFile>,
) -> io::Result<Option<ExistingFile>> {
    match save(storage, path, contents, confirmed)? {
        SaveOutcome::Replace(existing) => Ok(Some(existing)),
        SaveOutcome::Saved(destination) => {
            let expected = path.canonicalize().expect("saved file must exist");
            assert_eq!(destination, expected);
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(
        path: &Path,
        contents: &str,
        confirmed: Option<&ExistingFile>,
    ) -> io::Result<Option<ExistingFile>> {
        save_and_check_destination(&Storage::default(), path, contents, confirmed)
    }

    #[cfg(unix)]
    #[test]
    fn recognizes_the_source_through_a_directory_alias_before_and_after_save() {
        let root = tempfile::tempdir().unwrap();
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(root.path(), &alias).unwrap();

        let source = root.path().join("notebook.md");
        let destination = alias.join("notebook.md");
        assert!(is_source(&destination, &source));
        assert!(!is_source(&alias.join("copy.md"), &source));

        fs::write(&source, "original").unwrap();
        assert!(is_source(&destination, &source));
    }

    #[test]
    fn requires_fresh_confirmation_and_never_truncates_the_destination() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("papers.bib");
        assert_eq!(save(&path, "original\n", None).unwrap(), None);

        let first = save(&path, "replacement", None).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "original\n");

        fs::write(&path, "updated").unwrap();
        assert!(save(&path, "replacement", Some(&first)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "updated");

        let second = save(&path, "replacement", None).unwrap().unwrap();
        assert!(save(&path, "", Some(&second)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "updated");

        assert_eq!(save(&path, "replacement\n", Some(&second)).unwrap(), None);
        assert_eq!(fs::read_to_string(&path).unwrap(), "replacement\n");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn swapping_files_with_the_same_size_and_timestamp_invalidates_confirmation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("papers.bib");
        let incoming = directory.path().join("incoming");
        fs::write(&path, "old!").unwrap();
        let original = save(&path, "export", None).unwrap().unwrap();

        fs::write(&incoming, "new!").unwrap();
        let file = fs::File::options().write(true).open(&incoming).unwrap();
        file.set_modified(original.modified).unwrap();
        drop(file);
        fs::rename(incoming, &path).unwrap();

        assert!(save(&path, "export", Some(&original)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "new!");
        assert!(save(&path, "export", None).unwrap().is_some());
    }

    #[test]
    fn refuses_directories_and_missing_parents() {
        let directory = tempfile::tempdir().unwrap();
        assert!(save(directory.path(), "data", None).is_err());
        assert!(save(&directory.path().join("missing/file"), "data", None).is_err());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_including_dangling_links() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("link");
        let target = directory.path().join("target");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(save(&path, "data", None).is_err());
        fs::write(&target, "original").unwrap();
        assert!(save(&path, "data", None).is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "original");
    }
}
