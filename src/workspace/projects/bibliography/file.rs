use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::SystemTime,
};

use tempfile::NamedTempFile;

#[derive(Debug, PartialEq)]
pub(super) struct ExistingFile {
    modified: SystemTime,
    size: u64,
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
        modified: metadata.modified()?,
        size: metadata.len(),
    }))
}

pub(super) fn save(
    path: &Path,
    contents: &str,
    confirmed: Option<&ExistingFile>,
) -> io::Result<Option<ExistingFile>> {
    if path.file_name().is_none() || contents.trim().is_empty() {
        return Err(io::Error::other("Missing file name or bibliography"));
    }

    let current = existing(path)?;
    if current.is_some() && current.as_ref() != confirmed {
        return Ok(current);
    }

    // Stage beside the destination so the completed file can be renamed atomically.
    let mut staged = NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    writeln!(staged, "{}", contents.trim_end())?;
    staged.as_file().sync_all()?;

    if current.is_none() {
        staged.persist_noclobber(path)?;
    } else {
        if existing(path)? != current {
            return Err(io::Error::other("File changed during export"));
        }
        staged.persist(path)?;
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_fresh_confirmation_and_never_truncates_the_destination() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("papers.bib");
        assert_eq!(save(&path, "original", None).unwrap(), None);

        let first = save(&path, "replacement", None).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "original\n");

        fs::write(&path, "updated").unwrap();
        let second = save(&path, "replacement", Some(&first)).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "updated");
        assert!(save(&path, "", Some(&second)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "updated");

        assert_eq!(save(&path, "replacement", Some(&second)).unwrap(), None);
        assert_eq!(fs::read_to_string(&path).unwrap(), "replacement\n");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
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
