use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::CellWidth,
    layout::{Position, Rect},
};
use ratatui_textarea::{CursorMove, DataCursor, TextArea};
use unicode_segmentation::UnicodeSegmentation;

use super::{EditorInputMode, MarkdownEditor, Notes, Preview, vim};
use crate::{
    markdown::{RowLink, SourceLabel, SourceLine},
    workspace::text::byte_at,
};

pub(super) fn glyph_width(glyph: &str) -> u16 {
    if glyph.starts_with(char::is_control) {
        return 0;
    }
    glyph.cell_width()
}

#[derive(Clone, Copy)]
struct Hit {
    first: DataCursor,
    last: DataCursor,
}

pub(super) struct Drag {
    anchor: Hit,
    hits: Hits,
}

#[derive(Clone, Default)]
pub(super) struct Hits {
    area: Rect,
    rows: Vec<Vec<Hit>>,
}

impl Hits {
    pub(super) fn reset(&mut self, area: Rect) {
        self.area = area;
        self.rows.clear();
    }

    pub(super) fn raw(
        &mut self,
        raw: &TextArea<'_>,
        line: usize,
        height: u16,
        links: &[RowLink],
        labels: &[SourceLabel],
        source: &str,
    ) {
        let top = usize::from(raw.scroll_offset().0);
        let mut base = 0;
        let mut previous = 0;
        for row in top..top + usize::from(height) {
            let DataCursor(index, column) = raw.screen_to_data(row, 0);
            for text in &raw.lines()[previous..index] {
                base += text.chars().count() + 1;
            }
            previous = index;

            let text = &raw.lines()[index];
            let end = raw.screen_to_data(row, usize::from(self.area.width) + 1).1;
            let slice = &text[byte_at(text, column)..byte_at(text, end)];
            let mut cells = Vec::new();
            let mut position = base + column;
            let tab = usize::from(raw.tab_length()).max(1);
            for glyph in slice.graphemes(true) {
                let width = if glyph == "\t" {
                    tab - cells.len() % tab
                } else {
                    usize::from(glyph_width(glyph))
                };
                let offset = source_column(position, links, labels, source);
                let cursor = DataCursor(line, offset);
                cells.extend(std::iter::repeat_n(
                    Hit {
                        first: cursor,
                        last: cursor,
                    },
                    width,
                ));
                position += glyph.chars().count();
            }
            self.rows.push(cells);
        }
    }

    pub(super) fn rendered(
        &mut self,
        line: usize,
        rendered: &SourceLine,
        skip: usize,
        height: u16,
    ) {
        for row in rendered.columns.iter().skip(skip).take(usize::from(height)) {
            self.rows.push(
                row.iter()
                    .map(|columns| Hit {
                        first: DataCursor(line, columns.start),
                        last: DataCursor(line, columns.end.saturating_sub(1).max(columns.start)),
                    })
                    .collect(),
            );
        }
    }

    fn at(&self, point: Position, dragging: bool) -> Option<Hit> {
        if !self.area.contains(point) {
            return None;
        }
        let row = self.rows.get(usize::from(point.y - self.area.y))?;
        let column = usize::from(point.x - self.area.x);
        row.get(column)
            .or_else(|| if dragging { row.last() } else { None })
            .copied()
    }
}

// The active line can replace full citation destinations with short labels.
fn source_column(
    position: usize,
    links: &[RowLink],
    labels: &[SourceLabel],
    source: &str,
) -> usize {
    for (link, label) in links.iter().zip(labels).rev() {
        if position >= link.columns.end {
            return source[..label.bytes.end].chars().count() + position - link.columns.end;
        }
        if link.columns.contains(&position) {
            return source[..label.bytes.start].chars().count();
        }
    }
    position
}

pub(in crate::workspace) fn copy_key(key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('c' | 'C') => {
            matches!(key.modifiers, KeyModifiers::CONTROL | KeyModifiers::SUPER)
                || key.modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT)
        }
        KeyCode::Insert => key.modifiers == KeyModifiers::CONTROL,
        _ => false,
    }
}

impl Notes {
    fn markdown_mut(&mut self) -> Option<&mut MarkdownEditor> {
        Some(&mut self.draft.as_mut()?.editor.as_mut().ok()?.markdown)
    }

