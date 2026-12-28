use std::fs;

use ratatui::{Terminal, backend::TestBackend};

use super::*;

fn form() -> ExportDialog {
    let mut dialog = ExportDialog::new(vec![paper("Study", NonZeroU32::MIN)], 0, "Test");
    press(&mut dialog, KeyCode::Enter);
    assert_eq!(dialog.form.focus, Focus::Folder);
    render(&dialog, 80, 24);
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
fn unique_completion_hands_off_but_explicit_choices_keep_browsing() {
    let root = tempfile::tempdir().unwrap();
    let reports = root.path().join("Reports");
    fs::create_dir_all(reports.join("April")).unwrap();
    fs::create_dir_all(reports.join("May/Week")).unwrap();
    fs::write(root.path().join("Reply"), "file").unwrap();

    let mut dialog = form();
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
    assert_eq!(dialog.form.focus, Focus::Folder);
    assert!(dialog.form.choosing());
    assert!(value(&dialog.form.folder).ends_with("/May/"));

    press(&mut dialog, KeyCode::Right);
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
fn compact_overwrite_requires_the_complete_filename() {
    let root = tempfile::tempdir().unwrap();
    for name in [
        "survey.bib",
        "a long survey filename that needs two rows.bib",
    ] {
        let path = root.path().join(name);
        fs::write(&path, "original").unwrap();
        let mut dialog = form();
        replace_text(&mut dialog, path.to_str().unwrap());
        save_visible(&mut dialog);
        assert!(matches!(dialog.step, Step::Replace(_)));

        let compact = render(&dialog, 26, 5);
        if name == "survey.bib" {
            assert!(compact.contains(name), "{compact}");
            assert!(!dialog.targets.get().submit.is_empty());
        } else {
            assert!(!compact.contains("y  Replace"), "{compact}");
            assert!(dialog.targets.get().submit.is_empty());
            press(&mut dialog, KeyCode::Char('y'));
            assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        }

        let wide = render(&dialog, 80, 24);
        assert!(wide.contains("y  Replace"), "{wide}");
        press(&mut dialog, KeyCode::Char('y'));
        assert!(matches!(dialog.step, Step::Saved));
        assert_ne!(fs::read_to_string(path).unwrap(), "original");
    }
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
    focus_filename(&mut dialog);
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
    focus_filename(&mut dialog);
    let select = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL);
    dialog.key(select);
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Up);
    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(value(&dialog.form.filename), "test.bibx");

    press(&mut dialog, KeyCode::BackTab);
    let original = value(&dialog.form.folder).to_owned();
    if dialog.form.menu_rows() > 0 {
        press(&mut dialog, KeyCode::Esc);
    }
    dialog.key(select);
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::BackTab);
    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(value(&dialog.form.folder), format!("{original}x"));
}

#[test]
fn compact_replacement_resets_horizontal_scroll_and_shows_the_active_bindings() {
    let mut dialog = form();
    focus_filename(&mut dialog);
    let long = "long-folder".repeat(8);
    replace_text(&mut dialog, &long);
    render(&dialog, 42, 12);
    replace_text(&mut dialog, "ok.md");
    assert!(
        render(&dialog, 42, 12)
            .lines()
            .nth(5)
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
            .nth(3)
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
            .skip(7)
            .take(2)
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

#[test]
fn home_opens_in_folder_and_paths_can_be_edited_without_traversing_the_menu() {
    let mut dialog = form();
    let Some(home) = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        assert_eq!(value(&dialog.form.folder), "./");
        return;
    };
    assert_eq!(value(&dialog.form.folder), "~/");
    assert_eq!(dialog.form.destination().unwrap(), home.join("test.bib"));

    assert_eq!(dialog.form.folder.cursor(), (0, 2));
    assert!(dialog.paste("My Papers/α β"));
    dialog.key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
    assert_eq!(value(&dialog.form.folder), "~/My Papers/");
    dialog.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!(value(&dialog.form.folder), "");

    assert!(dialog.paste("~/"));
    for ch in "notes".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }
    press(&mut dialog, KeyCode::Left);
    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(value(&dialog.form.folder), "~/notexs");
    dialog.key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
    press(&mut dialog, KeyCode::Char('!'));
    assert_eq!(value(&dialog.form.folder), "~/notexs!");
}

