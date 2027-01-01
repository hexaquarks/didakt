use std::{
    fs,
    num::NonZeroU32,
    thread,
    time::{Duration, Instant},
};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Cell,
    layout::{Position, Rect},
};
use time::OffsetDateTime;

use super::Workspace;
use crate::{
    discovery::{Completion, FeedResults},
    library::{Library, ReadingPosition},
    page_graphics::{Ink, PageGraphics, PaletteAction},
    paper::{Paper, PaperId},
};

const PDF: &[u8] = include_bytes!("../../tests/fixtures/graphics-pages.pdf");
// Kitty's placeholders address pixels in the uploaded page image.
const IMAGE_CELL: char = '\u{10eeee}';
const WIDTH: u16 = 120;
const HEIGHT: u16 = 22;
const WAIT_FOR_WORKER: Duration = Duration::from_secs(5);
const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(5);

#[test]
fn sidebar_logo_dims_restores_and_releases_both_images_when_hidden() {
    let mut workspace = Workspace::default();
    workspace.sidebar.brand.renderer = PageGraphics::for_test().thumbnail_renderer();
    workspace.about_logo.renderer = PageGraphics::for_test().thumbnail_renderer();
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 43)).unwrap();
    let mut draw_logo = |workspace: &Workspace| {
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let bounds = workspace.sidebar.brand.bounds.get();
        assert_eq!(bounds.height, 2);
        assert_eq!(bounds.y, 1);
        assert_eq!(
            workspace
                .workspace_layout(Rect::new(0, 0, WIDTH, 43))
                .tabs
                .y,
            bounds.y
        );
        let buffer = terminal.backend().buffer();
        assert!(
            bounds
                .positions()
                .all(|point| buffer[point].symbol().contains(IMAGE_CELL))
        );
        let gap = Rect::new(bounds.x, bounds.bottom(), bounds.width, 1);
        assert!(gap.positions().all(|point| buffer[point].symbol() == " "));
        let heading = buffer[(bounds.x + 1, gap.bottom())].symbol();
        assert_eq!(heading, "L");

        buffer[bounds.as_position()].fg
    };

    let original = draw_logo(&workspace);
    workspace.flush_pdf_graphics(&mut Vec::new()).unwrap();
    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('A'));
    assert_ne!(draw_logo(&workspace), original);
    assert_eq!(workspace.about_logo.bounds.get().height, 3);
    workspace.flush_pdf_graphics(&mut Vec::new()).unwrap();

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw_logo(&workspace), original);
    assert!(workspace.about_logo.bounds.get().is_empty());
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('t'));
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(workspace.sidebar.brand.bounds.get().is_empty());

    let mut cleanup = Vec::new();
    workspace.flush_pdf_graphics(&mut cleanup).unwrap();
    assert!(!cleanup.is_empty());
    cleanup.clear();
    workspace.flush_pdf_graphics(&mut cleanup).unwrap();
    assert!(cleanup.is_empty());
}

#[test]
fn quitting_with_about_open_releases_both_logos_once() {
    let mut workspace = Workspace::default();
    workspace.sidebar.brand.renderer = PageGraphics::for_test().thumbnail_renderer();
    workspace.about_logo.renderer = PageGraphics::for_test().thumbnail_renderer();
    workspace.about = Some(Default::default());

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 43)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(!workspace.sidebar.brand.bounds.get().is_empty());
    assert!(!workspace.about_logo.bounds.get().is_empty());
    workspace.flush_pdf_graphics(&mut Vec::new()).unwrap();

    let mut cleanup = Vec::new();
    workspace.stop_pdf_graphics(&mut cleanup).unwrap();
    assert!(workspace.sidebar.brand.bounds.get().is_empty());
    assert!(workspace.about_logo.bounds.get().is_empty());
    assert_eq!(String::from_utf8_lossy(&cleanup).matches("a=d").count(), 2);

    cleanup.clear();
    workspace.stop_pdf_graphics(&mut cleanup).unwrap();
    assert!(cleanup.is_empty());
}

#[test]
fn empty_pane_artwork_reuses_images_and_releases_them_on_switch_and_exit() {
    use super::empty::Icon;

    const KITTY_DELETE: &str = "a=d";
    let mut workspace = Workspace::default();
    workspace.artwork.get_mut().renderer = PageGraphics::for_test().thumbnail_renderer();
    let mut terminal = Terminal::new(TestBackend::new(144, 43)).unwrap();

    for icon in [
        Icon::Browse,
        Icon::Saved,
        Icon::Queue,
        Icon::Notes,
        Icon::Inbox,
        Icon::Projects,
    ] {
        let mut draw = |dimmed| {
            terminal
                .draw(|frame| {
                    let artwork = workspace.artwork.get_mut();
                    artwork.begin_frame(dimmed);
                    artwork.place(frame, frame.area(), icon, 32, 5);
                })
                .unwrap();
            assert!(terminal.backend().to_string().contains(IMAGE_CELL));

            let mut commands = Vec::new();
            workspace.flush_pdf_graphics(&mut commands).unwrap();
            String::from_utf8(commands).unwrap()
        };

        // Each switch retires both the normal and dimmed image from the previous pane.
        let retired = draw(false).matches(KITTY_DELETE).count();
        assert_eq!(retired, if icon == Icon::Browse { 0 } else { 2 });
        assert!(draw(false).is_empty());
        assert!(!draw(true).is_empty());
        assert!(draw(true).is_empty());
        assert!(draw(false).is_empty());
    }

    let mut commands = Vec::new();
    workspace.stop_pdf_graphics(&mut commands).unwrap();
    let cleanup = String::from_utf8(commands).unwrap();
    assert_eq!(cleanup.matches(KITTY_DELETE).count(), 2);
}

#[test]
fn browse_list_stops_loading_while_the_selected_thumbnail_retries() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace =
        Workspace::with_profile(profile.path().join("library"), profile.path().join("pdf"))
            .unwrap();
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("birds".into()));
    press(&mut workspace, KeyCode::Enter);
    let request = workspace.take_discovery_update().unwrap();
    workspace.discovery.include_without_pdf = true;

    let mut paper = test_paper(PaperId::record("W42").unwrap());
    paper.pdf_check_failed = true;
    paper.pdf_url.clear();
    let reply = |event| Completion {
        generation: request.generation,
        result: Ok(event),
    };
    assert!(workspace.finish_discovery(reply(FeedResults::CheckingPdf {
        rank: 0,
        paper: Box::new(paper.clone()),
    })));
    let loading = render(&workspace);
    assert!(loading.contains("Loading papers"), "{loading}");
    assert!(loading.contains("(1/1)…"), "{loading}");

    assert!(workspace.finish_discovery(reply(FeedResults::RowsReady)));
    let listing = render(&workspace);
    assert!(!listing.contains("Loading papers"), "{listing}");
    assert!(!listing.contains("(1/1)…"), "{listing}");
    assert!(!listing.contains("PDF access"), "{listing}");
    assert!(workspace.take_discovery_update().is_none());

    assert!(workspace.finish_discovery(reply(FeedResults::Readable {
        rank: 0,
        paper: Box::new(paper),
    })));
    let settled = render(&workspace);
    assert!(settled.contains("PDF access"), "{settled}");
    assert!(!settled.contains("Loading papers"), "{settled}");
    assert!(workspace.finish_discovery(reply(FeedResults::Verified { next: None })));
}

#[test]
fn compact_browse_lists_missing_pdf_status_and_preserves_paper_actions() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace =
        Workspace::with_profile(profile.path().join("library"), profile.path().join("pdf"))
            .unwrap();
    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('t'));
    let browse = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(browse);
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("galaxy".into()));
    press(&mut workspace, KeyCode::Enter);
    let request = workspace.take_discovery_update().unwrap();
    workspace.discovery.include_without_pdf = true;

    let mut unavailable = test_paper(PaperId::record("W42").unwrap());
    unavailable.title = "Unavailable edition".into();
    unavailable.pdf_url.clear();

    let mut unknown = test_paper(PaperId::record("W43").unwrap());
    unknown.title = "Unverified edition".into();
    unknown.pdf_url.clear();
    unknown.pdf_check_failed = true;

    let mut readable = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    readable.title = "Readable edition".into();
    readable.pdf_url.clear();

    workspace.finish_discovery(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(vec![unavailable, unknown, readable])),
    });

    fn selected_rows(frame: &str) -> impl Iterator<Item = &str> {
        // TestBackend quotes each row. Only the split layout has a right-hand border.
        frame.lines().filter_map(|line| {
            let (_, text) = line.split_once("▌ ")?;
            Some(text.trim_end_matches([' ', '"', '▐', '▕', '│']))
        })
    }

    // A notice shares the last title line, which can wrap above the byline.
    let selected_title = |frame: &str| {
        selected_rows(frame)
            .take_while(|text| !text.starts_with("Fixture author"))
            .collect::<Vec<_>>()
            .join(" ")
    };

    for (width, height) in [(72, 18), (66, 14)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut draw = |workspace: &Workspace| {
            terminal.draw(|frame| workspace.draw(frame)).unwrap();
            terminal.backend().to_string()
        };

        let missing = draw(&workspace);
        assert_eq!(
            selected_title(&missing),
            "Unavailable edition  No PDF found",
            "{missing}"
        );
        assert_eq!(missing.matches("No PDF").count(), 1, "{missing}");
        assert!(missing.contains("Enter  Details"), "{missing}");

        press(&mut workspace, KeyCode::Down);
        let unknown = draw(&workspace);
        assert!(
            matches!(
                selected_title(&unknown).as_str(),
                "Unverified edition  PDF unknown" | "Unverified edition  PDF access unknown"
            ),
            "{unknown}"
        );
        assert!(unknown.contains("Enter  Details"), "{unknown}");

        press(&mut workspace, KeyCode::Down);
        let readable = draw(&workspace);
        assert_eq!(selected_title(&readable), "Readable edition", "{readable}");
        assert!(readable.contains("Enter  Open"), "{readable}");

        let date_column = |frame: &str| {
            let metadata = selected_rows(frame)
                .find(|text| text.starts_with("Fixture author"))
                .unwrap_or_else(|| panic!("missing selected byline in {frame}"));
            metadata
                .find("1970-01-01")
                .unwrap_or_else(|| panic!("missing date in {metadata}"))
        };
        assert_eq!(date_column(&missing), date_column(&readable));
        assert_eq!(date_column(&unknown), date_column(&readable));

        press(&mut workspace, KeyCode::Up);
        press(&mut workspace, KeyCode::Up);
    }

    let wide = render(&workspace);
    assert_eq!(wide.matches("No PDF").count(), 1, "{wide}");
    assert!(!wide.contains("PDF access unknown"), "{wide}");

    press(&mut workspace, KeyCode::Down);
    let unknown = render(&workspace);
    assert!(unknown.contains("PDF access"), "{unknown}");
    assert!(unknown.contains("unknown"), "{unknown}");

    press(&mut workspace, KeyCode::Enter);
    let details = render(&workspace);
    assert!(details.contains("Source"), "{details}");
    assert!(details.contains("PDF access unknown"), "{details}");

    press(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace).contains("Unverified edition"));
}

#[test]
fn clipped_saved_cards_distinguish_unknown_access_from_missing_pdfs() {
    let mut paper = test_paper(PaperId::record("W43").unwrap());
    paper.pdf_url.clear();
    for (failed, expected) in [(true, "PDF unknown"), (false, "No PDF")] {
        paper.pdf_check_failed = failed;
        let preview = super::library::PaperPreview {
            paper: &paper,
            linked: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(11, 1)).unwrap();
        terminal
            .draw(|frame| preview.draw_record_label(frame, frame.area(), 0))
            .unwrap();
        let card = terminal.backend().to_string();
        assert!(card.contains(expected), "{card}");
    }
}

#[test]
fn saved_unverified_pdf_has_one_notice_and_opens_details() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let mut paper = test_paper(PaperId::record("W43").unwrap());
    paper.pdf_url.clear();
    paper.pdf_check_failed = true;
    paper.summary = "Summary without a verified download".into();
    Library::new(library.clone()).ensure_saved(paper).unwrap();

    let mut workspace = Workspace::with_profile(library, profile.path().join("pdf")).unwrap();
    press(&mut workspace, KeyCode::Tab);
    let saved = wait_for_frame(&mut workspace, |frame| frame.contains("PDF access"));
    assert_eq!(saved.matches("unknown").count(), 1, "{saved}");

    press(&mut workspace, KeyCode::Enter);
    let details = render(&workspace);
    assert!(details.contains("PDF access unknown"), "{details}");
    assert!(
        details.contains("Summary without a verified download"),
        "{details}"
    );
    assert!(!workspace.pdf_graphics_pending());

    press(&mut workspace, KeyCode::Esc);
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 12)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let compact = terminal.backend().to_string();
    assert_eq!(
        compact.matches("PDF access unknown").count(),
        1,
        "{compact}"
    );
}

#[test]
fn saved_record_draws_a_file_icon_without_starting_pdf_work() {
    let profile = tempfile::tempdir().unwrap();
    let library_dir = profile.path().join("library");
    let pdf_dir = profile.path().join("pdf");
    let mut paper = test_paper(PaperId::record("W42").unwrap());
    paper.pdf_url.clear();
    Library::new(library_dir.clone())
        .ensure_saved(paper)
        .unwrap();

    let mut workspace = Workspace::with_profile(library_dir, pdf_dir).unwrap();
    press(&mut workspace, KeyCode::Tab);
    let fallback = wait_for_frame(&mut workspace, |frame| frame.contains("No PDF"));
    assert_eq!(fallback.matches("No PDF").count(), 1, "{fallback}");
    assert!(saved_cover_cells(&workspace).is_empty());

    let renderer = PageGraphics::for_test().thumbnail_renderer();
    workspace
        .dashboard
        .thumbnails
        .get_mut()
        .set_renderer(renderer);

    let icon = saved_cover_cells(&workspace);
    assert!(!icon.is_empty());
    let wide = render(&workspace);
    assert!(!wide.contains("No PDF"), "{wide}");
    assert!(!workspace.dashboard.thumbnails.borrow().is_pending());

    press(&mut workspace, KeyCode::Char('a'));
    let dimmed = saved_cover_cells(&workspace);
    assert_eq!(dimmed.len(), icon.len());
    assert_ne!(dimmed[0].fg, icon[0].fg);

    press(&mut workspace, KeyCode::Esc);
    let restored = saved_cover_cells(&workspace);
    assert_eq!(restored[0].fg, icon[0].fg);

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 12)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let compact = terminal.backend().to_string();
    assert_eq!(compact.matches("No PDF").count(), 1, "{compact}");
    assert!(!compact.contains(IMAGE_CELL), "{compact}");
}

#[test]
fn saved_copy_shortcut_matches_only_the_same_work_and_version() {
    let profile = tempfile::tempdir().unwrap();
    let library = Library::new(profile.path().join("library"));
    let record = PaperId::ArxivRecord {
        submission: "2501.01234".into(),
        version: NonZeroU32::MIN,
    };
    let mut metadata = test_paper(record.clone());
    metadata.pdf_url.clear();
    library.ensure_saved(metadata).unwrap();

    let other_work = PaperId::new("2501.22222", NonZeroU32::MIN);
    let other_version = PaperId::new("2501.01234", NonZeroU32::new(2).unwrap());
    library.ensure_saved(test_paper(other_work)).unwrap();
    library.ensure_saved(test_paper(other_version)).unwrap();
    assert!(library.load().unwrap().readable_copy(&record).is_none());

    let exact = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    library.ensure_saved(exact.clone()).unwrap();
    let saved = library.load().unwrap();
    assert_eq!(saved.readable_copy(&record), Some(&exact));
    assert!(saved.readable_copy(&exact.id).is_none());

    let mut workspace =
        Workspace::with_profile(profile.path().join("library"), profile.path().join("pdf"))
            .unwrap();
    press(&mut workspace, KeyCode::Tab);
    let frame = wait_for_frame(&mut workspace, |frame| frame.contains("PDF saved"));
    assert!(!frame.contains("No PDF"), "{frame}");
    assert_eq!(frame.matches("PDF saved").count(), 2, "{frame}");
}

#[test]
fn settings_and_actions_dim_saved_covers_once_and_restores_the_original_image() {
    let profile = tempfile::tempdir().unwrap();
    let pdf_dir = profile.path().join("pdf");
    let library_dir = profile.path().join("library");
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);

    fs::create_dir(&pdf_dir).unwrap();
    fs::write(pdf_dir.join(format!("{id}.pdf")), PDF).unwrap();
    Library::new(library_dir.clone())
        .save(test_paper(id), ReadingPosition::default())
        .unwrap();

    let mut workspace = Workspace::with_profile(library_dir, pdf_dir).unwrap();
    let renderer = PageGraphics::for_test().thumbnail_renderer();
    workspace
        .dashboard
        .thumbnails
        .get_mut()
        .set_renderer(renderer);
    press(&mut workspace, KeyCode::Tab);
    wait_for_pdf(&mut workspace);

    let original = saved_cover_cells(&workspace);
    assert!(!original.is_empty());

    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('s'));

    let dimmed = saved_cover_cells(&workspace);
    assert_eq!(dimmed.len(), original.len());
    assert_ne!(dimmed[0].fg, original[0].fg);

    let mut uploads = Vec::new();
    workspace.flush_pdf_graphics(&mut uploads).unwrap();
    assert!(!uploads.is_empty());

    assert_eq!(saved_cover_cells(&workspace), dimmed);
    uploads.clear();
    workspace.flush_pdf_graphics(&mut uploads).unwrap();
    assert!(uploads.is_empty());

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(saved_cover_cells(&workspace), original);

    press(&mut workspace, KeyCode::Char('a'));
    assert_eq!(saved_cover_cells(&workspace), dimmed);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(saved_cover_cells(&workspace), original);
}

