use std::{fs, thread, time::Instant};

use crate::{
    arxiv::parse_feed,
    library::ReadingPosition,
    projects::ProjectCommand,
    workspace::research::{QueueCommand, ResearchStore},
};
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

use super::*;

pub(super) fn paper() -> Paper {
    parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
        .unwrap()
        .remove(0)
}

fn wait(workspace: &mut Workspace, ready: impl Fn(&Workspace) -> bool) {
    let start = Instant::now();
    while !ready(workspace) {
        workspace.poll();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "activity worker timed out"
        );
        thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn press(workspace: &mut Workspace, key: KeyCode) {
    assert!(workspace.handle_key(key.into()).is_continue());
}

#[test]
fn export_history_records_only_completed_writes_and_keeps_replacements_distinct() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let pdf = root.path().join("pdf");
    let path = root.path().join("survey.bib");
    let mut workspace = Workspace::with_profile(library.clone(), pdf.clone()).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();

    let submit_path = |workspace: &mut Workspace, terminal: &mut Terminal<TestBackend>| {
        workspace.open_bibliography(vec![paper()], 0, "Survey");
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        press(workspace, KeyCode::Enter);
        assert!(workspace.handle_paste(path.to_str().unwrap().to_owned()));
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        press(workspace, KeyCode::Enter);
    };

    submit_path(&mut workspace, &mut terminal);
    let original = fs::read_to_string(&path).unwrap();
    for _ in 0..2 {
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
    }
    press(&mut workspace, KeyCode::Enter);

    submit_path(&mut workspace, &mut terminal);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);

    submit_path(&mut workspace, &mut terminal);
    fs::write(&path, "changed elsewhere").unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    press(&mut workspace, KeyCode::Char('y'));
    assert_eq!(fs::read_to_string(&path).unwrap(), "changed elsewhere");

    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(
        terminal
            .backend()
            .to_string()
            .contains("File changed during export")
    );
    press(&mut workspace, KeyCode::Enter);
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    press(&mut workspace, KeyCode::Char('y'));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    press(&mut workspace, KeyCode::Esc);

    drop(workspace);
    let mut reopened = Workspace::with_profile(library, pdf).unwrap();
    reopened.show_activity();
    wait(&mut reopened, |app| !app.activity.events.is_empty());

    let events = &reopened.activity.events;
    assert_eq!(events.len(), 2);
    assert_ne!(events[0].id, events[1].id);
    for event in events {
        assert_eq!(event.action, Action::Exported);
        assert_eq!(event.target, Target::ExportFile);
        assert_eq!(event.label, path.canonicalize().unwrap().to_string_lossy());
    }

    let result = reopened.activity.recorder.resolve(events[0].clone(), None);
    assert!(result.recv().unwrap().is_none());

    assert!(!reopened.activity.can_open());
    press(&mut reopened, KeyCode::Enter);
    assert!(reopened.activity.pending.is_none());
    assert!(reopened.activity_screen());
}

#[test]
fn recent_papers_hide_removed_visits_and_only_offer_the_latest_open() {
    let paper = paper();
    let visit = Event::paper(Action::Opened, &paper);
    let removed = Event::paper(Action::Removed, &paper);
    let mut activity = Activity {
        events: vec![removed, visit],
        ..Activity::default()
    };
    assert!(activity.recent_papers().next().is_none());

    let reopened = Event::paper(Action::Opened, &paper);
    let newest = Event::paper(Action::Opened, &paper);
    activity.events.insert(0, reopened);
    activity.events.insert(0, newest.clone());
    assert_eq!(
        activity.recent_papers().collect::<Vec<_>>(),
        [(newest.id, paper.title.as_str())]
    );

    activity.error = Some("Activity unavailable");
    assert!(activity.recent_papers().next().is_none());
}

#[test]
fn only_adjacent_edits_and_reopens_of_the_same_edition_merge() {
    let mut paper = paper();
    let mut event = Event::paper(Action::Opened, &paper);
    let mut latest = event.clone();
    latest.at += MERGE_WINDOW;
    assert!(event.merge(&latest));
    assert_eq!(event.at, latest.at);

    latest.at += MERGE_WINDOW + Duration::SECOND;
    assert!(!event.merge(&latest));

    let next_version = paper.id.version().unwrap().checked_add(1).unwrap();
    paper.id = PaperId::new(paper.id.work_id(), next_version);
    let mut different = Event::paper(Action::Opened, &paper);
    different.at = event.at;
    assert!(!event.merge(&different));

    event.action = Action::CreatedNote;
    let mut edit = event.clone();
    edit.action = Action::EditedNote;
    assert!(event.merge(&edit));
    assert_eq!(event.action, Action::CreatedNote);

    edit.action = Action::ClearedNote;
    assert!(!event.merge(&edit));
}