#[test]
fn arrows_traverse_and_retrace_a_directory_without_changing_the_filename() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Reports");
    fs::create_dir_all(folder.join("April")).unwrap();
    fs::create_dir_all(folder.join("May/Week")).unwrap();

    for size in [(110, 28), (42, 12)] {
        let mut dialog = form();
        render(&dialog, size.0, size.1);
        let initial = dialog.targets.get().folder;
        assert!(dialog.paste(folder.to_str().unwrap()));
        press(&mut dialog, KeyCode::Right);
        let screen = render(&dialog, size.0, size.1);
        assert!(screen.contains("April/"), "{screen}");
        assert_eq!(initial, dialog.targets.get().folder);

        press(&mut dialog, KeyCode::Esc);
        press(&mut dialog, KeyCode::Up);
        press(&mut dialog, KeyCode::Right);
        assert_eq!(
            dialog.form.destination().unwrap(),
            folder.join("May/test.bib")
        );
        press(&mut dialog, KeyCode::Left);
        assert_eq!(dialog.form.destination().unwrap(), folder.join("test.bib"));
        assert!(dialog.form.choosing());
        press(&mut dialog, KeyCode::Right);
        press(&mut dialog, KeyCode::Esc);
        press(&mut dialog, KeyCode::Tab);
        assert_eq!(dialog.form.focus, Focus::Filename);
        press(&mut dialog, KeyCode::Down);
        assert_eq!(dialog.form.focus, Focus::Save);
        press(&mut dialog, KeyCode::Up);
        assert_eq!(dialog.form.focus, Focus::Filename);
        assert_eq!(
            dialog.form.destination().unwrap(),
            folder.join("May/test.bib")
        );
        assert!(!folder.join("May/test.bib").exists());
    }
}

#[test]
fn parent_follows_the_resolved_folder_for_trailing_dots() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("A");
    fs::create_dir_all(folder.join("B")).unwrap();

    for suffix in ["A/./", "A/B/../"] {
        let mut dialog = form();
        assert!(dialog.paste(root.path().join(suffix).to_str().unwrap()));
        press(&mut dialog, KeyCode::Left);
        let parent = root.path().canonicalize().unwrap();
        assert_eq!(dialog.form.destination().unwrap(), parent.join("test.bib"));
        assert!(dialog.form.choosing());
        press(&mut dialog, KeyCode::Right);
        assert_eq!(
            dialog.form.destination().unwrap(),
            parent.join("A/test.bib")
        );
    }
}

#[test]
fn tab_and_control_keys_browse_visible_folders_before_enter() {
    let root = tempfile::tempdir().unwrap();
    for name in ["Applications", "Desktop", "Documents", "Downloads"] {
        fs::create_dir(root.path().join(name)).unwrap();
    }

    for (width, height) in [(110, 28), (42, 12)] {
        let mut dialog = form();
        assert!(dialog.paste(&format!("{}/", root.path().display())));
        let screen = render(&dialog, width, height);
        assert!(
            screen.contains("Tab") && screen.contains("Browse"),
            "{screen}"
        );

        press(&mut dialog, KeyCode::Tab);
        assert_eq!(dialog.form.focus, Focus::Folder);
        assert!(dialog.form.choosing());
        press(&mut dialog, KeyCode::Tab);
        dialog.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        let screen = render(&dialog, width, height);
        assert!(screen.contains("Documents/"), "{screen}");
        dialog.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        press(&mut dialog, KeyCode::Enter);
        assert_eq!(
            dialog.form.destination().unwrap(),
            root.path().join("Desktop/test.bib")
        );
        press(&mut dialog, KeyCode::Tab);
        assert_eq!(dialog.form.focus, Focus::Filename);
    }
}

#[test]
fn control_navigation_wraps_and_reopens_a_dismissed_list() {
    let root = tempfile::tempdir().unwrap();
    for name in ["Alpha", "Beta", "Gamma"] {
        fs::create_dir(root.path().join(name)).unwrap();
    }
    let next = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL);
    let previous = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);

    for (keys, expected) in [
        (vec![previous], "Gamma"),
        (vec![previous, next], "Alpha"),
        (vec![next, next], "Beta"),
        (vec![next, previous], "Gamma"),
    ] {
        let mut dialog = form();
        assert!(dialog.paste(&format!("{}/", root.path().display())));
        press(&mut dialog, KeyCode::Esc);
        for key in keys {
            dialog.key(key);
        }
        assert!(dialog.form.choosing());
        press(&mut dialog, KeyCode::Enter);
        assert_eq!(
            dialog.form.destination().unwrap(),
            root.path().join(expected).join("test.bib")
        );
    }
}

#[test]
fn revisiting_a_completed_folder_restores_tab_completion() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("Drafts/Current")).unwrap();
    let mut dialog = form();
    assert!(dialog.paste(&format!("{}/Dr", root.path().display())));

    press(&mut dialog, KeyCode::Tab);
    assert!(value(&dialog.form.folder).ends_with("/Drafts/"));
    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.form.focus, Focus::Filename);
    press(&mut dialog, KeyCode::BackTab);
    press(&mut dialog, KeyCode::Tab);
    assert!(value(&dialog.form.folder).ends_with("/Drafts/Current/"));

    press(&mut dialog, KeyCode::Left);
    press(&mut dialog, KeyCode::Tab);
    assert!(dialog.form.choosing());
    assert!(value(&dialog.form.folder).ends_with("/Drafts/"));
}

