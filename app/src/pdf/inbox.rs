use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::{paper::PaperId, paper_files};

use super::{CachedPdfRevision, PdfCache, PreviewPdf, check_edition, is_unshared_file};

// Keep a small offline working set separate from reader and Saved files.
// Removing an inbox link never removes the reader's copy.
const INBOX_CACHE_BYTES: u64 = 128 * 1024 * 1024;
const INBOX_CACHE_FILES: usize = 32;

struct InboxFile {
    id: PaperId,
    path: PathBuf,
    modified: SystemTime,
    bytes: u64,
    revision: CachedPdfRevision,
}

impl InboxFile {
    fn evict(self) -> io::Result<()> {
        let current = fs::symlink_metadata(&self.path)?;
        if current.is_file() && CachedPdfRevision::at_path(&self.path, &current)? == self.revision {
            fs::remove_file(self.path)?;
        }

        Ok(())
    }
}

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
        if !fs::symlink_metadata(&directory)?.is_dir() {
            return Ok(());
        }

        match fs::hard_link(staged.as_ref(), self.inbox_path(id)?) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }

        self.trim_inbox(&directory, INBOX_CACHE_BYTES)
    }

    fn trim_inbox(&self, directory: &Path, byte_limit: u64) -> io::Result<()> {
        let mut files = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().and_then(|name| name.strip_suffix(".pdf")) else {
                continue;
            };
            let Some(id) = paper_files::external_edition(name) else {
                continue;
            };

            let metadata = entry.metadata()?;
            if !self.owns_inbox_file(&id, &entry.path(), &metadata) {
                continue;
            }

            files.push(InboxFile {
                id,
                path: entry.path(),
                modified: metadata.modified()?,
                bytes: metadata.len(),
                revision: CachedPdfRevision::at_path(&entry.path(), &metadata)?,
            });
        }

        let total_bytes = files
            .iter()
            .fold(0u64, |total, file| total.saturating_add(file.bytes));
        if files.len() <= INBOX_CACHE_FILES && total_bytes <= byte_limit {
            return Ok(());
        }

        // Only hash under pressure. A local replacement must neither be removed
        // nor displace a verified download from the offline working set.
        files.sort_unstable_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
        let mut remaining_bytes = byte_limit;
        let mut remaining_files = INBOX_CACHE_FILES;
        for file in files.into_iter().rev() {
            if check_edition(&file.id, &file.path).is_err() {
                continue;
            }

            if remaining_files == 0 || file.bytes > remaining_bytes {
                file.evict()?;
                continue;
            }

            remaining_files -= 1;
            remaining_bytes -= file.bytes;
        }

        Ok(())
    }

    fn owns_inbox_file(&self, id: &PaperId, path: &Path, metadata: &fs::Metadata) -> bool {
        if !matches!(id, PaperId::OpenAlex { .. } | PaperId::EuropePmc { .. }) {
            return false;
        }

        // A larger file cannot be one of our downloads. Leave it outside the
        // budget so a local replacement cannot evict every subsequent arrival.
        if metadata.len() > super::external::MAX_PDF_BYTES as u64 {
            return false;
        }

        if is_unshared_file(path, metadata) {
            return true;
        }

        #[cfg(windows)]
        if metadata.is_file()
            && let Ok(file) = fs::File::open(path)
            && let Ok(info) = winapi_util::file::information(&file)
            && info.number_of_links() == 2
        {
            return self.previews.shares_file(id, &info);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            // A live staged preview and its inbox entry share one inode by design.
            if metadata.is_file() && metadata.nlink() == 2 {
                return self.previews.shares_file(id, metadata);
            }
        }

        false
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Write, sync::Arc};

    use tempfile::NamedTempFile;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn trimming_keeps_links_records_and_unverified_files() {
        use std::os::unix::fs::symlink;
        use std::time::{Duration, SystemTime};

        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let inbox = root.path().join("inbox");
        fs::create_dir(&inbox).unwrap();

        let original = root.path().join("import.pdf");
        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        fs::write(&original, pdf).unwrap();
        let digest = blake3::hash(pdf).to_string();
        let path = |number| {
            let id = PaperId::openalex(&format!("W{number}"), &digest).unwrap();
            cache.inbox_path(&id).unwrap()
        };

        let linked = path(1);
        let unrelated = path(2);
        let record = inbox.join("record-W3.pdf");
        let hard_link = path(3);
        symlink(&original, &linked).unwrap();
        fs::hard_link(&original, &hard_link).unwrap();
        fs::write(&unrelated, b"locally replaced").unwrap();
        fs::write(&record, pdf).unwrap();

        let newer = SystemTime::now() + Duration::from_secs(60);
        for index in 0..INBOX_CACHE_FILES {
            let mut file = fs::File::create(path(index + 4)).unwrap();
            file.write_all(pdf).unwrap();
            file.set_modified(newer).unwrap();
        }

        cache.trim_inbox(&inbox, INBOX_CACHE_BYTES).unwrap();
        assert_eq!(fs::read_link(linked).unwrap(), original);
        assert_eq!(fs::read(hard_link).unwrap(), pdf);
        assert_eq!(fs::read(unrelated).unwrap(), b"locally replaced");
        assert_eq!(fs::read(record).unwrap(), pdf);
        assert_eq!(fs::read(original).unwrap(), pdf);
    }

    #[test]
    fn oversized_local_replacement_does_not_evict_later_arrivals() {
        use std::time::Duration;

        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        fs::create_dir(root.path().join("inbox")).unwrap();

        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        let digest = blake3::hash(pdf).to_string();
        let original = PaperId::openalex("W1", &digest).unwrap();
        let path = cache.inbox_path(&original).unwrap();
        let replacement = fs::File::create(&path).unwrap();
        replacement.set_len(INBOX_CACHE_BYTES + 1).unwrap();
        replacement
            .set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();

        let mut arrivals = Vec::new();
        for work in ["W2", "W3"] {
            let id = PaperId::openalex(work, &digest).unwrap();
            let mut staged = NamedTempFile::new_in(root.path()).unwrap();
            staged.write_all(pdf).unwrap();
            let preview = PreviewPdf::Staged(Arc::new(staged.into_temp_path()));
            cache.keep_preview(id.clone(), preview);
            cache.keep_inbox_pdf(&id).unwrap();
            arrivals.push(id);
        }
        drop(cache);

        assert_eq!(fs::metadata(path).unwrap().len(), INBOX_CACHE_BYTES + 1);
        let reopened = PdfCache::new(root.path().to_owned());
        for id in arrivals {
            assert!(reopened.open_cached(&id, false).unwrap().is_some());
        }
    }

    #[test]
    fn local_replacements_do_not_consume_the_file_or_byte_budget() {
        use std::time::Duration;

        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let inbox = root.path().join("inbox");
        fs::create_dir(&inbox).unwrap();

        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        let digest = blake3::hash(pdf).to_string();
        let newer = SystemTime::now() + Duration::from_secs(60);
        let replacement = vec![0; pdf.len()];
        let mut local_paths = Vec::new();
        for number in 1..=INBOX_CACHE_FILES {
            let id = PaperId::openalex(&format!("W{number}"), &digest).unwrap();
            let path = cache.inbox_path(&id).unwrap();
            let mut file = fs::File::create(&path).unwrap();
            file.write_all(&replacement).unwrap();
            file.set_modified(newer).unwrap();
            local_paths.push(path);
        }

        let mut arrivals = Vec::new();
        for work in ["W101", "W102"] {
            let id = PaperId::openalex(work, &digest).unwrap();
            fs::write(cache.inbox_path(&id).unwrap(), pdf).unwrap();
            cache.trim_inbox(&inbox, INBOX_CACHE_BYTES).unwrap();
            cache.trim_inbox(&inbox, 2 * pdf.len() as u64).unwrap();
            arrivals.push(id);
        }

        for path in local_paths {
            assert_eq!(fs::read(path).unwrap(), replacement);
        }

        let reopened = PdfCache::new(root.path().to_owned());
        for id in arrivals {
            assert!(reopened.open_cached(&id, false).unwrap().is_some());
        }
    }

    #[test]
    fn byte_limit_prunes_inbox_files_only() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let inbox = root.path().join("inbox");
        fs::create_dir(&inbox).unwrap();
        let unrelated = inbox.join("unrelated.pdf");
        fs::write(&unrelated, b"untouched").unwrap();

        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        let digest = blake3::hash(pdf).to_string();
        let edition = PaperId::openalex("W1", &digest).unwrap();
        let mut staged = NamedTempFile::new_in(root.path()).unwrap();
        staged.write_all(pdf).unwrap();
        let preview = Arc::new(staged.into_temp_path());
        cache.keep_preview(edition.clone(), PreviewPdf::Staged(preview.clone()));
        cache.keep_inbox_pdf(&edition).unwrap();

        let path = cache.inbox_path(&edition).unwrap();
        assert!(path.exists());
        cache.trim_inbox(&inbox, pdf.len() as u64 - 1).unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read(preview.as_ref()).unwrap(), pdf);
        assert!(unrelated.exists());
    }

    #[cfg(unix)]
    #[test]
    fn inbox_linked_to_an_external_directory_is_not_managed() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let external = root.path().join("elsewhere");
        fs::create_dir(&external).unwrap();
        std::os::unix::fs::symlink(&external, root.path().join("inbox")).unwrap();

        let pdf = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
        let id = PaperId::openalex("W1", &blake3::hash(pdf).to_string()).unwrap();
        let mut staged = NamedTempFile::new_in(root.path()).unwrap();
        staged.write_all(pdf).unwrap();
        cache.keep_preview(
            id.clone(),
            PreviewPdf::Staged(Arc::new(staged.into_temp_path())),
        );
        cache.keep_inbox_pdf(&id).unwrap();

        assert_eq!(fs::read_dir(external).unwrap().count(), 0);
        assert!(cache.open_cached(&id, false).unwrap().is_some());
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
                fs::File::options()
                    .write(true)
                    .open(first)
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
