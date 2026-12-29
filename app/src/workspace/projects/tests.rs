use std::num::NonZeroU32;

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{Terminal, backend::TestBackend};

use super::{ProjectAction, ProjectOption, ProjectUi};
use crate::library::{Library, ReadingPosition, SavedPapers};
use crate::paper::{Paper, PaperId};
use crate::projects::{ProjectCommand, Projects};

#[test]
fn project_creation_cancels_without_a_command_and_keeps_draft_after_failure() {
    let mut ui = ProjectUi::default();
    ui.replace(Projects::default());
    let saved = SavedPapers::default();

    assert!(ui.key(key(KeyCode::Char('n')), &saved).is_none());
    assert!(ui.paste("Agent evaluations"));
    assert!(ui.key(key(KeyCode::Esc), &saved).is_none());
    assert!(!ui.has_dialog());
    assert!(ui.projects().records().is_empty());

    ui.key(key(KeyCode::Char('n')), &saved);
    ui.paste("Agent evaluations");
    let mut tiny = Terminal::new(TestBackend::new(12, 2)).unwrap();
    draw_dialog(&ui, &saved, &mut tiny);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);
    assert!(terminal.backend().to_string().contains("Agent evaluations"));
    assert!(matches!(
        ui.key(key(KeyCode::Enter), &saved),
        Some(ProjectAction::Submit(write))
            if matches!(&write.command, ProjectCommand::Create { name, papers }
                if name == "Agent evaluations" && papers.is_empty())
    ));
    ui.failed("A project with this name already exists.".into());

    let mut terminal = Terminal::new(TestBackend::new(36, 7)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);
    let screen = terminal.backend().to_string();
    assert!(screen.contains("Agent evaluations"), "{screen}");
    assert!(
        screen.contains("already exists") || screen.contains("with this name"),
        "{screen}"
    );
    assert!(ui.projects().records().is_empty());
}

#[test]
fn project_click_after_joined_glyphs_preserves_the_name() {
    let mut ui = ProjectUi::default();
    ui.replace(Projects::default());
    let saved = SavedPapers::default();
    ui.key(key(KeyCode::Char('n')), &saved);
    assert!(ui.paste("Field notes 👩‍🔬Québec"));

    let mut terminal = Terminal::new(TestBackend::new(58, 18)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);
    ui.mouse(click_symbol(&terminal, "Q"), &saved);
    assert!(ui.paste(" - "));

    let Some(ProjectAction::Submit(write)) = ui.key(key(KeyCode::Enter), &saved) else {
        panic!("expected a project name");
    };
    assert!(matches!(
        write.command,
        ProjectCommand::Create { name, .. } if name == "Field notes 👩‍🔬 - Québec"
    ));
}

#[test]
fn project_name_and_click_target_recover_after_widening() {
    let mut ui = ProjectUi::default();
    ui.replace(Projects::default());
    let saved = SavedPapers::default();
    ui.key(key(KeyCode::Char('n')), &saved);
    assert!(ui.paste("Marine observations in Québec"));

    let mut narrow = Terminal::new(TestBackend::new(18, 10)).unwrap();
    draw_dialog(&ui, &saved, &mut narrow);
    assert!(narrow.backend().to_string().contains("Québec"));
    ui.mouse(click_symbol(&narrow, "Q"), &saved);
    assert!(ui.paste("northern "));
    ui.key(key(KeyCode::End), &saved);
    draw_dialog(&ui, &saved, &mut narrow);

    let mut wide = Terminal::new(TestBackend::new(80, 24)).unwrap();
    draw_dialog(&ui, &saved, &mut wide);
    let screen = wide.backend().to_string();
    assert!(
        screen.contains("Marine observations in northern Québec"),
        "{screen}"
    );
    ui.mouse(click_symbol(&wide, "Q"), &saved);
    assert!(ui.paste("rural "));
    draw_dialog(&ui, &saved, &mut wide);
    assert!(wide.backend().to_string().contains("northern rural Québec"));
}