#[test]
fn pasted_directory_with_a_file_extension_keeps_the_suggested_name() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("archive.bib");
    fs::create_dir(&folder).unwrap();

    let mut dialog = form();
    assert!(dialog.paste(folder.to_str().unwrap()));
    assert_eq!(dialog.form.focus, Focus::Folder);
    assert_eq!(dialog.form.destination().unwrap(), folder.join("test.bib"));
}

#[test]
fn pasted_file_takes_priority_over_a_matching_folder_prefix() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("notes");
    fs::write(&file, "original").unwrap();
    fs::create_dir(root.path().join("notes-backup")).unwrap();

    let mut dialog = form();
    assert!(dialog.paste(file.to_str().unwrap()));
    assert_eq!(dialog.form.focus, Focus::Filename);
    assert_eq!(dialog.form.destination().unwrap(), file);
    press(&mut dialog, KeyCode::Enter);
    assert!(matches!(dialog.step, Step::Replace(_)));
    assert_eq!(fs::read_to_string(file).unwrap(), "original");
}

#[test]
fn pasted_markdown_path_wins_over_a_partial_directory_match_even_after_clear() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("report.md-backup")).unwrap();
    let path = root.path().join("report.md");

    let mut dialog = form();
    assert!(dialog.paste(path.to_str().unwrap()));
    assert_eq!(dialog.form.focus, Focus::Filename);
    assert_eq!(dialog.form.destination().unwrap(), path);
    press(&mut dialog, KeyCode::Enter);
    assert!(matches!(dialog.step, Step::Saved));

    let mut retry = form();
    retry.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert!(retry.paste(path.to_str().unwrap()));
    assert_eq!(retry.form.destination().unwrap(), path);
    press(&mut retry, KeyCode::Enter);
    assert!(matches!(retry.step, Step::Replace(_)));
}

#[test]
fn typing_an_absolute_path_replaces_home_and_stops_at_root() {
    let mut dialog = form();
    assert!(dialog.paste("~/"));

    press(&mut dialog, KeyCode::Char('/'));
    assert_eq!(value(&dialog.form.folder), "/");

    press(&mut dialog, KeyCode::Left);
    assert_eq!(value(&dialog.form.folder), "/");
    assert_eq!(dialog.form.folder.cursor(), (0, 1));
}

#[test]
fn completion_preserves_folder_case_and_ignores_repeated_tab() {
    let root = tempfile::tempdir().unwrap();
    let reports = root.path().join("Reports");
    fs::create_dir(&reports).unwrap();

    let mut dialog = form();
    let prefix = format!("{}/rep", root.path().display());
    replace_text(&mut dialog, &prefix);
    let screen = render(&dialog, 110, 28);
    assert!(screen.contains("Complete"), "{screen}");

    dialog.key(KeyEvent::new_with_kind(
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    ));
    assert_eq!(value(&dialog.form.folder), prefix);

    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.form.destination().unwrap(), reports.join("test.bib"));
}

#[test]
fn clicking_filename_and_returning_with_up_keeps_the_chosen_folder() {
    let root = tempfile::tempdir().unwrap();
    let mut dialog = form();
    replace_text(&mut dialog, &format!("{}/", root.path().display()));

    for (width, height) in [(110, 28), (42, 12)] {
        render(&dialog, width, height);
        let filename = dialog.targets.get().filename;
        click(&mut dialog, filename);
        assert_eq!(dialog.form.focus, Focus::Filename);

        replace_text(&mut dialog, "reading.bib");
        press(&mut dialog, KeyCode::Up);
        assert_eq!(dialog.form.focus, Focus::Folder);
        assert_eq!(
            dialog.form.destination().unwrap(),
            root.path().join("reading.bib")
        );
    }
}

#[test]
fn scrolling_suggestions_clears_the_previous_keyboard_choice() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..8 {
        fs::create_dir(root.path().join(format!("Folder{index}"))).unwrap();
    }

    let mut dialog = form();
    replace_text(&mut dialog, &format!("{}/", root.path().display()));
    press(&mut dialog, KeyCode::Right);
    assert!(dialog.form.choosing());
    render(&dialog, 110, 28);

    let menu = dialog.targets.get().menu;
    dialog.mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: menu.x,
        row: menu.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!dialog.form.choosing());
    let screen = render(&dialog, 110, 28);
    assert!(!screen.contains("Folder0/"), "{screen}");
    assert_eq!(
        dialog.form.destination().unwrap(),
        root.path().join("test.bib")
    );
}
