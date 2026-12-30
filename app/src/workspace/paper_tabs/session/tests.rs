use std::fs;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::{Duration, Instant};

use super::*;
use crate::library::Library;
use crate::workspace::dialog_tests::paper;

fn wait_for(workspace: &mut Workspace, ready: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        workspace.poll();
        if ready(workspace) {
            return;
        }
        assert!(Instant::now() < deadline, "workspace did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn launch(root: &Path) -> Workspace {
    let mut workspace = Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();
    wait_for(&mut workspace, |app| {
        app.dashboard.initialized() && app.project_ui.initialized() && !app.session_pending()
    });
    workspace
}

fn cached(root: &Path, version: u32) -> Paper {
    let mut paper = paper();
    paper.id = PaperId::new("2501.01234", NonZeroU32::new(version).unwrap());
    paper.pdf_url = "https://example.invalid/private?token=secret".into();
    fs::create_dir_all(root.join("pdf")).unwrap();
    let path = root.join("pdf").join(format!("{}.pdf", paper.id));
    fs::write(
        path,
        include_bytes!("../../../../tests/fixtures/pixel-smoke.pdf"),
    )
    .unwrap();
    paper
}

fn quit(mut app: Workspace) {
    assert!(app.flush_notes_before_quitting());
    app.save_session().unwrap();
    app.finish_notes().unwrap();
}

#[test]
fn session_restores_unsaved_editions_pins_notes_and_closures_without_bookmarking() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let first = cached(root, 1);
    let second = cached(root, 2);
    let mut app = launch(root);
    assert!(app.browse.is_some());
    app.open_discovery_result(first.clone());
    wait_for(&mut app, |app| app.active_document().is_some());
    app.reader.as_mut().unwrap().position.page = 2;
    app.open(second.clone());
    wait_for(&mut app, |app| app.active_document().is_some());
    app.tab_command('P');
    app.notes.visible = true;
    app.focus_pane(Focus::Assistant);
    quit(app);

    let path = root.join("library/workspace/session.json");
    assert!(!fs::read_to_string(path).unwrap().contains("secret"));
    let mut app = launch(root);
    wait_for(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.active_document().unwrap().0.id, second.id);
    assert!(app.tabs.order[0].pinned);
    assert!(app.notes.visible);
    assert!(app.focus.get() == Focus::Assistant);
    assert_eq!(app.dashboard.saved_count(), 0);
    assert!(app.tabs.parked[&first.id].reader.is_loading());

    app.tab_command(']');
    wait_for(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.active_document().unwrap().0.id, first.id);
    assert_eq!(app.active_document().unwrap().2.page, 2);
    app.tab_command('w');
    app.tab_command('P');
    app.tab_command('w');
    quit(app);

    let app = launch(root);
    assert!(app.tabs.order.is_empty());
    assert!(app.reader.is_none());
    assert!(app.browse.is_none());
    assert_eq!(app.dashboard.saved_count(), 0);
}

#[test]
fn session_does_not_reopen_replaced_membership_or_overwrite_another_window() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let library = Library::new(root.join("library"));
    let paper = cached(root, 1);
    library
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    let mut app = launch(root);
    app.open(paper.clone());
    wait_for(&mut app, |app| app.active_document().is_some());
    quit(app);

    library.remove(&paper.id).unwrap();
    library.save(paper, ReadingPosition::default()).unwrap();
    let mut first = launch(root);
    let mut second = launch(root);
    assert!(first.tabs.order.is_empty());
    first.show_reading_queue();
    quit(first);
    second.show_all_notes();
    quit(second);

    assert!(launch(root).destination == Destination::ReadingQueue);
}