    pub(in crate::workspace) fn body(&mut self) -> Option<Body<'_>> {
        self.markdown_mut().map(Body::Editor)
    }

    pub(in crate::workspace) fn clear_selection(&mut self) {
        if let Some(editor) = self.markdown_mut() {
            editor.clear_selection();
        }
    }
}

pub(in crate::workspace) enum Body<'a> {
    Editor(&'a mut MarkdownEditor),
    Preview(&'a mut Preview),
}

impl Body<'_> {
    pub(in crate::workspace) fn selected_text(&self) -> Option<String> {
        match self {
            Self::Editor(editor) => editor.selected_text(),
            Self::Preview(preview) => preview.selected_text(),
        }
    }

    pub(in crate::workspace) fn copy_key(
        &mut self,
        key: KeyEvent,
        mode: EditorInputMode,
    ) -> Option<String> {
        match self {
            Self::Editor(editor) => editor.copy_key(key),
            Self::Preview(preview) => preview.copy_key(key, mode),
        }
    }

    pub(in crate::workspace) fn mouse(&mut self, mouse: MouseEvent, mode: EditorInputMode) -> bool {
        match self {
            Self::Editor(editor) => editor.select_mouse(mouse, mode),
            Self::Preview(preview) => preview.select_mouse(mouse),
        }
    }

    pub(in crate::workspace) fn clear_selection(&mut self) {
        match self {
            Self::Editor(editor) => editor.clear_selection(),
            Self::Preview(preview) => preview.clear_selection(),
        }
    }
}

impl MarkdownEditor {
    pub(in crate::workspace) fn clear_selection(&mut self) {
        self.drag = None;
        self.widget.get_mut().cancel_selection();
        self.vim.clear_visual();
    }