fn saved_cover_cells(workspace: &Workspace) -> Vec<Cell> {
    let mut terminal = Terminal::new(TestBackend::new(200, 30)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();

    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .filter(|cell| cell.symbol().contains(IMAGE_CELL))
        .cloned()
        .collect()
}

#[test]
fn reading_progress_requires_one_continuous_foreground_visit() {
    let (profile, mut workspace, id) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    let mut now = Instant::now();
    let mut advance = |workspace: &mut Workspace, seconds: u64| {
        workspace.poll_reading_progress(now);
        for _ in 0..seconds {
            now += Duration::from_secs(1);
            workspace.poll_reading_progress(now);
        }
    };

    advance(&mut workspace, 7);
    workspace
        .dashboard
        .save(test_paper(id.clone()), ReadingPosition::default());
    wait_for_frame(&mut workspace, |frame| {
        (frame.contains('') || frame.contains("Saved"))
            && !frame.contains('')
            && !frame.contains("Saving…")
    });

    advance(&mut workspace, 4);
    workspace.focus_pane(super::Focus::Assistant);
    advance(&mut workspace, 10);
    workspace.focus_pane(super::Focus::Content);
    advance(&mut workspace, 4);

    workspace.set_terminal_focus(false);
    advance(&mut workspace, 10);
    workspace.set_terminal_focus(true);
    advance(&mut workspace, 4);

    press(&mut workspace, KeyCode::Char('a'));
    assert!(render(&workspace).contains("Actions"));
    advance(&mut workspace, 10);
    press(&mut workspace, KeyCode::Esc);
    wait_for_pdf(&mut workspace);
    advance(&mut workspace, 4);

    press(&mut workspace, KeyCode::Right);
    wait_for_frame(&mut workspace, |frame| frame.contains("2/2"));
    advance(&mut workspace, 6);
    drop(workspace);

    let library = Library::new(profile.path().join("library"));
    let saved = library.load().unwrap();
    let progress = &saved.entries()[0].progress;
    assert_eq!(progress.page_count, 2);
    assert_eq!(progress.viewed, [2].into());
}

#[test]
fn retrying_a_failed_first_bookmark_counts_continued_reading_on_the_same_page() {
    let (profile, mut workspace, id) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    // Drain only library replies so real-time polls cannot interrupt the simulated visit.
    let start = Instant::now();
    for second in 0..6 {
        workspace.poll_reading_progress(start + Duration::from_secs(second));
    }

    let root = profile.path().join("library");
    let lock = root.join(".lock");
    if lock.is_file() {
        fs::remove_file(&lock).unwrap();
    }
    fs::create_dir_all(&lock).unwrap();
    workspace
        .dashboard
        .save(test_paper(id.clone()), ReadingPosition::default());
    workspace.poll_reading_progress(start + Duration::from_secs(6));

    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while workspace.dashboard.membership_error(&id).is_none() {
        workspace.poll_library();
        assert!(Instant::now() < deadline, "Expected a failed bookmark");
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    fs::remove_dir(lock).unwrap();
    workspace
        .dashboard
        .save(test_paper(id.clone()), ReadingPosition::default());

    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while workspace.dashboard.saved().position(&id).is_none() {
        workspace.poll_library();
        assert!(Instant::now() < deadline, "Bookmark retry did not finish");
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    let library = Library::new(root);
    let retried = library.load().unwrap();
    assert!(retried.record(&id).unwrap().progress.viewed.is_empty());

    for second in 7..=13 {
        workspace.poll_reading_progress(start + Duration::from_secs(second));
    }
    drop(workspace);

    let saved = library.load().unwrap();
    assert_eq!(saved.record(&id).unwrap().progress.viewed, [1].into());
}

#[test]
fn chat_recovery_after_unbookmark_counts_a_new_visit_to_a_previously_finished_edition() {
    use super::research::{QueueCommand, ResearchStore};
    use crate::conversation_storage::{CompletedTurn, ConversationStorage};

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path().join("library");
    let pdf = profile.path().join("pdf");
    fs::create_dir_all(&pdf).unwrap();
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);
    let sibling = PaperId::new(id.work_id(), NonZeroU32::new(2).unwrap());
    fs::write(pdf.join(format!("{id}.pdf")), PDF).unwrap();

    let library = Library::new(root.clone());
    let other = library.ensure_saved(test_paper(sibling.clone())).unwrap();
    library.ensure_saved(test_paper(id.clone())).unwrap();
    let store = ResearchStore::new(root.clone());
    store
        .apply_queue(QueueCommand::Add {
            id: id.clone(),
            queued_at: OffsetDateTime::UNIX_EPOCH,
            opened_at: None,
        })
        .unwrap();
    store.apply_queue(QueueCommand::Finish(id.clone())).unwrap();

    let open = || {
        let mut workspace = Workspace::with_profile(root.clone(), pdf.clone()).unwrap();
        *workspace.graphics.get_mut() = PageGraphics::for_test();
        workspace.open(test_paper(id.clone()));
        workspace
    };
    let mut reader = open();
    assert!(wait_for_pdf(&mut reader).contains("1/2"));
    reader.record_pdf_presentation();
    let chats = ConversationStorage::new(&root);
    let turn = CompletedTurn {
        question: "Which page shows the first figure?".into(),
        answer: "The first physical page.".into(),
        cited_pages: vec![1],
    };

    let conversations = root.join("conversations");
    fs::create_dir_all(&conversations).unwrap();
    let lock = fs::File::create(conversations.join(".lock")).unwrap();
    lock.lock().unwrap();
    reader.assistant.restore_chat(&id, vec![turn.clone()]);
    reader.checkpoint_chat(&id);
    wait_for_frame(&mut reader, |frame| frame.contains("Could not save chat"));
    assert!(reader.dashboard.queue.is_finished(&id));
    assert!(chats.load(&id).unwrap().is_empty());
    drop(lock);

    store.unlink_saved(&id).unwrap();
    assert!(!store.load_queue().unwrap().is_finished(&id));
    press(&mut reader, KeyCode::Char('s'));
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while reader.dashboard.persisted_chat_turns(&id) != 1 {
        reader.poll();
        assert!(Instant::now() < deadline, "{}", render(&reader));
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    press(&mut reader, KeyCode::Right);
    wait_for_frame(&mut reader, |frame| frame.contains("2/2"));
    reader.record_pdf_presentation();
    let now = Instant::now();
    for second in 0..=6 {
        reader.poll_reading_progress(now + Duration::from_secs(second));
    }
    drop(reader);

    let saved = Library::new(root.clone()).load().unwrap();
    assert_eq!(saved.record(&sibling), Some(&other));
    assert!(chats.load(&sibling).unwrap().is_empty());
    assert_eq!(chats.load(&id).unwrap(), [turn]);
    assert!(wait_for_pdf(&mut open()).contains("2/2"));
    let record = saved.record(&id).unwrap();
    assert_eq!(record.position.page, 2);
    assert_eq!(record.progress.viewed, [2].into());
    assert_eq!(record.progress.page_count, 2);
}

#[test]
fn discovery_opens_pdf_graphics_and_restores_the_selected_result() {
    let (_profile, mut workspace, id) = open_graphics_fixture();
    let first = wait_for_pdf(&mut workspace);
    assert!(first.contains("1/2"));

    press(&mut workspace, KeyCode::Right);
    let second = wait_for_frame(&mut workspace, |frame| {
        frame.contains(IMAGE_CELL) && frame.contains("2/2")
    });
    assert!(!second.contains("Landscape page"));

    let shortcut = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(shortcut);
    let picker = render(&workspace);
    assert!(
        picker.contains("Browse") && picker.contains("Subjects"),
        "{picker}"
    );
    assert!(!picker.contains("2/2"));
    let mut terminal_commands = Vec::new();
    workspace
        .flush_pdf_graphics(&mut terminal_commands)
        .unwrap();
    assert!(terminal_commands.is_empty());
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Left);
    press(&mut workspace, KeyCode::Char('v'));
    let isolated = render(&workspace);
    assert!(isolated.contains("Browse"));
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    press(&mut workspace, KeyCode::Esc);
    assert!(wait_for_pdf(&mut workspace).contains("2/2"));

    for key in ['v', 'p', 'p'] {
        press(&mut workspace, KeyCode::Char(key));
        let frame = render(&workspace);
        assert!(frame.contains(IMAGE_CELL));
        assert!(!frame.contains("Landscape page"));
        assert!(!frame.contains("PDF/Text"));
        assert!(!frame.contains("Cached PDF"));
    }

    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.active_document().is_some());
    press(&mut workspace, KeyCode::Esc);
    let results = render(&workspace);
    assert!(!results.contains(IMAGE_CELL));
    assert!(results.contains("Page graphics fixture"));
    assert_eq!(workspace.selected_paper().unwrap().id, id);
}

#[test]
fn paper_zoom_steps_keep_the_current_page_and_fit_returns_to_its_top() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    assert!(wait_for_pdf(&mut workspace).contains("100%"));

    let shifted_plus = KeyEvent::new(KeyCode::Char('+'), KeyModifiers::SHIFT);
    let _ = workspace.handle_key(shifted_plus);
    press(&mut workspace, KeyCode::Char('='));
    wait_for_frame(&mut workspace, |frame| frame.contains("120%"));

    press(&mut workspace, KeyCode::Char('-'));
    wait_for_frame(&mut workspace, |frame| frame.contains("110%"));
    press(&mut workspace, KeyCode::Right);
    wait_for_frame(&mut workspace, |frame| {
        (frame.contains("2 / 2") || frame.contains("2/2")) && frame.contains("110%")
    });

    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Char('0'));
    let position = workspace.active_document().unwrap().2;
    assert_eq!(position.page, 2);
    assert_eq!(position.pdf_scroll_row, 0);
}

#[test]
fn nested_browse_back_restores_the_same_zoomed_pdf_pixels() {
    let profile = tempfile::tempdir().unwrap();
    let pdf_dir = profile.path().join("pdf");
    fs::create_dir(&pdf_dir).unwrap();
    let library_dir = profile.path().join("library");

    let saved_id = PaperId::new("2501.01234", NonZeroU32::MIN);
    let other_id = PaperId::new("2501.02345", NonZeroU32::MIN);
    for id in [&saved_id, &other_id] {
        fs::write(pdf_dir.join(format!("{id}.pdf")), PDF).unwrap();
    }
    Library::new(library_dir.clone())
        .save(test_paper(saved_id.clone()), ReadingPosition::default())
        .unwrap();

    let mut workspace = Workspace::with_profile(library_dir, pdf_dir).unwrap();
    render(&workspace);
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("Enter  Open"));
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("1/2") && frame.contains("100%")
    });
    let initial = raster_cells(&workspace);

    for _ in 0..3 {
        press(&mut workspace, KeyCode::Char('='));
    }
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("1/2") && frame.contains("130%")
    });
    for _ in 0..3 {
        press(&mut workspace, KeyCode::Down);
    }
    let before_pan = raster_cells(&workspace);
    press(&mut workspace, KeyCode::Char(']'));
    let zoomed = raster_cells(&workspace);
    assert!(!zoomed.is_empty());
    assert!(
        zoomed != initial && zoomed != before_pan,
        "The fixture must show the pan"
    );

    open_browse_detour(&mut workspace, "comparison", test_paper(other_id.clone()));
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("1/2") && frame.contains("100%")
    });
    assert_eq!(workspace.active_document().unwrap().0.id, other_id);

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    let restored = wait_for_frame(&mut workspace, |frame| frame.contains("1/2"));
    assert_eq!(workspace.active_document().unwrap().0.id, saved_id);
    assert!(
        raster_cells(&workspace) == zoomed,
        "The rendered PDF crop changed.\n{restored}"
    );
    assert!(restored.contains("130%"), "{restored}");

    open_browse_detour(&mut workspace, "compare again", test_paper(other_id));
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("1/2") && frame.contains("100%")
    });
    open_browse_detour(
        &mut workspace,
        "return to original",
        test_paper(saved_id.clone()),
    );

    let reselected = wait_for_frame(&mut workspace, |frame| frame.contains("1/2"));
    assert_eq!(workspace.active_document().unwrap().0.id, saved_id);
    assert!(
        raster_cells(&workspace) == zoomed,
        "The reselected PDF crop changed.\n{reselected}"
    );
}

#[test]
fn finishing_a_reader_swipe_keeps_the_full_wheel_distance_for_the_next_input() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let pane = workspace.reader_pane.get();
    let point = Position::new(pane.x + pane.width / 2, pane.y + pane.height / 2);
    for _ in 0..3 {
        mouse(
            &mut workspace,
            point,
            MouseEventKind::ScrollDown,
            KeyModifiers::NONE,
        );
    }

    let down = Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(workspace.finish_reader_scroll_before(&down));
    assert!(!workspace.finish_reader_scroll_before(&down));
    assert_eq!(workspace.active_document().unwrap().2.pdf_scroll_row, 3);
}

#[test]
fn tmux_arrows_continue_a_reader_swipe_without_skipping_to_its_end() {
    let (profile, mut workspace, _) = open_graphics_fixture();
    *workspace.graphics.get_mut() = PageGraphics::for_tmux_test(profile.path());
    wait_for_pdf(&mut workspace);

    let pane = workspace.reader_pane.get();
    let point = Position::new(pane.x + pane.width / 2, pane.y + pane.height / 2);
    for _ in 0..6 {
        mouse(
            &mut workspace,
            point,
            MouseEventKind::ScrollDown,
            KeyModifiers::NONE,
        );
    }

    for (key, row) in [(KeyCode::Down, 7), (KeyCode::Up, 6)] {
        let arrow = Event::Key(KeyEvent::new(key, KeyModifiers::NONE));
        assert!(!workspace.finish_reader_scroll_before(&arrow));
        press(&mut workspace, key);
        assert_eq!(workspace.active_document().unwrap().2.pdf_scroll_row, row);
        assert!(workspace.tmux_scroll_pending());
    }

    let selection = Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert!(workspace.finish_reader_scroll_before(&selection));
    press(&mut workspace, KeyCode::Down);
    assert!(!workspace.tmux_scroll_pending());
    assert_eq!(workspace.active_document().unwrap().2.pdf_scroll_row, 7);
}

#[test]
fn highlight_palette_accepts_both_shift_tab_encodings() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    for key in [KeyCode::Tab, KeyCode::BackTab] {
        press(&mut workspace, KeyCode::Char('c'));
        let _ = workspace.handle_key(KeyEvent::new(key, KeyModifiers::SHIFT));

        assert!(workspace.focus.get() == super::Focus::Content);
        let focused = workspace.graphics.borrow().palette;
        assert!(focused == Some(PaletteAction::Color(Ink::Purple)));
        press(&mut workspace, KeyCode::Esc);
    }
}

#[test]
fn clear_highlights_requires_confirmation_and_defaults_to_cancel() {
    let (_profile, mut workspace, id) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Char('c'));
    let picker = render(&workspace);
    assert!(picker.contains("Clear all…"));
    assert!(picker.contains("Yellow  ✓"));

    let palette = workspace.graphics.borrow().palette_area;
    let clear = Position::new(palette.x + 1, palette.bottom() - 1);
    mouse(
        &mut workspace,
        clear,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert!(workspace.confirmation.is_none());

    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    press(&mut workspace, KeyCode::Char('h'));
    wait_for_pdf(&mut workspace);

    for cancel in [KeyCode::Enter, KeyCode::Esc] {
        press(&mut workspace, KeyCode::Char('c'));
        press(&mut workspace, KeyCode::Up);
        press(&mut workspace, KeyCode::Enter);
        let dialog = render(&workspace);
        assert!(dialog.contains("Clear 1 annotation from this paper?"));
        assert!(!dialog.contains(&id.to_string()));

        press(&mut workspace, cancel);
        assert!(workspace.confirmation.is_none());
        assert_eq!(workspace.graphics.borrow().highlight_count(), 1);
        wait_for_pdf(&mut workspace);
    }

    click_toolbar(&mut workspace, KeyCode::Char('c'));
    render(&workspace);
    mouse(
        &mut workspace,
        clear,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert!(workspace.confirmation.is_some());
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Enter);
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.graphics.borrow().highlight_count(), 0);
}

#[test]
fn right_click_removes_a_saved_highlight_without_a_selection() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    let highlight = open_highlight_picker(&mut workspace);
    mouse(
        &mut workspace,
        highlight,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_pdf(&mut workspace);
    assert!(!workspace.pdf_selection_active());

    let screen = Rect::new(0, 0, WIDTH, HEIGHT);
    let point = screen
        .positions()
        .find(|&point| workspace.graphics.get_mut().open_picker(point, true))
        .expect("painted saved highlight");
    workspace.graphics.get_mut().dismiss_picker();
    mouse(
        &mut workspace,
        point,
        MouseEventKind::Down(MouseButton::Right),
        KeyModifiers::NONE,
    );
    render(&workspace);

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.graphics.borrow().highlight_count(), 1);

    mouse(
        &mut workspace,
        point,
        MouseEventKind::Down(MouseButton::Right),
        KeyModifiers::NONE,
    );
    render(&workspace);
    press(&mut workspace, KeyCode::Enter);
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.graphics.borrow().highlight_count(), 0);
}