#[test]
fn two_writers_drain_at_shutdown_without_losing_actions_or_storing_note_text() {
    let root = tempfile::tempdir().unwrap();
    let first = Activity::new(root.path());
    let second = Activity::new(root.path());
    let paper = paper();
    first.recorder.document(
        Target::Note(paper.id.clone()),
        &paper.title,
        None,
        "private observation",
    );
    second.recorder.record(Event::paper(Action::Queued, &paper));
    drop(first);
    drop(second);

    let path = root.path().join("activity/events.json");
    let data = fs::read_to_string(path).unwrap();
    assert!(!data.contains("private observation"));
    let events: Vec<Event> = serde_json::from_str(&data).unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().any(|event| event.action == Action::Queued));
    assert!(
        events
            .iter()
            .any(|event| event.action == Action::CreatedNote)
    );
}

#[test]
fn queue_and_project_changes_ignore_failures_duplicates_and_unlink_cascades() {
    let root = tempfile::tempdir().unwrap();
    let library = Library::new(root.path().to_owned());
    let activity = Activity::new(root.path());
    let mut research = ResearchStore::new(root.path().to_owned());
    research.activity = activity.recorder.clone();
    let paper = paper();
    let add = || QueueCommand::Add {
        id: paper.id.clone(),
        queued_at: OffsetDateTime::now_utc(),
        opened_at: None,
    };
    assert!(research.apply_queue(add()).is_err());
    library
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    research.apply_queue(add()).unwrap();
    research.apply_queue(add()).unwrap();

    let project = research
        .apply_project(ProjectCommand::Create {
            name: "Galaxies".into(),
            papers: vec![],
        })
        .unwrap();
    for _ in 0..2 {
        research
            .apply_project(ProjectCommand::Add {
                id: project.id,
                papers: vec![paper.id.clone()],
            })
            .unwrap();
    }
    research.unlink_saved(&paper.id).unwrap();
    drop(activity);

    let data = fs::read(root.path().join("activity/events.json")).unwrap();
    let events: Vec<Event> = serde_json::from_slice(&data).unwrap();
    let actions: Vec<_> = events.iter().map(|event| event.action).collect();
    assert_eq!(
        actions,
        [
            Action::Removed,
            Action::AddedToProject,
            Action::CreatedProject,
            Action::Queued
        ]
    );
}

#[test]
fn a_delayed_visit_keeps_selection_on_the_surviving_group() {
    let root = tempfile::tempdir().unwrap();
    let mut workspace =
        Workspace::with_profile(root.path().join("library"), root.path().join("pdf")).unwrap();
    let paper = paper();
    let first = Event::paper(Action::Opened, &paper);
    let mut delayed = Event::paper(Action::Opened, &paper);
    delayed.at = first.at + Duration::minutes(3);
    let mut later = Event::paper(Action::Opened, &paper);
    later.at = first.at + Duration::minutes(6);
    let surviving_id = later.id;
    let mut unrelated = Event::paper(Action::Queued, &paper);
    unrelated.at = later.at + Duration::MINUTE;

    let recorder = workspace.activity.recorder.clone();
    recorder.record(first);
    recorder.record(later);
    recorder.record(unrelated);
    workspace.show_activity();
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 3
    });
    press(&mut workspace, KeyCode::End);
    assert_eq!(workspace.activity.selected, 2);

    recorder.record(delayed);
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 2
    });
    assert_eq!(workspace.activity.selected_id(), Some(surviving_id));
}

#[test]
fn sidebar_refresh_follows_newest_until_the_user_moves() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let mut workspace = Workspace::with_profile(library.clone(), root.path().join("pdf")).unwrap();
    let record_elsewhere = |action| {
        let writer = Activity::new(&library);
        writer.recorder.record(Event::paper(action, &paper()));
    };
    let open = || super::super::sidebar::Action::Navigate(Destination::Activity);

    record_elsewhere(Action::Saved);
    workspace.apply_sidebar_action(open());
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 1
    });

    record_elsewhere(Action::Opened);
    workspace.apply_sidebar_action(open());
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 2
    });
    assert_eq!(workspace.activity.selected, 0);

    record_elsewhere(Action::Queued);
    workspace.apply_sidebar_action(open());
    press(&mut workspace, KeyCode::Down);
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 3
    });
    assert_eq!(workspace.activity.selected, 2);
}