#[test]
fn session_recovers_after_damage_and_does_not_download_missing_pdf() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let directory = root.join("library/workspace");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("session.json"), b"{").unwrap();
    let mut app = launch(root);
    assert!(app.browse.is_some());
    let paper = cached(root, 1);
    app.open(paper.clone());
    wait_for(&mut app, |app| app.active_document().is_some());
    quit(app);

    fs::remove_file(root.join("pdf").join(format!("{}.pdf", paper.id))).unwrap();
    let mut app = launch(root);
    wait_for(&mut app, |app| {
        app.reader.as_ref().is_some_and(Reader::failed)
    });
    assert_eq!(app.dashboard.saved_count(), 0);
    assert!(app.reader.as_ref().unwrap().restoring);
    quit(app);

    cached(root, 1);
    let mut app = launch(root);
    wait_for(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.active_document().unwrap().0.id, paper.id);
}

#[test]
fn session_keeps_background_tabs_across_non_reader_views() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut app = launch(root);
    app.open(cached(root, 1));
    wait_for(&mut app, |app| app.active_document().is_some());

    for destination in [
        Destination::AllNotes,
        Destination::Activity,
        Destination::Inbox,
        Destination::ManageProjects,
        Destination::ReadingQueue,
        Destination::Browse,
        Destination::Saved,
    ] {
        app.apply_sidebar_action(sidebar::Action::Navigate(destination));
        app.focus_pane(Focus::Navigation);
        quit(app);

        app = launch(root);
        assert!(app.destination == destination);
        assert!(app.focus.get() == Focus::Navigation);
        assert!(app.reader.is_none());
        assert_eq!(app.tabs.order.len(), 1);
        assert!(app.discovery.take_update().is_none());
    }

    app.tab_command(']');
    wait_for(&mut app, |app| app.active_document().is_some());
}

#[test]
fn session_does_not_replay_citation_requests_or_transient_menus() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut app = launch(root);
    app.open(cached(root, 1));
    wait_for(&mut app, |app| app.active_document().is_some());
    app.citations.visible = true;
    app.focus_pane(Focus::Assistant);
    app.open_active_tab_menu(ratatui::layout::Rect::new(0, 0, 144, 43));
    quit(app);

    let mut app = launch(root);
    wait_for(&mut app, |app| app.active_document().is_some());
    app.poll();
    assert!(app.showing_citations());
    assert_eq!(app.citation_generation, 0);
    assert!(!app.tabs.menu_open());
}

#[test]
fn session_leaves_the_previous_checkpoint_intact_when_another_writer_holds_the_lock() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut app = launch(root);
    app.show_reading_queue();
    quit(app);

    let lock = fs::File::options()
        .write(true)
        .open(root.join("library/workspace/session.lock"))
        .unwrap();
    lock.lock().unwrap();
    let mut app = launch(root);
    app.show_all_notes();
    quit(app);
    drop(lock);

    assert!(launch(root).destination == Destination::ReadingQueue);
}

#[test]
fn session_uses_current_settings_and_existing_note_without_copying_the_draft() {
    use crate::workspace::EditorInputMode;

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let library = Library::new(root.join("library"));
    let paper = cached(root, 1);
    library
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let mut app = launch(root);
    app.open(paper);
    wait_for(&mut app, |app| app.active_document().is_some());
    app.notes.visible = true;
    app.attach_notes();
    assert!(
        app.notes
            .handle_paste("unique draft", EditorInputMode::Standard)
    );
    app.focus_pane(Focus::Assistant);
    quit(app);

    let directory = root.join("library/workspace");
    let json = fs::read_to_string(directory.join("session.json")).unwrap();
    assert!(!json.contains("unique draft"));
    let mut settings = crate::workspace::settings::EditorSettings::default();
    settings.input_mode = EditorInputMode::Vim;
    crate::workspace::workspace_state::save(&directory.join("editor-settings.json"), &settings)
        .unwrap();

    for _ in 0..2 {
        let mut app = launch(root);
        wait_for(&mut app, |app| app.notes.editor_loaded());
        assert!(app.editor_input_mode() == EditorInputMode::Vim);
        assert_eq!(app.notes.export_text().unwrap().text.trim(), "unique draft");
        quit(app);
    }
}

