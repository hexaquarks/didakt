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
        // Path::file_name silently strips trailing separators and "/.".
        let entered = path.as_os_str().to_string_lossy();
        if matches!(
            entered.rsplit(std::path::is_separator).next(),
            Some("" | ".")
        ) {
            return Err(io::Error::other("Missing file name"));
        }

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
            if reserved_name(&destination, &library) || (directory == library && record) {
                return Err(managed_file());
            }

            // Resolve each storage directory separately in case it lives on another volume.
            for folder in [
                "workspace",
                "notes",
                "notes/conflicts",
                "highlights",
                "conversations",
                "assistant",
                "activity",
            ] {
                if reserved(&destination, &resolve_root(&library.join(folder))?) {
                    return Err(managed_file());
                }
            }

            protect_notebooks(&library, &destination)?;
        }

        if let Some(root) = &self.pdf_cache {
            let cache = resolve_root(root)?;
            if reserved(&destination, &cache) {
                return Err(managed_file());
            }
            for folder in ["inbox", "thumbnails"] {
                if reserved(&destination, &resolve_root(&cache.join(folder))?) {
                    return Err(managed_file());
                }
            }
        }

        Ok(destination)
    }
}

// Nested links can put a notebook outside the canonical workspace. Check again
// at save time so a newly redirected project also invalidates a pending Replace.
fn protect_notebooks(library: &Path, destination: &Path) -> io::Result<()> {
    let projects = resolve_root(&library.join("workspace/projects"))?;
    if reserved(destination, &projects) {
        return Err(managed_file());
    }

    let entries = match fs::read_dir(projects) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };

    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_symlink() {
            continue;
        }

        if uuid::Uuid::try_parse(&entry.file_name().to_string_lossy()).is_ok()
            && reserved(destination, &resolve_root(&entry.path())?)
        {
            return Err(managed_file());
        }
    }

    Ok(())
}

fn reserved(destination: &Path, root: &Path) -> bool {
    if destination.starts_with(root) {
        return true;
    }

    reserved_name(destination, root)
}

fn reserved_name(destination: &Path, root: &Path) -> bool {
    // A missing directory has no canonical spelling on case-insensitive volumes.
    destination.parent() == root.parent()
        && destination
            .file_name()
            .zip(root.file_name())
            .is_some_and(|(name, folder)| name.eq_ignore_ascii_case(folder))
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
            // A file blocking notes/conflicts also makes that child unavailable.
            // Reserve it beneath the resolved parent without blocking unrelated exports.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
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
    use crate::workspace::projects::bibliography::file::save_and_check_destination as save;

    #[test]
    fn reserves_missing_directories_without_creating_files() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("library");
        let storage = Storage {
            library: Some(library.clone()),
            pdf_cache: Some(root.path().join("cache")),
        };

        for name in ["Library", "CACHE", "new-folder/", "new-folder/."] {
            assert!(save(&storage, &root.path().join(name), "text", None).is_err());
        }
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);

        fs::create_dir(&library).unwrap();
        assert!(save(&storage, &library.join("Notes"), "text", None).is_err());
        fs::create_dir(library.join("notes")).unwrap();
        save(&storage, &library.join("Notes.bib"), "text", None).unwrap();
    }

    #[test]
    fn blocked_notes_folder_allows_export_but_protects_workspace_recovery() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("library");
        let workspace = library.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        fs::write(library.join("notes"), "obstruction").unwrap();

        let recovery = workspace.join("draft.md");
        fs::write(&recovery, "Local draft").unwrap();
        let storage = Storage {
            library: Some(library.clone()),
            pdf_cache: None,
        };

        let export = root.path().join("export.md");
        save(&storage, &export, "Local draft", None).unwrap();
        assert_eq!(fs::read_to_string(export).unwrap(), "Local draft");
        assert!(save(&storage, &recovery, "Other note", None).is_err());

        fs::remove_file(library.join("notes")).unwrap();
        fs::create_dir(library.join("notes")).unwrap();
        assert!(save(&storage, &recovery, "Other note", None).is_err());
        assert_eq!(fs::read_to_string(recovery).unwrap(), "Local draft");
    }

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
        assert_eq!(fs::read_to_string(&output).unwrap(), "first");
        save(&storage, &output, "second", Some(&approval)).unwrap();
        assert_eq!(fs::read_to_string(output).unwrap(), "second");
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
            "original"
        );
    }

    #[cfg(unix)]
    #[test]
    fn redirected_note_conflicts_invalidate_pending_replacement() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("library");
        let conflicts = library.join("notes/conflicts");
        let target = root.path().join("recovery");
        fs::create_dir_all(library.join("notes")).unwrap();
        fs::create_dir(&target).unwrap();

        let storage = Storage {
            library: Some(library),
            pdf_cache: None,
        };
        let name = "2611.34934v1.notes.md";
        let copy = target.join(name);
        fs::write(&copy, "original notes").unwrap();
        let approval = save(&storage, &copy, "export", None).unwrap().unwrap();

        symlink(&target, &conflicts).unwrap();
        assert!(save(&storage, &copy, "export", Some(&approval)).is_err());
        assert_eq!(fs::read_to_string(&copy).unwrap(), "original notes");

        for directory in [&conflicts, &target] {
            assert!(save(&storage, &directory.join(name), "export", None).is_err());
            assert!(save(&storage, &directory.join("new.bib"), "export", None).is_err());
        }
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1);

        let sibling = root.path().join("recovery-exports");
        fs::create_dir(&sibling).unwrap();
        let output = sibling.join("paper.bib");
        save(&storage, &output, "export", None).unwrap();
        assert_eq!(fs::read_to_string(output).unwrap(), "export");
    }

    #[cfg(unix)]
    #[test]
    fn redirected_notebook_folders_are_protected_by_both_names() {
        use std::os::unix::fs::symlink;

        for redirect_collection in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let library = root.path().join("library");
            let projects = library.join("workspace/projects");
            let id = uuid::Uuid::new_v4().to_string();
            let project = projects.join(&id);
            let target = root.path().join("external");
            let folder = if redirect_collection {
                target.join(&id)
            } else {
                target.clone()
            };

            fs::create_dir_all(&folder).unwrap();
            let storage = Storage {
                library: Some(library),
                pdf_cache: None,
            };
            let existing = folder.join("notebook.md");
            fs::write(&existing, "draft").unwrap();
            let approval = save(&storage, &existing, "export", None).unwrap().unwrap();

            let link = if redirect_collection {
                &projects
            } else {
                &project
            };
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(&target, link).unwrap();

            for directory in [&project, &folder] {
                let notebook = directory.join("notebook.md");
                assert!(save(&storage, &notebook, "export", None).is_err());
                assert!(save(&storage, &notebook, "export", Some(&approval)).is_err());
            }
            assert_eq!(fs::read_to_string(&existing).unwrap(), "draft");

            fs::remove_file(&existing).unwrap();
            for directory in [&project, &folder] {
                assert!(save(&storage, &directory.join("notebook.md"), "export", None).is_err());
            }
            assert_eq!(fs::read_dir(folder).unwrap().count(), 0);

            let sibling = root.path().join("external-exports");
            fs::create_dir(&sibling).unwrap();
            let output = sibling.join("notebook.md");
            save(&storage, &output, "export", None).unwrap();
            assert_eq!(fs::read_to_string(output).unwrap(), "export");
        }
    }
}
