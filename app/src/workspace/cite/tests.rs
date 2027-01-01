use super::*;
use crate::workspace::dialog_tests::paper;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::{Terminal, backend::TestBackend, style::Modifier};

#[test]
fn dialog_copy_states() {
    let mut dialog = Dialog::new(&paper());
    for state in [
        CopyState::Writing,
        CopyState::Busy,
        CopyState::Copied,
        CopyState::Failed,
    ] {
        dialog.copy = state;
        crate::workspace::dialog_tests::assert_dialog("Cite paper", "Esc", |frame| {
            dialog.draw(frame)
        });
    }
}

#[test]
fn dialog_compact_citation_keeps_the_active_format_visible() {
    let mut dialog = Dialog::new(&paper());
    dialog.select(3);
    for (width, height, name) in [
        (26, 10, "Chicago author-date"),
        (12, 10, "Chicago"),
        (26, 5, "Chicago"),
        (66, 4, "Chicago"),
    ] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| dialog.draw(frame)).unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains(name), "{screen}");
        assert!(
            !screen.contains("Tab  Form") || screen.contains("Tab  Format"),
            "{screen}"
        );
        assert!(!dialog.controls.borrow().format.is_empty());
    }

    let mut terminal = Terminal::new(TestBackend::new(8, 10)).unwrap();
    terminal.draw(|frame| dialog.draw(frame)).unwrap();
    dialog.handle(Event::Key(KeyCode::Tab.into()));
    assert_eq!(dialog.selected, 3);

    let mut terminal = Terminal::new(TestBackend::new(26, 10)).unwrap();
    terminal.draw(|frame| dialog.draw(frame)).unwrap();
    dialog.handle(Event::Key(KeyCode::Tab.into()));
    assert_eq!(dialog.selected, 0);
}

fn draw(dialog: &Dialog, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| dialog.draw(frame)).unwrap();
    terminal.backend().to_string()
}

fn key(code: KeyCode) -> Event {
    Event::Key(code.into())
}

fn shift(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::SHIFT))
}

fn pointer(kind: MouseEventKind, point: Position) -> MouseEvent {
    MouseEvent {
        kind,
        column: point.x,
        row: point.y,
        modifiers: KeyModifiers::NONE,
    }
}

fn mouse(kind: MouseEventKind, point: Position) -> Event {
    Event::Mouse(pointer(kind, point))
}

#[test]
fn cite_wraps_without_changing_any_format_and_resets_selection_on_tab() {
    let mut paper = paper();
    paper.authors = (1..=80).map(|i| format!("Zoë 調査 García{i}")).collect();
    paper.title = "Étude de l'e\u{301}nergie 調査 ".repeat(36);
    let mut dialog = Dialog::new(&paper);

    for style in CitationStyle::ALL {
        let screen = draw(&dialog, 58, 18);
        assert!(screen.contains("Missing year"), "{screen}");
        assert!(screen.contains(style.label()), "{screen}");
        assert!(dialog.limit.get() > 0);
        dialog.handle(shift(KeyCode::End));
        assert_eq!(dialog.start.get(), dialog.limit.get());

        draw(&dialog, 144, 43);
        let expected = format_set(&[&paper], style);
        assert_eq!(
            dialog.selection.text(&dialog.layout.borrow()).unwrap(),
            expected
        );

        dialog.handle(key(KeyCode::Tab));
        assert!(!dialog.selection.active);
        assert_eq!(dialog.start.get(), 0);
        assert!(matches!(dialog.copy_selection(), Action::Stay));
    }
}

#[test]
fn cite_drag_copies_logical_text_and_cancels_edge_scroll_on_focus_loss() {
    let mut dialog = Dialog::new(&paper());
    dialog.auto_copy = true;
    dialog.select(1);
    draw(&dialog, 58, 18);
    let area = dialog.layout.borrow().area;
    let first = Position::new(area.x, area.y);
    let edge = Position::new(area.x, area.bottom());
    dialog.handle(mouse(MouseEventKind::Down(MouseButton::Left), first));
    dialog.handle(mouse(MouseEventKind::Drag(MouseButton::Left), edge));
    assert!(dialog.scroll_drag(Instant::now()));

    let mut workspace = Workspace {
        cite: Some(dialog),
        ..Workspace::default()
    };
    workspace.cancel_pending_input();
    let dialog = workspace.cite.as_mut().unwrap();
    assert!(dialog.selection.drag.is_none());
    assert!(dialog.selection.active);
    dialog.handle(key(KeyCode::Esc));
    assert!(!dialog.selection.active);

    dialog.handle(key(KeyCode::Home));
    draw(dialog, 58, 18);
    dialog.handle(mouse(MouseEventKind::Down(MouseButton::Left), first));
    let last = Position::new(area.x + 4, area.y);
    let action = dialog.handle(mouse(MouseEventKind::Up(MouseButton::Left), last));
    assert!(matches!(action, Action::Copy(Some(text)) if text == "@misc"));
}

