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
        for label in ["Folder", "April/", "Filename", "test.bib"] {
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
    click(&mut dialog, menu.rows().next_back().unwrap());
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

#[test]
fn refocusing_either_field_clears_the_old_selection() {
    let mut dialog = form();
    let select = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL);
    dialog.key(select);
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Up);
    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(value(&dialog.form.filename), "test.bibx");

    press(&mut dialog, KeyCode::BackTab);
    let original = value(&dialog.form.folder).to_owned();
    dialog.key(select);
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::BackTab);
    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(value(&dialog.form.folder), format!("{original}x"));
}

#[test]
fn compact_replacement_resets_horizontal_scroll_and_shows_the_active_bindings() {
    let mut dialog = form();
    let long = "long-folder".repeat(8);
    replace_text(&mut dialog, &long);
    render(&dialog, 42, 12);
    replace_text(&mut dialog, "ok.md");
    assert!(
        render(&dialog, 42, 12)
            .lines()
            .nth(4)
            .unwrap()
            .contains("ok.md")
    );

    press(&mut dialog, KeyCode::BackTab);
    replace_text(&mut dialog, &long);
    render(&dialog, 42, 12);
    replace_text(&mut dialog, "Reports/");
    assert!(
        render(&dialog, 42, 12)
            .lines()
            .nth(2)
            .unwrap()
            .contains("Reports/")
    );

    let root = tempfile::tempdir().unwrap();
    for folder in ["Reports", "Other"] {
        let base = root.path().join(folder);
        fs::create_dir_all(base.join("child")).unwrap();
        replace_text(&mut dialog, &format!("{}/", base.display()));
        press(&mut dialog, KeyCode::Down);
        let screen = render(&dialog, 42, 12);
        assert!(
            screen.contains("Choose") && screen.contains("Hide"),
            "{screen}"
        );
        assert!(!screen.contains("Enter  Save") && !screen.contains("Esc  Cancel"));
        let preview: String = screen
            .lines()
            .skip(6)
            .take(3)
            .flat_map(|line| line.trim_matches(['"', '│', ' ']).chars())
            .collect();
        assert!(preview.contains(&format!("{folder}/ok.md")), "{screen}");
    }
}

#[test]
fn hidden_form_does_not_accept_save_until_resize() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("small.bib");
    let mut dialog = form();
    replace_text(&mut dialog, path.to_str().unwrap());

    for (width, height) in [(20, 8), (4, 16), (6, 16), (1, 1)] {
        render(&dialog, width, height);
        assert!(dialog.targets.get().submit.is_empty());
        press(&mut dialog, KeyCode::Enter);
        assert!(!path.exists());
    }

    render(&dialog, 40, 16);
    press(&mut dialog, KeyCode::Enter);
    assert!(path.exists());
}
