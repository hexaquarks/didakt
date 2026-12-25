use super::*;

#[test]
fn saved_range_ignores_a_completed_load_from_before_reopen() {
    let profile = tempfile::tempdir().unwrap();
    let cache = crate::pdf::PdfCache::new(profile.path().to_owned());
    let paper = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    let path = cache.cached_path(&paper.id).unwrap();
    fs::write(&path, PDF).unwrap();

    let mut workspace = Workspace {
        pdf_loads: Some(crate::workspace::PdfLoads::new(cache)),
        ..Workspace::default()
    };
    workspace.open(paper.clone());

    // Extraction starts after the open result is queued. Leave that result unpolled.
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while !path.with_extension("text.json").exists() {
        assert!(Instant::now() < deadline, "First PDF did not finish opening");
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    workspace.return_from_paper();
    let replacement = profile.path().join("replacement.pdf");
    fs::copy("tests/fixtures/physical-pages.pdf", &replacement).unwrap();
    fs::rename(replacement, path).unwrap();
    workspace.open(paper);

    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while workspace.active_document().is_none() {
        workspace.poll();
        assert!(Instant::now() < deadline, "{}", render(&workspace));
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    let (_, document, _) = workspace.active_document().unwrap();
    assert_eq!(document.page_count(), 3);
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
    workspace.record_pdf_presentation();
    drop(workspace);

    let saved = library.load().unwrap();
    assert_eq!(saved.position(&paper.id).unwrap().page, 2);
}