#[test]
fn cite_whole_and_partial_writes_report_only_the_originating_request() {
    let mut workspace = Workspace::default();
    workspace.graphics.get_mut().hold_clipboard_writes();
    let paper = paper();
    workspace.open_citation(&paper);
    let screen = |workspace: &Workspace| draw(workspace.cite.as_ref().unwrap(), 144, 43);
    screen(&workspace);
    workspace.handle_cite(shift(KeyCode::Right));
    workspace.handle_cite(key(KeyCode::Enter));
    assert_eq!(
        workspace.graphics.get_mut().take_clipboard_writes(),
        [format_set(&[&paper], CitationStyle::Apa7)]
    );
    assert!(workspace.finish_cite_write(false));
    assert!(screen(&workspace).contains("Clipboard unavailable"));

    assert!(screen(&workspace).contains(" y  Copy selection"));
    workspace.handle_cite(key(KeyCode::Char('c')));
    assert!(
        workspace
            .graphics
            .get_mut()
            .take_clipboard_writes()
            .is_empty()
    );

    workspace.handle_cite(key(KeyCode::Char('y')));
    assert_eq!(workspace.graphics.get_mut().take_clipboard_writes(), ["Au"]);
    assert!(workspace.finish_cite_write(true));
    assert!(screen(&workspace).contains("Selection copied"));

    let copy = Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    workspace.handle_cite(copy);
    assert_eq!(workspace.graphics.get_mut().take_clipboard_writes(), ["Au"]);
    workspace.handle_cite(key(KeyCode::Tab));
    assert!(!workspace.finish_cite_write(true));
    assert!(!screen(&workspace).contains("copied"));

    workspace.handle_cite(key(KeyCode::Enter));
    workspace.handle_cite(key(KeyCode::Esc));
    assert!(workspace.cite.is_none());
    workspace.open_citation(&paper);
    screen(&workspace);
    workspace.handle_cite(key(KeyCode::Enter));
    assert!(screen(&workspace).contains("Finishing previous copy"));
    assert!(workspace.finish_cite_write(false));
    assert!(!screen(&workspace).contains("Clipboard unavailable"));
}

#[test]
fn cite_hover_never_underlines_inactive_formats_in_any_theme() {
    let mut dialog = Dialog::new(&paper());
    let mut terminal = Terminal::new(TestBackend::new(144, 43)).unwrap();
    for index in 0..CitationStyle::ALL.len() {
        dialog.select(index);
        let mut hover = theme::Hover::default();
        let next = (index + 1) % CitationStyle::ALL.len();
        let frame = terminal
            .draw(|frame| {
                dialog.draw(frame);
                let inactive = dialog.controls.borrow().styles[next].0;
                hover.move_to(Some(inactive.as_position()));
                dialog.hover(frame, &hover);
            })
            .unwrap();

        let controls = dialog.controls.borrow();
        let inactive = controls.styles[next].0;
        let active = controls.styles[index].0;
        for name in theme::ThemeName::ALL {
            let mut buffer = frame.buffer.clone();
            name.palette().paint(&mut buffer, true);
            for position in inactive.positions() {
                assert!(
                    !buffer[position].modifier.contains(Modifier::UNDERLINED),
                    "{name:?}"
                );
            }
            assert_ne!(
                buffer[active.as_position()].style(),
                buffer[inactive.as_position()].style()
            );
        }

        let mut plain = frame.buffer.clone();
        theme::apply_monochrome(&mut plain);
        for position in inactive.positions() {
            assert!(!plain[position].modifier.contains(Modifier::UNDERLINED));
        }
    }
}

#[test]
fn cite_bibtex_indent_leaves_room_for_wide_glyphs() {
    let mut paper = paper();
    paper.title = "調査 study".into();
    let mut dialog = Dialog::new(&paper);
    dialog.select(1);
    let layout = dialog.preview(2);
    assert!(layout.text.contains("調査 study"));
    assert!(layout.glyphs.iter().all(|glyph| glyph.x + glyph.width <= 2));
}