#[test]
fn click_remove_highlight_in_the_context_menu() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    open_highlight_picker(&mut workspace);
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait_for_pdf(&mut workspace);

    let screen = Rect::new(0, 0, WIDTH, HEIGHT);
    assert!(
        screen
            .positions()
            .any(|point| workspace.graphics.get_mut().open_picker(point, true))
    );
    render(&workspace);
    let remove = screen
        .positions()
        .find(|&point| {
            workspace.graphics.borrow().passage_action_at(point)
                == Some(crate::page_graphics::PassageAction::RemoveHighlight)
        })
        .expect("Remove annotation in context menu");
    mouse(
        &mut workspace,
        remove,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.graphics.borrow().highlight_count(), 0);
}

#[test]
fn highlight_toolbar_supports_mouse_keyboard_and_cancel() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    click_toolbar(&mut workspace, KeyCode::Char('c'));
    let choices = render(&workspace);
    for color in Ink::ALL {
        assert!(choices.contains(color.name()), "{choices}");
    }

    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.graphics.borrow().ink, Ink::Yellow);

    press(&mut workspace, KeyCode::Char('c'));
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.graphics.borrow().ink, Ink::Green);

    render(&workspace);
    click_toolbar(&mut workspace, KeyCode::Char('h'));
    render(&workspace);
    let palette = workspace.graphics.borrow().palette_area;
    mouse(
        &mut workspace,
        Position::new(palette.x, palette.y + 2),
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert_eq!(workspace.graphics.borrow().ink, Ink::Pink);

    assert!(!render(&workspace).contains("Highlight"));
    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    assert!(render(&workspace).contains("Highlight"));

    click_toolbar(&mut workspace, KeyCode::Char('c'));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.pdf_selection_active());
    assert_eq!(workspace.graphics.borrow().ink, Ink::Pink);

    click_toolbar(&mut workspace, KeyCode::Char('h'));
    wait_for_pdf(&mut workspace);
    assert!(!workspace.pdf_selection_active());
    assert!(!render(&workspace).contains("Highlight"));
    assert!(workspace.active_document().is_some());
}

#[test]
fn highlight_color_choice_applies_to_selection_and_footer_reuses_it() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    click_toolbar(&mut workspace, KeyCode::Char('c'));
    render(&workspace);
    let palette = workspace.graphics.borrow().palette_area;
    mouse(
        &mut workspace,
        Position::new(palette.x, palette.y + 1),
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_pdf(&mut workspace);
    assert!(!workspace.pdf_selection_active());
    assert_eq!(workspace.graphics.borrow().ink, Ink::Green);

    let path = profile.path().join("library/highlights").join(format!(
        "{}.json",
        crate::paper_files::file_stem(&id).unwrap()
    ));
    let marks: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(marks[0]["color"], "Green");

    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    let mut layout = workspace.workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT));
    let point = layout
        .paper
        .positions()
        .find(|&point| {
            matches!(
                super::view::status_command(&mut layout, &workspace, point),
                Some(super::view::StatusCommand::Key(KeyCode::Char('h')))
            )
        })
        .expect("clickable Highlight in the reader footer");
    mouse(
        &mut workspace,
        point,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_pdf(&mut workspace);
    assert!(!workspace.pdf_selection_active());
    assert_eq!(workspace.graphics.borrow().ink, Ink::Green);
}

#[test]
fn underline_shortcut_and_menu_mark_the_selection() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);

    for modifiers in [KeyModifiers::SHIFT, KeyModifiers::NONE] {
        let (_profile, mut workspace, _) = open_reader_fixture(pdf);
        wait_for_pdf(&mut workspace);
        let _ = workspace.handle_key(select);
        wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
        let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('U'), modifiers));
        wait_for_pdf(&mut workspace);

        assert!(!workspace.pdf_selection_active());
        let marks: Vec<_> = workspace.graphics.borrow().saved_highlights().collect();
        assert_eq!(marks.len(), 1);
        assert!(marks[0].underline);
    }

    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    open_highlight_picker(&mut workspace);
    while workspace.graphics.borrow().focused_passage_action()
        != Some(crate::page_graphics::PassageAction::Underline)
    {
        press(&mut workspace, KeyCode::Down);
    }
    press(&mut workspace, KeyCode::Enter);
    wait_for_pdf(&mut workspace);
    let underlined = workspace
        .graphics
        .borrow()
        .saved_highlights()
        .all(|mark| mark.underline);
    assert!(underlined);
    assert_eq!(workspace.graphics.borrow().highlight_count(), 1);
}

fn open_highlight_picker(workspace: &mut Workspace) -> Position {
    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(workspace, |frame| frame.contains("Selected"));

    let screen = Rect::new(0, 0, WIDTH, HEIGHT);
    let point = screen
        .positions()
        .find(|&point| workspace.graphics.get_mut().open_picker(point, true))
        .expect("painted selection");
    workspace.graphics.get_mut().dismiss_picker();
    mouse(
        workspace,
        point,
        MouseEventKind::Down(MouseButton::Right),
        KeyModifiers::NONE,
    );
    render(workspace);

    screen
        .positions()
        .find(|&point| {
            workspace.graphics.borrow().passage_action_at(point)
                == Some(crate::page_graphics::PassageAction::Highlight)
        })
        .expect("Highlight in passage picker")
}

#[test]
fn highlight_picker_uses_current_ink_and_expires_on_tab_switch_and_close() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, first) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Char('c'));
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Enter);
    let highlight = open_highlight_picker(&mut workspace);
    mouse(
        &mut workspace,
        highlight,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_pdf(&mut workspace);
    assert!(!workspace.pdf_selection_active());
    assert!(workspace.graphics.borrow().palette.is_none());

    let directory = profile.path().join("library/highlights");
    let path = directory.join(format!(
        "{}.json",
        crate::paper_files::file_stem(&first).unwrap()
    ));
    let saved = fs::read(&path).unwrap();
    let marks: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(marks[0]["color"], "Green");

    let second = PaperId::new(first.work_id(), NonZeroU32::new(2).unwrap());
    fs::write(
        profile.path().join("pdf").join(format!("{second}.pdf")),
        pdf,
    )
    .unwrap();
    workspace.open(test_paper(second.clone()));
    wait_for_pdf(&mut workspace);

    let stale = open_highlight_picker(&mut workspace);
    workspace.tab_command('[');
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().0.id, first);
    assert!(
        workspace
            .graphics
            .borrow()
            .passage_action_at(stale)
            .is_none()
    );
    assert!(!workspace.pdf_selection_active());

    let stale = open_highlight_picker(&mut workspace);
    workspace.tab_command('w');
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().0.id, second);
    assert!(
        workspace
            .graphics
            .borrow()
            .passage_action_at(stale)
            .is_none()
    );
    assert_eq!(fs::read(path).unwrap(), saved);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn successive_keyboard_highlights_match_with_or_without_a_pause() {
    let saved = |pause: bool| {
        let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
        let (profile, mut workspace, id) = open_reader_fixture(pdf);
        wait_for_pdf(&mut workspace);

        let character = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
        let _ = workspace.handle_key(character);
        press(&mut workspace, KeyCode::Char('h'));

        // A repeated shortcut belongs to this range, even during extraction.
        press(&mut workspace, KeyCode::Char('h'));
        if pause {
            wait_for_pdf(&mut workspace);
        }

        let line = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
        let _ = workspace.handle_key(line);
        press(&mut workspace, KeyCode::Char('c'));
        press(&mut workspace, KeyCode::Char('2'));
        wait_for_pdf(&mut workspace);

        let stem = crate::paper_files::file_stem(&id).unwrap();
        let path = profile
            .path()
            .join("library/highlights")
            .join(format!("{stem}.json"));
        serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap()
    };

    let expected = saved(true);
    assert_eq!(expected[0]["color"], "Yellow");
    assert_eq!(expected[1]["color"], "Green");
    assert_eq!(saved(false), expected);
}

#[test]
fn pending_highlight_survives_opening_find() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    press(&mut workspace, KeyCode::Char('h'));
    assert!(workspace.graphics.borrow().highlight_pending());

    press(&mut workspace, KeyCode::Char('/'));
    assert!(!workspace.pdf_selection_active());
    wait_for_pdf(&mut workspace);

    let directory = profile.path().join("library/highlights");
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn failed_highlight_during_find_keeps_the_original_selection_for_retry() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let library = Library::new(profile.path().join("library"));
    let lock = library.try_lock_writes().unwrap();
    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    press(&mut workspace, KeyCode::Char('h'));
    press(&mut workspace, KeyCode::Char('/'));
    wait_for_frame(&mut workspace, |frame| frame.contains("Library busy"));

    drop(lock);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.pdf_selection_active());
    press(&mut workspace, KeyCode::Char('h'));
    wait_for_pdf(&mut workspace);
    assert!(!workspace.pdf_selection_active());

    let directory = library.directory().join("highlights");
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn pending_highlight_quits_after_saving_despite_a_new_selection() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let character = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(character);
    press(&mut workspace, KeyCode::Char('h'));

    let line = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(line);
    press(&mut workspace, KeyCode::Char('q'));
    assert!(!workspace.quit_confirmed());

    wait_for_pdf(&mut workspace);
    workspace.poll();
    let directory = profile.path().join("library/highlights");
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
    assert!(workspace.quit_confirmed());
}

#[test]
fn pending_highlight_survives_immediate_close_and_quit() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    press(&mut workspace, KeyCode::Char('h'));
    assert!(workspace.graphics.borrow().highlight_pending());

    workspace.tab_command('w');
    assert!(workspace.active_document().is_some());
    press(&mut workspace, KeyCode::Char('q'));
    assert!(!workspace.quit_confirmed());

    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while !workspace.quit_confirmed() {
        assert!(Instant::now() < deadline);
        workspace.poll();
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    let directory = profile.path().join("library/highlights");
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn highlight_keyboard_retries_the_same_selection_after_lock_contention() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let library = Library::new(profile.path().join("library"));
    let lock = library.try_lock_writes().unwrap();
    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    press(&mut workspace, KeyCode::Char('h'));
    press(&mut workspace, KeyCode::Char('q'));
    wait_for_frame(&mut workspace, |frame| frame.contains("Library busy"));
    workspace.poll();
    assert!(!workspace.quit_confirmed());
    assert!(workspace.pdf_selection_active());

    drop(lock);
    press(&mut workspace, KeyCode::Char('h'));
    wait_for_pdf(&mut workspace);
    assert!(!workspace.pdf_selection_active());

    let directory = library.directory().join("highlights");
    let path = directory.join(format!(
        "{}.json",
        crate::paper_files::file_stem(&id).unwrap()
    ));
    let marks: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(marks[0]["color"], "Yellow");

    let _ = workspace.handle_key(select);
    press(&mut workspace, KeyCode::Char('u'));
    wait_for_frame(&mut workspace, |_| fs::read(&path).unwrap() == b"[]");
    assert_eq!(
        fs::read(profile.path().join("pdf").join(format!("{id}.pdf"))).unwrap(),
        pdf
    );
}

#[test]
fn pdf_toolbar_keyboard_activation_and_search_return_to_the_document() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("2/2"));

    // Repeating Enter at the boundary must not turn back or activate another action.
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    press(&mut workspace, KeyCode::Left);
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("1/2"));

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Right);
    wait_for_frame(&mut workspace, |frame| frame.contains("2/2"));

    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.accepts_paste());

    press(&mut workspace, KeyCode::Esc);
    assert!(!workspace.accepts_paste());
    press(&mut workspace, KeyCode::Left);
    wait_for_frame(&mut workspace, |frame| frame.contains("1/2"));
}

#[test]
fn pdf_toolbar_keeps_fit_targets_fixed_and_outer_margins_equal() {
    const FIT_BUTTON_WIDTH: u16 = 7;
    const INFO_BUTTON_WIDTH: u16 = 3;

    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    let reader = workspace.reader.as_ref().unwrap();

    let (back, forward, fit_controls) = if super::terminal_icons::ghostty_icons_available() {
        ("󱞳", "󱞷", " w |⟷|   0 |⤢| ")
    } else {
        ("<", ">", "w |<->|  0 Fit ")
    };

    for (width, pages_visible) in [
        (80, true),
        (121, true),
        (180, true),
        (65, false),
        (73, false),
        (74, false),
        (78, false),
        (80, false),
        (84, false),
    ] {
        let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
        let rendered = terminal
            .draw(|frame| {
                reader.draw(
                    frame,
                    frame.area(),
                    super::reader::ReaderPresentation {
                        pane: frame.area(),
                        focused: true,
                        pages_visible,
                        stacked_above_chat: false,
                    },
                    &workspace.dashboard,
                    &mut workspace.graphics.borrow_mut(),
                    &workspace.pdf_loading,
                );
            })
            .unwrap();

        let info = rendered
            .area
            .positions()
            .find(|&point| reader.toolbar_key(point) == Some(KeyCode::Char('i')))
            .unwrap();
        let row = info.y;
        let line: String = (0..width)
            .map(|x| rendered.buffer[(x, row)].symbol())
            .collect();
        if pages_visible {
            let margin = crate::theme::PANEL_PADDING;
            let first_icon = " ≡ Sections".chars().count() as u16 + margin + 1;
            assert_eq!(rendered.buffer[(first_icon, row)].symbol(), back);
            assert_eq!(rendered.buffer[(first_icon + 3, row)].symbol(), forward);
            assert_eq!(rendered.buffer[(first_icon + 7, row)].symbol(), "←");
            assert_eq!(width - info.x - INFO_BUTTON_WIDTH, margin);
        } else {
            for key in ['t', 'p', '/', 'h', 'c', '+'] {
                assert!(
                    rendered
                        .area
                        .positions()
                        .any(|point| reader.toolbar_key(point) == Some(KeyCode::Char(key))),
                    "{key} missing from {line}"
                );
            }
            // The fixture has a one-digit page count, saving two cells.
            let labels_fit = width >= 74;
            assert_eq!(line.contains("Pages"), labels_fit, "{line}");
            assert_eq!(line.contains("Find"), labels_fit, "{line}");
            assert_eq!(line.contains('?'), width < 84, "{line}");
        }
        assert_eq!(rendered.buffer[(1, row)].symbol(), "≡");

        let (prefix, _) = line.split_once(fit_controls).unwrap();
        let start = prefix.chars().count() as u16;

        for (offset, key) in [(0, 'w'), (FIT_BUTTON_WIDTH + 1, '0')] {
            let left = start + offset;
            let end = left + FIT_BUTTON_WIDTH;
            for x in left..end {
                assert_eq!(
                    reader.toolbar_key(Position::new(x, row)),
                    Some(KeyCode::Char(key))
                );
            }
            assert_eq!(reader.toolbar_key(Position::new(end, row)), None);
        }
    }
}

#[test]
fn pdf_toolbar_returns_arrows_to_the_document_when_resize_hides_fit() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let mut wide = Terminal::new(TestBackend::new(180, HEIGHT)).unwrap();
    wide.draw(|frame| workspace.draw(frame)).unwrap();
    press(&mut workspace, KeyCode::Enter);
    for _ in 0..3 {
        press(&mut workspace, KeyCode::Right);
    }
    assert_eq!(
        workspace.reader.as_ref().unwrap().toolbar_focus.get(),
        Some(KeyCode::Char('w'))
    );

    let mut compact = Terminal::new(TestBackend::new(58, HEIGHT)).unwrap();
    compact.draw(|frame| workspace.draw(frame)).unwrap();
    press(&mut workspace, KeyCode::Right);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
}

fn toolbar_control(workspace: &Workspace, key: KeyCode) -> Option<Position> {
    let reader = workspace.reader.as_ref().unwrap();
    let pane = workspace
        .workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT))
        .paper;
    pane.positions()
        .find(|&point| reader.toolbar_key(point) == Some(key))
}

fn click_toolbar(workspace: &mut Workspace, key: KeyCode) {
    let point = toolbar_control(workspace, key).expect("enabled toolbar control");
    mouse(
        workspace,
        point,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
}

fn reader_symbol(workspace: &Workspace, symbol: &str) -> Position {
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let tabs = workspace.workspace_layout(buffer.area).tabs;

    // The tab edge uses the same glyph as a scrollbar thumb.
    buffer
        .area
        .positions()
        .filter(|&point| !tabs.contains(point))
        .find(|&point| buffer[point].symbol() == symbol)
        .unwrap()
}

#[test]
fn pages_click_moves_the_backdrop_and_leaves_the_heading_plain() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let mut layout = workspace.workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT));
    let inner = super::view::pane_content(layout.paper);
    let pdf = workspace.pdf_content(inner);
    let center = (inner.x + pdf.x - 2) / 2;
    let heading = Position::new(center, reader_symbol(&workspace, "×").y);
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[heading].symbol(), "g");
    let title_style = buffer[heading].style();

    let second = inner
        .rows()
        .find_map(|row| {
            let point = Position::new(center, row.y);
            (buffer[point].symbol() == "2").then_some(point)
        })
        .expect("second thumbnail label");
    let click = Position::new(center, second.y - 1);
    mouse(
        &mut workspace,
        click,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_frame(&mut workspace, |frame| frame.contains("2/2"));

    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[heading].style(), title_style);
    assert_eq!(buffer[second].fg, crate::theme::ACCENT);
    assert_ne!(buffer[second].bg, buffer[heading].bg);
    for x in [inner.x, pdf.x - 3] {
        assert_eq!(buffer[(x, click.y)].bg, buffer[second].bg);
    }

    let footer = inner.bottom() - 1;
    assert!(
        inner
            .rows()
            .all(|row| buffer[(center, row.y)].symbol() != "─")
    );
    let at_footer = Position::new(center, footer);
    assert!(super::view::status_command(&mut layout, &workspace, at_footer).is_none());
}

