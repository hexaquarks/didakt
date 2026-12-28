use std::{
    io,
    num::NonZeroUsize,
    path::Path,
    sync::{Arc, Mutex},
};

use lru::LruCache;

use super::{CachedPdfRevision, PageGeometry, PdfDocument, check_open_edition};
use crate::paper::PaperId;

// Keep recently parsed page bounds and links, never whole PDFs or extracted text.
const RECENT_DOCUMENTS: NonZeroUsize = NonZeroUsize::new(8).unwrap();
const MAX_GEOMETRY_BYTES_PER_DOCUMENT: usize = 512 * 1024;

#[derive(Clone, Debug)]
struct ParsedPages {
    revision: CachedPdfRevision,
    geometry: Arc<PageGeometry>,
}

#[derive(Debug)]
pub(super) struct RecentPdfs {
    entries: Mutex<LruCache<PaperId, ParsedPages>>,
}

impl Default for RecentPdfs {
    fn default() -> Self {
        Self {
            entries: Mutex::new(LruCache::new(RECENT_DOCUMENTS)),
        }
    }
}

impl RecentPdfs {
    pub(super) fn reopen(&self, id: &PaperId, path: &Path) -> io::Result<Option<PdfDocument>> {
        let Some(parsed) = self.entries.lock().unwrap().get(id).cloned() else {
            return Ok(None);
        };

        // Open the current file even on a hit. Its access or identity can have
        // changed, and a provider's exact-edition digest must still match.
        let mut file = super::open_pdf_file(path)?;
        let revision = CachedPdfRevision::from_metadata(&file.metadata()?)?;
        if revision != parsed.revision {
            return Ok(None);
        }

        check_open_edition(id, &mut file)?;
        revision.check_path(path)?;
        Ok(Some(PdfDocument {
            path: path.to_owned(),
            geometry: parsed.geometry,
            revision,
            evidence: Arc::default(),
        }))
    }

    pub(super) fn remember(&self, id: &PaperId, document: &PdfDocument) {
        // Size and modification time alone cannot identify a replacement.
        if !cfg!(unix) || geometry_bytes(&document.geometry) > MAX_GEOMETRY_BYTES_PER_DOCUMENT {
            return;
        }

        let parsed = ParsedPages {
            revision: document.revision,
            geometry: document.geometry.clone(),
        };
        self.entries.lock().unwrap().put(id.clone(), parsed);
    }
}