#[test]
fn session_keeps_early_navigation_and_allows_later_saves() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut app = launch(root);
    app.open(cached(root, 1));
    wait_for(&mut app, |app| app.active_document().is_some());
    quit(app);

    let mut app = Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();
    app.session_input();
    app.show_reading_queue();
    wait_for(&mut app, |app| !app.session_pending());
    assert!(app.destination == Destination::ReadingQueue);
    assert_eq!(app.tabs.order.len(), 1);
    quit(app);

    let app = launch(root);
    assert!(app.destination == Destination::ReadingQueue);
    assert!(app.reader.is_none());
    assert_eq!(app.tabs.order.len(), 1);
}

#[test]
fn session_reopens_a_bookmark_explicitly_created_again_here() {
    use crate::workspace::research::RemovalConsent;

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let paper = cached(root, 1);
    Library::new(root.join("library"))
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    let mut app = launch(root);
    app.open(paper.clone());
    wait_for(&mut app, |app| app.active_document().is_some());

    let original = app.dashboard.saved().record(&paper.id).unwrap();
    let consent = RemovalConsent::new(original, Default::default());
    app.dashboard.remove(paper.id.clone(), consent);
    wait_for(&mut app, |app| app.dashboard.saved_count() == 0);
    app.dashboard
        .save(paper.clone(), ReadingPosition::default());

    // Quit before polling the save reply. Its new ID must reach the checkpoint.
    assert!(app.request_quit().is_continue());
    wait_for(&mut app, Workspace::quit_confirmed);
    app.save_session().unwrap();
    app.finish_notes().unwrap();
    drop(app);

    let mut app = launch(root);
    wait_for(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.active_document().unwrap().0.id, paper.id);
}

#[test]
fn session_recovers_from_oversized_input_and_preserves_the_last_readable_save() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let directory = root.join("library/workspace");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("session.json");
    let oversized = 16 * 1024 * 1024 + 1;
    fs::File::create(&path).unwrap().set_len(oversized).unwrap();

    let mut app = launch(root);
    app.show_reading_queue();
    quit(app);
    let mut app = launch(root);
    assert!(app.destination == Destination::ReadingQueue);

    let mut paper = cached(root, 1);
    paper.summary = "s".repeat(oversized as usize);
    app.open(paper);
    assert!(app.save_session().is_err());
    assert!(launch(root).destination == Destination::ReadingQueue);
}

