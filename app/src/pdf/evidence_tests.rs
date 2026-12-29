use super::*;
use std::num::NonZeroU32;

const ORIGINAL: &[u8] = include_bytes!("../../tests/fixtures/physical-pages.pdf");
const BLANK: &[u8] = include_bytes!("../../tests/fixtures/continuous-pages.pdf");

#[cfg(unix)]
#[test]
fn regenerating_text_preserves_linked_files() {
    use std::os::unix::fs::{MetadataExt, symlink};

    let directory = tempfile::tempdir().unwrap();
    let original = directory.path().join("import.txt");
    fs::write(&original, "User text").unwrap();

    let first = directory.path().join("first.pdf");
    let second = directory.path().join("second.pdf");
    let symbolic = first.with_extension("text.json");
    let hard = second.with_extension("text.json");
    symlink(&original, &symbolic).unwrap();
    fs::hard_link(&original, &hard).unwrap();

    for path in [&first, &second] {
        fs::write(path, ORIGINAL).unwrap();
        assert!(open(path).pages()[0].starts_with("An original fixture"));
    }

    assert_eq!(fs::read_link(&symbolic).unwrap(), original);
    assert_eq!(fs::metadata(&hard).unwrap().nlink(), 2);
    assert_eq!(fs::read_to_string(original).unwrap(), "User text");
}

fn open(path: &Path) -> PdfDocument {
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);
    read_cached_pdf(path.to_owned(), &id)
        .unwrap()
        .into_result()
        .unwrap()
}

fn replace(path: &Path, bytes: &[u8]) {
    let mut staged = NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    staged.write_all(bytes).unwrap();
    staged.persist(path).unwrap();
}

#[test]
fn canceled_waiter_leaves_failed_extraction_for_the_next_live_request() {
    let directory = tempfile::tempdir().unwrap();
    let pdf = directory.path().join("paper.pdf");
    fs::write(&pdf, ORIGINAL).unwrap();
    let document = open(&pdf);
    let (sender, receiver) = tokio::sync::oneshot::channel::<()>();
    let mut failed = document.evidence.failed.lock().unwrap();

    std::thread::scope(|scope| {
        let (started, waiting) = std::sync::mpsc::sync_channel(0);
        let reader = &document;
        let waiter = scope.spawn(move || {
            started.send(()).unwrap();
            reader.pages_if(|| {
                assert!(reader.evidence.failed.try_lock().is_err());
                !sender.is_closed()
            })
        });

        waiting.recv().unwrap();
        drop(receiver);
        *failed = true;
        drop(failed);
        assert!(waiter.join().unwrap().is_none());
    });

    assert!(matches!(document.text_state(), TextState::Failed));
    assert!(!pdf.with_extension("text.json").exists());
    assert_eq!(document.pages().len(), 3);
}

#[test]
fn swapping_the_path_during_extraction_never_publishes_another_files_pages() {
    let directory = tempfile::tempdir().unwrap();
    let pdf = directory.path().join("paper.pdf");
    let sidecar = pdf.with_extension("text.json");
    fs::write(&pdf, ORIGINAL).unwrap();
    let document = open(&pdf);

    let result = document.load_evidence(|snapshot, count| {
        replace(&pdf, BLANK);
        let pages = extract_text(snapshot, count)?;
        assert!(pages[0].starts_with("An original fixture"));
        assert_eq!(fs::read(snapshot)?, ORIGINAL);

        Ok(pages)
    });
    assert!(result.is_err());
    assert!(!sidecar.exists());

    let replacement = open(&pdf);
    assert_eq!(replacement.pages(), ["", "", ""]);
    replace(&pdf, ORIGINAL);
    assert!(replacement.pages().is_empty());

    let restored = open(&pdf);
    assert!(restored.pages()[0].starts_with("An original fixture"));
    fs::remove_file(sidecar).unwrap();
    assert_eq!(restored.pages(), open(&pdf).pages());
}

#[cfg(any(unix, windows))]
#[test]
fn even_a_restored_path_must_still_belong_to_the_open_document() {
    let directory = tempfile::tempdir().unwrap();
    let pdf = directory.path().join("paper.pdf");
    fs::write(&pdf, ORIGINAL).unwrap();
    let modified = fs::metadata(&pdf).unwrap().modified().unwrap();
    let document = open(&pdf);

    let result = document.load_evidence(|snapshot, count| {
        replace(&pdf, BLANK);
        let pages = extract_text(snapshot, count)?;
        replace(&pdf, ORIGINAL);
        fs::File::options()
            .write(true)
            .open(&pdf)?
            .set_modified(modified)?;

        Ok(pages)
    });

    assert!(result.is_err());
    assert!(!pdf.with_extension("text.json").exists());
    assert!(document.pages().is_empty());
    assert!(open(&pdf).pages()[0].starts_with("An original fixture"));
}