fn geometry_bytes(geometry: &PageGeometry) -> usize {
    // Serde may leave spare capacity, especially on pages with few links.
    let pages = geometry.dimensions.capacity() * size_of::<super::PageDimensions>();
    let rows = geometry.links.capacity() * size_of::<Vec<super::InternalLink>>();
    let links: usize = geometry
        .links
        .iter()
        .map(|page| page.capacity() * size_of::<super::InternalLink>())
        .sum();

    pages + rows + links
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::pdf::{
        InternalLink, PdfCache, PreviewPdf, open_pdf_file, read_open_geometry, read_page_dimensions,
    };
    use std::{fs, num::NonZeroU32};

    const PAPER: &[u8] = include_bytes!("../../tests/fixtures/physical-pages.pdf");

    #[test]
    fn reopen_reuses_only_the_parsed_pages_of_the_same_file() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let path = cache.cached_path(&id).unwrap();
        fs::write(&path, PAPER).unwrap();
        let modified = path.metadata().unwrap().modified().unwrap();

        let first = cache.open(&id, "offline").unwrap();
        assert_eq!(first.pages().len(), 3);

        let second = cache.clone().open_cached(&id, false).unwrap().unwrap();
        assert!(Arc::ptr_eq(&first.geometry, &second.geometry));
        assert!(second.ready_pages().is_none());
        assert_eq!(second.pages(), first.pages());

        let staged = root.path().join("replacement");
        let mut replacement = include_bytes!("../../tests/fixtures/graphics-pages.pdf").to_vec();
        replacement.resize(PAPER.len(), b' ');
        fs::write(&staged, replacement).unwrap();
        fs::File::open(&staged)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        fs::rename(&staged, &path).unwrap();

        let updated = cache.open(&id, "offline").unwrap();
        assert_eq!(updated.page_count(), 2);
        assert!(!Arc::ptr_eq(&second.geometry, &updated.geometry));
        assert!(first.pages().is_empty());

        fs::remove_file(path).unwrap();
        assert!(cache.open_cached(&id, false).unwrap().is_none());
        assert_eq!(updated.page_count(), 2);
    }

    #[test]
    fn parsing_uses_the_open_file_during_a_temporary_directory_swap() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("pdf");
        let original = root.path().join("original");
        fs::create_dir(&directory).unwrap();
        let path = directory.join("paper.pdf");
        fs::write(&path, PAPER).unwrap();
        let file = open_pdf_file(&path).unwrap();
        let revision = CachedPdfRevision::from_metadata(&file.metadata().unwrap()).unwrap();

        fs::rename(&directory, &original).unwrap();
        fs::create_dir(&directory).unwrap();
        fs::write(
            &path,
            include_bytes!("../../tests/fixtures/graphics-pages.pdf"),
        )
        .unwrap();
        let geometry = read_open_geometry(file, &path).unwrap();

        fs::remove_file(&path).unwrap();
        fs::remove_dir(&directory).unwrap();
        fs::rename(&original, &directory).unwrap();
        revision.check_path(&path).unwrap();
        assert_eq!(geometry, read_page_dimensions(&path).unwrap());
    }

    #[test]
    fn promoted_geometry_is_cached_only_after_a_stable_read() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let staged = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        fs::write(staged.path(), PAPER).unwrap();
        let preview = PreviewPdf::Staged(Arc::new(staged.into_temp_path()));
        cache.keep_preview(id.clone(), preview);

        let published = cache.open_cached(&id, false).unwrap().unwrap();
        assert!(cache.recent.entries.lock().unwrap().is_empty());

        let stable = cache.open(&id, "offline").unwrap();
        assert_eq!(published.geometry, stable.geometry);
        assert!(!Arc::ptr_eq(&published.geometry, &stable.geometry));

        let reopened = cache.open_cached(&id, false).unwrap().unwrap();
        assert!(Arc::ptr_eq(&stable.geometry, &reopened.geometry));
    }

    #[test]
    fn oversized_link_allocations_are_not_retained() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let path = cache.cached_path(&id).unwrap();
        fs::write(&path, PAPER).unwrap();

        let revision = CachedPdfRevision::read(&path).unwrap();
        let mut geometry = read_page_dimensions(&path).unwrap();
        let capacity = MAX_GEOMETRY_BYTES_PER_DOCUMENT / size_of::<InternalLink>();
        geometry.links[0].reserve(capacity);
        let document = PdfDocument::new(path, geometry, revision);

        let recent = RecentPdfs::default();
        recent.remember(&id, &document);
        assert!(recent.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn many_editions_evict_metadata_without_touching_their_files() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        for index in 0..=RECENT_DOCUMENTS.get() {
            let id = PaperId::new(format!("2501.{index:05}"), NonZeroU32::MIN);
            fs::write(cache.cached_path(&id).unwrap(), PAPER).unwrap();
            cache.open(&id, "offline").unwrap();
        }

        let oldest = PaperId::new("2501.00000", NonZeroU32::MIN);
        let entries = cache.recent.entries.lock().unwrap();
        assert_eq!(entries.len(), RECENT_DOCUMENTS.get());
        assert!(!entries.contains(&oldest));
        drop(entries);

        assert_eq!(
            fs::read(cache.cached_path(&oldest).unwrap()).unwrap(),
            PAPER
        );
        assert_eq!(cache.open(&oldest, "offline").unwrap().page_count(), 3);
    }
}
