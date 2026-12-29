use super::*;

fn pending_open() -> (tempfile::TempDir, Workspace, Paper, std::path::PathBuf) {
    let profile = tempfile::tempdir().unwrap();
    let pdf_dir = profile.path().join("pdf");
    fs::create_dir(&pdf_dir).unwrap();
    let paper = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    let path = pdf_dir.join(format!("{}.pdf", paper.id));
    fs::write(&path, PDF).unwrap();

    let mut workspace = Workspace::with_profile(profile.path().join("library"), pdf_dir).unwrap();
    *workspace.graphics.get_mut() = PageGraphics::for_test();
    workspace.open(paper.clone());

    // Extraction starts after the open result is queued. Leave that result unpolled.
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while !path.with_extension("text.json").exists() {
        assert!(
            Instant::now() < deadline,
            "First PDF did not finish opening"
        );
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    workspace.return_from_paper();
    (profile, workspace, paper, path)
}

fn wait_for_open(workspace: &mut Workspace) {
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while workspace.reader.as_ref().unwrap().is_loading() {
        workspace.poll();
        assert!(Instant::now() < deadline, "{}", render(workspace));
        thread::sleep(WORKER_POLL_INTERVAL);
    }
}

#[test]
fn reopening_ignores_a_completed_load_from_before_replacement() {
    let (profile, mut workspace, paper, path) = pending_open();
    let replacement = profile.path().join("replacement.pdf");
    fs::copy("app/tests/fixtures/physical-pages.pdf", &replacement).unwrap();
    fs::rename(replacement, path).unwrap();
    workspace.open(paper);

    wait_for_open(&mut workspace);
    let (_, document, _) = workspace.active_document().unwrap();
    assert_eq!(document.page_count(), 3);

    wait_for_pdf(&mut workspace);
    workspace.record_pdf_presentation();

    for expected in ["2/3", "3/3"] {
        press(&mut workspace, KeyCode::Right);
        wait_for_frame(&mut workspace, |frame| frame.contains(expected));
        workspace.record_pdf_presentation();
    }
    press(&mut workspace, KeyCode::Left);
    wait_for_frame(&mut workspace, |frame| frame.contains("2/3"));
}

#[test]
fn reopening_an_unchanged_pending_pdf_keeps_its_range() {
    let (_profile, mut workspace, paper, _path) = pending_open();
    workspace.open(paper);
    wait_for_open(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().1.page_count(), 2);
}

#[test]
fn missing_or_invalid_replacement_does_not_resurrect_a_queued_document() {
    for missing in [true, false] {
        let (_profile, mut workspace, paper, path) = pending_open();
        fs::remove_file(&path).unwrap();
        if !missing {
            fs::write(&path, b"invalid PDF").unwrap();
        }

        workspace.open(paper.clone());
        wait_for_open(&mut workspace);
        assert!(workspace.reader.as_ref().unwrap().failed());

        workspace.return_from_paper();
        fs::write(path, PDF).unwrap();
        workspace.open(paper);
        wait_for_open(&mut workspace);
        assert_eq!(workspace.active_document().unwrap().1.page_count(), 2);
    }
}

#[test]
fn windows_and_unix_mutool_failures_distinguish_missing_and_denied() {
    use crate::workspace::reader::{Reader, Recovery};
    use std::io::ErrorKind;

    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    let id = PaperId::zotero(&"a".repeat(64), Some(&"b".repeat(64))).unwrap();
    workspace.reader = Some(Reader::new(test_paper(id)));

    let missing = if cfg!(windows) {
        "Reinstall Didakt."
    } else {
        "MuPDF installation"
    };
    for (kind, message) in [
        (ErrorKind::NotFound, missing),
        (ErrorKind::PermissionDenied, "execution permissions"),
    ] {
        let reader = workspace.reader.as_mut().unwrap();
        reader.finish_open(
            Err(crate::pdf::mutool_error(kind.into())),
            ReadingPosition::default(),
        );
        assert!(reader.recovery() == Some(Recovery::Retry));
        let screen = render(&workspace);
        assert!(screen.contains(message), "{screen}");
        assert!(!screen.contains("PATH"), "{screen}");
    }

    let reader = workspace.reader.as_mut().unwrap();
    reader.finish_open(Err(ErrorKind::NotFound.into()), ReadingPosition::default());
    assert!(reader.recovery() == Some(Recovery::Abstract));
}

#[test]
fn pinned_pdf_failures_keep_the_source_and_offer_the_right_recovery() {
    use crate::paper_source::PaperSource;
    use crate::workspace::reader::{Reader, Recovery};
    use std::io::ErrorKind;
    use std::num::NonZeroUsize;

    let (_profile, mut workspace, id) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    let source = PaperSource::new(test_paper(id), NonZeroUsize::new(2).unwrap());
    workspace.reader = Some(Reader::for_source(source));

    for (kind, notice, action) in [
        (ErrorKind::WouldBlock, "Retry later.", Recovery::Retry),
        (
            ErrorKind::InvalidData,
            "PDF could not be verified.",
            Recovery::Abstract,
        ),
    ] {
        let reader = workspace.reader.as_mut().unwrap();
        reader.finish_open(Err(kind.into()), ReadingPosition::default());
        assert!(reader.recovery() == Some(action));
        let screen = render(&workspace);
        assert!(screen.contains("page 2:"), "{screen}");
        assert!(screen.contains(notice), "{screen}");
    }
}

#[test]
fn a_withdrawn_edition_and_a_cache_only_miss_have_different_recovery() {
    use crate::workspace::reader::Recovery;

    let id = PaperId::repository("PSY-4gtzd", Some(NonZeroU32::MIN), &"a".repeat(64)).unwrap();
    let mut paper = test_paper(id);
    paper.pdf_url = "https://www.psyarxiv.org/preprint/4gtzd/v1.pdf".into();
    let mut reader = crate::workspace::reader::Reader::new(paper);

    reader.restoring = true;
    reader.position.page = 2;
    let cache_miss = std::io::Error::new(
        std::io::ErrorKind::NotFound,
        crate::workspace::pdf_loads::CacheMiss,
    );
    reader.finish_open(Err(cache_miss), ReadingPosition::default());
    assert!(reader.recovery() == Some(Recovery::Retry));

    reader.begin_retry();
    let withdrawn = std::io::ErrorKind::NotFound.into();
    reader.finish_open(Err(withdrawn), ReadingPosition::default());
    assert!(reader.recovery() == Some(Recovery::Abstract));
    assert_eq!(reader.position.page, 2);
}

#[test]
fn saved_range_persists_a_presented_clamp_after_shrink() {
    let profile = tempfile::tempdir().unwrap();
    let library_dir = profile.path().join("library");
    let library = Library::new(library_dir.clone());
    let paper = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    let previous = ReadingPosition {
        page: 3,
        ..ReadingPosition::default()
    };
    library.save(paper.clone(), previous).unwrap();

    let pdf_dir = profile.path().join("pdf");
    fs::create_dir(&pdf_dir).unwrap();
    fs::write(pdf_dir.join(format!("{}.pdf", paper.id)), PDF).unwrap();
    let mut workspace = Workspace::with_profile(library_dir, pdf_dir).unwrap();
    *workspace.graphics.get_mut() = PageGraphics::for_test();
    workspace.open(paper.clone());
    assert!(wait_for_pdf(&mut workspace).contains("2/2"));
    assert_eq!(workspace.dashboard.position(&paper.id).page, 3);
    workspace.record_pdf_presentation();
    drop(workspace);

    let saved = library.load().unwrap();
    assert_eq!(saved.position(&paper.id).unwrap().page, 2);
}