#[test]
fn cite_pointer_tracks_format_controls_through_workspace_input() {
    let mut workspace = Workspace::default();
    workspace.open_citation(&paper());
    let screen = Rect::new(0, 0, 144, 43);
    let mut terminal = Terminal::new(TestBackend::new(screen.width, screen.height)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();

    let dialog = workspace.cite.as_ref().unwrap();
    let bibtex = dialog.controls.borrow().styles[1].0.as_position();
    let ieee = dialog.controls.borrow().styles[2].0.as_position();
    let idle = terminal.backend().buffer()[bibtex].style();

    for point in [bibtex, ieee] {
        let moved = pointer(MouseEventKind::Moved, point);
        assert!(workspace.handle_mouse(moved, screen));
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_ne!(buffer[point].style(), idle);
        assert_eq!(buffer[bibtex].style() == idle, point == ieee);
        assert_eq!(workspace.cite.as_ref().unwrap().selected, 0);
    }
}

#[test]
fn cite_footer_clicks_distinguish_selection_from_whole_citation() {
    let mut dialog = Dialog::new(&paper());
    draw(&dialog, 144, 43);
    dialog.handle(shift(KeyCode::Right));
    draw(&dialog, 144, 43);

    let excerpt = dialog.controls.borrow().excerpt.as_position();
    let copy = dialog.controls.borrow().copy.as_position();
    let clear = dialog.controls.borrow().close.as_position();
    assert!(matches!(dialog.press(excerpt), Action::Copy(Some(text)) if text == "Au"));
    assert!(matches!(dialog.press(copy), Action::Copy(None)));
    assert!(matches!(dialog.press(clear), Action::Stay));
    assert!(!dialog.selection.active);

    draw(&dialog, 144, 43);
    dialog.handle(shift(KeyCode::Right));
    let compact = draw(&dialog, 66, 18);
    assert!(compact.contains("y  Selection"));

    let border = dialog.controls.borrow().area.as_position();
    assert!(matches!(dialog.press(border), Action::Stay));
    assert!(!dialog.selection.active);

    draw(&dialog, 66, 18);
    let back = dialog.controls.borrow().close.as_position();
    assert!(matches!(dialog.press(back), Action::Close));

    draw(&dialog, 144, 43);
    assert!(matches!(dialog.press(Position::new(0, 0)), Action::Close));
}

#[test]
fn cite_scrolling_keeps_the_format_and_switching_back_resets_the_view() {
    let mut paper = paper();
    paper.title = "A long title ".repeat(100);
    let mut dialog = Dialog::new(&paper);
    draw(&dialog, 58, 18);
    let point = dialog.layout.borrow().area.as_position();

    dialog.handle(mouse(MouseEventKind::ScrollDown, point));
    assert_eq!(dialog.start.get(), WHEEL_ROWS);
    dialog.handle(mouse(MouseEventKind::ScrollUp, point));
    assert_eq!(dialog.start.get(), 0);

    dialog.handle(key(KeyCode::PageDown));
    assert_eq!(dialog.start.get(), dialog.page.get());
    dialog.handle(key(KeyCode::PageUp));
    assert_eq!(dialog.start.get(), 0);

    dialog.handle(key(KeyCode::Down));
    assert_eq!(dialog.start.get(), 1);
    assert_eq!(dialog.selected, 0);

    dialog.handle(key(KeyCode::BackTab));
    assert_eq!(dialog.selected, CitationStyle::ALL.len() - 1);
    assert_eq!(dialog.start.get(), 0);
}

#[test]
fn selection_prefix_takes_priority_over_citation_actions() {
    for key in [
        KeyCode::Char('y').into(),
        KeyEvent::new(KeyCode::Esc, KeyModifiers::CONTROL),
    ] {
        let mut workspace = Workspace::default();
        workspace.editor_settings.prefix_key = super::super::keybindings::PrefixKey::record(key);
        workspace.paper_information = Some(
            super::super::paper_information::Dialog::with_availability(&paper(), "PDF available"),
        );
        let mut terminal = Terminal::new(TestBackend::new(144, 43)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let _ = workspace.handle_key(key);
        let _ = workspace.handle_key(KeyCode::Char('v').into());
        assert!(workspace.cite.is_none());
        assert!(
            workspace
                .paper_information
                .as_ref()
                .unwrap()
                .selection
                .active
        );

        workspace.open_citation(&paper());
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let _ = workspace.handle_key(key);
        let _ = workspace.handle_key(KeyCode::Char('v').into());
        assert!(workspace.cite.as_ref().unwrap().selection.active);
    }
}
