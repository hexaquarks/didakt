use std::{fs, num::NonZeroU32};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use didakt::{
    discovery::{Completion, FeedResults},
    library::{Library, ReadingPosition},
    paper::{Paper, PaperId},
    workspace::{
        Workspace,
        research::{QueueCommand, ResearchStore},
    },
};
use ratatui::layout::Rect;

use super::pdf_screen;

#[test]
fn saved_actions_add_the_exact_edition_and_offer_open_queue_without_resetting_progress() {
    let profile = tempfile::tempdir().unwrap();
    let library_path = profile.path().join("library");
    let cache = profile.path().join("pdf");
    let library = Library::new(library_path.clone());
    let paper = paper();
    let position = ReadingPosition {
        page: 9,
        ..ReadingPosition::default()
    };
    library.save(paper.clone(), position).unwrap();

    let mut workspace = Workspace::with_profile(library_path.clone(), cache).unwrap();
    wait(&mut workspace, "Inference budgets");
    prefix(&mut workspace, 'p');
    key(&mut workspace, KeyCode::Char('a'));
    wait(&mut workspace, "Add to queue");
    key(&mut workspace, KeyCode::Enter);

    wait(&mut workspace, "o  Open queue");
    assert_eq!(library.load().unwrap().position(&paper.id), Some(position));
    key(&mut workspace, KeyCode::Char('a'));
    wait(&mut workspace, "Open queue");
    key(&mut workspace, KeyCode::Enter);

    let queue = wait(&mut workspace, "Up next");
    assert!(queue.contains("Page 9"));
    assert_eq!(
        ResearchStore::new(library_path)
            .load_queue()
            .unwrap()
            .up_next()
            .len(),
        1
    );
}

#[test]
fn queueing_an_unsaved_ready_reader_checkpoints_the_displayed_page_on_first_save() {
    let profile = tempfile::tempdir().unwrap();
    let library_path = profile.path().join("library");
    let cache = profile.path().join("pdf");
    let paper = paper();
    fs::create_dir_all(&cache).unwrap();
    let pdf = include_bytes!("../fixtures/raster-retention.pdf");
    fs::write(cache.join(format!("{}.pdf", paper.id)), pdf).unwrap();

    let mut workspace = Workspace::with_profile(library_path.clone(), cache).unwrap();
    workspace.open(paper.clone());
    wait(&mut workspace, "1/9");
    for page in 2..=9 {
        key(&mut workspace, KeyCode::Right);
        wait(&mut workspace, &format!("{page}/9"));
    }

    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Add to queue");
    click(&mut workspace, &menu, "Add to queue");
    key(&mut workspace, KeyCode::Char('p'));
    let reader = wait(&mut workspace, "o  Open queue");
    assert!(reader.contains("a  Actions"), "{reader}");
    drop(workspace);

    let saved = Library::new(library_path.clone()).load().unwrap();
    assert_eq!(saved.position(&paper.id).unwrap().page, 9);
    let queue = ResearchStore::new(library_path).load_queue().unwrap();
    assert_eq!(queue.reading()[0].id, paper.id);
}