#[test]
fn pages_center_the_displayed_page_after_document_and_strip_navigation() {
    fn draw_page(workspace: &mut Workspace, terminal: &mut Terminal<TestBackend>, page: usize) {
        let deadline = Instant::now() + WAIT_FOR_WORKER;
        loop {
            workspace.poll();
            terminal.draw(|frame| workspace.draw(frame)).unwrap();

            let displayed = workspace.graphics.borrow().displayed_position();
            if displayed.is_some_and(|position| position.page == page) {
                return;
            }

            assert!(Instant::now() < deadline, "Page {page} did not appear");
            thread::sleep(WORKER_POLL_INTERVAL);
        }
    }

    let pdf = include_bytes!("../../tests/fixtures/notebook-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    for _ in 0..5 {
        press(&mut workspace, KeyCode::Right);
    }

    let mut terminal = Terminal::new(TestBackend::new(167, 45)).unwrap();
    draw_page(&mut workspace, &mut terminal, 6);

    let buffer = terminal.backend().buffer();
    let screen = *buffer.area();
    let paper = workspace.workspace_layout(screen).paper;
    let inner = super::view::pane_content(paper);
    let center = (inner.x + workspace.pdf_content(inner).x - 2) / 2;
    let labels: Vec<_> = inner
        .rows()
        .map(|row| Position::new(center, row.y))
        .filter(|&point| buffer[point].symbol().parse::<usize>().is_ok())
        .collect();

    assert_eq!(labels.len(), 4);
    assert_eq!(buffer[labels[0]].symbol(), "5");
    assert_eq!(buffer[labels[3]].symbol(), "8");
    assert_eq!(buffer[labels[1]].symbol(), "6");
    assert_eq!(buffer[labels[1]].fg, crate::theme::ACCENT);

    let send_mouse = |workspace: &mut Workspace, point: Position, kind| {
        let event = MouseEvent {
            kind,
            column: point.x,
            row: point.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(workspace.handle_mouse(event, screen));
    };

    send_mouse(
        &mut workspace,
        labels[3],
        MouseEventKind::Down(MouseButton::Left),
    );
    draw_page(&mut workspace, &mut terminal, 8);
    assert_eq!(terminal.backend().buffer()[labels[1]].symbol(), "8");

    press(&mut workspace, KeyCode::Up);
    draw_page(&mut workspace, &mut terminal, 7);
    assert_eq!(terminal.backend().buffer()[labels[1]].symbol(), "7");

    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Char('k'));
    press(&mut workspace, KeyCode::Up);
    draw_page(&mut workspace, &mut terminal, 6);
    assert_eq!(terminal.backend().buffer()[labels[1]].symbol(), "6");

    // Browsing one card ahead leaves page six at the top until it is clicked again.
    send_mouse(&mut workspace, labels[1], MouseEventKind::ScrollDown);
    draw_page(&mut workspace, &mut terminal, 6);
    assert_eq!(terminal.backend().buffer()[labels[0]].symbol(), "6");

    send_mouse(
        &mut workspace,
        labels[0],
        MouseEventKind::Down(MouseButton::Left),
    );
    draw_page(&mut workspace, &mut terminal, 6);
    assert_eq!(terminal.backend().buffer()[labels[1]].symbol(), "6");
}

#[test]
fn pages_wheel_detaches_until_reader_navigation() {
    let pdf = include_bytes!("../../tests/fixtures/notebook-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Char('p'));
    let collapsed = reader_symbol(&workspace, "»");
    let click = MouseEventKind::Down(MouseButton::Left);
    mouse(&mut workspace, collapsed, click, KeyModifiers::NONE);
    let expanded = reader_symbol(&workspace, "«");
    let anchor = workspace.active_document().unwrap().2;

    for _ in 0..12 {
        mouse(
            &mut workspace,
            expanded,
            MouseEventKind::ScrollDown,
            KeyModifiers::NONE,
        );
    }
    let last = Position::new(expanded.x - 6, expanded.y + 3);
    for _ in 0..3 {
        workspace.poll();
        render(&workspace);
        assert_eq!(workspace.active_document().unwrap().2, anchor);
    }

    mouse(&mut workspace, last, click, KeyModifiers::NONE);
    assert_eq!(workspace.active_document().unwrap().2.page, 12);
    press(&mut workspace, KeyCode::Down);
    assert_eq!(workspace.active_document().unwrap().2.page, 12);
    wait_for_frame(&mut workspace, |frame| frame.contains("12/12"));

    for _ in 0..12 {
        mouse(
            &mut workspace,
            expanded,
            MouseEventKind::ScrollUp,
            KeyModifiers::NONE,
        );
    }
    render(&workspace);
    press(&mut workspace, KeyCode::Up);
    wait_for_frame(&mut workspace, |frame| frame.contains("11/12"));
    mouse(&mut workspace, last, click, KeyModifiers::NONE);
    assert!(workspace.active_document().unwrap().2.page >= 11);
}

#[test]
fn pages_ignore_late_scrollbar_release_after_navigation_or_focus_loss() {
    let pdf = include_bytes!("../../tests/fixtures/notebook-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Tab);
    let thumb = reader_symbol(&workspace, "▐");
    let grab = MouseEventKind::Down(MouseButton::Left);
    let release = MouseEventKind::Up(MouseButton::Left);
    let bottom = Position::new(thumb.x, HEIGHT - 1);

    mouse(&mut workspace, thumb, grab, KeyModifiers::NONE);
    press(&mut workspace, KeyCode::Down);
    wait_for_frame(&mut workspace, |frame| frame.contains("2/12"));
    let after_turn = reader_symbol(&workspace, "▐");
    mouse(&mut workspace, bottom, release, KeyModifiers::NONE);
    assert_eq!(reader_symbol(&workspace, "▐"), after_turn);

    mouse(&mut workspace, after_turn, grab, KeyModifiers::NONE);
    workspace.cancel_pending_input();
    mouse(&mut workspace, bottom, release, KeyModifiers::NONE);
    assert_eq!(reader_symbol(&workspace, "▐"), after_turn);
}

#[test]
fn pages_divider_ignores_clicks_until_the_document_is_ready() {
    for visible in [true, false] {
        let (_profile, mut workspace, _) = open_graphics_fixture();
        wait_for_pdf(&mut workspace);
        workspace.pane_sizes.pages_visible = visible;
        let symbol = if visible { "«" } else { "»" };
        let divider = reader_symbol(&workspace, symbol);

        let reader = workspace.reader.as_mut().unwrap();
        let document = reader.document().unwrap().clone();
        reader.finish_open(
            Err(std::io::Error::other("Unavailable PDF")),
            ReadingPosition::default(),
        );

        let click_missing_divider = |workspace: &mut Workspace| {
            assert!(!render(workspace).contains(symbol));
            mouse(
                workspace,
                divider,
                MouseEventKind::Down(MouseButton::Left),
                KeyModifiers::NONE,
            );
            assert_eq!(workspace.pane_sizes.pages_visible, visible);
        };

        click_missing_divider(&mut workspace);
        workspace.reader.as_mut().unwrap().begin_retry();
        click_missing_divider(&mut workspace);

        let reader = workspace.reader.as_mut().unwrap();
        reader.finish_open(Ok(document), ReadingPosition::default());
        assert_eq!(reader_symbol(&workspace, symbol), divider);
    }
}

#[test]
fn pages_toggle_preserves_the_preference_when_the_strip_cannot_fit() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let mut narrow = Terminal::new(TestBackend::new(28, 18)).unwrap();
    let toggle = KeyCode::Char('p');

    for visible in [true, false] {
        narrow.draw(|frame| workspace.draw(frame)).unwrap();
        let reader = workspace.reader.as_ref().unwrap();
        let area = narrow.backend().buffer().area;
        let toggle_enabled = area
            .positions()
            .any(|point| reader.toolbar_key(point) == Some(toggle));
        assert!(!toggle_enabled);

        press(&mut workspace, toggle);
        assert_eq!(workspace.pane_sizes.pages_visible, visible);

        let restored = render(&workspace);
        assert!(restored.contains(if visible { '«' } else { '»' }));
        press(&mut workspace, toggle);
    }
}

#[test]
fn pages_controls_navigate_immediately_and_persist_visibility() {
    let (profile, mut workspace, _) = open_graphics_fixture();
    assert!(wait_for_pdf(&mut workspace).contains('«'));

    press(&mut workspace, KeyCode::Char('p'));
    assert!(render(&workspace).contains('»'));
    click_toolbar(&mut workspace, KeyCode::Char('p'));
    assert!(render(&workspace).contains('«'));

    for (key, page) in [
        (KeyCode::Up, 1),
        (KeyCode::Char('j'), 2),
        (KeyCode::Down, 2),
        (KeyCode::Char('k'), 1),
        (KeyCode::Down, 2),
        (KeyCode::Up, 1),
    ] {
        press(&mut workspace, key);
        assert_eq!(workspace.active_document().unwrap().2.page, page);
    }

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Down);
    wait_for_frame(&mut workspace, |frame| frame.contains("2/2"));

    let divider = reader_symbol(&workspace, "«");
    let first_page = Position::new(divider.x - 6, divider.y - 4);
    let click = MouseEventKind::Down(MouseButton::Left);
    mouse(&mut workspace, first_page, click, KeyModifiers::NONE);
    assert_eq!(workspace.active_document().unwrap().2.page, 1);

    mouse(&mut workspace, divider, click, KeyModifiers::NONE);
    assert!(render(&workspace).contains('»'));
    workspace.reset_pane_sizes();
    drop(workspace);

    let restored =
        Workspace::with_profile(profile.path().join("library"), profile.path().join("pdf"))
            .unwrap();
    assert!(!restored.pane_sizes.pages_visible);
}

#[test]
fn pages_heading_closes_without_moving_the_zoomed_reader() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('+'));
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Down);
    let anchor = workspace.active_document().unwrap().2;
    assert!(anchor.pdf_scroll_row > 0);

    for (width, height) in [(58, 18), (WIDTH, HEIGHT)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let close = buffer
            .area
            .positions()
            .find(|&point| buffer[point].symbol() == "×")
            .expect("expanded Pages close button");
        assert_eq!(buffer[(close.x - 1, close.y)].symbol(), " ");
        assert_eq!(buffer[(close.x + 1, close.y)].symbol(), " ");
        assert_eq!(buffer[(close.x + 2, close.y)].symbol(), "│");
        assert_eq!(buffer[(close.x - 8, close.y)].symbol(), "P");

        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: close.x,
            row: close.y,
            modifiers: KeyModifiers::NONE,
        };
        workspace.handle_mouse(click, Rect::new(0, 0, width, height));
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let collapsed = terminal.backend().to_string();
        assert!(collapsed.contains('»'));
        assert!(!collapsed.contains('×'));
        assert_eq!(workspace.active_document().unwrap().2, anchor);
        assert!(workspace.focus.get() == super::Focus::Content);
        assert!(!workspace.reader.as_ref().unwrap().pages.borrow().focused);

        press(&mut workspace, KeyCode::Char('p'));
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert_eq!(terminal.backend().buffer()[close].symbol(), "×");
        assert_eq!(workspace.active_document().unwrap().2, anchor);
    }
}

#[test]
fn pages_leave_selection_and_find_input_with_the_reader_across_papers() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Tab);
    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);

    // Enter must leave Pages even while the reader is extracting the selection.
    assert!(workspace.reader.as_ref().unwrap().pages.borrow().focused);
    press(&mut workspace, KeyCode::Enter);
    assert!(!workspace.reader.as_ref().unwrap().pages.borrow().focused);

    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.graphics.get_mut().selection_status().is_none());

    press(&mut workspace, KeyCode::Char('/'));
    for letter in "pjk".chars() {
        press(&mut workspace, KeyCode::Char(letter));
    }
    assert!(render(&workspace).contains("/ pjk"));
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.active_document().is_none());

    let other_id = PaperId::new("2501.02345", NonZeroU32::MIN);
    let path = profile.path().join("pdf").join(format!("{other_id}.pdf"));
    fs::write(
        path,
        include_bytes!("../../tests/fixtures/notebook-pages.pdf"),
    )
    .unwrap();
    open_discovery_result(&mut workspace, test_paper(other_id));
    let second = wait_for_frame(&mut workspace, |frame| frame.contains("1/12"));
    assert!(second.contains('«'));
}

#[test]
fn pages_preserve_the_zoomed_scroll_anchor_across_reflow() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('+'));
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Down);
    let anchor = workspace.active_document().unwrap().2;
    assert!(anchor.pdf_scroll_row > 0);

    for width in [58, WIDTH, 48, WIDTH] {
        press(&mut workspace, KeyCode::Char('p'));
        let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert_eq!(workspace.active_document().unwrap().2, anchor);
    }
}

#[test]
fn pdf_quote_from_reader_opens_a_draft_only_after_clicking_the_action() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));

    // Locate the rendered highlight without assuming the same PDF cell on every platform.
    let pane = workspace.reader_pane.get();
    let graphics = workspace.graphics.get_mut();
    assert!(!graphics.dismiss_picker());
    let title = pane
        .positions()
        .find(|&point| graphics.open_picker(point, true))
        .expect("the selected title should be visible");
    graphics.dismiss_picker();

    let action = Position::new(title.x + 1, title.y);
    let right = MouseEventKind::Down(MouseButton::Right);
    mouse(&mut workspace, title, right, KeyModifiers::NONE);
    let picker = render(&workspace);
    assert!(
        workspace
            .graphics
            .borrow()
            .passage_action_at(action)
            .is_some()
    );
    assert!(!picker.contains("PDF p. 1"));

    let outside = pane.as_position();
    mouse(&mut workspace, outside, right, KeyModifiers::NONE);
    assert!(
        workspace
            .graphics
            .borrow()
            .passage_action_at(action)
            .is_none()
    );

    mouse(&mut workspace, title, right, KeyModifiers::NONE);
    render(&workspace);
    let left = MouseEventKind::Down(MouseButton::Left);
    mouse(&mut workspace, action, left, KeyModifiers::NONE);

    let draft = render(&workspace);
    assert!(draft.contains("PDF p. 1"), "{draft}");
    assert!(workspace.handle_paste("Explain this".to_owned()));
    assert!(render(&workspace).contains("Explain this"));
}

#[test]
fn short_reader_shares_the_toolbar_row_with_selection_feedback() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));

    let mut terminal = Terminal::new(TestBackend::new(42, 6)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let selected = terminal.backend().to_string();
    assert!(selected.contains("Selected"), "{selected}");
    assert!(selected.contains("1/2"), "{selected}");

    press(&mut workspace, KeyCode::Esc);
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let cleared = terminal.backend().to_string();
    assert!(!cleared.contains("Selected"), "{cleared}");
    assert!(cleared.contains("100%"), "{cleared}");
}

#[test]
fn focused_toolbar_activates_instead_of_copying_selected_text() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Enter);
    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));

    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.graphics.get_mut().selection_status().is_none());
    let reader = workspace.reader.as_ref().unwrap();
    assert_eq!(reader.toolbar_focus.get(), Some(KeyCode::Right));
}

#[test]
fn pdf_toolbar_can_reverse_a_failed_turn_while_the_first_page_is_still_visible() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.visible_pdf_page(), Some(1));
    workspace.graphics.get_mut().fail_page_for_test(2);

    click_toolbar(&mut workspace, KeyCode::Right);
    let frame = render(&workspace);
    assert!(frame.contains("Retry"));
    assert!(frame.contains(IMAGE_CELL));
    let displayed = workspace.graphics.borrow().displayed_position().unwrap();
    assert_eq!(displayed.page, 1);
    assert_eq!(workspace.visible_pdf_page(), None);
    assert!(toolbar_control(&workspace, KeyCode::Right).is_none());

    click_toolbar(&mut workspace, KeyCode::Left);
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 1);

    press(&mut workspace, KeyCode::Right);
    assert!(render(&workspace).contains("Retry"));
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 1);
}

#[test]
fn only_plain_page_and_zoom_presses_repeat_on_the_current_toolbar() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let screen = Rect::new(0, 0, WIDTH, HEIGHT);
    let press = |key| {
        let point = toolbar_control(&workspace, key).unwrap();
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: point.x,
            row: point.y,
            modifiers: KeyModifiers::NONE,
        }
    };

    let zoom = press(KeyCode::Char('+'));
    assert!(workspace.repeatable_toolbar_press(zoom, screen));
    assert!(workspace.repeatable_toolbar_press(press(KeyCode::Right), screen));
    assert!(!workspace.repeatable_toolbar_press(press(KeyCode::Char('/')), screen));
    assert!(!workspace.repeatable_toolbar_press(zoom, Rect::default()));

    let mut modified = zoom;
    modified.modifiers = KeyModifiers::SHIFT;
    assert!(!workspace.repeatable_toolbar_press(modified, screen));

    let mut drag = zoom;
    drag.kind = MouseEventKind::Drag(MouseButton::Left);
    assert!(!workspace.repeatable_toolbar_press(drag, screen));
}