fn click_symbol(terminal: &Terminal<TestBackend>, symbol: &str) -> MouseEvent {
    let buffer = terminal.backend().buffer();
    let point = buffer
        .area
        .positions()
        .find(|&point| buffer[point].symbol() == symbol)
        .unwrap();

    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: point.x,
        row: point.y,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn add_papers_click_tracks_the_visible_query_after_resize() {
    let saved = SavedPapers::default();
    let mut projects = Projects::default();
    let project = projects.create("Survey").unwrap();
    let mut ui = ProjectUi::default();
    ui.replace(projects);
    ui.show_add(project, &saved);
    ui.key(key(KeyCode::Char('/')), &saved);
    assert!(ui.paste("Marine observations from 👩‍🔬 Québec"));

    let mut narrow = Terminal::new(TestBackend::new(28, 16)).unwrap();
    draw_dialog(&ui, &saved, &mut narrow);
    ui.mouse(click_symbol(&narrow, "Q"), &saved);
    assert!(ui.paste("northern "));

    let mut wide = Terminal::new(TestBackend::new(100, 24)).unwrap();
    draw_dialog(&ui, &saved, &mut wide);
    ui.mouse(click_symbol(&wide, "Q"), &saved);
    assert!(ui.paste("rural "));
    draw_dialog(&ui, &saved, &mut wide);

    let screen = wide.backend().to_string();
    assert!(
        screen.contains("Marine observations from 👩‍🔬 northern rural Québec"),
        "{screen}"
    );
}

#[test]
fn picker_can_filter_multiple_editions_without_losing_a_checked_row() {
    let profile = tempfile::tempdir().unwrap();
    let library = Library::new(profile.path().join("library"));
    let first = paper("Budget Study", NonZeroU32::MIN);
    let second = paper("Replication Study", NonZeroU32::new(2).unwrap());
    for paper in [&first, &second] {
        library
            .save(paper.clone(), ReadingPosition::default())
            .unwrap();
    }
    let saved = library.load().unwrap();

    let mut projects = Projects::default();
    let project = projects.create("Agent evaluations").unwrap();
    let mut ui = ProjectUi::default();
    ui.replace(projects);

    ui.show_add(project, &saved);
    let mut narrow = Terminal::new(TestBackend::new(6, 16)).unwrap();
    draw_dialog(&ui, &saved, &mut narrow);
    let marker = click(&narrow.backend().to_string(), crate::theme::LIST_POINTER);

    assert!(ui.key(key(KeyCode::Char(' ')), &saved).is_none());
    assert!(ui.key(key(KeyCode::Enter), &saved).is_none());
    assert!(ui.mouse(marker, &saved).is_none());
    let clipped_cancel = MouseEvent {
        column: 1,
        row: 12,
        ..marker
    };
    assert!(ui.mouse(clipped_cancel, &saved).is_none());
    assert!(ui.has_dialog());
    assert!(ui.key(key(KeyCode::Enter), &saved).is_none());

    for (width, height, label) in [(58, 18, "Space  Toggle"), (40, 12, "Space")] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        draw_dialog(&ui, &saved, &mut terminal);
        let picker = terminal.backend().to_string();
        assert!(picker.contains(label), "{picker}");
        assert!(picker.contains("Add selected (0)"), "{picker}");
    }

    ui.key(key(KeyCode::Char(' ')), &saved);
    ui.key(key(KeyCode::Tab), &saved);
    assert!(ui.paste("Replication"));
    assert!(ui.key(key(KeyCode::Enter), &saved).is_none());
    ui.key(key(KeyCode::Char(' ')), &saved);

    ui.key(key(KeyCode::Tab), &saved);
    assert!(ui.paste("-no-matches"));
    let repeat = KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Repeat);
    assert!(ui.key(key(KeyCode::Enter), &saved).is_none());
    assert!(ui.key(repeat, &saved).is_none());
    assert!(ui.has_dialog());

    let Some(ProjectAction::Submit(write)) = ui.key(key(KeyCode::Enter), &saved) else {
        panic!("Enter on the paper list should submit the checked papers");
    };
    let ProjectCommand::Add { id, papers } = &write.command else {
        panic!("Expected an Add command");
    };

    assert_eq!(*id, project);
    assert_eq!(papers, &[first.id, second.id]);
}

