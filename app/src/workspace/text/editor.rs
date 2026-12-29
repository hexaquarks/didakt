use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Frame, layout::Rect, text::Span};
use ratatui_textarea::{CursorMove, DataCursor, TextArea};
use unicode_segmentation::UnicodeSegmentation;

use super::fitted_suffix;
use crate::theme;

// TextArea indexes Unicode scalars. A terminal displays a base character and
// its accents, or a joined emoji, in one indivisible group of cells.
pub(in crate::workspace) fn edit_text(field: &mut TextArea<'_>, key: KeyEvent) -> bool {
    let code = match (key.modifiers - KeyModifiers::SHIFT, key.code) {
        (KeyModifiers::NONE, code) => code,
        (KeyModifiers::CONTROL, KeyCode::Char('b')) => KeyCode::Left,
        (KeyModifiers::CONTROL, KeyCode::Char('f')) => KeyCode::Right,
        (KeyModifiers::CONTROL, KeyCode::Char('h')) => KeyCode::Backspace,
        (KeyModifiers::CONTROL, KeyCode::Char('d')) => KeyCode::Delete,
        _ => return field.input(key),
    };

    let backward = match code {
        KeyCode::Left | KeyCode::Backspace => true,
        KeyCode::Right | KeyCode::Delete => false,
        _ => return field.input(key),
    };

    let deleting = matches!(code, KeyCode::Backspace | KeyCode::Delete);
    // Reversing a Shift selection leaves its anchor active even when empty.
    if deleting
        && field
            .selection_range()
            .is_some_and(|(start, end)| start != end)
    {
        return field.input(key);
    }

    let DataCursor(row, column) = field.cursor();
    let target = if backward {
        column.checked_sub(1)
    } else {
        Some(column)
    };

    let line = &field.lines()[row];
    let Some((start, end)) = target.and_then(|index| compound_glyph(line, index)) else {
        return field.input(key);
    };

    let Ok(row) = u16::try_from(row) else {
        return field.input(key);
    };

    if deleting {
        field.move_cursor(CursorMove::Jump(row, start));
        field.start_selection();
        field.move_cursor(CursorMove::Jump(row, end));
        return field.delete_char();
    }

    if !key.modifiers.contains(KeyModifiers::SHIFT) {
        field.cancel_selection();
    } else if !field.is_selecting() {
        field.start_selection();
    }

    let destination = if backward { start } else { end };
    field.move_cursor(CursorMove::Jump(row, destination));
    false
}

// Vertical movement uses the editor's scalar columns. Finish the glyph when
// the destination falls between its base and an accent or joined component.
pub(in crate::workspace) fn align_caret(field: &mut TextArea<'_>) {
    let DataCursor(row, column) = field.cursor();
    if let Some((start, end)) = compound_glyph(&field.lines()[row], column)
        && column > usize::from(start)
        && let Ok(row) = u16::try_from(row)
    {
        field.move_cursor(CursorMove::Jump(row, end));
    }
}

fn compound_glyph(line: &str, index: usize) -> Option<(u16, u16)> {
    if line.is_ascii() {
        return None;
    }

    let mut start = 0;
    for glyph in line.graphemes(true) {
        let end = start + glyph.chars().count();
        if index < end {
            if end == start + 1 {
                return None;
            }
            return Some((start.try_into().ok()?, end.try_into().ok()?));
        }
        start = end;
    }
    None
}

pub(in crate::workspace) fn draw_single_line(
    frame: &mut Frame,
    area: Rect,
    field: &TextArea<'_>,
) -> usize {
    if area.is_empty() {
        return 0;
    }

    if field.is_empty() {
        frame.render_widget(field, area);
        return 0;
    }

    // Keep the caret span on a full grapheme. Recompute the visible prefix
    // from the current width so resizing never retains an old scroll offset.
    let line = &field.lines()[0];
    let caret = field.cursor().1;
    let (before, after) = line.split_at(byte_at(line, caret));
    let glyph = after.graphemes(true).next().unwrap_or(" ");
    let remaining = usize::from(area.width).saturating_sub(Span::raw(glyph).width());
    let prefix = fitted_suffix(before, remaining);
    let hidden = &before[..before.len() - prefix.len()];
    let first = DataCursor(0, hidden.chars().count());
    draw_caret_row(frame, area, field, first, &line[hidden.len()..]);

    Span::raw(hidden).width()
}

pub(in crate::workspace) fn byte_at(line: &str, column: usize) -> usize {
    line.char_indices()
        .nth(column)
        .map_or(line.len(), |(index, _)| index)
}

// TextArea normally splits the cursor span after one scalar, which can detach
// an accent or draw the rest of an emoji twice. Keep the entire glyph styled.
pub(in crate::workspace) fn draw_caret_row(
    frame: &mut Frame,
    area: Rect,
    field: &TextArea<'_>,
    first: DataCursor,
    text: &str,
) -> Option<u16> {
    let base = field.style().patch(field.cursor_line_style());
    let selection = field.selection_range();
    let mut caret = None;
    let mut x = area.x;
    let mut column = first.1;
    let mut glyphs = text.graphemes(true);

    while x < area.right() {
        let at_cursor = field.cursor() == (first.0, column);
        let glyph = match glyphs.next() {
            Some(glyph) => glyph,
            None if at_cursor => " ",
            None => break,
        };

        let mut style = base;
        if selection.is_some_and(|(start, end)| (start..end).contains(&(first.0, column))) {
            style = style.patch(theme::field_selection());
        }

        if at_cursor {
            caret = Some(x);
            style = style.patch(field.cursor_style());
        }

        let remaining = usize::from(area.right() - x);
        let buffer = frame.buffer_mut();
        if glyph == "\t" {
            let tab = usize::from(field.tab_length().max(1));
            let padding = tab - usize::from(x - area.x) % tab;
            x = buffer
                .set_stringn(x, area.y, " ".repeat(padding), remaining, style)
                .0;
        } else {
            let next = buffer.set_stringn(x, area.y, glyph, remaining, style).0;
            if next == x && Span::raw(glyph).width() > remaining {
                if at_cursor {
                    buffer[(x, area.y)].set_char(' ').set_style(style);
                }
                break;
            }
            x = next;
        }

        column += glyph.chars().count();
    }

    caret
}