#[test]
fn pdf_toolbar_clicks_use_the_painted_controls_and_respect_limits() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    assert!(toolbar_control(&workspace, KeyCode::Left).is_none());
    click_toolbar(&mut workspace, KeyCode::Right);
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("2 / 2") || frame.contains("2/2")
    });
    assert!(toolbar_control(&workspace, KeyCode::Right).is_none());

    click_toolbar(&mut workspace, KeyCode::Char('+'));
    wait_for_frame(&mut workspace, |frame| frame.contains("110%"));
    press(&mut workspace, KeyCode::Char('0'));
    wait_for_frame(&mut workspace, |frame| {
        !frame.contains("110%") && frame.contains(IMAGE_CELL)
    });
    assert!(toolbar_control(&workspace, KeyCode::Char('-')).is_none());

    click_toolbar(&mut workspace, KeyCode::Char('w'));
    wait_for_frame(&mut workspace, |frame| frame.contains("100%"));
    for _ in 0..20 {
        press(&mut workspace, KeyCode::Char('+'));
    }
    wait_for_frame(&mut workspace, |frame| frame.contains("300%"));
    assert!(toolbar_control(&workspace, KeyCode::Char('+')).is_none());

    let percentage = reader_symbol(&workspace, "%");
    mouse(
        &mut workspace,
        percentage,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_frame(&mut workspace, |frame| frame.contains("100%"));
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    click_toolbar(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.accepts_paste());
}

#[test]
fn wheel_pans_the_zoomed_pdf_in_both_directions() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Char('='));
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("110%") && frame.contains(IMAGE_CELL)
    });

    let pane = workspace.reader_pane.get();
    let point = Position::new(pane.x + pane.width / 2, pane.y + pane.height / 2);
    let wheel = |workspace: &mut Workspace, kind| {
        mouse(workspace, point, kind, KeyModifiers::NONE);
    };

    let original = raster_cells(&workspace);
    press(&mut workspace, KeyCode::Char(']'));
    let shifted = raster_cells(&workspace);
    assert!(
        shifted != original,
        "The fixture must show a horizontal pan"
    );

    press(&mut workspace, KeyCode::Char('['));
    assert!(raster_cells(&workspace) == original);

    wheel(&mut workspace, MouseEventKind::ScrollRight);
    assert!(
        raster_cells(&workspace) == shifted,
        "Wheel and keyboard must pan right equally"
    );

    wheel(&mut workspace, MouseEventKind::ScrollLeft);
    assert!(
        raster_cells(&workspace) == original,
        "Scrolling left must restore the original crop"
    );

    wheel(&mut workspace, MouseEventKind::ScrollDown);
    assert_eq!(workspace.active_document().unwrap().2.pdf_scroll_row, 1);

    wheel(&mut workspace, MouseEventKind::ScrollUp);
    assert!(
        raster_cells(&workspace) == original,
        "Scrolling up must restore the original crop"
    );
}

#[test]
fn pointer_zoom_and_drag_start_only_on_displayed_pdf_cells() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let first_image = buffer
        .area
        .positions()
        .find(|&point| buffer[point].symbol().contains(IMAGE_CELL))
        .unwrap();
    // A ten percent zoom must move the anchor by at least one full terminal row.
    let point = Position::new(first_image.x + 12, first_image.y + 10);
    assert!(buffer[point].symbol().contains(IMAGE_CELL));

    let toolbar = reader_symbol(&workspace, "%");
    let header = Position::new(point.x, toolbar.y - 1);

    let wheel = MouseEventKind::ScrollUp;
    mouse(&mut workspace, header, wheel, KeyModifiers::CONTROL);
    assert!(render(&workspace).contains("100%"));

    mouse(&mut workspace, point, wheel, KeyModifiers::CONTROL);
    wait_for_frame(&mut workspace, |frame| frame.contains("110%"));
    let anchored = workspace.active_document().unwrap().2;
    assert!(anchored.pdf_scroll_row > 0);

    let press = MouseEventKind::Down(MouseButton::Left);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    let release = MouseEventKind::Up(MouseButton::Left);
    let moved = Position::new(point.x - 2, point.y - 2);

    mouse(&mut workspace, header, press, KeyModifiers::NONE);
    mouse(&mut workspace, moved, drag, KeyModifiers::NONE);
    assert_eq!(workspace.active_document().unwrap().2, anchored);

    mouse(&mut workspace, point, press, KeyModifiers::NONE);
    mouse(&mut workspace, moved, release, KeyModifiers::NONE);
    assert_eq!(workspace.active_document().unwrap().2, anchored);

    mouse(&mut workspace, point, drag, KeyModifiers::NONE);
    assert_eq!(workspace.active_document().unwrap().2, anchored);
}

fn disable_auto_copy(workspace: &mut Workspace) {
    assert!(workspace.editor_settings.auto_copy);
    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(workspace, KeyCode::Char('s'));

    press(workspace, KeyCode::Tab);
    press(workspace, KeyCode::Down);
    press(workspace, KeyCode::Right);
    press(workspace, KeyCode::Tab);
    press(workspace, KeyCode::Right);
    press(workspace, KeyCode::Enter);
    assert!(!workspace.editor_settings.auto_copy);
}

fn drag_without_auto_copy(workspace: &mut Workspace, start: Position, end: Position) -> String {
    workspace.graphics.get_mut().hold_clipboard_writes();

    let left = MouseButton::Left;
    let modifiers = KeyModifiers::NONE;
    mouse(workspace, start, MouseEventKind::Down(left), modifiers);
    mouse(workspace, end, MouseEventKind::Drag(left), modifiers);
    mouse(workspace, end, MouseEventKind::Up(left), modifiers);

    let automatic = workspace.graphics.get_mut().take_clipboard_writes();
    assert!(automatic.is_empty(), "unexpected writes: {automatic:?}");

    let copy = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(copy);
    let mut manual = workspace.graphics.get_mut().take_clipboard_writes();
    assert_eq!(manual.len(), 1);
    manual.pop().unwrap()
}

fn first_word_cell(workspace: &mut Workspace) -> Position {
    // Locate a painted cell in the first word independently of terminal dimensions.
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    wait_for_frame(workspace, |frame| frame.contains("Selected"));
    let graphics = workspace.graphics.get_mut();
    let point = workspace
        .reader_pane
        .get()
        .positions()
        .find(|&point| graphics.open_picker(point, true))
        .expect("selected first word");
    graphics.dismiss_picker();
    graphics.hold_clipboard_writes();

    point
}

fn click_pdf(workspace: &mut Workspace, point: Position) {
    let left = MouseButton::Left;
    mouse(
        workspace,
        point,
        MouseEventKind::Down(left),
        KeyModifiers::NONE,
    );
    mouse(
        workspace,
        point,
        MouseEventKind::Up(left),
        KeyModifiers::NONE,
    );
}

#[test]
fn toolbar_press_interrupts_repeated_clicks_and_unreleased_drags() {
    let pdf = include_bytes!("../../tests/fixtures/reading-order.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let word = first_word_cell(&mut workspace);
    let fit = toolbar_control(&workspace, KeyCode::Char('w')).unwrap();
    click_pdf(&mut workspace, word);
    click_pdf(&mut workspace, word);
    assert!(workspace.graphics.get_mut().selected_passage().is_some());

    click_pdf(&mut workspace, fit);
    click_pdf(&mut workspace, word);
    let graphics = workspace.graphics.get_mut();
    assert_eq!(graphics.selected_passage(), None);
    assert_eq!(graphics.take_clipboard_writes().len(), 1);

    // The release outside the terminal never reached the reader.
    mouse(
        &mut workspace,
        word,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    click_pdf(&mut workspace, fit);
    let graphics = workspace.graphics.get_mut();
    assert!(graphics.take_clipboard_writes().is_empty());
}

#[test]
fn triple_click_copies_wrapped_text_only_in_the_clicked_column() {
    let pdf = include_bytes!("../../tests/fixtures/reading-order.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let point = first_word_cell(&mut workspace);
    for _ in 0..3 {
        click_pdf(&mut workspace, point);
    }

    let graphics = workspace.graphics.get_mut();
    let paragraph = graphics.selected_passage().unwrap();
    assert!(paragraph.starts_with("Left column:"));
    assert!(paragraph.ends_with("L/16 with baseline."));
    assert!(!paragraph.contains("Right column"));
    assert_eq!(graphics.take_clipboard_writes(), [paragraph.as_str()]);

    // The picker only accepts the selection on the painted frame.
    wait_for_frame(&mut workspace, |_| true);
    let graphics = workspace.graphics.get_mut();
    assert!(graphics.open_picker(point, true));
    graphics.request_note();
    assert_eq!(graphics.take_requested_note(), Some(paragraph));
}

#[test]
fn auto_copy_off_keeps_explicit_pdf_copy_after_apply() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    disable_auto_copy(&mut workspace);

    // Find the title on the painted page and warm the text cache before holding writes.
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    let graphics = workspace.graphics.get_mut();
    let title = workspace
        .reader_pane
        .get()
        .positions()
        .find(|&point| graphics.open_picker(point, true))
        .expect("selected title");
    graphics.dismiss_picker();

    let end = Position::new(title.x + 3, title.y);
    let text = drag_without_auto_copy(&mut workspace, title, end);
    assert_eq!(text, "FI");
}

#[test]
fn auto_copy_off_keeps_explicit_chat_copy_after_reopen() {
    let (profile, mut workspace, id) = open_graphics_fixture();
    disable_auto_copy(&mut workspace);
    drop(workspace);

    let library = profile.path().join("library");
    let pdf = profile.path().join("pdf");
    let mut workspace = Workspace::with_profile(library, pdf).unwrap();
    assert!(!workspace.editor_settings.auto_copy);
    *workspace.graphics.get_mut() = PageGraphics::for_test();
    open_discovery_result(&mut workspace, test_paper(id));
    wait_for_pdf(&mut workspace);

    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('c'));
    assert!(workspace.handle_paste("λabcd".into()));
    let start = reader_symbol(&workspace, "λ");
    let end = Position::new(start.x + 3, start.y);
    assert_eq!(drag_without_auto_copy(&mut workspace, start, end), "λabc");
}

fn mouse(
    workspace: &mut Workspace,
    point: Position,
    kind: MouseEventKind,
    modifiers: KeyModifiers,
) {
    let event = MouseEvent {
        kind,
        column: point.x,
        row: point.y,
        modifiers,
    };
    workspace.handle_mouse(event, Rect::new(0, 0, WIDTH, HEIGHT));
}

fn open_graphics_fixture() -> (tempfile::TempDir, Workspace, PaperId) {
    open_reader_fixture(PDF)
}

fn open_reader_fixture(bytes: &[u8]) -> (tempfile::TempDir, Workspace, PaperId) {
    let profile = tempfile::tempdir().unwrap();
    let pdf_dir = profile.path().join("pdf");
    fs::create_dir_all(&pdf_dir).unwrap();

    let id = PaperId::new("2501.01234", NonZeroU32::MIN);
    let cached_pdf = pdf_dir.join(format!("{id}.pdf"));
    fs::write(&cached_pdf, bytes).unwrap();
    let mut workspace = Workspace::with_profile(profile.path().join("library"), pdf_dir).unwrap();
    *workspace.graphics.get_mut() = PageGraphics::for_test();
    open_discovery_result(&mut workspace, test_paper(id.clone()));

    (profile, workspace, id)
}

fn open_discovery_result(workspace: &mut Workspace, paper: Paper) {
    let browse = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(browse);
    press(workspace, KeyCode::Char('/'));

    for letter in "galaxy".chars() {
        press(workspace, KeyCode::Char(letter));
    }

    press(workspace, KeyCode::Enter);
    let request = workspace.take_discovery_update().unwrap();
    workspace.finish_discovery(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(vec![paper])),
    });

    press(workspace, KeyCode::Enter);
}

fn open_browse_detour(workspace: &mut Workspace, query: &str, paper: Paper) {
    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(workspace, KeyCode::Char('n'));
    press(workspace, KeyCode::Char('/'));

    let clear = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(clear);
    assert!(workspace.handle_paste(query.into()));
    press(workspace, KeyCode::Enter);

    let request = workspace.take_discovery_update().unwrap();
    workspace.finish_discovery(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(vec![paper])),
    });
    press(workspace, KeyCode::Enter);
}

fn test_paper(id: PaperId) -> Paper {
    Paper {
        id,
        title: "Page graphics fixture".into(),
        authors: vec!["Fixture author".into()],
        summary: "A test paper with two colored figures.".into(),
        categories: vec!["astro-ph.GA".into()],
        pdf_url: "offline".into(),
        pdf_check_failed: false,
        published_at: Some(OffsetDateTime::UNIX_EPOCH),
        publication: None,
    }
}

fn press(workspace: &mut Workspace, code: KeyCode) {
    let _ = workspace.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn render(workspace: &Workspace) -> String {
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    terminal.backend().to_string()
}

fn raster_cells(workspace: &Workspace) -> Vec<Cell> {
    let layout = workspace.workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT));
    // The fixture reader has one title row and a toolbar with gaps above the raster.
    let content =
        workspace.pdf_content(super::view::pane_content(layout.content_pane(layout.paper)));
    let pdf = super::view::below_header(content, 4);
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();

    pdf.positions().map(|point| buffer[point].clone()).collect()
}

fn wait_for_pdf(workspace: &mut Workspace) -> String {
    wait_for_frame(workspace, |frame| frame.contains(IMAGE_CELL))
}

fn wait_for_frame(workspace: &mut Workspace, ready: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + WAIT_FOR_WORKER;

    loop {
        workspace.poll();

        let frame = render(workspace);
        if ready(&frame) && !workspace.pdf_graphics_pending() {
            return frame;
        }

        assert!(
            Instant::now() < deadline,
            "Reader view did not appear.\n{frame}"
        );
        thread::sleep(WORKER_POLL_INTERVAL);
    }
}

#[test]
fn pdf_search_owns_plain_q_and_printable_shortcuts_only_while_editing() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));

    assert!(workspace.accepts_paste());
    for c in "q?oan/".chars() {
        let key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert!(workspace.handle_key(key).is_continue());
    }
    assert!(workspace.handle_paste("é\nß".to_owned()));

    let draft = render(&workspace);
    assert!(draft.contains("/ q?oan/é ß"));
    assert!(draft.contains("Esc  Cancel"), "{draft}");
    assert!(!draft.contains("  a  Actions"), "{draft}");

    workspace.focus_pane(super::Focus::Assistant);
    workspace.focus_pane(super::Focus::Content);
    assert!(!render(&workspace).contains("Esc  Cancel"));
    assert!(!workspace.accepts_paste());
    let quit = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
    assert!(workspace.handle_key(quit).is_break());
}

#[test]
fn pdf_find_reveals_the_query_after_widening_without_moving_the_caret() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("Marine readings in Montréal".into()));
    press(&mut workspace, KeyCode::Left);

    let mut narrow = Terminal::new(TestBackend::new(20, 12)).unwrap();
    narrow.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(narrow.backend().to_string().contains("Montréal"));

    let wide = render(&workspace);
    assert!(wide.contains("/ Marine readings in Montréal"), "{wide}");
    assert!(workspace.handle_paste("Z".into()));
    assert!(render(&workspace).contains("Marine readings in MontréaZl"));
}

#[test]
fn pdf_search_control_q_remains_global() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));

    let quit = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(workspace.handle_key(quit).is_break());
}

#[test]
fn pdf_search_reveals_physical_pages_and_clears_without_closing_the_reader() {
    let bytes = include_bytes!("../../tests/fixtures/physical-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(bytes);
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("the".to_owned());
    press(&mut workspace, KeyCode::Enter);
    let results = wait_for_frame(&mut workspace, |frame| frame.contains("1 / 2"));
    assert!(results.contains("Esc  Clear"), "{results}");

    press(&mut workspace, KeyCode::Char('n'));
    wait_for_frame(&mut workspace, |frame| frame.contains("2 / 2"));
    workspace.record_pdf_presentation();
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 3);
    assert!(toolbar_control(&workspace, KeyCode::Char('N')).is_some());

    click_toolbar(&mut workspace, KeyCode::Char('N'));
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 2"));
    click_toolbar(&mut workspace, KeyCode::Char('n'));
    wait_for_frame(&mut workspace, |frame| frame.contains("2 / 2"));

    let previous = KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT);
    let _ = workspace.handle_key(previous);
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 2"));
    workspace.record_pdf_presentation();
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 1);

    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace).contains("1 / 2"));
    press(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace).contains("1/3"));
    assert!(workspace.reader.as_ref().unwrap().search.borrow().is_none());
}

#[test]
fn pdf_search_control_shortcuts_step_only_after_submission_and_share_history() {
    let bytes = include_bytes!("../../tests/fixtures/physical-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(bytes);
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Right);
    wait_for_pdf(&mut workspace);
    workspace.record_pdf_presentation();

    let next = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL);
    let previous = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);

    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("body".to_owned());
    let _ = workspace.handle_key(next);
    assert!(workspace.reader.as_ref().unwrap().search_field.is_some());
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 20"));
    workspace.record_pdf_presentation();

    press(&mut workspace, KeyCode::Tab);
    assert!(workspace.reader.as_ref().unwrap().pages.borrow().focused);
    let _ = workspace.handle_key(previous);
    assert!(!workspace.reader.as_ref().unwrap().pages.borrow().focused);
    wait_for_frame(&mut workspace, |frame| frame.contains("20 / 20"));
    workspace.record_pdf_presentation();

    let _ = workspace.handle_key(next);
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 20"));
    press(&mut workspace, KeyCode::Char('n'));
    wait_for_frame(&mut workspace, |frame| frame.contains("2 / 20"));
    workspace.record_pdf_presentation();

    press(&mut workspace, KeyCode::Char('b'));
    wait_for_pdf(&mut workspace);
    workspace.record_pdf_presentation();
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 2);
    assert!(toolbar_control(&workspace, KeyCode::Char('b')).is_none());
}