#[test]
fn add_picker_keeps_one_checked_row_and_requires_a_visible_submit() {
    let profile = tempfile::tempdir().unwrap();
    let library = Library::new(profile.path().join("library"));
    let study = paper("Field study", NonZeroU32::MIN);
    library
        .save(study.clone(), ReadingPosition::default())
        .unwrap();
    let saved = library.load().unwrap();

    for pointer in [false, true] {
        let mut projects = Projects::default();
        let project = projects.create("Research").unwrap();
        let mut ui = ProjectUi::default();
        ui.replace(projects);
        ui.show_add(project, &saved);

        let mut wide = Terminal::new(TestBackend::new(54, 16)).unwrap();
        draw_dialog(&ui, &saved, &mut wide);
        ui.key(key(KeyCode::Char(' ')), &saved);

        let mut tiny = Terminal::new(TestBackend::new(54, 4)).unwrap();
        draw_dialog(&ui, &saved, &mut tiny);
        assert!(!tiny.backend().to_string().contains("Add selected"));
        assert!(ui.key(key(KeyCode::Enter), &saved).is_none());

        let mut short = Terminal::new(TestBackend::new(54, 5)).unwrap();
        draw_dialog(&ui, &saved, &mut short);
        let screen = short.backend().to_string();
        assert!(screen.contains("Field study"), "{screen}");
        assert!(screen.contains("Add selected (1)"), "{screen}");

        ui.key(key(KeyCode::Char(' ')), &saved);
        draw_dialog(&ui, &saved, &mut short);
        let screen = short.backend().to_string();
        assert!(screen.contains("Add selected (0)"), "{screen}");
        ui.mouse(click(&screen, "Field study"), &saved);
        draw_dialog(&ui, &saved, &mut short);

        let action = if pointer {
            ui.mouse(
                click(&short.backend().to_string(), "Add selected (1)"),
                &saved,
            )
        } else {
            ui.key(key(KeyCode::Enter), &saved)
        };
        let Some(ProjectAction::Submit(write)) = action else {
            panic!("The visible Add action should submit the checked paper");
        };
        assert!(
            matches!(write.command, ProjectCommand::Add { papers, .. } if papers == [study.id.clone()])
        );
    }
}

#[test]
fn hidden_add_button_leaves_checked_rows_editable() {
    let profile = tempfile::tempdir().unwrap();
    let library = Library::new(profile.path().join("library"));
    for version in 1..=10 {
        let edition = paper("Study", NonZeroU32::new(version).unwrap());
        library.save(edition, ReadingPosition::default()).unwrap();
    }
    let saved = library.load().unwrap();
    let mut projects = Projects::default();
    let project = projects.create("Study").unwrap();
    let mut ui = ProjectUi::default();
    ui.replace(projects);
    ui.show_add(project, &saved);

    let mut terminal = Terminal::new(TestBackend::new(16, 16)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);
    for _ in 0..9 {
        ui.key(key(KeyCode::Char(' ')), &saved);
        ui.key(key(KeyCode::Down), &saved);
        draw_dialog(&ui, &saved, &mut terminal);
    }
    assert!(terminal.backend().to_string().contains("Add (9)"));

    for pointer in [false, true] {
        ui.key(key(KeyCode::Char(' ')), &saved);
        draw_dialog(&ui, &saved, &mut terminal);
        let screen = terminal.backend().to_string();
        assert!(!screen.contains("Add ("), "{screen}");
        assert!(ui.key(key(KeyCode::Enter), &saved).is_none());

        if pointer {
            ui.mouse(click(&screen, crate::theme::LIST_POINTER), &saved);
        } else {
            ui.key(key(KeyCode::Char(' ')), &saved);
        }
        draw_dialog(&ui, &saved, &mut terminal);
        assert!(terminal.backend().to_string().contains("Add (9)"));
    }

    ui.key(key(KeyCode::Char(' ')), &saved);
    let mut wide = Terminal::new(TestBackend::new(80, 24)).unwrap();
    draw_dialog(&ui, &saved, &mut wide);
    assert!(wide.backend().to_string().contains("Add selected (10)"));
    let Some(ProjectAction::Submit(write)) = ui.key(key(KeyCode::Enter), &saved) else {
        panic!("Visible Add should submit");
    };
    assert!(matches!(write.command, ProjectCommand::Add { papers, .. } if papers.len() == 10));
}

