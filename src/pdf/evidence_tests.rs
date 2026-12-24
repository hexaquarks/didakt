use super::*;
use std::num::NonZeroU32;

const ORIGINAL: &[u8] = include_bytes!("../../tests/fixtures/physical-pages.pdf");
const BLANK: &[u8] = include_bytes!("../../tests/fixtures/continuous-pages.pdf");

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

#[cfg(unix)]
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
        fs::File::open(&pdf)?.set_modified(modified)?;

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