#[test]
fn session_restores_local_inbox_rows_without_acknowledging_arrivals() {
    use crate::arxiv::{CoverageCompletion, CoverageResult};

    let mut app = Workspace::default();
    let now = time::OffsetDateTime::now_utc();
    let subject = "astro-ph.GA";
    let state = &mut app.inbox.state;
    state.follow(subject, now - time::Duration::days(1));
    let request = state.refresh_request(subject, now).unwrap();
    let mut papers =
        crate::arxiv::parse_feed(include_str!("../../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap();
    papers[0].published_at = Some(now);

    let completion = CoverageCompletion {
        request,
        result: CoverageResult::Complete(papers),
    };
    state.apply(completion, now);
    let before = serde_json::to_value(&app.inbox.state).unwrap();

    app.restore_view(View::Inbox);
    assert!(app.selected_inbox_paper().is_some());
    assert_eq!(serde_json::to_value(&app.inbox.state).unwrap(), before);
}

#[test]
fn original_page_survives_switching_tabs_before_the_hidden_reader_draws() {
    use crate::page_graphics::PageGraphics;

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut app = launch(root);
    *app.graphics.get_mut() = PageGraphics::plain_for_test();
    app.open(cached(root, 1));
    wait_for(&mut app, |app| app.active_document().is_some());
    app.open(cached(root, 2));
    wait_for(&mut app, |app| app.active_document().is_some());
    app.graphics.get_mut().show_original();
    app.notes.visible = true;
    app.focus_pane(Focus::Assistant);
    app.zoom = Some(Focus::Assistant);
    quit(app);

    let mut app = Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();
    *app.graphics.get_mut() = PageGraphics::plain_for_test();
    wait_for(&mut app, |app| app.active_document().is_some());
    assert!(app.zoom == Some(Focus::Assistant));
    assert!(app.graphics.borrow().prefers_original());

    // Notes fill the screen, so the reader has no rendered viewport to park.
    app.tab_command('[');
    wait_for(&mut app, |app| app.active_document().is_some());
    assert!(!app.graphics.borrow().prefers_original());

    app.tab_command(']');
    assert!(app.graphics.borrow().prefers_original());
    assert!(app.notes.visible);
}

#[test]
fn session_restores_followed_papers_without_searching_and_respects_unfollowing() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let directory = root.join("library/workspace");
    fs::create_dir_all(&directory).unwrap();
    let favorites = directory.join("discover-favorites.json");
    fs::write(
        &favorites,
        r#"{"stars":{},"following":{"astro-ph.GA":null}}"#,
    )
    .unwrap();

    let subject = Destination::Followed("astro-ph.GA");
    let mut app = launch(root);
    app.apply_sidebar_action(sidebar::Action::Navigate(subject));
    app.discovery.focus_papers();
    quit(app);

    let mut app = launch(root);
    assert!(app.destination == subject);
    assert!(app.discovery.paper_has_focus());
    assert!(app.discovery.take_update().is_none());
    quit(app);

    fs::remove_file(favorites).unwrap();
    let mut app = launch(root);
    assert!(app.destination == Destination::Browse);
    assert!(app.discovery.take_update().is_none());
}

#[test]
fn session_restores_both_project_views_only_while_the_project_is_active() {
    use crate::projects::ProjectCommand;
    use crate::workspace::research::ResearchStore;

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let store = ResearchStore::new(root.join("library"));
    let id = store
        .apply_project(ProjectCommand::Create {
            name: "Survey".into(),
            papers: Vec::new(),
        })
        .unwrap()
        .id;

    let mut app = launch(root);
    for destination in [
        Destination::ProjectPapers(id),
        Destination::ProjectNotebook(id),
    ] {
        app.apply_sidebar_action(sidebar::Action::Navigate(destination));
        if destination == Destination::ProjectNotebook(id) {
            wait_for(&mut app, |app| app.notebook.export_text().is_some());
        }
        quit(app);

        app = launch(root);
        assert!(app.destination == destination);
    }

    wait_for(&mut app, |app| app.notebook.export_text().is_some());
    quit(app);
    store.apply_project(ProjectCommand::Archive(id)).unwrap();
    assert!(launch(root).destination == Destination::Saved);
}

#[test]
fn session_reopens_the_detached_note_editor_from_the_library() {
    use crate::workspace::EditorInputMode;

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let paper = cached(root, 1);
    Library::new(root.join("library"))
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let mut app = launch(root);
    app.show_all_notes();
    app.edit_paper_note(paper.clone());
    wait_for(&mut app, |app| app.all_notes.editor.editor_loaded());
    let editor = &mut app.all_notes.editor;
    assert!(editor.handle_paste("Detached note", EditorInputMode::Standard));
    quit(app);

    let mut app = launch(root);
    assert!(app.all_notes.editing());
    wait_for(&mut app, |app| app.all_notes.editor.editor_loaded());
    let editor = &app.all_notes.editor;
    assert_eq!(editor.draft_id(), Some(paper.id));
    assert_eq!(editor.export_text().unwrap().text.trim(), "Detached note");
}

#[test]
fn session_falls_back_to_a_newly_bookmarked_tab_when_the_active_record_disappears() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let library = Library::new(root.join("library"));
    let first = cached(root, 1);
    let second = cached(root, 2);
    library
        .save(second.clone(), ReadingPosition::default())
        .unwrap();

    let mut app = launch(root);
    app.open(first.clone());
    wait_for(&mut app, |app| app.active_document().is_some());
    app.open(second.clone());
    wait_for(&mut app, |app| app.active_document().is_some());
    quit(app);

    library
        .save(first.clone(), ReadingPosition::default())
        .unwrap();
    library.remove(&second.id).unwrap();
    let mut app = launch(root);
    wait_for(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.tabs.order.len(), 1);
    assert_eq!(app.active_document().unwrap().0.id, first.id);
    assert!(app.tabs.order[0].save_id.is_some());
}