#[test]
fn pdf_search_updates_highlights_while_typing_pasting_and_deleting_before_enter() {
    let bytes = include_bytes!("../../tests/fixtures/physical-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(bytes);
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('t'));

    let highlight = |workspace: &Workspace| {
        let reader = workspace.reader.as_ref().unwrap();
        let search = reader.search.borrow();
        search.as_ref().unwrap().highlight(1)
    };
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while highlight(&workspace).is_none() {
        assert!(Instant::now() < deadline, "Missing live PDF highlights");
        workspace.poll();
        render(&workspace);
        thread::sleep(WORKER_POLL_INTERVAL);
    }
    let (first, _) = highlight(&workspace).unwrap();
    assert_eq!(first.current, None);

    assert!(workspace.handle_paste("he".to_owned()));
    let (pasted, matches) = highlight(&workspace).unwrap();
    assert_ne!(pasted, first);
    assert_eq!(matches.hits.len(), 1);

    press(&mut workspace, KeyCode::Char('x'));
    assert!(highlight(&workspace).is_none());
    press(&mut workspace, KeyCode::Backspace);
    assert!(highlight(&workspace).is_some());
    press(&mut workspace, KeyCode::Home);
    for _ in "the".chars() {
        press(&mut workspace, KeyCode::Delete);
    }
    assert!(highlight(&workspace).is_none());

    workspace.handle_paste("the".to_owned());
    let (preview, _) = highlight(&workspace).unwrap();
    press(&mut workspace, KeyCode::Enter);
    let (selected, _) = highlight(&workspace).unwrap();
    assert_eq!(selected.query, preview.query);
    assert_eq!(selected.current, Some(0));
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 2"));

    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('x'));
    assert!(highlight(&workspace).is_none());
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(highlight(&workspace).unwrap().0, selected);
}

#[test]
fn pdf_search_replacement_and_empty_submission_discard_old_jobs() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('a'));
    press(&mut workspace, KeyCode::Enter);
    workspace.poll();

    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Backspace);
    press(&mut workspace, KeyCode::Enter);
    workspace.poll();
    assert!(workspace.reader.as_ref().unwrap().search.borrow().is_none());

    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('b'));
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("No matches"));
}

fn click_pdf_footer_escape(workspace: &mut Workspace, label: &str) {
    assert!(render(workspace).contains(label));
    let mut layout = workspace.workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT));
    let escape = layout
        .paper
        .positions()
        .filter(|point| {
            matches!(
                super::view::status_command(&mut layout, workspace, *point),
                Some(super::view::StatusCommand::Key(KeyCode::Esc))
            )
        })
        .last();

    mouse(
        workspace,
        escape.expect("PDF footer escape control"),
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
}

#[test]
fn pdf_search_footer_clicks_cancel_then_clear_without_leaving_the_reader() {
    for action in ['/', 'N'] {
        let (_profile, mut workspace, _) = open_graphics_fixture();
        wait_for_pdf(&mut workspace);

        press(&mut workspace, KeyCode::Char('/'));
        press(&mut workspace, KeyCode::Char('q'));
        press(&mut workspace, KeyCode::Enter);
        press(&mut workspace, KeyCode::Char('/'));
        click_pdf_footer_escape(&mut workspace, "Cancel");
        assert!(render(&workspace).contains("Clear"));

        press(&mut workspace, KeyCode::Enter);
        if action == 'N' {
            press(&mut workspace, KeyCode::Tab);
        }
        assert_eq!(
            workspace.reader.as_ref().unwrap().toolbar_focus.get(),
            Some(KeyCode::Char(action))
        );

        click_pdf_footer_escape(&mut workspace, "Clear");
        assert!(render(&workspace).contains("Esc  Back"));
        let reader = workspace.reader.as_ref().unwrap();
        assert!(reader.search.borrow().is_none());
        assert!(reader.toolbar_focus.get().is_none());

        press(&mut workspace, KeyCode::Right);
        assert_eq!(workspace.active_document().unwrap().2.page, 2);
    }
}

#[test]
fn open_sections_distinguishes_keyboard_focus_in_solarized() {
    use crate::theme::ThemeName;

    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('t'));
    wait_for_frame(&mut workspace, |frame| frame.contains("No sections"));
    press(&mut workspace, KeyCode::Char('w'));

    let sections = KeyCode::Char('t');
    let icon = |workspace: &Workspace| {
        let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let mut point = toolbar_control(workspace, sections).unwrap();
        point.x += 1;
        terminal.backend().buffer()[point].clone()
    };

    for name in [ThemeName::SolarizedDark, ThemeName::SolarizedLight] {
        workspace.editor_settings.theme = name;
        let open = icon(&workspace);
        assert_eq!(open.symbol(), "▸");

        let reader = workspace.reader.as_ref().unwrap();
        reader.toolbar_focus.set(Some(sections));
        let focused = icon(&workspace);
        assert_eq!(focused.symbol(), open.symbol());
        assert_ne!(focused.bg, open.bg);

        reader.toolbar_focus.set(None);
        assert_eq!(icon(&workspace), open);
    }
}

#[test]
fn sections_button_stays_available_while_editing_find() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Char('/'));
    assert!(render(&workspace).contains("≡ Sections"));
    click_toolbar(&mut workspace, KeyCode::Char('t'));
    wait_for_frame(&mut workspace, |frame| frame.contains("No sections"));
    assert!(workspace.reader.as_ref().unwrap().search_field.is_none());
}

#[test]
fn narrow_pdf_search_skips_clipped_buttons_for_focus_and_clicks() {
    let bytes = include_bytes!("../../tests/fixtures/physical-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(bytes);
    wait_for_pdf(&mut workspace);

    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("the".to_owned());
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 2"));

    for (width, last_button) in [(12, 'N'), (15, 'n')] {
        let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
        let reader = workspace.reader.as_ref().unwrap();
        let rendered = terminal
            .draw(|frame| {
                reader.draw(
                    frame,
                    frame.area(),
                    super::reader::ReaderPresentation {
                        pane: frame.area(),
                        focused: true,
                        pages_visible: true,
                        stacked_above_chat: false,
                    },
                    &workspace.dashboard,
                    &mut workspace.graphics.borrow_mut(),
                    &workspace.pdf_loading,
                );
            })
            .unwrap();

        assert!(
            rendered
                .area
                .positions()
                .any(|point| reader.toolbar_key(point) == Some(KeyCode::Char('t')))
        );
        let last_key = KeyCode::Char(last_button);
        let last_hit = rendered
            .area
            .positions()
            .filter(|point| reader.toolbar_key(*point).is_some())
            .last()
            .unwrap();
        assert_eq!(reader.toolbar_key(last_hit), Some(last_key));
        assert_eq!(
            rendered.buffer[(last_hit.x - 1, last_hit.y)].symbol(),
            last_button.to_string()
        );

        press(&mut workspace, KeyCode::Enter);
        press(&mut workspace, KeyCode::BackTab);
        assert_eq!(
            workspace.reader.as_ref().unwrap().toolbar_focus.get(),
            Some(KeyCode::Char('t'))
        );
        press(&mut workspace, KeyCode::BackTab);
        assert_eq!(
            workspace.reader.as_ref().unwrap().toolbar_focus.get(),
            Some(last_key)
        );
        press(&mut workspace, KeyCode::Esc);
    }
}

#[test]
fn paper_information_uses_current_reader_and_restores_position_pixels_and_focus() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Right);
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("2/2") && frame.contains(IMAGE_CELL)
    });

    let paper = &mut workspace.reader.as_mut().unwrap().paper;
    paper.title = "Current reader".into();
    paper.summary = format!("{}Endpoint", "Measurements from the site. ".repeat(100));
    paper.publication = Some(Box::new(crate::paper::Publication {
        venue: Some("Field Studies".into()),
        volume: Some("12".into()),
        issue: Some("3".into()),
        first_page: Some("41".into()),
        last_page: Some("58".into()),
        doi: Some("10.0000/study".into()),
        ..Default::default()
    }));

    let before = raster_cells(&workspace);
    let position = workspace.reader.as_ref().unwrap().position;
    assert!(
        before
            .iter()
            .any(|cell| cell.symbol().starts_with(IMAGE_CELL))
    );

    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Left);
    press(&mut workspace, KeyCode::Left);
    press(&mut workspace, KeyCode::Enter);
    let first = render(&workspace);
    for expected in [
        "Paper information",
        "Current reader",
        "Fixture author",
        "Field Studies",
        "Vol. 12",
        "Issue 3",
        "Pages 41–58",
        "10.0000/study",
        "1970-01-01",
        "astro-ph.GA",
        "Abstract",
    ] {
        assert!(first.contains(expected), "{expected}");
    }
    assert_ne!(raster_cells(&workspace), before);
    assert!(!first.contains("Endpoint"));
    assert!(first.contains("Cite"));

    press(&mut workspace, KeyCode::Char('y'));
    assert!(render(&workspace).contains("Cite paper"));
    assert!(workspace.accepts_paste());
    assert!(!workspace.handle_paste("q".into()));
    press(&mut workspace, KeyCode::Tab);
    assert!(render(&workspace).contains("Current reader"));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(first, render(&workspace));

    assert!(workspace.accepts_paste());
    assert!(!workspace.handle_paste("q".into()));

    press(&mut workspace, KeyCode::PageDown);
    assert_ne!(render(&workspace), first);
    press(&mut workspace, KeyCode::End);
    assert!(render(&workspace).contains("Endpoint"));
    press(&mut workspace, KeyCode::Home);
    assert_eq!(render(&workspace), first);

    mouse(
        &mut workspace,
        Position::new(40, 10),
        MouseEventKind::ScrollDown,
        KeyModifiers::NONE,
    );
    assert_ne!(render(&workspace), first);
    press(&mut workspace, KeyCode::Home);
    let thumb = reader_symbol(&workspace, "▐");
    mouse(
        &mut workspace,
        thumb,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    mouse(
        &mut workspace,
        Position::new(thumb.x, HEIGHT - 1),
        MouseEventKind::Drag(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert!(render(&workspace).contains("Endpoint"));

    press(&mut workspace, KeyCode::Left);
    press(&mut workspace, KeyCode::Esc);
    let reader = workspace.reader.as_ref().unwrap();
    assert_eq!(reader.toolbar_focus.get(), Some(KeyCode::Char('i')));
    assert_eq!(reader.position, position);
    assert!(
        raster_cells(&workspace) == before,
        "PDF crop changed after Escape"
    );
}

#[test]
fn paper_information_handles_sparse_records_and_reflows_unicode_after_resize() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let paper = &mut workspace.reader.as_mut().unwrap().paper;
    paper.title.clear();
    paper.authors.clear();
    paper.summary.clear();
    paper.published_at = None;
    paper.categories.clear();
    click_toolbar(&mut workspace, KeyCode::Char('i'));
    let sparse = render(&workspace);
    assert!(sparse.contains("Untitled paper"));
    assert!(!sparse.contains("Abstract"));
    assert!(!sparse.contains("DOI"));
    press(&mut workspace, KeyCode::Esc);

    let paper = &mut workspace.reader.as_mut().unwrap().paper;
    paper.title = "調査".repeat(65);
    paper.authors = vec!["Zoë García".repeat(24)];
    paper.publication = Some(Box::new(crate::paper::Publication {
        doi: Some(format!("10.0000/{}終", "α".repeat(300))),
        ..Default::default()
    }));

    for (width, height) in [(58, 18), (80, 24), (120, 28)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        if workspace.paper_information.is_none() {
            press(&mut workspace, KeyCode::Enter);
            press(&mut workspace, KeyCode::Left);
            press(&mut workspace, KeyCode::Left);
            press(&mut workspace, KeyCode::Enter);
        }

        press(&mut workspace, KeyCode::Home);
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let top = terminal.backend().to_string();
        assert!(top.contains("Paper information"));
        assert!(top.contains("調査"));
        assert!(top.contains("Zoë"));

        press(&mut workspace, KeyCode::End);
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert!(terminal.backend().to_string().contains("終"));
    }
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.paper_information.is_none());
}

#[test]
fn passage_notes_keep_unsaved_edits_and_reuse_spacing_across_reopens() {
    use super::{EditorInputMode, notes::Notes};
    use crate::paper_notes::PaperNotes;

    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let pdf = profile.path().join("pdf");
    let paper = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    let other = PaperId::new("2501.02345", NonZeroU32::MIN);
    let store = PaperNotes::with_profile(&library, &pdf);
    let open = || {
        let mut notes = Notes::with_profile(&library, &pdf);
        notes.visible = true;
        notes.attach(&paper, Some(2));
        notes
    };

    let mut notes = open();
    assert!(notes.append_passage(&paper.id, "First\nline", EditorInputMode::Standard));
    assert!(notes.handle_paste("Unsaved λ", EditorInputMode::Standard));
    assert!(!notes.append_passage(&other, "Unrelated", EditorInputMode::Standard));
    assert!(notes.append_passage(&paper.id, "Second", EditorInputMode::Standard));
    assert!(notes.append_passage(&paper.id, "Third", EditorInputMode::Standard));
    assert!(notes.poll(Instant::now() + super::notes::AUTOSAVE_DELAY));

    let expected = "\nFirst\nline\n\nUnsaved λ\n\nSecond\n\nThird\n\n";
    assert_eq!(store.read(&paper.id).unwrap().unwrap(), expected);
    assert!(store.read(&other).unwrap().is_none());

    let mut reopened = open();
    assert!(reopened.append_passage(&paper.id, "Fourth", EditorInputMode::Standard));
    reopened.flush().unwrap();
    assert_eq!(
        store.read(&paper.id).unwrap().unwrap(),
        format!("{expected}Fourth\n\n")
    );
}

#[test]
fn the_first_action_claims_the_range_while_pdf_text_loads() {
    use crate::paper_notes::PaperNotes;

    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    for (first, second) in [('t', 'h'), ('h', 't')] {
        let (profile, mut workspace, id) = open_reader_fixture(pdf);
        wait_for_pdf(&mut workspace);

        let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
        let _ = workspace.handle_key(select);
        press(&mut workspace, KeyCode::Char(first));
        press(&mut workspace, KeyCode::Char(second));
        wait_for_pdf(&mut workspace);

        workspace.notes.flush().unwrap();
        let library = profile.path().join("library");
        let notes = PaperNotes::new(&library).read(&id).unwrap();
        let highlights = library.join("highlights");
        if first == 't' {
            assert_eq!(notes.unwrap().trim().chars().count(), 1);
            assert!(!highlights.exists());
        } else {
            assert!(notes.is_none());
            assert_eq!(fs::read_dir(highlights).unwrap().count(), 1);
        }
    }
}

#[cfg(unix)]
#[test]
fn focused_sections_copy_selected_text_before_quit() {
    use std::{env, process::Command};

    // Never send a test passage to the desktop clipboard.
    if env::var_os("DIDAKT_TEST_SECTIONS_COPY").is_none() {
        let directory = tempfile::tempdir().unwrap();
        let mutool = env::split_paths(&env::var_os("PATH").unwrap())
            .map(|path| path.join("mutool"))
            .find(|path| path.is_file())
            .expect("PDF tests require mutool");
        std::os::unix::fs::symlink(mutool, directory.path().join("mutool")).unwrap();

        let status = Command::new(env::current_exe().unwrap())
            .arg("focused_sections_copy_selected_text_before_quit")
            .env("DIDAKT_TEST_SECTIONS_COPY", "1")
            .env("PATH", directory.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    for palette in [false, true] {
        let (_profile, mut workspace, _) = open_reader_fixture(pdf);
        wait_for_pdf(&mut workspace);

        let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
        let _ = workspace.handle_key(select);
        wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
        click_toolbar(&mut workspace, KeyCode::Char('t'));
        wait_for_frame(&mut workspace, |frame| frame.contains("No sections"));
        if palette {
            press(&mut workspace, KeyCode::Char('c'));
        }

        let copy = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(workspace.handle_key(copy).is_continue());
        let graphics = workspace.graphics.get_mut();
        assert_eq!(graphics.selection_status(), Some(("Copying…", true)));
        assert_eq!(graphics.palette.is_some(), palette);
    }
}

#[test]
fn focused_sections_close_without_saving_the_underlying_selection() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    click_toolbar(&mut workspace, KeyCode::Char('t'));
    wait_for_frame(&mut workspace, |frame| frame.contains("No sections"));
    assert!(workspace.pdf_selection_active());

    press(&mut workspace, KeyCode::Char('h'));
    assert!(!workspace.graphics.get_mut().highlight_pending());
    assert!(workspace.pdf_selection_active());

    press(&mut workspace, KeyCode::Char('c'));
    assert!(workspace.graphics.get_mut().palette.is_some());
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.editing_sections());
    assert!(workspace.pdf_selection_active());
    press(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Char('c'));
    assert!(workspace.graphics.get_mut().palette.is_some());
    press(&mut workspace, KeyCode::Char('t'));
    wait_for_frame(&mut workspace, |frame| frame.contains("Pages"));
    assert!(!workspace.notes.visible);
    assert!(workspace.pdf_selection_active());

    click_toolbar(&mut workspace, KeyCode::Char('t'));
    wait_for_frame(&mut workspace, |frame| frame.contains("No sections"));
    click_pdf_footer_escape(&mut workspace, "Esc");
    assert!(!workspace.pdf_selection_active());
    assert!(render(&workspace).contains("No sections"));
}

fn quote_by_keyboard(workspace: &mut Workspace) {
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    wait_for_frame(workspace, |frame| frame.contains("Selected"));
    press(workspace, KeyCode::Char('T'));
    assert!(workspace.graphics.borrow().picker_open());
    press(workspace, KeyCode::Up);
    press(workspace, KeyCode::Enter);
}