#[test]
fn detached_note_round_trip_keeps_selection_across_new_events_and_rejects_deleted_notes() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let mut workspace = Workspace::with_profile(library.clone(), root.path().join("pdf")).unwrap();
    let paper = paper();
    workspace.edit_paper_note(paper.clone());
    assert!(workspace.handle_paste("private observation".to_owned()));
    assert!(workspace.finish_note_edit());

    workspace.show_activity();
    wait(&mut workspace, |workspace| {
        !workspace.activity.events.is_empty()
    });
    assert_eq!(workspace.activity.events[0].action, Action::CreatedNote);
    assert!(workspace.action_target().is_none());

    workspace
        .activity
        .recorder
        .record(Event::paper(Action::Queued, &paper));
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 2
    });
    assert_eq!(workspace.activity.selected, 1);
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, Workspace::notes_screen);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.activity_screen());
    assert_eq!(workspace.activity.selected, 1);

    let notes = crate::paper_notes::PaperNotes::new(&library);
    fs::remove_file(notes.path(&paper.id).unwrap()).unwrap();
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.open_error.is_some()
    });
    assert!(workspace.activity_screen());
    assert_eq!(workspace.activity.selected, 1);
}

#[test]
fn mouse_and_keyboard_use_the_same_single_line_rows_after_scrolling() {
    let mut workspace = Workspace::default();
    workspace.show_activity();
    let paper = paper();
    workspace.activity.events = (0..40)
        .map(|_| Event::paper(Action::Opened, &paper))
        .collect();

    for (width, height) in [(120, 28), (58, 18)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        press(&mut workspace, KeyCode::Home);
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        press(&mut workspace, KeyCode::End);
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let body = workspace.activity.body.get();
        assert_eq!(workspace.activity.selected, 39);

        let mouse = MouseEvent {
            column: body.left() + 2,
            row: body.bottom() - 2,
            kind: MouseEventKind::Down(MouseButton::Left),
            modifiers: KeyModifiers::NONE,
        };
        assert!(workspace.handle_mouse(mouse, terminal.backend().buffer().area));
        assert_eq!(workspace.activity.selected, 38);
        assert!(workspace.activity.can_open());
        assert!(workspace.activity.pending.is_none());

        assert!(workspace.handle_mouse(mouse, terminal.backend().buffer().area));
        assert!(workspace.activity.pending.is_none());
        assert!(workspace.activity_screen());

        press(&mut workspace, KeyCode::Enter);
        assert!(workspace.activity.pending.is_some());
    }
}

#[test]
fn shrinking_after_wheel_and_click_keeps_the_selected_activity_visible() {
    let mut workspace = Workspace::default();
    workspace.show_activity();
    let paper = paper();
    workspace.activity.events = (0..40)
        .map(|_| Event::paper(Action::Opened, &paper))
        .collect();

    let mut wide = Terminal::new(TestBackend::new(120, 28)).unwrap();
    wide.draw(|frame| workspace.draw(frame)).unwrap();
    let area = wide.backend().buffer().area;
    let body = workspace.activity.body.get();
    let wheel = MouseEvent {
        column: body.left() + 2,
        row: body.bottom() - 1,
        kind: MouseEventKind::ScrollDown,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(wheel, area));
    wide.draw(|frame| workspace.draw(frame)).unwrap();

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        ..wheel
    };
    assert!(workspace.handle_mouse(click, area));
    let selected = workspace.activity.selected;

    let mut short = Terminal::new(TestBackend::new(120, 18)).unwrap();
    short.draw(|frame| workspace.draw(frame)).unwrap();
    assert_eq!(workspace.activity.selected, selected);
    let scroll = workspace.activity.scroll.borrow();
    let visible = scroll.start()..scroll.visible_end(workspace.activity.events.len());
    assert!(visible.contains(&selected));
}