#[test]
fn save_and_queue_from_browse_starts_the_exact_live_reader_at_its_displayed_page() {
    let profile = tempfile::tempdir().unwrap();
    let library_path = profile.path().join("library");
    let cache = profile.path().join("pdf");
    let paper = paper();
    let mut other_edition = paper.clone();
    other_edition.id = PaperId::new(paper.id.work_id(), NonZeroU32::new(2).unwrap());
    other_edition.title = "Revised inference budgets".into();
    fs::create_dir_all(&cache).unwrap();
    fs::write(
        cache.join(format!("{}.pdf", paper.id)),
        include_bytes!("../fixtures/raster-retention.pdf"),
    )
    .unwrap();

    let mut workspace = Workspace::with_profile(library_path.clone(), cache.clone()).unwrap();
    workspace.open(paper.clone());
    wait(&mut workspace, "1/9");
    for page in 2..=9 {
        key(&mut workspace, KeyCode::Right);
        wait(&mut workspace, &format!("{page}/9"));
    }

    prefix(&mut workspace, 'n');
    wait(&mut workspace, "Agriculture & Biology");
    key(&mut workspace, KeyCode::Char('/'));
    key(&mut workspace, KeyCode::Char('x'));
    key(&mut workspace, KeyCode::Enter);
    let request = workspace.take_discovery_update().unwrap();
    workspace.finish_discovery(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(vec![
            paper.clone(),
            other_edition.clone(),
        ])),
    });

    let results = wait(&mut workspace, &other_edition.title);
    click(&mut workspace, &results, &other_edition.title);
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Bookmark & queue");
    click(&mut workspace, &menu, "Bookmark & queue");
    wait(&mut workspace, "o  Open queue");

    let results = wait(&mut workspace, &paper.title);
    click(&mut workspace, &results, &paper.title);
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Bookmark & queue");
    click(&mut workspace, &menu, "Bookmark & queue");
    wait(&mut workspace, "o  Open queue");
    assert_eq!(workspace.selected_paper().unwrap().id, paper.id);
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "9/9");
    drop(workspace);

    let library = Library::new(library_path.clone());
    assert_eq!(library.load().unwrap().position(&paper.id).unwrap().page, 9);
    let queue = ResearchStore::new(library_path.clone())
        .load_queue()
        .unwrap();
    assert_eq!(queue.reading()[0].id, paper.id);
    assert_eq!(queue.up_next()[0].id, other_edition.id);
    assert_eq!(
        library.load().unwrap().position(&other_edition.id),
        Some(ReadingPosition::default())
    );

    let mut restarted = Workspace::with_profile(library_path, cache).unwrap();
    wait(&mut restarted, "Saved papers");
    key(&mut restarted, KeyCode::Down);
    key(&mut restarted, KeyCode::Enter);
    wait(&mut restarted, "Continue reading");
    key(&mut restarted, KeyCode::Enter);
    wait(&mut restarted, "9/9");
    assert_eq!(restarted.active_document().unwrap().0.id, paper.id);
}

#[test]
fn retry_uses_a_reader_that_became_ready_after_the_add_failed() {
    let profile = tempfile::tempdir().unwrap();
    let library_path = profile.path().join("library");
    let cache = profile.path().join("pdf");
    let paper = paper();
    let library = Library::new(library_path.clone());
    let position = ReadingPosition {
        page: 9,
        ..ReadingPosition::default()
    };
    library.save(paper.clone(), position).unwrap();
    fs::create_dir_all(&cache).unwrap();
    fs::write(
        cache.join(format!("{}.pdf", paper.id)),
        include_bytes!("../fixtures/raster-retention.pdf"),
    )
    .unwrap();

    let settings = library_path.join("workspace");
    fs::create_dir_all(&settings).unwrap();
    let research_file = settings.join("research.json");
    fs::write(&research_file, b"{not JSON").unwrap();

    let mut workspace = Workspace::with_profile(library_path.clone(), cache).unwrap();
    wait(&mut workspace, &paper.title);
    prefix(&mut workspace, 'p');
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Add to queue");
    click(&mut workspace, &menu, "Add to queue");
    wait(&mut workspace, "Couldn’t add to queue");

    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "9/9");
    wait(&mut workspace, "Could not record successful open");
    fs::remove_file(research_file).unwrap();
    let competing_position = ReadingPosition {
        page: 7,
        ..position
    };
    Library::new(library_path.clone())
        .save(paper.clone(), competing_position)
        .unwrap();

    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Retry adding to queue");
    click(&mut workspace, &menu, "Retry adding to queue");
    key(&mut workspace, KeyCode::Char('p'));
    let result = wait(&mut workspace, "o  Open queue");
    assert!(result.contains("a  Actions"), "{result}");
    assert!(!result.contains("Could not record successful open"));

    let queue = ResearchStore::new(library_path).load_queue().unwrap();
    assert!(queue.up_next().is_empty());
    assert_eq!(queue.reading()[0].id, paper.id);
    assert_eq!(
        library.load().unwrap().position(&paper.id),
        Some(competing_position)
    );
}

