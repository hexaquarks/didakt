use std::num::{NonZeroU32, NonZeroUsize};

use ratatui::{Frame, Terminal, backend::TestBackend};

use super::{
    Workspace, confirmation::Confirmation, notebook_capture::Capture, paper_information,
    settings::SettingsDialog, shortcut_help::ShortcutHelp,
};
use crate::paper::{Paper, PaperId};

pub(super) fn paper() -> Paper {
    Paper {
        id: PaperId::new("2611.34934", NonZeroU32::MIN),
        title: "Learning representations across languages ".repeat(5),
        authors: vec!["Fixture Author".into()],
        summary: "Long summary ".repeat(120),
        categories: vec!["cs.AI".into()],
        pdf_url: "offline".into(),
        pdf_check_failed: false,
        published_at: None,
        publication: None,
    }
}

pub(crate) fn assert_dialog(title: &str, key: &str, draw: impl Fn(&mut Frame)) {
    check_frames(title, Some(key), draw);
}

pub(super) fn assert_compact_footer(
    width: u16,
    height: u16,
    expected: &str,
    draw: impl Fn(&mut Frame),
) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(draw).unwrap();

    let screen = terminal.backend().to_string();
    let line = screen.lines().find(|line| line.contains(expected)).unwrap();
    let footer = line.split('│').nth(1).unwrap();
    assert_eq!(footer.trim(), expected, "{screen}");
}

pub(crate) fn assert_busy(title: &str, draw: impl Fn(&mut Frame)) {
    check_frames(title, None, draw);
}

fn check_frames(title: &str, key: Option<&str>, draw: impl Fn(&mut Frame)) {
    for (width, height) in [(120, 32), (66, 4), (26, 5), (12, 2), (54, 16)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(&draw).unwrap();
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = buffer
            .content
            .chunks(usize::from(width))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect();
        let screen = rows.join("\n");
        println!("{title} {width}x{height}\n{screen}");
        if height < 16 {
            continue;
        }

        let top = rows
            .iter()
            .position(|row| row.contains('┌') && row.contains(title))
            .unwrap_or_else(|| panic!("missing {title} on border\n{screen}"));
        let left = rows[top].chars().position(|c| c == '┌').unwrap();
        let right = rows[top].chars().position(|c| c == '┐').unwrap();
        let gap: String = rows[top + 1]
            .chars()
            .skip(left + 1)
            .take(right - left - 1)
            .collect();
        assert!(gap.trim().is_empty(), "{screen}");
        assert!(
            !rows[top + 2].trim_matches([' ', '│', '▐', '▕']).is_empty(),
            "{screen}"
        );
        let rule = rows
            .iter()
            .rposition(|row| row.contains("────") && !row.contains('┘') && !row.contains('┐'))
            .unwrap_or_else(|| panic!("missing rule\n{screen}"));
        let Some(key) = key else {
            assert!(
                !screen.contains(" Enter ") && !screen.contains(" Esc "),
                "{screen}"
            );
            assert!(rows[rule + 1].contains("Saving"), "{screen}");
            continue;
        };

        let footer = &rows[rule + 1];
        assert!(footer.contains(key), "missing {key}\n{screen}");
        for hint in ["↑/↓", "←/→", "j/k", "Tab  Focus", "Tab  Move"] {
            assert!(!footer.contains(hint), "unexpected {hint}\n{screen}");
        }
    }
}

#[test]
fn settings_and_help_dialogs() {
    let settings = SettingsDialog::new(Default::default());
    assert_dialog("Settings", "Esc", |frame| settings.draw(frame, None));
    for nested in [false, true] {
        let help = ShortcutHelp::new(nested);
        assert_dialog("Keybindings", "Esc", |frame| help.draw(frame));
    }
}

#[test]
fn paper_and_provider_dialogs() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    assert_dialog("What's new providers", "Enter", |frame| {
        workspace.provider_picker.as_ref().unwrap().draw(frame)
    });
    let paper = paper();
    let information = paper_information::Dialog::with_availability(&paper, "Offline");
    assert_dialog("Paper information", "Esc", |frame| {
        information.draw(frame, None)
    });
    workspace.open_citation(&paper);
    assert_dialog("Cite paper", "Enter", |frame| {
        workspace.cite.as_ref().unwrap().draw(frame)
    });
}

#[test]
fn capture_and_confirmation_dialogs() {
    let capture = Capture::page(paper(), NonZeroUsize::MIN, "An excerpt", Vec::new());
    assert_dialog("Send page to notebook", "Esc", |frame| capture.draw(frame));
    let clear = Confirmation::clear_highlights(paper().id, 8);
    assert_dialog("Clear highlights?", "Enter", |frame| clear.draw(frame));
    let record = crate::library::SavedPaper {
        save_id: uuid::Uuid::nil(),
        paper: paper(),
        position: Default::default(),
        progress: Default::default(),
    };
    let remove = Confirmation::remove(&record, Default::default());
    assert_dialog("Remove from Library?", "Esc", |frame| remove.draw(frame));
    let confirm = Confirmation::quit(true, true).unwrap();
    assert_dialog("Quit Didakt", "Enter", |frame| confirm.draw(frame));
}