    pub(in crate::workspace) fn select_mouse(
        &mut self,
        mouse: MouseEvent,
        mode: EditorInputMode,
    ) -> bool {
        let point = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.clear_selection();
                // Moving the caret reveals raw Markdown and can reflow rows above
                // the pointer. Finish this gesture against the layout it began on.
                let hits = &self.hybrid.get_mut().hits;
                self.drag = hits.at(point, false).map(|anchor| Drag {
                    anchor,
                    hits: hits.clone(),
                });
                self.drag.is_some()
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(drag) = &self.drag else {
                    return false;
                };
                if let Some(head) = drag.hits.at(point, true) {
                    let anchor = drag.anchor;
                    if anchor.first <= head.first {
                        self.select_range(anchor.first, head.last, mode);
                    } else {
                        self.select_range(anchor.last, head.first, mode);
                    }
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) => self.drag.take().is_some(),
            _ => false,
        }
    }

    fn select_range(&mut self, anchor: DataCursor, head: DataCursor, mode: EditorInputMode) {
        let widget = self.widget.get_mut();
        if mode == EditorInputMode::Vim {
            self.vim.drag(widget, anchor, head);
            return;
        }

        let mut end = anchor.max(head);
        let line = &widget.lines()[end.0];
        if let Some(glyph) = line[byte_at(line, end.1)..].graphemes(true).next() {
            end.1 += glyph.chars().count();
        }
        let start = anchor.min(head);
        let (anchor, head) = if anchor <= head {
            (start, end)
        } else {
            (end, start)
        };
        let jump = |DataCursor(row, col)| {
            Some(CursorMove::Jump(
                u16::try_from(row).ok()?,
                u16::try_from(col).ok()?,
            ))
        };
        if let (Some(from), Some(to)) = (jump(anchor), jump(head)) {
            widget.cancel_selection();
            widget.move_cursor(from);
            widget.start_selection();
            widget.move_cursor(to);
        }
    }

    pub(in crate::workspace) fn copy_key(&mut self, key: KeyEvent) -> Option<String> {
        if self.vim.visual_yank(key) {
            let text = self.vim.selection_text(self.widget.get_mut())?;
            self.handle_key(key, EditorInputMode::Vim);
            return Some(text);
        }
        if copy_key(key) {
            return self.selected_text();
        }
        None
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let widget = self.widget.borrow();
        if let Some(text) = self.vim.selection_text(&widget) {
            return Some(text);
        }
        let (start, end) = widget.selection_range()?;
        if start == end {
            return None;
        }
        Some(vim::text_in(widget.lines(), &(start.into()..end.into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        theme,
        workspace::EditorInputMode::{Standard, Vim},
    };
    use ratatui::{Terminal, backend::TestBackend};

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn drag(mut body: Body<'_>, mode: EditorInputMode, start: (u16, u16), end: (u16, u16)) {
        let left = MouseButton::Left;
        assert!(body.mouse(mouse(MouseEventKind::Down(left), start.0, start.1), mode));
        assert!(body.mouse(mouse(MouseEventKind::Drag(left), end.0, end.1), mode));
        assert!(body.mouse(mouse(MouseEventKind::Up(left), end.0, end.1), mode));
    }

    fn copy() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
    }

    #[test]
    fn reverse_drag_yanks_graphemes_and_pastes_from_the_visual_register() {
        let mut editor = MarkdownEditor::new("a界e\u{301}👩‍🔬z");
        let mut terminal = Terminal::new(TestBackend::new(24, 4)).unwrap();
        terminal
            .draw(|frame| editor.draw(frame, frame.area(), true, Vim, false))
            .unwrap();
        assert!(!editor.select_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 0, 0), Vim));

        drag(Body::Editor(&mut editor), Vim, (7, 0), (3, 0));
        terminal
            .draw(|frame| editor.draw(frame, frame.area(), true, Vim, false))
            .unwrap();
        assert_eq!(
            terminal.backend().buffer()[(5, 0)].bg,
            theme::TEXT_SELECTION
        );
        assert_eq!(editor.vim.label(), "VISUAL");
        let text = "界e\u{301}👩‍🔬";
        assert_eq!(editor.copy_key(copy()).as_deref(), Some(text));
        assert_eq!(
            editor.copy_key(KeyCode::Char('y').into()).as_deref(),
            Some(text)
        );
        assert_eq!(editor.vim.label(), "NORMAL");
        assert_eq!(editor.source(), format!("a{text}z"));

        assert!(editor.handle_key(KeyCode::Char('P').into(), Vim));
        assert_eq!(editor.source(), format!("a{text}{text}z"));
    }

    #[test]
    fn drag_keeps_the_pressed_row_when_the_heading_above_reflows() {
        let mut editor = MarkdownEditor::new(
            "# Stellar populations\n\nCompare the stellar mass estimates across filters.",
        );
        let mut terminal = Terminal::new(TestBackend::new(22, 7)).unwrap();
        let mut draw = |editor: &MarkdownEditor| {
            terminal
                .draw(|frame| editor.draw(frame, frame.area(), true, Vim, false))
                .unwrap();
        };
        draw(&editor);
        let left = MouseButton::Left;
        let start = editor
            .hybrid
            .borrow()
            .hits
            .rows
            .iter()
            .position(|row| row.first().is_some_and(|hit| hit.first == DataCursor(2, 0)))
            .unwrap() as u16;
        assert!(editor.select_mouse(mouse(MouseEventKind::Down(left), 14, start), Vim));
        for column in 15..=20 {
            assert!(editor.select_mouse(mouse(MouseEventKind::Drag(left), column, start), Vim));
            draw(&editor);
        }
        assert!(editor.select_mouse(mouse(MouseEventKind::Up(left), 20, start), Vim));
        assert_eq!(editor.selected_text().as_deref(), Some("stellar"));
    }

    #[test]
    fn rendered_offsets_survive_tabs_entities_and_hidden_delimiters() {
        for (prefix, start) in [("left\t", 8), ("A &amp; ", 4), ("**bold** ", 5)] {
            for mode in [Standard, Vim] {
                let source = format!("first\n{prefix}right");
                let mut editor = MarkdownEditor::new(&source);
                let mut terminal = Terminal::new(TestBackend::new(32, 5)).unwrap();
                terminal
                    .draw(|frame| editor.draw(frame, frame.area(), true, mode, false))
                    .unwrap();

                let x = if mode == Vim { start + 2 } else { start };
                drag(Body::Editor(&mut editor), mode, (x, 1), (x + 4, 1));
                assert_eq!(
                    editor.selected_text().as_deref(),
                    Some("right"),
                    "{source:?}"
                );
                let y = KeyCode::Char('y').into();
                if mode == Vim {
                    assert_eq!(editor.copy_key(y).as_deref(), Some("right"));
                    assert_eq!(editor.source(), source);
                } else {
                    assert!(editor.handle_key(y, mode));
                    assert_eq!(editor.source(), format!("first\n{prefix}y"));
                }
            }
        }
    }

    #[test]
    fn rendered_endpoints_select_whole_source_tokens_in_both_directions() {
        for (line, start, end, selected, replaced) in [
            ("Value $abc$", 6, 8, "abc", "Value $y$"),
            ("A &amp; B", 0, 2, "A &amp;", "y B"),
            ("A &copy; B", 0, 2, "A &copy;", "y B"),
        ] {
            for mode in [Standard, Vim] {
                for (from, to) in [(start, end), (end, start)] {
                    let source = format!("first\n{line}");
                    let mut editor = MarkdownEditor::new(&source);
                    let mut terminal = Terminal::new(TestBackend::new(32, 5)).unwrap();
                    terminal
                        .draw(|frame| editor.draw(frame, frame.area(), true, mode, false))
                        .unwrap();
                    let gutter = if mode == Vim { 2 } else { 0 };
                    drag(
                        Body::Editor(&mut editor),
                        mode,
                        (from + gutter, 1),
                        (to + gutter, 1),
                    );
                    assert_eq!(editor.selected_text().as_deref(), Some(selected), "{line}");
                    let y = KeyCode::Char('y').into();
                    if mode == Vim {
                        assert_eq!(editor.copy_key(y).as_deref(), Some(selected));
                        assert_eq!(editor.source(), source);
                    } else {
                        assert!(editor.handle_key(y, mode));
                        assert_eq!(editor.source(), format!("first\n{replaced}"));
                    }
                }
            }
        }
    }

    #[test]
    fn standard_drag_preserves_wraps_and_hard_breaks_until_replacement() {
        let mut editor = MarkdownEditor::new("one two three\nfour **five**");
        let mut terminal = Terminal::new(TestBackend::new(9, 6)).unwrap();
        terminal
            .draw(|frame| editor.draw(frame, frame.area(), true, Standard, false))
            .unwrap();
        drag(Body::Editor(&mut editor), Standard, (4, 0), (3, 2));
        assert_eq!(editor.copy_key(copy()).as_deref(), Some("two three\nfour"));
        let y = KeyCode::Char('y').into();
        assert_eq!(editor.copy_key(y), None);
        assert!(editor.handle_key(y, Standard));
        assert_eq!(editor.source(), "one y **five**");
    }

    #[test]
    fn preview_keyboard_selection_preserves_columns_and_reverses_across_rows() {
        let mut preview = Preview::default();
        preview.replace_source("Alpha\nBravo\nCharlie".into());
        let mut terminal = Terminal::new(TestBackend::new(24, 2)).unwrap();
        terminal
            .draw(|frame| preview.draw(frame, frame.area(), true))
            .unwrap();

        let shift = |code| KeyEvent::new(code, KeyModifiers::SHIFT);
        let insert = KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL);
        for (key, expected) in [
            (KeyCode::Right, "A"),
            (KeyCode::Right, "Al"),
            (KeyCode::Down, "Alpha\nBr"),
            (KeyCode::Down, "Alpha\nBravo\nCh"),
            (KeyCode::Up, "Alpha\nBr"),
            (KeyCode::Home, "Alpha\nB"),
            (KeyCode::End, "Alpha\nBravo"),
            (KeyCode::Left, "Alpha\nBrav"),
        ] {
            assert!(preview.selection_key(shift(key)));
            assert_eq!(
                preview.copy_key(insert, Standard).as_deref(),
                Some(expected)
            );
        }

        assert!(!preview.selection_key(shift(KeyCode::Tab)));
        assert!(preview.selection_key(KeyCode::Esc.into()));
        assert_eq!(preview.copy_key(insert, Standard), None);
    }

    #[test]
    fn preview_drag_outside_the_body_keeps_the_last_hit_until_cancelled() {
        let mut preview = Preview::default();
        preview.replace_source("# Heading\n\nBody".into());
        let mut terminal = Terminal::new(TestBackend::new(24, 5)).unwrap();
        let mut draw = |preview: &mut Preview| {
            terminal
                .draw(|frame| preview.draw(frame, frame.area(), true))
                .unwrap();
        };
        draw(&mut preview);

        let left = MouseButton::Left;
        let down = mouse(MouseEventKind::Down(left), 1, 0);
        let inside = mouse(MouseEventKind::Drag(left), 4, 0);
        let outside = mouse(MouseEventKind::Drag(left), 24, 0);
        let mut body = Body::Preview(&mut preview);
        assert!(!body.mouse(inside, Standard));
        assert!(!body.mouse(mouse(MouseEventKind::Moved, 1, 0), Standard));
        assert!(body.mouse(down, Standard));
        assert!(body.mouse(inside, Standard));
        assert!(body.mouse(outside, Standard));
        assert_eq!(body.selected_text().as_deref(), Some("Head"));

        draw(&mut preview);
        preview.clear_selection();
        assert!(!preview.select_mouse(inside));
        assert_eq!(preview.selected_text(), None);
    }

    #[test]
    fn dragging_during_counted_insert_does_not_repeat_typed_text() {
        let mut editor = MarkdownEditor::new("alpha");
        for key in ['3', 'i', 'y'] {
            editor.handle_key(KeyCode::Char(key).into(), Vim);
        }
        let mut terminal = Terminal::new(TestBackend::new(24, 4)).unwrap();
        terminal
            .draw(|frame| editor.draw(frame, frame.area(), true, Vim, false))
            .unwrap();

        drag(Body::Editor(&mut editor), Vim, (3, 0), (16, 0));
        assert_eq!(editor.vim.label(), "VISUAL");
        assert_eq!(
            editor.copy_key(KeyCode::Char('y').into()).as_deref(),
            Some("alpha")
        );
        assert_eq!(editor.source(), "yalpha");

        editor.handle_key(KeyCode::Char('u').into(), Vim);
        assert_eq!(editor.source(), "alpha");
    }

    #[test]
    fn preview_heading_selection_excludes_padding_and_stands_out_in_monochrome() {
        let mut preview = Preview::default();
        preview.replace_source("# Heading".into());
        let mut terminal = Terminal::new(TestBackend::new(24, 4)).unwrap();
        terminal
            .draw(|frame| preview.draw(frame, frame.area(), true))
            .unwrap();

        for _ in 0..3 {
            assert!(preview.selection_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT)));
        }
        terminal
            .draw(|frame| preview.draw(frame, frame.area(), true))
            .unwrap();
        let mut buffer = terminal.backend().buffer().clone();
        theme::apply_monochrome(&mut buffer);
        assert_ne!(buffer[(3, 0)].modifier, buffer[(4, 0)].modifier);
        assert_eq!(preview.copy_key(copy(), Standard).as_deref(), Some("Hea"));
    }

    #[test]
    fn preview_selection_uses_rendered_bytes_across_scroll_and_wraps() {
        let mut preview = Preview::default();
        preview.replace_source("**one** two three four five six seven".into());
        let mut terminal = Terminal::new(TestBackend::new(10, 2)).unwrap();
        terminal
            .draw(|frame| preview.draw(frame, frame.area(), true))
            .unwrap();
        drag(Body::Preview(&mut preview), Standard, (0, 0), (4, 1));
        assert_eq!(
            preview.copy_key(copy(), Standard).as_deref(),
            Some("one two three")
        );
        assert!(preview.selection_key(KeyCode::Esc.into()));
        assert_eq!(preview.copy_key(copy(), Standard), None);

        preview.handle_key(KeyCode::Down.into());
        terminal
            .draw(|frame| preview.draw(frame, frame.area(), true))
            .unwrap();
        assert!(preview.selection_key(KeyEvent::new(KeyCode::End, KeyModifiers::SHIFT)));
        let yank = KeyCode::Char('y').into();
        assert_eq!(preview.copy_key(yank, Standard), None);
        assert_eq!(preview.copy_key(yank, Vim).as_deref(), Some("three"));
        assert!(preview.copy_key(yank, Vim).is_none());
    }
}