#[test]
fn queue_input_is_owned_by_its_destination_after_leaving_a_saved_search() {
    let profile = tempfile::tempdir().unwrap();
    let library_path = profile.path().join("library");
    let cache = profile.path().join("pdf");
    let paper = paper();
    let library = Library::new(library_path.clone());
    library
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    ResearchStore::new(library_path.clone())
        .apply_queue(QueueCommand::Add {
            id: paper.id.clone(),
            queued_at: time::OffsetDateTime::UNIX_EPOCH,
            opened_at: None,
        })
        .unwrap();

    fs::create_dir_all(&cache).unwrap();
    let pdf = include_bytes!("../fixtures/raster-retention.pdf");
    fs::write(cache.join(format!("{}.pdf", paper.id)), pdf).unwrap();

    let mut workspace = Workspace::with_profile(library_path, cache).unwrap();
    wait(&mut workspace, "Inference budgets");
    prefix(&mut workspace, 'p');
    key(&mut workspace, KeyCode::Char('/'));
    wait(&mut workspace, "Search saved papers");
    key(&mut workspace, KeyCode::Char('I'));
    prefix(&mut workspace, 'h');
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "Up next");

    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "1/9");
}

fn queued_editions(profile: &std::path::Path) -> (Workspace, Paper, Paper) {
    let library_path = profile.join("library");
    let cache = profile.join("pdf");
    fs::create_dir_all(&cache).unwrap();

    let first = paper();
    let mut second = first.clone();
    second.id = PaperId::new(first.id.work_id(), NonZeroU32::new(2).unwrap());
    second.title = "Revised inference budgets".into();
    let pdf = include_bytes!("../fixtures/raster-retention.pdf");
    let library = Library::new(library_path.clone());
    let research = ResearchStore::new(library_path.clone());
    for edition in [&first, &second] {
        library
            .save(edition.clone(), ReadingPosition::default())
            .unwrap();
        research
            .apply_queue(QueueCommand::Add {
                id: edition.id.clone(),
                queued_at: time::OffsetDateTime::UNIX_EPOCH,
                opened_at: None,
            })
            .unwrap();
        fs::write(cache.join(format!("{}.pdf", edition.id)), pdf).unwrap();
    }

    let mut workspace = Workspace::with_profile(library_path, cache).unwrap();
    wait(&mut workspace, "Saved papers");
    (workspace, first, second)
}

fn open_browse_result(workspace: &mut Workspace, paper: &Paper) {
    select_browse_result(workspace, paper);
    key(workspace, KeyCode::Enter);
}

fn select_browse_result(workspace: &mut Workspace, paper: &Paper) {
    prefix(workspace, 'n');
    wait(workspace, "Subjects");
    key(workspace, KeyCode::Char('/'));
    key(workspace, KeyCode::Char('x'));
    key(workspace, KeyCode::Enter);
    let request = workspace.take_discovery_update().unwrap();
    workspace.finish_discovery(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(vec![paper.clone()])),
    });
    wait(workspace, &paper.title);
}

#[test]
fn cite_saved_and_queue_preserves_selection_and_uses_the_exact_edition() {
    let profile = tempfile::tempdir().unwrap();
    let (mut workspace, first, second) = queued_editions(profile.path());
    prefix(&mut workspace, 'p');
    let saved = wait(&mut workspace, "y  Cite");
    click(&mut workspace, &saved, "y  Cite");
    let preview = wait(&mut workspace, "Cite paper");
    assert!(preview.contains("Missing year"), "{preview}");
    click(&mut workspace, &preview, "BibTeX");
    wait(&mut workspace, "@misc");
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "Saved papers");

    prefix(&mut workspace, 'r');
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    let queue = wait(&mut workspace, &second.title);
    click(&mut workspace, &queue, &second.title);
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Cite…");
    click(&mut workspace, &menu, "Cite…");
    key(&mut workspace, KeyCode::Tab);
    let bib = wait(&mut workspace, "@misc");
    assert!(
        bib.contains(&format!("eprint = {{{}}}", second.id)),
        "{bib}"
    );
    assert!(!bib.contains(&format!("eprint = {{{}}}", first.id)));

    key(&mut workspace, KeyCode::Esc);
    key(&mut workspace, KeyCode::Char('y'));
    let preview = wait(&mut workspace, "Cite paper");
    assert!(preview.contains(&format!("abs/{}", second.id)), "{preview}");
}

#[test]
fn resumed_tab_returns_to_the_selected_queue_row_on_back_and_close() {
    let profile = tempfile::tempdir().unwrap();
    let (mut workspace, _, second) = queued_editions(profile.path());
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    let queue = wait(&mut workspace, &second.title);
    click(&mut workspace, &queue, &second.title);
    key(&mut workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "Continue reading");

    prefix(&mut workspace, ']');
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "Continue reading");

    prefix(&mut workspace, '[');
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    prefix(&mut workspace, 'w');
    wait(&mut workspace, "Continue reading");

    key(&mut workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    assert_eq!(workspace.active_document().unwrap().0.id, second.id);
}

