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
        app.reader.as_ref().is_some_and(Reader::can_retry)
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