#[test]
fn returning_from_a_renamed_project_keeps_the_row_and_archiving_blocks_reentry() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let mut workspace = Workspace::with_profile(library.clone(), root.path().join("pdf")).unwrap();
    let mut research = ResearchStore::new(library);
    research.activity = workspace.activity.recorder.clone();
    let id = research
        .apply_project(ProjectCommand::Create {
            name: "Spectra".into(),
            papers: vec![],
        })
        .unwrap()
        .id;
    research
        .apply_project(ProjectCommand::Rename {
            id,
            name: "Stars".into(),
        })
        .unwrap();

    workspace.show_activity();
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 2
    });
    press(&mut workspace, KeyCode::Down);
    let library = Library::new(root.path().join("library"));
    let lock = library.lock_writes().unwrap();
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.open_error.is_some()
    });
    assert_eq!(workspace.activity.open_error, Some("Library busy"));
    assert!(workspace.activity_screen());

    drop(lock);
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.destination == Destination::ProjectPapers(id)
    });
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.activity_screen());
    assert_eq!(workspace.activity.selected, 1);

    research.apply_project(ProjectCommand::Archive(id)).unwrap();
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 3
    });
    assert_eq!(workspace.activity.selected, 2);
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.open_error.is_some()
    });
    assert!(workspace.activity_screen());
}

#[test]
fn a_peer_removal_invalidates_an_open_browse_visit_without_a_refresh() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let mut workspace = Workspace::with_profile(library.clone(), root.path().join("pdf")).unwrap();
    let paper = paper();
    let visit = Event::paper(Action::Opened, &paper);
    workspace.activity.recorder.record(visit.clone());
    workspace.show_activity();
    wait(&mut workspace, |workspace| {
        !workspace.activity.events.is_empty()
    });

    let result = workspace.activity.recorder.resolve(visit.clone(), None);
    assert!(matches!(result.recv().unwrap(), Some(Resolution::Browse(id)) if id == paper.id));

    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.open_error.is_some()
    });
    assert_eq!(workspace.activity.open_error, Some("Target unavailable"));
    assert!(workspace.reader.is_none());
    press(&mut workspace, KeyCode::Home);
    assert!(workspace.activity.open_error.is_none());

    let peer = Activity::new(&library);
    peer.recorder.record(Event::paper(Action::Removed, &paper));
    drop(peer);

    let result = workspace.activity.recorder.resolve(visit, None);
    assert!(result.recv().unwrap().is_none());
    assert_eq!(workspace.activity.events.len(), 1);

    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.open_error.is_some()
    });
    assert_eq!(workspace.activity.open_error, Some("Target unavailable"));
    assert!(workspace.reader.is_none());
}

#[test]
fn notebook_history_returns_to_activity_and_rejects_cleared_content() {
    use crate::workspace::notebook_store;

    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let id = ResearchStore::new(library.clone())
        .apply_project(ProjectCommand::Create {
            name: "Spectra".into(),
            papers: Vec::new(),
        })
        .unwrap()
        .id;
    let path = notebook_store::path(&library, id);
    notebook_store::save(&path, None, "Stars").unwrap();

    let peer = ResearchStore::new(library.clone());
    peer.apply_project(ProjectCommand::Archive(id)).unwrap();

    let mut workspace = Workspace::with_profile(library, root.path().join("pdf")).unwrap();
    workspace
        .activity
        .recorder
        .document(Target::Notebook(id), "Spectra", None, "Stars");
    workspace.show_activity();
    wait(&mut workspace, |workspace| {
        workspace
            .project_ui
            .projects()
            .get(id)
            .is_some_and(|project| project.is_archived())
            && !workspace.activity.events.is_empty()
    });

    peer.apply_project(ProjectCommand::Restore(id)).unwrap();
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.pending.is_none()
    });
    assert!(workspace.destination == Destination::ProjectNotebook(id));
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.activity_screen());

    notebook_store::save(&path, Some("Stars"), "").unwrap();
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.open_error.is_some()
    });
    assert_eq!(workspace.activity.open_error, Some("Target unavailable"));
    assert!(workspace.activity_screen());
}

#[test]
fn enter_opens_the_saved_edition_and_escape_returns_to_the_same_event() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let cache = root.path().join("pdf");
    fs::create_dir(&cache).unwrap();
    fs::write(
        cache.join("2501.01234v3.pdf"),
        include_bytes!("../../../tests/fixtures/physical-pages.pdf"),
    )
    .unwrap();

    let mut workspace = Workspace::with_profile(library.clone(), cache).unwrap();
    let paper = paper();
    Library::new(library)
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let saved = Event::paper(Action::Saved, &paper);
    let event_id = saved.id;
    workspace.activity.recorder.record(saved);
    workspace.show_activity();
    wait(&mut workspace, |workspace| {
        workspace.activity.selected_id() == Some(event_id)
    });

    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| workspace.reader.is_some());
    assert_eq!(workspace.reader.as_ref().unwrap().paper.id, paper.id);

    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.activity_screen());
    assert_eq!(workspace.activity.selected_id(), Some(event_id));
    assert!(workspace.focus.get() == Focus::Content);
}