fn zoom_queue_chat(workspace: &mut Workspace, first: &Paper) {
    key(workspace, KeyCode::Down);
    key(workspace, KeyCode::Enter);
    let queue = wait(workspace, &first.title);
    click(workspace, &queue, &first.title);
    key(workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(workspace, WIDTH, HEIGHT, "1/9");

    prefix(workspace, 'l');
    prefix(workspace, 'z');
    let zoomed = wait(workspace, "AI Chat");
    assert!(!zoomed.contains("Pages"));
}

#[test]
fn switching_back_from_browse_restores_the_interrupted_chat() {
    let profile = tempfile::tempdir().unwrap();
    let (mut workspace, first, second) = queued_editions(profile.path());
    zoom_queue_chat(&mut workspace, &first);

    open_browse_result(&mut workspace, &second);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    prefix(&mut workspace, '[');
    let zoomed = wait(&mut workspace, "AI Chat");
    assert!(!zoomed.contains("Pages"));
    workspace.handle_paste("restored draft".into());
    wait(&mut workspace, "restored draft");

    prefix(&mut workspace, ']');
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    assert_eq!(workspace.active_document().unwrap().0.id, second.id);
}

#[test]
fn leaving_browse_through_saved_papers_preserves_the_interrupted_chat() {
    let profile = tempfile::tempdir().unwrap();
    let (mut workspace, first, _) = queued_editions(profile.path());
    zoom_queue_chat(&mut workspace, &first);

    prefix(&mut workspace, 'n');
    let browse = wait(&mut workspace, "Agriculture & Biology");
    click(&mut workspace, &browse, "Saved papers");
    assert!(workspace.active_document().is_none());

    prefix(&mut workspace, ']');
    let zoomed = wait(&mut workspace, "AI Chat");
    assert!(!zoomed.contains("Pages"));
    assert!(workspace.handle_paste("restored draft".into()));
    wait(&mut workspace, "restored draft");
}

#[test]
fn closing_the_zoomed_reader_behind_browse_restores_a_usable_list() {
    for same_edition in [false, true] {
        let profile = tempfile::tempdir().unwrap();
        let (mut workspace, first, second) = queued_editions(profile.path());
        zoom_queue_chat(&mut workspace, &first);

        let result = if same_edition { &first } else { &second };
        open_browse_result(&mut workspace, result);
        pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
        if same_edition {
            prefix(&mut workspace, 'w');
        } else {
            let tabs = wait(&mut workspace, "Inference budgets");
            click_button(
                &mut workspace,
                &tabs,
                "Inference budgets",
                MouseButton::Right,
            );
            wait(&mut workspace, "Close");
            key(&mut workspace, KeyCode::Down);
            key(&mut workspace, KeyCode::Enter);
            key(&mut workspace, KeyCode::Esc);
        }

        wait(&mut workspace, &result.title);
        key(&mut workspace, KeyCode::Esc);
        wait(&mut workspace, "Continue reading");
        pdf_screen::wait_for_screen(&mut workspace, 64, 17, "Continue reading", |_| true);

        key(&mut workspace, KeyCode::Enter);
        pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
        assert_eq!(workspace.active_document().unwrap().0.id, first.id);
    }
}

#[test]
fn browse_reselection_of_an_interrupted_strip_visit_returns_to_results() {
    let profile = tempfile::tempdir().unwrap();
    let (mut workspace, first, second) = queued_editions(profile.path());
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    let queue = wait(&mut workspace, &first.title);
    click(&mut workspace, &queue, &first.title);
    key(&mut workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    key(&mut workspace, KeyCode::Esc);

    wait(&mut workspace, "Continue reading");
    prefix(&mut workspace, ']');
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");

    open_browse_result(&mut workspace, &second);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    assert_eq!(workspace.active_document().unwrap().0.id, second.id);
    open_browse_result(&mut workspace, &first);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    assert_eq!(workspace.active_document().unwrap().0.id, first.id);

    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "Subjects");
    wait(&mut workspace, &first.title);
}

#[test]
fn browse_reuses_an_unrelated_tab_and_returns_to_the_interrupted_reader() {
    let profile = tempfile::tempdir().unwrap();
    let (mut workspace, first, second) = queued_editions(profile.path());
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    let queue = wait(&mut workspace, &first.title);
    click(&mut workspace, &queue, &first.title);
    key(&mut workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    key(&mut workspace, KeyCode::Esc);

    let queue = wait(&mut workspace, "Continue reading");
    click(&mut workspace, &queue, &second.title);
    key(&mut workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    key(&mut workspace, KeyCode::Right);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2/9");

    prefix(&mut workspace, 'z');
    let expanded = pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2 / 9");
    assert!(!expanded.contains("AI Chat"));

    open_browse_result(&mut workspace, &first);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    assert_eq!(workspace.active_document().unwrap().0.id, first.id);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "AI Chat");

    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, &first.title);
    key(&mut workspace, KeyCode::Esc);
    let restored = pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2 / 9");
    assert!(!restored.contains("AI Chat"));

    prefix(&mut workspace, 'z');
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2/9");
    assert_eq!(workspace.active_document().unwrap().0.id, second.id);

    key(&mut workspace, KeyCode::Esc);
    let queue = wait(&mut workspace, "Continue reading");
    assert!(queue.find(&first.title).unwrap() < queue.find(&second.title).unwrap());
}

#[test]
fn browse_reselection_checks_the_restored_pdf_and_preserves_the_chat_draft() {
    for interrupted in [false, true] {
        for replaced in [false, true] {
            let profile = tempfile::tempdir().unwrap();
            let (mut workspace, first, second) = queued_editions(profile.path());
            workspace.open(first.clone());
            pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
            key(&mut workspace, KeyCode::Right);
            pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2/9");
            prefix(&mut workspace, 'l');
            assert!(workspace.handle_paste("pending draft".into()));
            wait(&mut workspace, "pending draft");

            if interrupted {
                open_browse_result(&mut workspace, &second);
                pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
                assert_eq!(workspace.active_document().unwrap().0.id, second.id);
            }

            select_browse_result(&mut workspace, &first);
            if replaced {
                let staged = profile.path().join("replacement.pdf");
                let cache = profile.path().join("pdf");
                fs::write(&staged, include_bytes!("../fixtures/physical-pages.pdf")).unwrap();
                fs::rename(staged, cache.join(format!("{}.pdf", first.id))).unwrap();
            }

            key(&mut workspace, KeyCode::Enter);
            let page = if replaced { "/3" } else { "2/9" };
            pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, page);
            assert_eq!(workspace.active_document().unwrap().0.id, first.id);
            prefix(&mut workspace, 'l');
            wait(&mut workspace, "pending draft");
        }
    }
}