#[test]
fn session_preserves_a_directory_at_the_checkpoint_path() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let path = root.join("library/workspace/session.json");
    fs::create_dir_all(&path).unwrap();

    let app = launch(root);
    assert!(app.browse.is_some());
    quit(app);
    assert!(path.is_dir());
}

#[test]
fn session_keeps_one_copy_of_a_repeated_tab_even_after_an_immediate_quit() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut app = launch(root);
    let paper = cached(root, 1);
    app.open(paper.clone());
    app.save_session().unwrap();
    drop(app);

    let path = root.join("library/workspace/session.json");
    let mut checkpoint: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let tabs = checkpoint["tabs"].as_array_mut().unwrap();
    tabs.push(tabs[0].clone());
    let bytes = serde_json::to_vec(&checkpoint).unwrap();
    fs::write(&path, &bytes).unwrap();

    let app = Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();
    assert!(app.session_pending());
    app.save_session().unwrap();
    assert_eq!(fs::read(path).unwrap(), bytes);
    drop(app);

    let mut app = launch(root);
    wait_for(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.tabs.order.len(), 1);
    assert_eq!(app.active_document().unwrap().0.id, paper.id);
}

#[test]
fn reader_sidebar_override_belongs_to_one_tab_and_expires_on_restart() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let first = cached(root, 1);
    let second = cached(root, 2);
    let mut app = launch(root);
    app.open_discovery_result(first.clone());
    wait_for(&mut app, |app| app.active_document().is_some());

    app.focus_pane(Focus::Assistant);
    app.toggle_workspace_expansion();
    let mut settings = app.editor_settings;
    settings.reader_sidebar = false;
    app.apply_settings(settings).unwrap();
    assert!(app.focus.get() == Focus::Content);
    assert!(app.zoom.is_none());

    app.toggle_reader_sidebar();
    assert!(app.reader_sidebar_visible());
    app.open(second);
    wait_for(&mut app, |app| app.active_document().is_some());
    assert!(!app.reader_sidebar_visible());

    app.tab_command('[');
    assert_eq!(app.active_document().unwrap().0.id, first.id);
    assert!(app.reader_sidebar_visible());
    assert!(app.focus.get() == Focus::Assistant);
    app.toggle_workspace_expansion();
    quit(app);

    let mut restored = launch(root);
    wait_for(&mut restored, |app| app.active_document().is_some());
    assert!(!restored.reader_sidebar_visible());
    assert!(restored.focus.get() == Focus::Content);
    assert!(restored.last_work_pane == Focus::Content);
    assert!(restored.zoom.is_none());
}

#[test]
fn sidebar_tab_default_applies_to_new_papers_and_generic_reopens_only() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut app = launch(root);
    let mut settings = app.editor_settings;
    settings.sidebar_tab = Some(PaperSideMode::Notes);
    app.apply_settings(settings).unwrap();

    app.open_discovery_result(cached(root, 1));
    wait_for(&mut app, |app| app.active_document().is_some());
    assert!(app.notes.visible);
    assert!(app.focus.get() == Focus::Content);

    app.toggle_reader_sidebar();
    app.toggle_reader_sidebar();
    assert!(app.notes.visible);
    app.set_paper_side(PaperSideMode::Chat);
    app.open(cached(root, 2));
    wait_for(&mut app, |app| app.active_document().is_some());
    assert!(app.notes.visible);

    app.tab_command('[');
    assert!(app.paper_side_mode() == PaperSideMode::Chat);
    settings.reader_sidebar = false;
    app.apply_settings(settings).unwrap();
    quit(app);

    let mut restored = launch(root);
    wait_for(&mut restored, |app| app.active_document().is_some());
    assert!(!restored.reader_sidebar_visible());
    restored.toggle_reader_sidebar();
    assert!(restored.notes.visible);
    assert!(restored.focus.get() == Focus::Assistant);
}
