use std::{fs, io, path::PathBuf};

use crate::{paper::PaperId, paper_files};

use super::{PdfCache, PreviewPdf};

// Keep a small offline working set separate from reader and Saved files.
// Removing an inbox link never removes the reader's copy.
const INBOX_CACHE_BYTES: u64 = 128 * 1024 * 1024;
const INBOX_CACHE_FILES: usize = 32;

impl PdfCache {
    fn inbox_path(&self, id: &PaperId) -> io::Result<PathBuf> {
        let stem = paper_files::file_stem(id)?;
        Ok(self.directory.join("inbox").join(format!("{stem}.pdf")))
    }

    pub(super) fn inbox_pdf(&self, id: &PaperId) -> io::Result<Option<PathBuf>> {
        if id.pdf_digest().is_none() {
            return Ok(None);
        }

        let path = self.inbox_path(id)?;
        Ok(path.try_exists()?.then_some(path))
    }

    pub(crate) fn keep_inbox_pdf(&self, id: &PaperId) -> io::Result<()> {
        let Some(PreviewPdf::Staged(staged)) = self.local_preview_pdf(id)? else {
            return Ok(());
        };

        let directory = self.directory.join("inbox");
        fs::create_dir_all(&directory)?;
        match fs::hard_link(staged.as_ref(), self.inbox_path(id)?) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }

        Self::trim_inbox(directory)
    }

    fn trim_inbox(directory: PathBuf) -> io::Result<()> {
        let mut files = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().and_then(|name| name.strip_suffix(".pdf")) else {
                continue;
            };
            if paper_files::external_edition(name).is_none() {
                continue;
            }

            let metadata = entry.metadata()?;
            files.push((metadata.modified()?, entry.path(), metadata.len()));
        }

        files.sort_unstable();
        let mut bytes = 0;
        for (index, (_, path, size)) in files.into_iter().rev().enumerate() {
            bytes += size;
            if index >= INBOX_CACHE_FILES || bytes > INBOX_CACHE_BYTES {
                fs::remove_file(path)?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Write, sync::Arc};

    use tempfile::NamedTempFile;

    use super::*;

    #[test]
    fn byte_limit_prunes_inbox_files_only() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let inbox = root.path().join("inbox");
        fs::create_dir(&inbox).unwrap();
        let unrelated = inbox.join("unrelated.pdf");
        fs::write(&unrelated, b"untouched").unwrap();

        let digest = blake3::hash(b"sparse fixture").to_string();
        let edition = PaperId::openalex("W1", &digest).unwrap();
        let path = cache.inbox_path(&edition).unwrap();
        let file = fs::File::create(&path).unwrap();
        file.set_len(INBOX_CACHE_BYTES + 1).unwrap();

        PdfCache::trim_inbox(inbox).unwrap();
        assert!(!path.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn staged_open_reports_a_broken_directory_instead_of_a_cache_miss() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let id = PaperId::openalex("W1", &blake3::hash(b"preview").to_string()).unwrap();
        let directory = root.path().join("staging");
        fs::create_dir(&directory).unwrap();
        let staged = NamedTempFile::new_in(&directory).unwrap().into_temp_path();
        cache.keep_preview(id.clone(), PreviewPdf::Staged(Arc::new(staged)));

        fs::remove_dir_all(&directory).unwrap();
        fs::write(&directory, b"not a directory").unwrap();

        let error = cache.open_cached(&id, false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotADirectory);
    }

    #[test]
    fn removed_staging_file_does_not_shadow_the_inbox_on_first_open() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        let digest = blake3::hash(pdf).to_string();

        for (work, retained) in [("W1", true), ("W2", false)] {
            let id = PaperId::openalex(work, &digest).unwrap();
            let mut staged = NamedTempFile::new_in(root.path()).unwrap();
            staged.write_all(pdf).unwrap();
            let path = staged.path().to_owned();
            cache.keep_preview(
                id.clone(),
                PreviewPdf::Staged(Arc::new(staged.into_temp_path())),
            );
            if retained {
                cache.keep_inbox_pdf(&id).unwrap();
            }
            fs::remove_file(path).unwrap();

            assert_eq!(cache.verified_preview(&id).unwrap().is_some(), retained);
            assert_eq!(cache.open_cached(&id, false).unwrap().is_some(), retained);
        }
    }

    #[test]
    fn repository_arrivals_reopen_the_verified_copy_after_restart() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        let digest = blake3::hash(pdf).to_string();
        let id = PaperId::repository("OSTI-123456", None, &digest).unwrap();

        let mut staged = NamedTempFile::new_in(root.path()).unwrap();
        staged.write_all(pdf).unwrap();
        let preview = PreviewPdf::Staged(Arc::new(staged.into_temp_path()));
        cache.keep_preview(id.clone(), preview);
        cache.keep_inbox_pdf(&id).unwrap();
        drop(cache);

        let restarted = PdfCache::new(root.path().to_owned());
        assert!(restarted.verified_preview(&id).unwrap().is_some());
        let opened = restarted.open_cached(&id, false).unwrap().unwrap();
        assert_eq!(opened.pages().len(), 2);
    }

    #[test]
    fn staged_inbox_editions_survive_restart_and_eviction_preserves_reader_files() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        let digest = blake3::hash(pdf).to_string();

        let mut reader = None;
        for number in 1..=INBOX_CACHE_FILES + 1 {
            let id = PaperId::openalex(&format!("W{number}"), &digest).unwrap();
            let mut staged = NamedTempFile::new_in(root.path()).unwrap();
            staged.write_all(pdf).unwrap();
            let preview = PreviewPdf::Staged(Arc::new(staged.into_temp_path()));
            cache.keep_preview(id.clone(), preview);
            cache.keep_inbox_pdf(&id).unwrap();

            if number == 1 {
                let first = cache.inbox_pdf(&id).unwrap().unwrap();
                fs::File::open(first)
                    .unwrap()
                    .set_modified(std::time::UNIX_EPOCH)
                    .unwrap();
                reader = cache.open_cached(&id, false).unwrap();
            }
        }
        drop(cache);

        let cache = PdfCache::new(root.path().to_owned());
        let count = fs::read_dir(root.path().join("inbox")).unwrap().count();
        assert_eq!(count, INBOX_CACHE_FILES);
        let first = PaperId::openalex("W1", &digest).unwrap();
        assert!(cache.inbox_pdf(&first).unwrap().is_none());
        assert_eq!(reader.unwrap().pages().len(), 2);
        assert!(cache.open_cached(&first, false).unwrap().is_some());

        let recent = PaperId::openalex(&format!("W{}", INBOX_CACHE_FILES + 1), &digest).unwrap();
        assert!(cache.verified_preview(&recent).unwrap().is_some());
        assert!(cache.open_cached(&recent, false).unwrap().is_some());
    }
}