#[test]
fn reopening_the_same_edition_from_browse_returns_to_the_selected_queue_row() {
    let profile = tempfile::tempdir().unwrap();
    let (mut workspace, _, second) = queued_editions(profile.path());
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, &second.title);
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "1/9");
    assert_eq!(workspace.active_document().unwrap().0.id, second.id);
    key(&mut workspace, KeyCode::Right);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2/9");

    open_browse_result(&mut workspace, &second);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2/9");

    key(&mut workspace, KeyCode::Esc);
    let browse = wait(&mut workspace, &second.title);
    assert!(!browse.contains("2/9"));
    assert_eq!(workspace.selected_paper().unwrap().id, second.id);

    key(&mut workspace, KeyCode::Esc);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "2/9");
    assert_eq!(workspace.active_document().unwrap().0.id, second.id);

    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "Continue reading");
    key(&mut workspace, KeyCode::Enter);
    pdf_screen::wait_for_page(&mut workspace, WIDTH, HEIGHT, "/9");
    assert_eq!(workspace.active_document().unwrap().0.id, second.id);
}

#[test]
fn save_and_queue_failure_keeps_the_metadata_and_offers_retry_from_browse() {
    let profile = tempfile::tempdir().unwrap();
    let library_path = profile.path().join("library");
    let cache = profile.path().join("pdf");
    let settings = library_path.join("workspace");
    fs::create_dir_all(&settings).unwrap();
    let research_file = settings.join("research.json");
    fs::write(&research_file, b"{not JSON").unwrap();

    let mut workspace = Workspace::with_profile(library_path.clone(), cache.clone()).unwrap();
    wait(&mut workspace, "Browse");
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    wait(&mut workspace, "Agriculture & Biology");
    key(&mut workspace, KeyCode::Char('/'));
    for letter in "budgets".chars() {
        key(&mut workspace, KeyCode::Char(letter));
    }
    key(&mut workspace, KeyCode::Enter);
    let request = workspace.take_discovery_update().unwrap();
    let paper = paper();
    workspace.finish_discovery(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(vec![paper.clone()])),
    });

    wait(&mut workspace, "Inference budgets");
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Bookmark & queue");
    click(&mut workspace, &menu, "Bookmark & queue");

    wait(&mut workspace, "Couldn’t add to queue");
    let library = Library::new(library_path.clone());
    assert_eq!(library.load().unwrap().entries().len(), 1);
    assert!(!cache.join(format!("{}.pdf", paper.id)).exists());

    fs::remove_file(research_file).unwrap();
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Retry adding to queue");
    click(&mut workspace, &menu, "Retry adding to queue");
    wait(&mut workspace, "o  Open queue");
    assert_eq!(
        ResearchStore::new(library_path)
            .load_queue()
            .unwrap()
            .up_next()[0]
            .id,
        paper.id
    );
}