#[test]
fn quote_with_source_accepts_keyboard_selection_before_its_scroll_is_painted() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));

    // A keyboard reveal can update the requested row before its raster arrives.
    let reader = workspace.reader.as_mut().unwrap();
    let mut pending = reader.position;
    pending.pdf_scroll_row += 1;
    reader.manual_move(pending);
    assert!(!workspace.graphics.borrow().presented_request(pending));

    press(&mut workspace, KeyCode::Char('T'));
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Enter);

    assert!(workspace.notes.visible);
    workspace.notes.flush().unwrap();
    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    let note = store.read(&id).unwrap().unwrap();
    assert!(note.contains("(didakt://arxiv/2501.01234/v1?p=1)"));
}

#[test]
fn quote_with_source_reveals_hidden_notes_and_follows_the_cached_edition() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, first) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    let stale = open_highlight_picker(&mut workspace);

    let second = PaperId::new(first.work_id(), NonZeroU32::new(2).unwrap());
    fs::write(
        profile.path().join("pdf").join(format!("{second}.pdf")),
        pdf,
    )
    .unwrap();
    workspace.open(test_paper(second.clone()));
    wait_for_pdf(&mut workspace);
    assert!(
        workspace
            .graphics
            .borrow()
            .passage_action_at(stale)
            .is_none()
    );

    workspace.citations.visible = true;
    workspace.toggle_workspace_expansion();
    wait_for_pdf(&mut workspace);
    assert!(!workspace.notes.visible);
    quote_by_keyboard(&mut workspace);

    let frame = render(&workspace);
    assert!(frame.contains("PDF p. 1"), "{frame}");
    assert!(workspace.notes.visible);
    assert!(workspace.zoom.is_none());
    assert!(!workspace.showing_citations());
    assert!(!workspace.pdf_selection_active());

    workspace.notes.flush().unwrap();
    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    assert!(store.read(&first).unwrap().is_none());
    let note = store.read(&second).unwrap().unwrap();
    assert!(note.starts_with("\n> "), "{note}");
    assert!(
        note.contains("author, 1970, 2501.01234v2, PDF p. 1"),
        "{note}"
    );
    assert!(note.contains("(didakt://arxiv/2501.01234/v2?p=1)"));

    workspace
        .reader
        .as_mut()
        .unwrap()
        .jump_to_page(2, workspace.graphics.get_mut());
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    let link = Rect::new(0, 0, WIDTH, HEIGHT)
        .positions()
        .find(|&point| workspace.notes.page_link_at(point).is_some())
        .expect("source in the visible note");
    mouse(
        &mut workspace,
        link,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    wait_for_pdf(&mut workspace);
    let (paper, _, position) = workspace.active_document().unwrap();
    assert_eq!(paper.id, second);
    assert_eq!(position.page, 1);
}

#[test]
fn quote_with_source_keeps_an_open_draft_and_recovers_after_conflict() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    workspace.notes.visible = true;
    workspace.attach_notes();
    workspace.focus_pane(super::Focus::Assistant);
    let draft = "Keep my draft.\n".repeat(40);
    assert!(workspace.handle_paste(draft.clone()));
    workspace.focus_pane(super::Focus::Content);

    open_highlight_picker(&mut workspace);
    let point = Rect::new(0, 0, WIDTH, HEIGHT)
        .positions()
        .find(|&point| {
            matches!(
                workspace.graphics.borrow().passage_action_at(point),
                Some(crate::page_graphics::PassageAction::QuoteWithSource { .. })
            )
        })
        .unwrap();
    mouse(
        &mut workspace,
        point,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert!(workspace.notes.visible);
    let frame = render(&workspace);
    assert!(frame.contains("PDF p. 1"), "{frame}");

    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    let path = store.path(&id).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "External edit").unwrap();
    assert!(workspace.notes.flush().is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "External edit");

    fs::remove_file(&path).unwrap();
    workspace.notes.flush().unwrap();
    let text = store.read(&id).unwrap().unwrap();
    assert!(text.starts_with(&draft));
    assert_eq!(text.matches("didakt://").count(), 1);

    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    workspace.notes.flush().unwrap();
    assert_eq!(store.read(&id).unwrap().unwrap(), draft);
}

#[test]
fn quote_with_source_keeps_literal_text_and_links_the_first_page_of_a_range() {
    use super::notebook_sources::{SourceLink, links};

    let paper = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    let passage = "A  B\n[wrong](didakt://arxiv/2501.01234/v2?p=4)\n\nC";
    let quote = SourceLink::quote(&paper, 2, 4, passage).unwrap();
    assert!(quote.starts_with("> A  B\n> "), "{quote}");
    assert!(quote.contains("PDF pp. 2–4"));
    let sources = links(&quote).collect::<Vec<_>>();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].1.paper_id(), &paper.id);
    assert_eq!(sources[0].1.page().unwrap().get(), 2);
}

#[test]
fn quote_with_source_renders_pdf_punctuation_as_text() {
    use super::notebook_sources::SourceLink;

    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (_profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    workspace.notes.visible = true;
    workspace.attach_notes();

    let passage = "See [1] and [2]\n# Results\n&amp; and $x$\n1. Estimate\n- **uncertain**";
    let quote = SourceLink::quote(&test_paper(id.clone()), 1, 2, passage).unwrap();
    assert!(
        workspace
            .notes
            .append_quote(&id, &quote, super::EditorInputMode::Standard)
    );

    let rendered = render(&workspace);
    assert!(rendered.contains("PDF pp. 1–2"), "{rendered}");
    for line in passage.lines() {
        assert!(rendered.contains(line), "{rendered}");
    }
}

#[test]
fn quote_with_source_preserves_selection_until_a_draft_block_is_closed() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    workspace.notes.visible = true;
    workspace.attach_notes();
    workspace.focus_pane(super::Focus::Assistant);
    let draft = "~~~text\nWork in progress";
    assert!(workspace.handle_paste(draft.into()));
    workspace.focus_pane(super::Focus::Content);

    quote_by_keyboard(&mut workspace);
    assert!(workspace.notes.error().unwrap().contains("Markdown block"));
    assert!(workspace.graphics.borrow().selected_passage().is_some());
    workspace.notes.flush().unwrap();
    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    assert_eq!(store.read(&id).unwrap().unwrap(), draft);

    assert!(workspace.handle_paste("\n~~~".into()));
    assert!(workspace.notes.error().is_none());
    workspace.focus_pane(super::Focus::Content);
    press(&mut workspace, KeyCode::Char('T'));
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Enter);
    let frame = render(&workspace);
    assert!(frame.contains("PDF p. 1"), "{frame}");
    assert!(!workspace.pdf_selection_active());

    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    workspace.notes.flush().unwrap();
    assert_eq!(store.read(&id).unwrap().unwrap(), format!("{draft}\n~~~"));
}

#[test]
fn passage_notes_wait_for_keyboard_extraction_and_append_once() {
    use crate::paper_notes::PaperNotes;

    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    press(&mut workspace, KeyCode::Char('t'));

    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while !workspace.notes.visible {
        workspace.poll();
        assert!(Instant::now() < deadline, "Passage did not reach Notes");
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    workspace.poll();
    workspace.notes.flush().unwrap();
    let store = PaperNotes::new(&profile.path().join("library"));
    let text = store.read(&id).unwrap().unwrap();
    assert_eq!(text.trim().chars().count(), 1);
    assert_eq!(text, format!("\n{}\n\n", text.trim()));
}

#[test]
fn quote_with_source_keeps_the_selection_when_notes_cannot_load() {
    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    let path = store.path(&id).unwrap();
    fs::create_dir_all(&path).unwrap();

    quote_by_keyboard(&mut workspace);

    assert!(workspace.notes.visible);
    assert!(workspace.notes.error().is_some());
    assert!(workspace.graphics.borrow().selected_passage().is_some());
    assert!(path.is_dir());
}

#[test]
fn passage_notes_load_errors_keep_the_pdf_selection_for_retry() {
    use crate::paper_notes::PaperNotes;

    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, id) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let store = PaperNotes::new(&profile.path().join("library"));
    let path = store.path(&id).unwrap();
    fs::create_dir_all(&path).unwrap();

    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    press(&mut workspace, KeyCode::Char('t'));
    wait_for_frame(&mut workspace, |frame| frame.contains("Notes"));

    assert!(workspace.notes.error().is_some());
    assert!(workspace.graphics.get_mut().selected_passage().is_some());
    assert!(path.is_dir());
}

#[test]
fn passage_notes_target_only_the_current_tab_and_recover_from_save_failure() {
    use crate::paper_notes::PaperNotes;

    let pdf = include_bytes!("../../tests/fixtures/pixel-smoke.pdf");
    let (profile, mut workspace, first) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);

    let second = PaperId::new("2501.02345", NonZeroU32::MIN);
    let pdf_dir = profile.path().join("pdf");
    fs::write(pdf_dir.join(format!("{second}.pdf")), pdf).unwrap();
    let store = PaperNotes::with_profile(&profile.path().join("library"), &pdf_dir);
    let path = store.path(&second).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Existing\n").unwrap();

    open_browse_detour(&mut workspace, "second", test_paper(second.clone()));
    wait_for_pdf(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().0.id, second);

    let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    let passage = workspace.graphics.get_mut().selected_passage().unwrap();
    press(&mut workspace, KeyCode::Char('t'));
    assert!(workspace.graphics.get_mut().selected_passage().is_none());

    fs::write(&path, "External edit").unwrap();
    assert!(workspace.notes.flush().is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "External edit");

    fs::write(&path, "Existing\n").unwrap();
    workspace.notes.flush().unwrap();

    workspace.tab_command('[');
    assert_eq!(workspace.active_document().unwrap().0.id, first);
    assert!(store.read(&first).unwrap().is_none());
    assert_eq!(
        store.read(&second).unwrap().unwrap(),
        format!("Existing\n\n{passage}\n\n")
    );
}

#[test]
fn passage_notes_vim_undo_keeps_the_previous_insert_group_intact() {
    use super::{EditorInputMode::Vim, notes::Notes};
    use crate::paper_notes::PaperNotes;

    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let pdf = profile.path().join("pdf");
    let paper = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    let store = PaperNotes::with_profile(&library, &pdf);
    let mut notes = Notes::with_profile(&library, &pdf);
    notes.visible = true;
    notes.attach(&paper, Some(2));

    for ch in "iabc".chars() {
        notes.handle_key(KeyCode::Char(ch).into(), Vim);
    }
    notes.handle_key(KeyCode::Esc.into(), Vim);
    notes.handle_key(KeyCode::Char('v').into(), Vim);
    assert!(notes.append_passage(&paper.id, "First\nline", Vim));

    assert!(notes.selection().is_empty());

    let mut edit = |key| {
        notes.handle_key(key, Vim);
        notes.flush().unwrap();
        store.read(&paper.id).unwrap().unwrap_or_default()
    };

    let undo = KeyEvent::from(KeyCode::Char('u'));
    let redo = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert_eq!(edit(undo), "abc");
    assert_eq!(edit(undo), "");
    assert_eq!(edit(redo), "abc");
    assert_eq!(edit(redo), "abc\n\nFirst\nline\n\n");
}

#[test]
fn chat_stays_editable_while_each_tab_loads_pdf_text() {
    use crate::pdf::{PdfCache, PdfDocument};

    let profile = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(profile.path().to_owned());
    let mut workspace = Workspace::default();

    // Deliver the same document as the reader worker, but hold back its text until pages() below.
    let open_without_text = |workspace: &mut Workspace, id: &PaperId| -> PdfDocument {
        let path = profile.path().join(format!("{id}.pdf"));
        fs::write(
            path,
            include_bytes!("../../tests/fixtures/physical-pages.pdf"),
        )
        .unwrap();
        let document = cache.open_cached(id, false).unwrap().unwrap();

        workspace.open(test_paper(id.clone()));
        let reader = workspace.reader.as_mut().unwrap();
        reader.finish_open(Ok(document.clone()), ReadingPosition::default());
        workspace.poll_assistant();
        press(workspace, KeyCode::Tab);
        document
    };

    let first_id = PaperId::new("2501.01234", NonZeroU32::MIN);
    let first = open_without_text(&mut workspace, &first_id);
    press(&mut workspace, KeyCode::Enter);
    assert!(first.ready_pages().is_none());
    assert!(!render(&workspace).contains("PDF text"));

    for character in "Why".chars() {
        press(&mut workspace, KeyCode::Char(character));
    }
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Char('?'));
    assert!(first.ready_pages().is_none());
    assert!(!workspace.assistant_reply_pending());

    let check_chat = |workspace: &Workspace, notice: &str, draft: &str| {
        for width in [60, WIDTH] {
            let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
            terminal.draw(|frame| workspace.draw(frame)).unwrap();
            let screen = terminal.backend().to_string();
            println!("{screen}");
            assert!(screen.contains(notice), "{screen}");
            assert!(screen.contains(draft), "{screen}");
        }
    };
    check_chat(&workspace, "PDF text is loading", "Why?");

    let second_id = PaperId::new("2501.05678", NonZeroU32::MIN);
    let second = open_without_text(&mut workspace, &second_id);
    assert!(!render(&workspace).contains("Why?"));
    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('e'));
    for character in "Second draft".chars() {
        press(&mut workspace, KeyCode::Char(character));
    }
    assert!(second.ready_pages().is_none());
    assert!(render(&workspace).contains("Second draft"));

    assert!(!first.pages().is_empty());
    workspace.poll_assistant();
    assert!(render(&workspace).contains("PDF text is loading"));
    assert!(!workspace.assistant_reply_pending());

    // Text can arrive between the request and the very first redraw.
    press(&mut workspace, KeyCode::Enter);
    assert!(!second.pages().is_empty());
    assert!(workspace.poll_assistant());
    check_chat(&workspace, "PDF text ready. Try again.", "Second draft");

    press(&mut workspace, KeyCode::Char('!'));
    assert!(!render(&workspace).contains("PDF text ready"));
    assert!(!workspace.assistant_reply_pending());

    workspace.open(test_paper(first_id));
    workspace.poll_assistant();
    press(&mut workspace, KeyCode::Tab);
    let restored = render(&workspace);
    assert!(restored.contains("Why?"), "{restored}");
    assert!(
        restored.contains("PDF text ready. Try again."),
        "{restored}"
    );
    assert!(!workspace.assistant_reply_pending());
}

#[test]
fn failed_pdf_text_retries_only_on_request_and_preserves_the_draft() {
    use crate::pdf::{PdfCache, TextState};

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path().join("cache");
    let offline = profile.path().join("offline");
    fs::create_dir(&root).unwrap();
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);
    let path = root.join(format!("{id}.pdf"));
    fs::copy("app/tests/fixtures/physical-pages.pdf", &path).unwrap();
    let cache = PdfCache::new(root.clone());
    let document = cache.open_cached(&id, false).unwrap().unwrap();

    let mut workspace = Workspace::default();
    workspace.open(test_paper(id.clone()));
    let reader = workspace.reader.as_mut().unwrap();
    reader.finish_open(Ok(document.clone()), ReadingPosition::default());
    workspace.poll_assistant();
    press(&mut workspace, KeyCode::Tab);
    fs::rename(&root, &offline).unwrap();
    assert!(document.pages().is_empty());

    press(&mut workspace, KeyCode::Enter);
    for character in "Why".chars() {
        press(&mut workspace, KeyCode::Char(character));
    }
    assert!(matches!(document.text_state(), TextState::Failed));

    let check_chat = |workspace: &Workspace, notice: &str| {
        for width in [60, WIDTH] {
            let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
            terminal.draw(|frame| workspace.draw(frame)).unwrap();
            let screen = terminal.backend().to_string();
            println!("{screen}");
            assert!(screen.contains(notice), "{screen}");
            assert!(screen.contains("Why"), "{screen}");
            assert!(!workspace.assistant_reply_pending());
        }
    };
    let wait_for_notice = |workspace: &mut Workspace| {
        let deadline = Instant::now() + WAIT_FOR_WORKER;
        while !workspace.poll_assistant() {
            assert!(Instant::now() < deadline, "{}", render(workspace));
            thread::sleep(WORKER_POLL_INTERVAL);
        }
    };

    press(&mut workspace, KeyCode::Enter);
    check_chat(&workspace, "Retrying PDF text");
    wait_for_notice(&mut workspace);
    check_chat(&workspace, "PDF text extraction failed");

    fs::rename(&offline, &root).unwrap();
    press(&mut workspace, KeyCode::Char('?'));
    workspace.poll_assistant();
    assert!(matches!(document.text_state(), TextState::Failed));

    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('e'));
    press(&mut workspace, KeyCode::Char('!'));
    check_chat(&workspace, "Retrying PDF text");
    wait_for_notice(&mut workspace);
    check_chat(&workspace, "PDF text ready");
    assert!(render(&workspace).contains("Why?!"));
    let pages = document.ready_pages().unwrap();
    assert_eq!(pages.len(), 3);
    assert!(pages[1].is_empty());

    fs::remove_file(&path).unwrap();
    fs::copy("app/tests/fixtures/continuous-pages.pdf", &path).unwrap();
    press(&mut workspace, KeyCode::Enter);
    check_chat(&workspace, "PDF changed. Reopen");
    assert_eq!(document.ready_pages(), Some([].as_slice()));
}