#[test]
fn dialog_creation_uses_one_clickable_footer_for_each_focus() {
    for width in [54, 120] {
        let saved = SavedPapers::default();
        let mut ui = ProjectUi::default();
        ui.replace(Projects::default());
        let source = paper(&"Long title ".repeat(12), NonZeroU32::MIN);
        ui.show_destinations(source, true, ReadingPosition::default());
        let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
        draw_dialog(&ui, &saved, &mut terminal);

        let picker = terminal.backend().to_string();
        assert_eq!(picker.matches("Select").count(), 1, "{picker}");
        ui.mouse(click(&picker, "Select"), &saved);
        assert!(ui.paste("Study"));

        for focus in [
            "Enter  Create & add",
            "Enter  Create & add",
            "Enter/Esc  Cancel",
        ] {
            draw_dialog(&ui, &saved, &mut terminal);
            let screen = terminal.backend().to_string();
            assert!(screen.contains(focus), "{screen}");
            assert!(!screen.contains("Tab  Move"), "{screen}");
            for label in ["Create & add", "Cancel"] {
                assert_eq!(screen.matches(label).count(), 1, "{screen}");
            }
            assert!(screen.contains("…"), "{screen}");
            let rows: Vec<_> = screen.lines().collect();
            let source = rows
                .iter()
                .position(|row| row.contains("Long title"))
                .unwrap();
            assert!(rows[source + 2].contains("────"), "{screen}");
            ui.key(key(KeyCode::Tab), &saved);
        }

        ui.key(key(KeyCode::BackTab), &saved);
        draw_dialog(&ui, &saved, &mut terminal);
        let screen = terminal.backend().to_string();
        assert!(ui.mouse(click(&screen, "Enter/Esc"), &saved).is_none());
        draw_dialog(&ui, &saved, &mut terminal);
        let picker = terminal.backend().to_string();
        assert!(picker.contains("New project…"), "{picker}");
        ui.key(key(KeyCode::Enter), &saved);
        assert!(ui.paste("Study"));
        draw_dialog(&ui, &saved, &mut terminal);
        let screen = terminal.backend().to_string();
        let action = ui.mouse(click(&screen, "Enter"), &saved);
        assert!(matches!(action, Some(ProjectAction::Submit(_))));
    }
}

#[test]
fn from_unsaved_source_new_project_remains_staged_until_submit() {
    let saved = SavedPapers::default();
    let paper = paper("Budget Study", NonZeroU32::MIN);
    let mut ui = ProjectUi::default();
    ui.replace(Projects::default());
    ui.show_destinations(paper.clone(), false, ReadingPosition::default());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);

    assert!(ui.key(key(KeyCode::Enter), &saved).is_none());
    assert!(ui.paste("Derivation"));
    assert!(ui.key(key(KeyCode::Esc), &saved).is_none());
    assert!(ui.has_dialog());
    assert!(ui.projects().records().is_empty());

    ui.key(key(KeyCode::Enter), &saved);
    ui.paste("Agent evaluations");
    assert!(matches!(
        ui.key(key(KeyCode::Enter), &saved),
        Some(ProjectAction::Submit(write))
            if write.ensure_saved.as_ref().is_some_and(|source| source.paper == paper)
                && matches!(&write.command, ProjectCommand::Create { name, papers }
                    if name == "Agent evaluations" && papers == &[paper.id])
    ));
}

