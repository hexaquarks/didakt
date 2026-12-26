use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Storage {
    pub library: Option<PathBuf>,
    pub pdf_cache: Option<PathBuf>,
}

impl Storage {
    pub fn destination(&self, path: &Path) -> io::Result<PathBuf> {
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("Missing file name"))?;
        let parent = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = parent.canonicalize()?;
        if !directory.is_dir() {
            return Err(io::Error::other("Choose an existing folder"));
        }

        let destination = directory.join(name);
        if let Some(root) = &self.library {
            let library = resolve_root(root)?;
            let filename = name.to_string_lossy().to_ascii_lowercase();
            let record = filename == ".lock" || filename.ends_with(".json");
            if destination == library || (directory == library && record) {
                return Err(managed_file());
            }

            // Resolve each storage directory separately in case it lives on another volume.
            for folder in [
                "workspace",
                "notes",
                "highlights",
                "conversations",
                "assistant",
                "activity",
            ] {
                if destination.starts_with(resolve_root(&library.join(folder))?) {
                    return Err(managed_file());
                }
            }
        }

        if let Some(root) = &self.pdf_cache {
            let cache = resolve_root(root)?;
            if destination.starts_with(&cache) {
                return Err(managed_file());
            }
            for folder in ["inbox", "thumbnails"] {
                if destination.starts_with(resolve_root(&cache.join(folder))?) {
                    return Err(managed_file());
                }
            }
        }

        Ok(destination)
    }
}

fn managed_file() -> io::Error {
    io::Error::other("Choose a file outside Didakt storage")
}

// Profile directories are created on demand. Reserve their names without creating them.
fn resolve_root(root: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(root)?;
    let mut ancestor = absolute.as_path();
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let mut resolved = ancestor.canonicalize()?;
                resolved.extend(missing.into_iter().rev());
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(ancestor.file_name().ok_or(error)?);
                ancestor = ancestor.parent().expect("a named path has a parent");
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::projects::bibliography::file::save;

    #[test]
    fn protects_separate_cache_and_allows_sibling_exports() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("pdf");
        let sibling = root.path().join("pdf-exports");
        fs::create_dir(&sibling).unwrap();
        let storage = Storage {
            library: Some(root.path().join("missing/library")),
            pdf_cache: Some(cache.clone()),
        };
        assert!(save(&storage, &cache, "new", None).is_err());
        assert!(!cache.exists());

        fs::create_dir(&cache).unwrap();
        let notes = cache.join("edition.notes.md");
        fs::write(&notes, "notes").unwrap();
        assert!(save(&storage, &notes, "new", None).is_err());
        assert_eq!(fs::read_to_string(&notes).unwrap(), "notes");

        let output = sibling.join("research.json");
        save(&storage, &output, "first", None).unwrap();
        let approval = save(&storage, &output, "second", None).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&output).unwrap(), "first\n");
        save(&storage, &output, "second", Some(&approval)).unwrap();
        assert_eq!(fs::read_to_string(output).unwrap(), "second\n");
    }

    #[cfg(unix)]
    #[test]
    fn checks_redirected_storage_and_rechecks_the_parent_on_confirmation() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("library");
        let managed = root.path().join("elsewhere");
        let alias = root.path().join("exports");
        fs::create_dir(&library).unwrap();
        fs::create_dir(&managed).unwrap();
        symlink(&managed, library.join("workspace")).unwrap();
        symlink(root.path(), &alias).unwrap();

        let storage = Storage {
            library: Some(library),
            pdf_cache: None,
        };
        let output = alias.join("survey.bib");
        save(&storage, &output, "original", None).unwrap();
        let approval = save(&storage, &output, "new", None).unwrap().unwrap();

        fs::remove_file(&alias).unwrap();
        symlink(&managed, &alias).unwrap();
        assert!(save(&storage, &output, "new", Some(&approval)).is_err());
        assert!(save(&storage, &output, "new", None).is_err());
        assert!(save(&storage, &managed.join("survey.bib"), "new", None).is_err());
        assert_eq!(fs::read_dir(managed).unwrap().count(), 0);
        assert_eq!(
            fs::read_to_string(root.path().join("survey.bib")).unwrap(),
            "original\n"
        );
    }
}