pub(in crate::workspace) fn place_caret(field: &mut TextArea<'_>, column: usize) {
    let mut cells = 0;
    let mut characters = 0;
    for glyph in field.lines()[0].graphemes(true) {
        cells += Span::raw(glyph).width();
        if cells > column {
            break;
        }
        characters += glyph.chars().count();
    }

    if let Ok(index) = u16::try_from(characters) {
        field.cancel_selection();
        field.move_cursor(CursorMove::Jump(0, index));
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    #[test]
    fn joined_glyphs_are_selected_and_removed_in_one_edit() {
        let text = "Café 👩‍🔬 e\u{301}";
        let mut field = TextArea::from([text]);
        field.move_cursor(CursorMove::End);
        field.set_yank_text("keep");

        let left = KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT);
        assert!(!edit_text(&mut field, left));
        assert_eq!(field.selection_range(), Some(((0, 9), (0, 11))));

        let backspace = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);
        assert!(edit_text(&mut field, backspace));
        assert_eq!(field.lines(), &["Café 👩‍🔬 "]);
        assert!(field.undo());
        assert_eq!(field.lines(), &[text]);
        assert_eq!(field.yank_text(), "keep");

        field.move_cursor(CursorMove::End);
        assert!(edit_text(&mut field, backspace));
        assert_eq!(field.lines(), &["Café 👩‍🔬 "]);
        assert_eq!(field.yank_text(), "keep");
        assert!(field.undo());
        assert_eq!(field.lines(), &[text]);
    }

    #[test]
    fn deleting_after_reversing_a_selection_removes_the_whole_glyph() {
        for (initial, toward, back, delete) in [
            (
                CursorMove::End,
                KeyCode::Left,
                KeyCode::Right,
                KeyCode::Backspace,
            ),
            (
                CursorMove::Jump(0, 1),
                KeyCode::Right,
                KeyCode::Left,
                KeyCode::Delete,
            ),
        ] {
            let mut field = TextArea::from(["A👩‍🔬"]);
            field.move_cursor(initial);
            edit_text(&mut field, KeyEvent::new(toward, KeyModifiers::SHIFT));
            edit_text(&mut field, KeyEvent::new(back, KeyModifiers::SHIFT));

            assert!(edit_text(&mut field, KeyEvent::from(delete)));
            assert_eq!(field.lines(), &["A"]);
            assert!(field.undo());
            assert_eq!(field.lines(), &["A👩‍🔬"]);
        }
    }

    #[test]
    fn joined_glyphs_follow_the_existing_editor_control_keys() {
        let mut field = TextArea::from(["ab👩‍🔬"]);
        field.move_cursor(CursorMove::End);
        let control = |ch| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
        assert!(!edit_text(&mut field, control('b')));
        assert_eq!(field.cursor(), (0, 2));
        assert!(!edit_text(&mut field, control('f')));
        assert_eq!(field.cursor(), (0, 5));

        assert!(!edit_text(&mut field, control('b')));
        assert!(edit_text(&mut field, control('d')));
        assert_eq!(field.lines(), &["ab"]);
    }

    #[test]
    fn selection_stands_out_on_picker_and_reader_field_backgrounds() {
        for background in [theme::SELECTION, theme::HOVER_ROW] {
            let mut field = TextArea::from(["fox"]);
            field.set_style(theme::text().bg(background));
            field.set_cursor_line_style(ratatui::style::Style::default());
            field.start_selection();
            field.move_cursor(CursorMove::Forward);

            let mut terminal = Terminal::new(TestBackend::new(6, 1)).unwrap();
            terminal
                .draw(|frame| {
                    draw_single_line(frame, frame.area(), &field);
                })
                .unwrap();

            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(0, 0)].bg, theme::TEXT_SELECTION);
            assert!(
                buffer[(0, 0)]
                    .modifier
                    .contains(ratatui::style::Modifier::UNDERLINED)
            );
            assert_eq!(buffer[(2, 0)].bg, background);
        }
    }

    #[test]
    fn a_one_cell_field_keeps_a_visible_caret_before_a_wide_glyph() {
        let mut field = TextArea::from(["漢字"]);
        field.set_cursor_style(theme::text().bg(theme::FOCUS));
        let mut terminal = Terminal::new(TestBackend::new(2, 1)).unwrap();
        terminal
            .draw(|frame| {
                draw_single_line(frame, Rect::new(0, 0, 1, 1), &field);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 0)].bg, theme::FOCUS);
        assert_eq!(buffer[(1, 0)].symbol(), " ");
    }

    #[test]
    fn clipped_wide_glyphs_do_not_let_following_text_jump_into_view() {
        let field = TextArea::from(["A漢Z"]);
        let mut terminal = Terminal::new(TestBackend::new(3, 1)).unwrap();
        terminal
            .draw(|frame| {
                draw_single_line(frame, Rect::new(0, 0, 2, 1), &field);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 0)].symbol(), "A");
        assert_eq!(buffer[(1, 0)].symbol(), " ");
        assert_eq!(buffer[(2, 0)].symbol(), " ");
    }
}