#[test]
fn history_rejects_a_missing_edition_and_never_replays_removal() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let mut workspace = Workspace::with_profile(library.clone(), root.path().join("pdf")).unwrap();
    let mut paper = paper();
    let saved = Event::paper(Action::Saved, &paper);
    let next_version = paper.id.version().unwrap().checked_add(1).unwrap();
    paper.id = PaperId::new(paper.id.work_id(), next_version);
    Library::new(library)
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    workspace.activity.recorder.record(saved);
    workspace
        .activity
        .recorder
        .record(Event::paper(Action::Removed, &paper));
    workspace.show_activity();
    wait(&mut workspace, |workspace| {
        workspace.activity.events.len() == 2
    });
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.activity.pending.is_none());

    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |workspace| {
        workspace.activity.open_error.is_some()
    });
    assert!(workspace.reader.is_none());
}

#[test]
fn opening_a_favorite_preserves_the_general_browse_draft() {
    let mut workspace = Workspace::default();
    workspace.show_discovery();
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.discovery.handle_paste("unfinished search"));
    workspace.dismiss_browse();

    workspace.show_activity();
    let target = Target::Subject {
        id: "d003".into(),
        native: Some("cs.AI".into()),
    };
    workspace
        .activity
        .events
        .push(Event::new(Action::Starred, target, "AI"));
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.browse.is_some());
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.activity_screen());

    workspace.show_discovery();
    let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(terminal.backend().to_string().contains("unfinished search"));
}

#[test]
fn favorite_targets_reject_unknown_or_unrelated_native_codes() {
    let workspace = Workspace::default();
    let discovery = &workspace.discovery;
    assert!(discovery.activity_subject("d003", None).is_some());
    assert!(discovery.activity_subject("d003", Some("cs.AI")).is_some());
    assert!(
        discovery
            .activity_subject("d003", Some("stat.ML"))
            .is_none()
    );
    assert!(discovery.activity_subject("missing", None).is_none());
}

fn launch_profile(library: &Path, pdf: &Path) -> Workspace {
    let mut app = Workspace::with_profile(library.to_owned(), pdf.to_owned()).unwrap();
    wait(&mut app, |app| {
        app.dashboard.initialized() && !app.session_pending()
    });
    app
}

fn cache_edition(directory: &Path, paper: &Paper) {
    fs::create_dir_all(directory).unwrap();
    let path = directory.join(format!("{}.pdf", paper.id));
    fs::write(
        path,
        include_bytes!("../../../tests/fixtures/pixel-smoke.pdf"),
    )
    .unwrap();
}

#[test]
fn activity_reopens_closed_browse_edition_after_restart() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let pdf = root.path().join("pdf");

    let mut app = launch_profile(&library, &pdf);
    let mut first = paper();
    first.pdf_url = "https://example.invalid/?token=private".into();
    cache_edition(&pdf, &first);

    app.open_discovery_result(first.clone());
    wait(&mut app, |app| app.active_document().is_some());
    app.reader.as_mut().unwrap().position.page = 2;
    app.tab_command('w');
    app.save_session().unwrap();
    drop(app);

    let history = fs::read_to_string(library.join("activity/events.json")).unwrap();
    assert!(!history.contains("token=private"));

    let mut other = first.clone();
    other.id = PaperId::new(
        first.id.work_id(),
        first.id.version().unwrap().checked_add(1).unwrap(),
    );
    Library::new(library.clone())
        .save(other, ReadingPosition::default())
        .unwrap();

    let mut app = launch_profile(&library, &pdf);
    assert!(app.reader.is_none());
    app.show_activity();
    wait(&mut app, |app| !app.activity.events.is_empty());
    press(&mut app, KeyCode::Enter);
    wait(&mut app, |app| app.activity.pending.is_none());
    assert_eq!(app.activity.open_error, None);
    wait(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.active_document().unwrap().0.id, first.id);
    assert_eq!(app.active_document().unwrap().2.page, 2);
    assert_eq!(app.dashboard.saved_count(), 1);
    assert!(app.dashboard.saved().record(&first.id).is_none());

    press(&mut app, KeyCode::Esc);
    assert!(app.activity_screen());
}