#[test]
fn adding_two_editions_while_the_worker_is_blocked_keeps_both() {
    let profile = tempfile::tempdir().unwrap();
    let library_path = profile.path().join("library");
    let pdf_path = profile.path().join("pdf");
    let library = Library::new(library_path.clone());
    let mut first = paper();
    first.title = "First pending addition".into();
    let mut second = paper();
    second.id = PaperId::new("2611.34935", NonZeroU32::MIN);
    second.title = "Second pending addition".into();
    library
        .save(first.clone(), ReadingPosition::default())
        .unwrap();
    library
        .save(second.clone(), ReadingPosition::default())
        .unwrap();

    let mut workspace = Workspace::with_profile(library_path.clone(), pdf_path).unwrap();
    wait(&mut workspace, "Second pending addition");
    prefix(&mut workspace, 'p');

    let lock = fs::File::options()
        .write(true)
        .open(library_path.join(".lock"))
        .unwrap();
    lock.lock().unwrap();
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Add to queue");
    assert!(menu.contains("First pending addition"));
    key(&mut workspace, KeyCode::Enter);

    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Add to queue");
    assert!(menu.contains("Second pending addition"));
    key(&mut workspace, KeyCode::Enter);
    drop(lock);

    wait(&mut workspace, "o  Open queue");
    let queue = ResearchStore::new(library_path).load_queue().unwrap();
    let ids: Vec<_> = queue.up_next().iter().map(|entry| &entry.id).collect();
    assert_eq!(ids, [&first.id, &second.id]);
}

fn paper() -> Paper {
    Paper {
        id: PaperId::new("2611.34934", NonZeroU32::MIN),
        title: "Inference budgets across agents".into(),
        authors: vec!["Ari North".into()],
        summary: "A deterministic reading fixture.".into(),
        categories: vec!["cs.AI".into()],
        pdf_url: "http://127.0.0.1:1/offline.pdf".into(),
        pdf_check_failed: false,
        published_at: None,
        publication: None,
    }
}

const WIDTH: u16 = 120;
const HEIGHT: u16 = 28;

fn click(workspace: &mut Workspace, screen: &str, text: &str) {
    click_button(workspace, screen, text, MouseButton::Left);
}

fn click_button(workspace: &mut Workspace, screen: &str, text: &str, button: MouseButton) {
    let (row, x) = screen
        .lines()
        .enumerate()
        .find_map(|(row, line)| {
            line.find(text)
                .map(|index| (row, line[..index].chars().count()))
        })
        .unwrap();
    workspace.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(button),
            column: x as u16,
            row: row as u16,
            modifiers: KeyModifiers::NONE,
        },
        Rect::new(0, 0, WIDTH, HEIGHT),
    );
}

fn prefix(workspace: &mut Workspace, command: char) {
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    key(workspace, KeyCode::Char(command));
}

fn key(workspace: &mut Workspace, code: KeyCode) {
    let _ = workspace.handle_key(KeyEvent::from(code));
}

#[track_caller]
fn wait(workspace: &mut Workspace, expected: &str) -> String {
    pdf_screen::wait_for_screen(workspace, WIDTH, HEIGHT, expected, |workspace| {
        !workspace.pdf_graphics_pending()
    })
}