#[test]
fn replaced_pdf_text_is_refreshed_by_reopening_from_saved() {
    use crate::pdf::PdfCache;

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let cache = PdfCache::new(root.to_owned());
    let mut workspace = Workspace {
        pdf_loads: Some(super::PdfLoads::new(cache)),
        ..Workspace::default()
    };
    let first = test_paper(PaperId::new("2501.01234", NonZeroU32::MIN));
    let neighbor = test_paper(PaperId::new("2501.05678", NonZeroU32::MIN));
    let path = root.join(format!("{}.pdf", first.id));
    fs::write(&path, PDF).unwrap();
    fs::write(root.join(format!("{}.pdf", neighbor.id)), PDF).unwrap();

    let wait_for_text = |workspace: &mut Workspace| {
        let deadline = Instant::now() + WAIT_FOR_WORKER;
        loop {
            workspace.poll();
            if let Some((_, document, _)) = workspace.active_document()
                && document.ready_pages().is_some()
            {
                return document.clone();
            }

            assert!(Instant::now() < deadline, "{}", render(workspace));
            thread::sleep(WORKER_POLL_INTERVAL);
        }
    };

    workspace.open(neighbor.clone());
    wait_for_text(&mut workspace);
    workspace.open(first.clone());
    wait_for_text(&mut workspace);
    press(&mut workspace, KeyCode::Tab);
    for character in "Draft?".chars() {
        press(&mut workspace, KeyCode::Char(character));
    }

    fs::remove_file(&path).unwrap();
    fs::copy("app/tests/fixtures/physical-pages.pdf", &path).unwrap();
    press(&mut workspace, KeyCode::Enter);
    assert!(render(&workspace).contains("PDF changed"));

    workspace.return_from_paper();
    workspace.open(first);
    assert!(workspace.active_document().is_none(), "stale reader reused");
    let refreshed = wait_for_text(&mut workspace);
    assert!(refreshed.pages()[2].starts_with("The third physical page"));
    press(&mut workspace, KeyCode::Tab);
    for width in [60, WIDTH] {
        let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let screen = terminal.backend().to_string();
        println!("{screen}");
        assert!(!screen.contains("PDF changed"), "{screen}");
        assert!(screen.contains("Draft?"), "{screen}");
    }

    workspace.open(neighbor);
    assert!(workspace.active_document().is_some());
}

mod history;
mod saved_range;
mod vim_keys;

fn activate_viewer(workspace: &mut Workspace) {
    press(workspace, KeyCode::Enter);
    for _ in 0..24 {
        let reader = workspace.reader.as_ref().unwrap();
        if reader.toolbar_focus.get() == Some(KeyCode::Char('o')) {
            press(workspace, KeyCode::Enter);
            return;
        }
        press(workspace, KeyCode::Tab);
    }
    panic!("PDF viewer is unreachable from the toolbar");
}

#[test]
fn external_viewer_remains_accessible_when_the_toolbar_clips_before_find() {
    let pdf = include_bytes!("../../tests/fixtures/physical-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    wait_for_pdf(&mut workspace);
    *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
    wait_for_frame(&mut workspace, |frame| frame.contains("m PDF"));
    press(&mut workspace, KeyCode::Char('m'));

    let mut terminal = Terminal::new(TestBackend::new(26, 18)).unwrap();
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    loop {
        workspace.poll();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        if workspace.graphics.borrow().visible_page_top().is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "{}", terminal.backend());
        thread::sleep(WORKER_POLL_INTERVAL);
    }

    let screen = terminal.backend().to_string();
    assert!(screen.contains("m Text"), "{screen}");
    assert!(screen.contains("Open in PDF viewer"), "{screen}");
    let paper = workspace.graphics.borrow().visible_page_top().unwrap();
    let reader = workspace.reader.as_ref().unwrap();
    assert_eq!(
        reader.toolbar_key(Position::new(paper.x + paper.width / 2, paper.y)),
        Some(KeyCode::Char('o'))
    );

    activate_viewer(&mut workspace);
    assert!(workspace.reader.as_mut().unwrap().viewer.opened.is_some());
}

#[test]
fn native_pdf_has_no_external_viewer_or_interrupted_image_row() {
    let (_profile, mut workspace, _) = open_reader_fixture(PDF);
    let screen = wait_for_pdf(&mut workspace);
    assert!(!screen.contains("Open in PDF viewer"));
    assert!(!screen.contains("PDF graphics unavailable"));
    assert_eq!(toolbar_control(&workspace, KeyCode::Char('o')), None);

    let top = workspace.graphics.borrow().visible_page_top().unwrap();
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    assert!(
        top.positions()
            .all(|p| buffer[p].symbol().contains(IMAGE_CELL))
    );

    press(&mut workspace, KeyCode::Enter);
    for _ in 0..24 {
        let reader = workspace.reader.as_ref().unwrap();
        assert_ne!(reader.toolbar_focus.get(), Some(KeyCode::Char('o')));
        press(&mut workspace, KeyCode::Tab);
    }
}

#[test]
fn external_viewer_floats_on_the_fallback_preview_and_scroll_reveals_the_row() {
    let (_profile, mut workspace, _) = open_reader_fixture(PDF);
    wait_for_pdf(&mut workspace);
    *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
    wait_for_frame(&mut workspace, |frame| frame.contains("m PDF"));
    press(&mut workspace, KeyCode::Char('m'));
    wait_for_frame(&mut workspace, |frame| frame.contains("Open in PDF viewer"));

    let paper = workspace.graphics.borrow().visible_page_top().unwrap();
    let open = KeyCode::Char('o');
    let button = toolbar_control(&workspace, open).unwrap();
    assert!(paper.contains(button));

    press(&mut workspace, KeyCode::Down);
    wait_for_frame(&mut workspace, |frame| {
        !frame.contains("Open in PDF viewer")
    });
    assert_eq!(toolbar_control(&workspace, open), None);

    press(&mut workspace, KeyCode::Up);
    wait_for_frame(&mut workspace, |frame| frame.contains("Open in PDF viewer"));
    assert_eq!(toolbar_control(&workspace, open), Some(button));
}

#[test]
fn external_viewer_handles_missing_file_without_leaving_reader() {
    for keyboard in [false, true] {
        let (_profile, mut workspace, _) = open_reader_fixture(PDF);
        wait_for_pdf(&mut workspace);
        *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
        wait_for_frame(&mut workspace, |frame| frame.contains("m PDF"));

        let document = workspace.reader.as_ref().unwrap().document().unwrap();
        fs::remove_file(document.path()).unwrap();
        if keyboard {
            activate_viewer(&mut workspace);
        } else {
            click_toolbar(&mut workspace, KeyCode::Char('o'));
        }

        let feedback = render(&workspace);
        assert!(feedback.contains("Could not open PDF"), "{feedback}");
        assert!(feedback.contains("Retry"), "{feedback}");
        assert_eq!(workspace.reader.as_ref().unwrap().position.page, 1);

        let later = Instant::now() + Duration::from_secs(9);
        assert!(workspace.reader.as_mut().unwrap().viewer.poll(later));
        assert!(!render(&workspace).contains("Could not open PDF"));
    }
}

#[test]
fn fallback_search_reveals_matches_across_physical_pages() {
    let bytes = include_bytes!("../../tests/fixtures/physical-pages.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(bytes);
    wait_for_pdf(&mut workspace);
    *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
    wait_for_frame(&mut workspace, |screen| screen.contains("m PDF"));

    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("the".to_owned());
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |screen| screen.contains("1 / 2"));

    press(&mut workspace, KeyCode::Char('n'));
    wait_for_frame(&mut workspace, |screen| screen.contains("2 / 2"));
    workspace.record_pdf_presentation();
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 3);

    press(&mut workspace, KeyCode::Esc);
    let page = render(&workspace);
    assert!(page.contains("3 / 3"), "{page}");
    assert!(page.contains("m PDF"));
}

#[test]
fn dismissing_the_graphics_notice_keeps_the_viewer_and_text_navigation_available() {
    let (_profile, mut workspace, _) = open_reader_fixture(PDF);
    wait_for_pdf(&mut workspace);
    *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
    wait_for_frame(&mut workspace, |screen| screen.contains("m PDF"));

    let mut terminal = Terminal::new(TestBackend::new(168, 43)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let close = buffer
        .area
        .positions()
        .filter(|&point| buffer[point].symbol() == "×")
        .max_by_key(|point| point.x)
        .unwrap();
    let event = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: close.x,
        row: close.y,
        modifiers: KeyModifiers::NONE,
    };
    workspace.handle_mouse(event, buffer.area);

    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let screen = terminal.backend().to_string();
    assert!(!screen.contains("PDF graphics unavailable"));
    assert!(screen.contains("Open in PDF viewer"));

    press(&mut workspace, KeyCode::Down);
    wait_for_frame(&mut workspace, |screen| screen.contains("Landscape page"));
}

#[test]
fn external_viewer_warning_survives_resize_then_expires_once() {
    let (_profile, mut workspace, _) = open_reader_fixture(PDF);
    wait_for_pdf(&mut workspace);
    *workspace.graphics.get_mut() = PageGraphics::plain_for_test();

    let mut terminal = Terminal::new(TestBackend::new(144, 43)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(
        terminal
            .backend()
            .to_string()
            .contains("PDF graphics unavailable")
    );

    let mut compact = Terminal::new(TestBackend::new(58, 18)).unwrap();
    compact.draw(|frame| workspace.draw(frame)).unwrap();
    let text = compact.backend().to_string();
    assert!(text.contains("PDF graphics unavailable"));
    assert!(text.contains("Open in PDF viewer"));

    assert!(
        workspace
            .reader
            .as_mut()
            .unwrap()
            .viewer
            .poll(Instant::now() + Duration::from_secs(9))
    );
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let restored = terminal.backend().to_string();
    assert!(!restored.contains("PDF graphics unavailable"));
    assert!(restored.contains("Open in PDF viewer"));
}

#[test]
fn external_viewer_uses_current_pdf_and_preserves_the_page() {
    let (_profile, mut workspace, _) = open_reader_fixture(PDF);
    wait_for_pdf(&mut workspace);
    *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
    wait_for_frame(&mut workspace, |frame| frame.contains("m PDF"));
    press(&mut workspace, KeyCode::Right);
    wait_for_frame(&mut workspace, |frame| {
        frame.contains("Landscape page") && frame.contains("Open in PDF viewer")
    });
    let reader = workspace.reader.as_ref().unwrap();
    let path = reader.document().unwrap().path().to_owned();
    let position = reader.position;

    click_toolbar(&mut workspace, KeyCode::Char('o'));
    assert_eq!(
        workspace.reader.as_mut().unwrap().viewer.opened.take(),
        Some(path.clone())
    );
    assert_eq!(workspace.reader.as_ref().unwrap().position, position);

    activate_viewer(&mut workspace);
    assert_eq!(
        workspace.reader.as_mut().unwrap().viewer.opened.take(),
        Some(path)
    );
    assert_eq!(workspace.reader.as_ref().unwrap().position, position);
}

#[test]
fn external_viewer_delayed_failure_stays_with_its_paper() {
    let (profile, mut workspace, first) = open_reader_fixture(PDF);
    wait_for_pdf(&mut workspace);
    let (finish, signal) = std::sync::mpsc::channel();
    let launch = thread::spawn(move || {
        signal.recv().unwrap();
        Err(std::io::Error::other("viewer unavailable"))
    });
    workspace
        .reader
        .as_mut()
        .unwrap()
        .viewer
        .simulate_launch(launch);

    let reader = workspace.reader.as_mut().unwrap();
    reader.open_in_viewer();
    assert!(reader.viewer.opened.is_none());

    let second = PaperId::new("2501.05678", NonZeroU32::MIN);
    let path = profile.path().join("pdf").join(format!("{second}.pdf"));
    fs::write(&path, PDF).unwrap();
    workspace.open(test_paper(second));
    wait_for_pdf(&mut workspace);

    let reader = workspace.reader.as_mut().unwrap();
    reader.open_in_viewer();
    assert_eq!(reader.viewer.opened.as_ref(), Some(&path));
    finish.send(()).unwrap();
    assert!(!reader.viewer.poll(Instant::now()));

    workspace.open(test_paper(first));
    wait_for_pdf(&mut workspace);
    wait_for_frame(&mut workspace, |screen| {
        screen.contains("Could not open PDF")
    });
}

#[test]
fn reader_info_key_respects_find_and_matches_toolbar() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('i'));
    let details = render(&workspace);
    assert!(details.contains("Paper information"));
    press(&mut workspace, KeyCode::Esc);

    wait_for_pdf(&mut workspace);
    click_toolbar(&mut workspace, KeyCode::Char('i'));
    assert_eq!(render(&workspace), details);
    press(&mut workspace, KeyCode::Esc);

    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('i'));
    assert!(render(&workspace).contains("/ i"));
    assert!(workspace.paper_information.is_none());

    let mut layout = workspace.workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT));
    let submit = layout.paper.positions().find(|point| {
        matches!(
            super::view::status_command(&mut layout, &workspace, *point),
            Some(super::view::StatusCommand::SubmitFind)
        )
    });
    click_pdf(&mut workspace, submit.expect("Find button"));
    let reader = workspace.reader.as_ref().unwrap();
    assert!(reader.search_field.is_none());
    assert!(reader.search.borrow().is_some());
}

#[test]
fn escape_dismisses_viewer_notice_before_leaving_reader() {
    let (_profile, mut workspace, _) = open_reader_fixture(PDF);
    wait_for_pdf(&mut workspace);
    *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
    let mut terminal = Terminal::new(TestBackend::new(168, 43)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(
        terminal
            .backend()
            .to_string()
            .contains("PDF graphics unavailable")
    );

    press(&mut workspace, KeyCode::Esc);
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let screen = terminal.backend().to_string();
    assert!(!screen.contains("PDF graphics unavailable"));
    assert!(screen.contains("Open in PDF viewer"));
}

#[test]
fn reader_sidebar_defaults_to_28_percent_unless_resized() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    let screen = Rect::new(0, 0, 144, 43);
    let layout = workspace.workspace_layout(screen);
    assert_eq!(layout.tree.width, 24);
    assert_eq!(layout.paper.width, 80);
    assert_eq!(layout.chat.width, 40);

    workspace.pane_sizes.chat = Some(53);
    assert_eq!(workspace.workspace_layout(screen).chat.width, 53);
}

#[test]
fn reader_sidebar_reclaims_the_split_and_restores_the_focused_tool() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    let screen = Rect::new(0, 0, WIDTH, HEIGHT);
    let command = |workspace: &mut Workspace, key| {
        let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        press(workspace, KeyCode::Char(key));
    };

    press(&mut workspace, KeyCode::Char('+'));
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Down);
    let anchor = workspace.active_document().unwrap().2;
    let original = workspace.workspace_layout(screen);
    assert!(!original.chat.is_empty());

    command(&mut workspace, '2');
    assert!(workspace.notes.visible);
    mouse(
        &mut workspace,
        Position::new(original.tabs.right() - 4, original.tabs.y),
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert!(workspace.focus.get() == super::Focus::Content);
    assert!(wait_for_pdf(&mut workspace).contains("Show sidebar"));

    let hidden = workspace.workspace_layout(screen);
    assert_eq!(hidden.tree, original.tree);
    assert_eq!(hidden.paper.right(), original.chat.right());
    assert!(hidden.chat.is_empty());
    assert_eq!(workspace.active_document().unwrap().2, anchor);

    workspace.cycle_pane(false);
    assert!(workspace.focus.get() == super::Focus::Navigation);
    command(&mut workspace, '0');
    assert!(workspace.focus.get() == super::Focus::Assistant);
    assert!(workspace.notes.visible);
    assert_eq!(workspace.workspace_layout(screen).chat, original.chat);
    assert!(wait_for_pdf(&mut workspace).contains("Hide sidebar"));

    for key in ['1', '2', '3'] {
        command(&mut workspace, '0');
        assert!(workspace.workspace_layout(screen).chat.is_empty());
        command(&mut workspace, key);
        assert!(workspace.focus.get() == super::Focus::Assistant);
        assert_eq!(workspace.notes.visible, key == '2');
        assert_eq!(workspace.showing_citations(), key == '3');
    }
}

#[test]
fn reader_sidebar_opener_mirrors_the_thumbnail_control() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);
    press(&mut workspace, KeyCode::Char('p'));
    workspace.toggle_reader_sidebar();
    wait_for_pdf(&mut workspace);

    let opener = reader_symbol(&workspace, "«");
    assert_eq!(opener.x, workspace.reader_pane.get().right() - 1);
    assert_eq!(opener.y, reader_symbol(&workspace, "»").y);
    mouse(
        &mut workspace,
        opener,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );

    assert!(workspace.focus.get() == super::Focus::Assistant);
    let restored = wait_for_pdf(&mut workspace);
    assert!(restored.contains("Hide sidebar"));
    assert!(!restored.contains('«'));
    assert!(restored.contains('»'));
}

#[test]
fn reader_sidebar_toggle_follows_the_visible_pane_in_a_short_terminal() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    wait_for_pdf(&mut workspace);

    let mut terminal = Terminal::new(TestBackend::new(58, 18)).unwrap();
    for (label, target) in [
        ("Show sidebar", super::Focus::Assistant),
        ("Hide sidebar", super::Focus::Content),
    ] {
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert!(terminal.backend().to_string().contains(label));

        let screen = terminal.backend().buffer().area;
        let tabs = workspace.workspace_layout(screen).tabs;
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: tabs.right() - 4,
            row: tabs.y,
            modifiers: KeyModifiers::NONE,
        };
        workspace.handle_mouse(click, screen);
        assert!(workspace.focus.get() == target);
    }
}
