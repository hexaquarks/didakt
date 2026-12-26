use std::fs;

use ratatui::{Terminal, backend::TestBackend};

use super::*;

fn form() -> ExportDialog {
    let mut dialog = ExportDialog::new(vec![paper("Study", NonZeroU32::MIN)], 0, "Test");
    press(&mut dialog, KeyCode::Enter);
    assert_eq!(dialog.form.focus, Focus::Filename);
    dialog
}

fn render(dialog: &ExportDialog, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| dialog.draw(frame)).unwrap();
    terminal.backend().to_string()
}

fn replace_text(dialog: &mut ExportDialog, text: &str) {
    dialog.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    assert!(dialog.paste(text));
}

fn click(dialog: &mut ExportDialog, target: Rect) {
    assert!(!target.is_empty());
    dialog.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: target.x,
        row: target.y,
        modifiers: KeyModifiers::NONE,
    });
}

#[test]
fn unique_prefix_hands_tab_to_filename_while_arrow_selection_keeps_browsing() {
    let root = tempfile::tempdir().unwrap();
    let reports = root.path().join("Reports");
    fs::create_dir_all(reports.join("April")).unwrap();
    fs::create_dir_all(reports.join("May/Week")).unwrap();
    fs::write(root.path().join("Reply"), "file").unwrap();

    let mut dialog = form();
    press(&mut dialog, KeyCode::BackTab);
    replace_text(&mut dialog, &format!("{}/Rep", root.path().display()));
    press(&mut dialog, KeyCode::Tab);
    assert_eq!(
        value(&dialog.form.folder),
        format!("{}/", reports.display())
    );

    for (width, height) in [(112, 30), (42, 12)] {
        let screen = render(&dialog, width, height);
        for label in ["Folder", "April/", "May/", "Filename", "test.bib"] {
            assert!(screen.contains(label), "{screen}");
        }
    }

    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.form.focus, Focus::Filename);
    replace_text(&mut dialog, "new.bib");
    assert_eq!(dialog.form.destination().unwrap(), reports.join("new.bib"));

    press(&mut dialog, KeyCode::BackTab);
    press(&mut dialog, KeyCode::Up);
    press(&mut dialog, KeyCode::Enter);
    assert_eq!(
        dialog.form.destination().unwrap(),
        reports.join("May/new.bib")
    );
    press(&mut dialog, KeyCode::Tab);
    assert!(value(&dialog.form.folder).ends_with("/May/"));
    press(&mut dialog, KeyCode::Enter);
    assert!(value(&dialog.form.folder).ends_with("/May/Week/"));
    press(&mut dialog, KeyCode::Enter);
    assert!(reports.join("May/Week/new.bib").is_file());
}

#[test]
fn click_browses_directories_and_escape_dismisses_choices_before_backtracking() {
    let root = tempfile::tempdir().unwrap();
    for name in ["Alpha", "Beta", "Delta", "Gamma", "Zeta/Sub", ".Secret"] {
        fs::create_dir_all(root.path().join(name)).unwrap();
    }

    let mut dialog = form();
    render(&dialog, 54, 16);
    let folder = dialog.targets.get().folder;
    click(&mut dialog, folder);
    replace_text(&mut dialog, &format!("{}/", root.path().display()));
    press(&mut dialog, KeyCode::Up);
    let screen = render(&dialog, 54, 16);
    assert!(screen.contains("Zeta/") && !screen.contains(".Secret"));
    let menu = dialog.targets.get().menu;
    assert_eq!(menu.height, 4);
    click(&mut dialog, menu.rows().last().unwrap());
    assert!(render(&dialog, 54, 16).contains("Sub/"));

    press(&mut dialog, KeyCode::Esc);
    assert!(!render(&dialog, 54, 16).contains("Sub/"));
    assert!(matches!(dialog.step, Step::Path));
    press(&mut dialog, KeyCode::Esc);
    assert!(matches!(dialog.step, Step::Format));
}

#[test]
fn compact_save_click_cannot_double_as_replace() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("test.bib");
    fs::write(&path, "original").unwrap();
    let mut dialog = form();
    replace_text(&mut dialog, path.to_str().unwrap());
    render(&dialog, 42, 12);
    let save = dialog.targets.get().submit;
    click(&mut dialog, save);
    assert!(matches!(dialog.step, Step::Replace(_)));
    render(&dialog, 42, 12);
    assert!(!dialog.targets.get().submit.intersects(save));
    click(&mut dialog, save);
    assert_eq!(fs::read_to_string(path).unwrap(), "original");
}

#[test]
fn buttons_and_invalid_filename_do_not_redirect_a_save() {
    let mut dialog = form();
    replace_text(&mut dialog, "../other.bib");
    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.form.focus, Focus::Cancel);
    press(&mut dialog, KeyCode::Right);
    press(&mut dialog, KeyCode::Char(' '));
    assert!(render(&dialog, 54, 16).contains("Filename must not contain"));
    press(&mut dialog, KeyCode::Left);
    press(&mut dialog, KeyCode::Enter);
    assert!(matches!(dialog.step, Step::Format));
}