#[test]
fn unverified_sidecars_are_rebuilt_even_when_the_original_digest_matches() {
    let directory = tempfile::tempdir().unwrap();
    let pdf = directory.path().join("paper.pdf");
    fs::write(&pdf, ORIGINAL).unwrap();

    let poisoned = serde_json::json!({
        "pdf_digest": blake3::hash(ORIGINAL).to_string(),
        "pages": ["", "", ""]
    });
    fs::write(pdf.with_extension("text.json"), poisoned.to_string()).unwrap();

    assert!(open(&pdf).pages()[0].starts_with("An original fixture"));
    let text = ExtractedText::read(&pdf).unwrap();
    assert_eq!(text.snapshot_digest, blake3::hash(ORIGINAL).to_string());
    assert_eq!(text.pages, open(&pdf).pages());
}

#[test]
fn releasing_a_staged_preview_keeps_the_published_evidence_available() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().into());
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);
    let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
    staged.write_all(ORIGINAL).unwrap();
    cache.keep_preview(
        id.clone(),
        PreviewPdf::Staged(Arc::new(staged.into_temp_path())),
    );

    let document = cache.open_cached(&id, false).unwrap().unwrap();
    assert!(document.pages()[0].starts_with("An original fixture"));
}

#[cfg(any(unix, windows))]
#[test]
fn losing_a_link_cannot_mask_a_same_size_rewrite_with_restored_mtime() {
    let mut reordered = ORIGINAL.to_vec();
    let kids = b"Kids[3 0 R 4 0 R 5 0 R]";
    let offset = reordered
        .windows(kids.len())
        .position(|slice| slice == kids)
        .unwrap();
    reordered[offset..offset + kids.len()].copy_from_slice(b"Kids[5 0 R 4 0 R 3 0 R]");

    let directory = tempfile::tempdir().unwrap();
    let pdf = directory.path().join("paper.pdf");
    let alias = directory.path().join("alias.pdf");
    fs::write(&pdf, ORIGINAL).unwrap();
    fs::hard_link(&pdf, &alias).unwrap();
    let modified = fs::metadata(&pdf).unwrap().modified().unwrap();
    let warm = open(&pdf);
    let cold = open(&pdf);
    let original = warm.pages().to_vec();
    let restored = open(&pdf);

    fs::remove_file(alias).unwrap();
    fs::write(&pdf, reordered).unwrap();
    fs::File::options()
        .write(true)
        .open(&pdf)
        .unwrap()
        .set_modified(modified)
        .unwrap();

    assert!(matches!(warm.text_state(), TextState::Replaced));
    assert_eq!(warm.ready_pages(), Some([].as_slice()));
    assert!(warm.pages().is_empty());
    assert!(cold.pages().is_empty());
    assert_eq!(open(&pdf).pages()[2], original[0]);

    // A different reader has now published a valid sidecar for the rewritten bytes.
    assert!(restored.pages().is_empty());
    assert!(restored.ready_pages().is_none());

    fs::write(&pdf, ORIGINAL).unwrap();
    fs::File::options()
        .write(true)
        .open(&pdf)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    #[cfg(unix)]
    assert!(restored.pages().is_empty());
    #[cfg(windows)]
    assert_eq!(restored.pages(), original);
}

#[test]
fn finishing_a_shared_raster_job_keeps_the_published_revision_valid() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().into());
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);
    let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
    staged.write_all(ORIGINAL).unwrap();
    let raster = Arc::new(staged.into_temp_path());
    let temporary = raster.to_path_buf();
    cache.keep_preview(id.clone(), PreviewPdf::Staged(raster.clone()));

    let document = cache.open_cached(&id, false).unwrap().unwrap();
    assert!(temporary.exists());
    let reopened = cache.open_cached(&id, false).unwrap().unwrap();
    drop(raster);
    assert!(document.pages()[0].starts_with("An original fixture"));
    drop(document);
    assert!(!temporary.exists());
    assert!(reopened.pages()[0].starts_with("An original fixture"));
}

#[test]
fn busy_and_blank_documents_never_schedule_a_retry() {
    let directory = tempfile::tempdir().unwrap();
    let pdf = directory.path().join("paper.pdf");
    fs::write(&pdf, BLANK).unwrap();
    let document = open(&pdf);
    let other = document.clone();

    let extracting = document.evidence.failed.lock().unwrap();
    assert!(matches!(other.text_state(), TextState::Loading));
    assert!(!other.retry_text());
    drop(extracting);

    assert_eq!(document.pages(), ["", "", ""]);
    assert!(matches!(other.text_state(), TextState::Ready(_)));
    assert!(!other.retry_text());
}

#[cfg(any(unix, windows))]
#[test]
fn rewriting_a_pdf_while_parsing_cannot_bind_another_editions_text() {
    let directory = tempfile::tempdir().unwrap();
    let pdf = directory.path().join("paper.pdf");
    fs::write(&pdf, ORIGINAL).unwrap();
    let modified = fs::metadata(&pdf).unwrap().modified().unwrap();
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);

    let result = read_cached_pdf_with(pdf, &id, |file, path| {
        let geometry = read_open_geometry(file, path)?;
        let mut replacement = ORIGINAL.to_vec();
        replacement[0] = b'!';
        fs::write(path, replacement)?;
        fs::File::options()
            .write(true)
            .open(path)?
            .set_modified(modified)?;
        Ok(geometry)
    });
    assert!(result.is_err());
}