#[test]
fn manager_filters_archived_projects_and_exposes_restore_for_the_selected_id() {
    let mut projects = Projects::default();
    let active = projects.create("Agent evaluations").unwrap();
    let archived = projects.create("Replication").unwrap();
    projects.archive(archived).unwrap();

    let mut ui = ProjectUi::default();
    ui.replace(projects);
    let saved = SavedPapers::default();
    assert!(matches!(
        ui.key(key(KeyCode::Enter), &saved),
        Some(ProjectAction::Open(active_id)) if active_id == active
    ));

    ui.key(key(KeyCode::Char('f')), &saved);
    assert!(ui.key(key(KeyCode::Enter), &saved).is_none());
    assert_eq!(ui.options(), [ProjectOption::Restore(archived)]);
}

#[test]
fn project_picker_mouse_uses_the_drawn_popup_row_and_cancel_button() {
    let saved = SavedPapers::default();
    let paper = paper("Budget Study", NonZeroU32::MIN);
    let mut projects = Projects::default();
    let existing = projects.create("Agent evaluations").unwrap();
    projects.add_papers(existing, [paper.id.clone()]).unwrap();

    let mut ui = ProjectUi::default();
    ui.replace(projects);
    ui.show_destinations(paper, true, ReadingPosition::default());

    let mut terminal = Terminal::new(TestBackend::new(55, 13)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);
    let screen = terminal.backend().to_string();
    assert!(screen.contains("Already added"), "{screen}");
    assert!(ui.mouse(click(&screen, "New project"), &saved).is_none());

    draw_dialog(&ui, &saved, &mut terminal);
    let screen = terminal.backend().to_string();
    assert!(screen.contains("Project name"), "{screen}");
    assert!(ui.mouse(click(&screen, "Cancel"), &saved).is_none());
    assert!(ui.has_dialog());
    assert_eq!(ui.projects().records().len(), 1);
}

fn draw_dialog(ui: &ProjectUi, saved: &SavedPapers, terminal: &mut Terminal<TestBackend>) {
    terminal.draw(|frame| ui.draw_dialog(frame, saved)).unwrap();
}

pub(super) fn click(screen: &str, label: &str) -> MouseEvent {
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(label))
        .unwrap();
    let column = line.split_once(label).unwrap().0.chars().count() as u16;
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(super) fn paper(title: &str, version: NonZeroU32) -> Paper {
    Paper {
        id: PaperId::new("2611.34934", version),
        title: title.into(),
        authors: vec!["Fixture Author".into()],
        summary: String::new(),
        categories: vec!["cs.AI".into()],
        pdf_url: "offline".into(),
        pdf_check_failed: false,
        published_at: None,
        publication: None,
    }
}

#[test]
fn rename_keeps_the_selected_project_after_it_moves_in_sorted_order() {
    let mut projects = Projects::default();
    let selected = projects.create("Agent evaluations").unwrap();
    projects.create("Replication").unwrap();

    let mut ui = ProjectUi::default();
    ui.replace(projects.clone());
    assert_eq!(ui.options()[0], ProjectOption::Rename(selected));

    projects.rename(selected, "Zeta").unwrap();
    ui.completed(projects, "Renamed to Zeta".into());

    assert_eq!(ui.options()[0], ProjectOption::Rename(selected));
}

#[test]
fn unlink_confirmation_displays_the_edition_at_the_smallest_size() {
    let mut projects = Projects::default();
    let long_name = "Research notes and evaluation planning ".repeat(8);
    let project = projects.create(&long_name).unwrap();
    let paper = paper("Budget Study", NonZeroU32::MIN);
    projects.add_papers(project, [paper.id.clone()]).unwrap();

    let mut ui = ProjectUi::default();
    ui.replace(projects);
    ui.show_remove(project, &paper);
    let mut terminal = Terminal::new(TestBackend::new(36, 7)).unwrap();
    draw_dialog(&ui, &SavedPapers::default(), &mut terminal);

    let screen = terminal.backend().to_string();
    assert!(screen.contains(&paper.id.to_string()), "{screen}");
    assert!(screen.contains("Cancel"), "{screen}");
}