#[test]
fn missing_cached_visit_offers_a_title_search_without_opening_another_edition() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let mut app = Workspace::with_profile(library, root.path().join("pdf")).unwrap();
    let mut paper = paper();
    paper.title = "Orbits of distant planets".into();
    app.activity.recorder.record(Event::browse_visit(&paper));
    app.show_activity();
    wait(&mut app, |app| !app.activity.events.is_empty());

    press(&mut app, KeyCode::Enter);
    wait(&mut app, |app| app.activity.pending.is_none());
    assert!(app.reader.is_none());
    let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("PDF not cached"));
    assert!(screen.contains("Find in Browse"));

    press(&mut app, KeyCode::Enter);
    assert!(app.browse.is_some());
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(terminal.backend().to_string().contains(&paper.title));
}

#[test]
fn restored_tab_keeps_its_visit_when_closed_after_reading() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let pdf = root.path().join("pdf");

    let mut app = launch_profile(&library, &pdf);
    let paper = paper();
    cache_edition(&pdf, &paper);
    app.open_discovery_result(paper.clone());
    wait(&mut app, |app| app.active_document().is_some());
    app.save_session().unwrap();
    drop(app);

    let mut app = launch_profile(&library, &pdf);
    wait(&mut app, |app| app.active_document().is_some());
    app.reader.as_mut().unwrap().position.page = 2;
    app.tab_command('w');
    app.show_activity();
    wait(&mut app, |app| !app.activity.events.is_empty());
    press(&mut app, KeyCode::Enter);
    wait(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.active_document().unwrap().0.id, paper.id);
    assert_eq!(app.active_document().unwrap().2.page, 2);
    assert_eq!(app.dashboard.saved_count(), 0);
}

#[test]
fn an_untouched_peer_does_not_reset_a_newer_activity_position() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let pdf = root.path().join("pdf");
    let paper = paper();
    cache_edition(&pdf, &paper);

    let history = Activity::new(&library);
    history.recorder.record(Event::browse_visit(&paper));
    drop(history);
    let open = || {
        let mut app = Workspace::with_profile(library.clone(), pdf.clone()).unwrap();
        app.show_activity();
        wait(&mut app, |app| !app.activity.events.is_empty());
        press(&mut app, KeyCode::Enter);
        wait(&mut app, |app| app.active_document().is_some());
        app
    };

    let mut first = open();
    let mut second = open();
    first.reader.as_mut().unwrap().position.page = 2;
    first.tab_command('w');
    drop(first);
    second.tab_command('w');
    drop(second);

    let app = open();
    assert_eq!(app.active_document().unwrap().2.page, 2);
}

#[test]
fn quitting_while_an_activity_tab_loads_keeps_its_known_position() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    let pdf = root.path().join("pdf");
    let mut app = launch_profile(&library, &pdf);
    let paper = paper();
    cache_edition(&pdf, &paper);
    let mut event = Event::browse_visit(&paper);
    event.visit.as_mut().unwrap().position.page = 2;
    app.activity.recorder.record(event);
    app.show_activity();
    wait(&mut app, |app| !app.activity.events.is_empty());
    press(&mut app, KeyCode::Enter);

    // Process the lookup without consuming the PDF loader's reply.
    let start = Instant::now();
    while app.activity.pending.is_some() {
        app.poll_activity();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.reader.as_ref().unwrap().is_loading());

    let mut other = paper.clone();
    other.id = PaperId::new(
        paper.id.work_id(),
        paper.id.version().unwrap().checked_add(1).unwrap(),
    );
    cache_edition(&pdf, &other);
    app.open(other);
    app.save_session().unwrap();
    drop(app);

    let mut app = launch_profile(&library, &pdf);
    app.tab_command('[');
    wait(&mut app, |app| app.active_document().is_some());
    assert_eq!(app.active_document().unwrap().0.id, paper.id);
    assert_eq!(app.active_document().unwrap().2.page, 2);

    app.reader.as_mut().unwrap().position.page = 1;
    app.tab_command('w');
    drop(app);
    let events = store::load(&Library::new(library)).unwrap();
    let row = events
        .iter()
        .find(|row| row.target == Target::Paper(paper.id.clone()))
        .unwrap();
    assert_eq!(row.visit.as_ref().unwrap().position.page, 1);
}
