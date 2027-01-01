use super::*;
use crate::workspace::{EditorInputMode, Focus, sidebar::Destination};

const THREE_PAGES: &[u8] = include_bytes!("../../../tests/fixtures/physical-pages.pdf");
const TEXT_PAGE: &[u8] = include_bytes!("../../../tests/fixtures/pixel-smoke.pdf");

fn open_vim_reader(bytes: &[u8]) -> (tempfile::TempDir, Workspace) {
    let (profile, mut workspace, _) = open_reader_fixture(bytes);
    workspace.editor_settings.navigation = EditorInputMode::Vim;
    wait_for_pdf(&mut workspace);
    (profile, workspace)
}

fn type_keys(workspace: &mut Workspace, keys: &str) {
    for key in keys.chars() {
        press(workspace, KeyCode::Char(key));
    }
}

fn control(workspace: &mut Workspace, key: char) {
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL));
}

fn page(workspace: &mut Workspace) -> usize {
    wait_for_pdf(workspace);
    workspace.record_pdf_presentation();
    workspace.reader.as_ref().unwrap().position.page
}

#[test]
fn page_motions_accept_counts_and_stay_reversible() {
    let (_profile, mut workspace) = open_vim_reader(THREE_PAGES);
    assert_eq!(page(&mut workspace), 1);

    type_keys(&mut workspace, "3G");
    assert_eq!(page(&mut workspace), 3);
    type_keys(&mut workspace, "gg");
    assert_eq!(page(&mut workspace), 1);
    type_keys(&mut workspace, "99G");
    assert_eq!(page(&mut workspace), 3);

    control(&mut workspace, 'o');
    assert_eq!(page(&mut workspace), 1);
    control(&mut workspace, 'i');
    assert_eq!(page(&mut workspace), 3);
    control(&mut workspace, 'b');
    assert!(page(&mut workspace) < 3);
}

#[test]
fn closing_keys_never_quit_and_escape_keeps_the_paper_open() {
    let (_profile, mut workspace) = open_vim_reader(THREE_PAGES);
    press(&mut workspace, KeyCode::Esc);
    control(&mut workspace, 'c');
    assert!(workspace.reader.is_some() && !workspace.quit_confirmed());
    assert!(render(&workspace).contains("q  Back"));

    press(&mut workspace, KeyCode::Char('q'));
    assert!(workspace.reader.is_none());
    press(&mut workspace, KeyCode::Char('q'));
    control(&mut workspace, 'c');
    assert!(!workspace.quit_confirmed());

    type_keys(&mut workspace, " qq");
    assert!(workspace.quit_confirmed());
}

#[test]
fn unfinished_sequences_are_shown_and_escape_cancels_them() {
    let (_profile, mut workspace) = open_vim_reader(THREE_PAGES);
    assert_eq!(workspace.vim_status().as_deref(), Some("NORMAL"));
    type_keys(&mut workspace, "3 f");
    assert_eq!(workspace.vim_status().as_deref(), Some("NORMAL 3Spacef"));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.vim_status().as_deref(), Some("NORMAL"));

    // An unknown sequence is dropped instead of running its last key.
    type_keys(&mut workspace, " fz");
    assert_eq!(page(&mut workspace), 1);
    type_keys(&mut workspace, " fq");
    assert!(workspace.destination == Destination::ReadingQueue);
}

#[test]
fn space_commands_leave_the_standard_prefix_working() {
    let (_profile, mut workspace) = open_vim_reader(THREE_PAGES);
    control(&mut workspace, 'x');
    press(&mut workspace, KeyCode::Char(' '));
    assert_eq!(workspace.vim_status().as_deref(), Some("NORMAL"));

    control(&mut workspace, 'x');
    press(&mut workspace, KeyCode::Char('?'));
    assert!(workspace.shortcuts.is_some());
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.shortcuts.is_none());

    type_keys(&mut workspace, " ?");
    assert!(workspace.shortcuts.is_some());
}

#[test]
fn chat_starts_in_insert_mode_and_keeps_command_letters_out_of_the_draft() {
    let (_profile, mut workspace) = open_vim_reader(THREE_PAGES);
    type_keys(&mut workspace, " aa");
    assert!(workspace.focus.get() == Focus::Assistant);
    type_keys(&mut workspace, "why q g");
    assert!(render(&workspace).contains("why q g"));

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.vim_status().as_deref(), Some("NORMAL"));
    type_keys(&mut workspace, "xyz");
    let frame = render(&workspace);
    assert!(frame.contains("why q g") && !frame.contains("why q gxyz"));

    type_keys(&mut workspace, "a?");
    assert!(render(&workspace).contains("why q g?"));
    press(&mut workspace, KeyCode::Esc);
    control(&mut workspace, 'h');
    assert!(workspace.focus.get() == Focus::Content);
}

#[test]
fn a_caret_selects_text_from_any_word() {
    let (_profile, mut workspace) = open_vim_reader(TEXT_PAGE);
    let mut copy = |keys: &str| {
        for key in keys.chars() {
            press(&mut workspace, KeyCode::Char(key));
            wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
        }
        assert_eq!(workspace.vim_status().as_deref(), Some("VISUAL"));

        workspace.graphics.get_mut().hold_clipboard_writes();
        press(&mut workspace, KeyCode::Char('y'));
        assert_eq!(workspace.vim_status().as_deref(), Some("NORMAL"));
        let mut writes = workspace.graphics.get_mut().take_clipboard_writes();
        assert_eq!(writes.len(), 1);
        writes.pop().unwrap()
    };

    // The caret covers one letter until a second `v` starts the selection.
    assert_eq!(copy("v").chars().count(), 1);
    let second_word = copy("vwve");
    assert!(second_word.chars().count() > 1, "{second_word}");
    assert!(!second_word.contains(char::is_whitespace), "{second_word}");
    let line = copy("V");
    assert!(line.contains(&second_word), "{line}");
    let next_line = copy("vjV");
    assert_eq!(copy("Vj"), format!("{line}\n{next_line}"));
}

#[test]
fn a_selected_line_can_be_highlighted_or_underlined() {
    for (key, underline) in [('m', false), ('U', true)] {
        let (_profile, mut workspace) = open_vim_reader(TEXT_PAGE);
        press(&mut workspace, KeyCode::Char('V'));
        wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
        press(&mut workspace, KeyCode::Char(key));
        wait_for_pdf(&mut workspace);

        assert_eq!(workspace.vim_status().as_deref(), Some("NORMAL"));
        let marks: Vec<_> = workspace.graphics.borrow().saved_highlights().collect();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].underline, underline);
    }
}

#[test]
fn text_fields_receive_every_printable_key() {
    let (_profile, mut workspace) = open_vim_reader(THREE_PAGES);
    press(&mut workspace, KeyCode::Char('/'));
    type_keys(&mut workspace, "3G q:");
    assert_eq!(workspace.vim_status().as_deref(), Some("INSERT"));
    assert!(render(&workspace).contains("/ 3G q:"));
}

#[test]
fn standard_navigation_ignores_vim_sequences() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    page(&mut workspace);
    type_keys(&mut workspace, "3G");
    assert_eq!(page(&mut workspace), 1);
    assert_eq!(workspace.vim_status(), None);
    assert!(render(&workspace).contains("Esc  Back"));
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.reader.is_none());
}