#[test]
fn manager_keeps_the_retry_control_and_wheel_moves_the_drawn_list() {
    let mut ui = ProjectUi::default();
    ui.load_failed("Profile unavailable".into());
    assert!(!ui.can_add_to_project());
    let saved = SavedPapers::default();
    assert!(matches!(
        ui.key(key(KeyCode::Char('r')), &saved),
        Some(ProjectAction::Refresh)
    ));

    let mut projects = Projects::default();
    let first = projects.create("Agent evaluations").unwrap();
    let second = projects.create("Replication").unwrap();
    ui.replace(projects);
    assert!(ui.can_add_to_project());

    let mut terminal = Terminal::new(TestBackend::new(55, 13)).unwrap();
    terminal
        .draw(|frame| ui.draw_manager(frame, frame.area(), true, &Default::default()))
        .unwrap();
    let screen = terminal.backend().to_string();
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        ..click(&screen, "Agent evaluations")
    };
    ui.mouse(wheel, &saved);
    assert_eq!(ui.options()[0], ProjectOption::Rename(first));
    ui.key(key(KeyCode::Char('j')), &saved);
    assert_eq!(ui.options()[0], ProjectOption::Rename(second));

    ui.choose_option(ProjectOption::Archive(second));
    draw_dialog(&ui, &saved, &mut terminal);
    assert!(terminal.backend().to_string().contains("Archive project?"));
}

#[test]
fn name_editing_keeps_option_characters_and_ignores_a_line_break_command() {
    let mut ui = ProjectUi::default();
    ui.replace(Projects::default());
    let saved = SavedPapers::default();
    ui.key(key(KeyCode::Char('n')), &saved);
    ui.paste("Study ");
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);
    ui.key(
        KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL),
        &saved,
    );
    ui.key(KeyEvent::new(KeyCode::Char('é'), KeyModifiers::ALT), &saved);

    assert!(matches!(
        ui.key(key(KeyCode::Enter), &saved),
        Some(ProjectAction::Submit(write))
            if matches!(&write.command, ProjectCommand::Create { name, .. } if name == "Study é")
    ));
}

#[test]
fn add_picker_drops_editions_that_disappear_from_saved() {
    let profile = tempfile::tempdir().unwrap();
    let library = Library::new(profile.path().join("library"));
    let paper = paper("Budget Study", NonZeroU32::MIN);
    library
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let mut projects = Projects::default();
    let project = projects.create("Agent evaluations").unwrap();
    let mut ui = ProjectUi::default();
    ui.replace(projects);
    ui.show_add(project, &library.load().unwrap());
    ui.key(key(KeyCode::Char(' ')), &library.load().unwrap());

    library.remove(&paper.id).unwrap();
    let saved = library.load().unwrap();
    ui.reconcile_saved(&saved);
    assert!(ui.key(key(KeyCode::Enter), &saved).is_none());

    let mut terminal = Terminal::new(TestBackend::new(55, 13)).unwrap();
    draw_dialog(&ui, &saved, &mut terminal);
    let picker = terminal.backend().to_string();
    assert!(picker.contains("Add selected (0)"));
    assert!(!picker.contains("Space  Toggle"), "{picker}");
}

#[test]
fn pending_restore_cannot_open_an_unrelated_project_dialog() {
    let mut projects = Projects::default();
    let restored = projects.create("Replication").unwrap();
    projects.archive(restored).unwrap();
    let mut ui = ProjectUi::default();
    ui.replace(projects);

    assert!(matches!(
        ui.choose_option(ProjectOption::Restore(restored)),
        Some(ProjectAction::Submit(_))
    ));
    assert!(ui.options().is_empty());
    assert!(ui.choose_option(ProjectOption::Restore(restored)).is_none());
    ui.show_destinations(
        paper("Source paper", NonZeroU32::MIN),
        false,
        ReadingPosition::default(),
    );
    assert!(!ui.has_dialog());
}
