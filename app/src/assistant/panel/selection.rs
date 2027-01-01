//! Selection is limited to graphemes in the last painted chat viewport.
//! Byte ranges refer to displayed text, never raw Markdown or expanded pastes.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Position, Rect},
    text::Line,
};
use unicode_segmentation::UnicodeSegmentation;

use super::Assistant;
use crate::{markdown::Continuation, theme};

// Match the PDF reader's interval between consecutive clicks.
const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(450);

#[derive(Clone, Copy)]
enum ClickUnit {
    Word,
    Paragraph,
}

struct LastClick {
    index: usize,
    time: Instant,
    next: ClickUnit,
}

#[derive(Default)]
pub(super) struct VisibleText {
    text: String,
    cells: Vec<Glyph>,
}

#[derive(PartialEq)]
struct Glyph {
    area: Rect,
    bytes: Range<usize>,
    row_end: u16,
}

impl VisibleText {
    pub(super) fn transcript_row(
        &mut self,
        area: Rect,
        line: &Line<'_>,
        wrap: Option<&Continuation>,
    ) {
        let Some((marker, spans)) = line.spans.split_first() else {
            return;
        };

        if marker.width() == 0 {
            return;
        }

        let body: String = spans.iter().map(|span| span.content.as_ref()).collect();
        let indent = wrap.map_or(0, |wrap| wrap.indent);
        let gap = wrap.map_or("\n", |wrap| &wrap.gap);
        let mut content = area;
        content.x += marker.width().min(area.width as usize) as u16;
        content.width = area.right() - content.x;

        self.row(content, body.trim_end(), indent, gap);
    }

    pub(super) fn row(&mut self, area: Rect, text: &str, indent: usize, gap: &str) {
        let mut x = area.x;
        if !self.cells.is_empty() {
            self.text.push_str(gap);
        }

        for grapheme in text.graphemes(true) {
            let width = grapheme.cell_width();
            if width == 0 {
                continue;
            }
            if width > area.right() - x {
                break;
            }

            let cell = Rect::new(x, area.y, width, 1);
            x += width;
            if usize::from(cell.x - area.x) < indent {
                continue;
            }

            let start = self.text.len();
            self.text.push_str(grapheme);
            self.cells.push(Glyph {
                area: cell,
                row_end: area.right(),
                bytes: start..self.text.len(),
            });
        }
    }

    // Notices use Ratatui's word wrapping. Match each painted row against
    // the notice to recover spaces without including the leading status icon.
    pub(super) fn notice(&mut self, frame: &mut Frame, area: Rect, text: &str, marker_width: u16) {
        let mut remaining = text;
        for mut row in area.rows() {
            if row.y == area.y {
                let skip = marker_width.min(row.width);
                row.x += skip;
                row.width -= skip;
            }

            let mut painted = String::new();
            let mut x = row.x;
            while x < row.right() {
                let symbol = frame.buffer_mut()[(x, row.y)].symbol();
                painted.push_str(symbol);
                x += symbol.cell_width().max(1);
            }

            let body = painted.trim_end();
            let Some(start) = remaining.find(body) else {
                break;
            };
            let gap = if row.y == area.y {
                "\n"
            } else {
                &remaining[..start]
            };
            if !gap.trim().is_empty() {
                break;
            }
            self.row(row, body, 0, gap);
            remaining = &remaining[start + body.len()..];
        }
    }

    fn selected_text(&self, selection: Selection) -> Option<&str> {
        let cells = self.cells.get(selection.range())?;
        let bytes = cells.first()?.bytes.start..cells.last()?.bytes.end;
        self.text.get(bytes)
    }

    fn click_selection(&self, index: usize, unit: ClickUnit) -> Option<Selection> {
        let offset = self.cells.get(index)?.bytes.start;

        // Soft wraps were joined during painting. Real newlines separate
        // paragraphs, including the boundaries between prompts and replies.
        let bytes = match unit {
            ClickUnit::Word => self
                .text
                .split_word_bound_indices()
                .find_map(|(start, word)| {
                    let range = start..start + word.len();
                    range.contains(&offset).then_some(range)
                })?,
            ClickUnit::Paragraph => {
                let start = self.text[..offset]
                    .rfind('\n')
                    .map_or(0, |newline| newline + 1);
                let rest = &self.text[offset..];
                let end = offset + rest.find('\n').unwrap_or(rest.len());
                start..end
            }
        };

        let anchor = self
            .cells
            .iter()
            .position(|cell| cell.bytes.end > bytes.start)?;
        let head = self
            .cells
            .iter()
            .rposition(|cell| cell.bytes.start < bytes.end)?;

        Some(Selection {
            anchor,
            head,
            mode: Mode::Complete {
                copy_requested: false,
            },
        })
    }

    fn hit(&self, point: Position) -> Option<usize> {
        self.cells
            .iter()
            .position(|glyph| glyph.area.contains(point))
    }

    // Releasing past the last letter is common. Keep the endpoint inside
    // this row's text area so the draft track and adjacent panes stay inert.
    fn endpoint(&self, point: Position) -> Option<usize> {
        self.cells.iter().rposition(|glyph| {
            glyph.area.y == point.y && (glyph.area.x..glyph.row_end).contains(&point.x)
        })
    }

    fn step(&self, index: usize, code: KeyCode) -> usize {
        let current = self.cells[index].area;
        let target = match code {
            KeyCode::Left => return index.saturating_sub(1),
            KeyCode::Right => return (index + 1).min(self.cells.len() - 1),
            KeyCode::Up => self
                .cells
                .iter()
                .rev()
                .find(|glyph| glyph.area.y < current.y),
            KeyCode::Down => self.cells.iter().find(|glyph| glyph.area.y > current.y),
            KeyCode::Home | KeyCode::End => Some(&self.cells[index]),
            _ => return index,
        };
        let Some(target) = target else {
            return index;
        };

        let x = match code {
            KeyCode::Home => 0,
            KeyCode::End => u16::MAX,
            _ => current.x,
        };
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, glyph)| glyph.area.y == target.area.y)
            .min_by_key(|(_, glyph)| glyph.area.x.abs_diff(x))
            .map_or(index, |(index, _)| index)
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Pressed,
    Dragging,
    Keyboard,
    Complete { copy_requested: bool },
}

#[derive(Clone, Copy)]
struct Selection {
    anchor: usize,
    head: usize,
    mode: Mode,
}

impl Selection {
    fn range(self) -> std::ops::RangeInclusive<usize> {
        self.anchor.min(self.head)..=self.anchor.max(self.head)
    }
}

#[derive(Default)]
pub(in crate::assistant) struct ChatSelection {
    visible: VisibleText,
    active: Option<Selection>,
    interrupted: bool,
    last_click: Option<LastClick>,
}

impl ChatSelection {
    pub(super) fn selecting(&self) -> bool {
        self.active
            .is_some_and(|selection| matches!(selection.mode, Mode::Keyboard | Mode::Dragging))
    }

    pub(super) fn update(&mut self, frame: &mut Frame, visible: VisibleText) {
        // Appending streamed words is safe. If the selected cells moved or
        // changed, cancel instead of copying whatever replaced them.
        let previous = std::mem::replace(&mut self.visible, visible);
        if let Some(click) = &self.last_click
            && (previous.cells.get(click.index) != self.visible.cells.get(click.index)
                || !self.visible.text.starts_with(&previous.text))
        {
            self.last_click = None;
        }

        let Some(selection) = self.active else {
            return;
        };
        let range = selection.range();
        if previous.cells.get(range.clone()) != self.visible.cells.get(range.clone())
            || previous.selected_text(selection) != self.visible.selected_text(selection)
        {
            // A resize can precede the user's confirmation key. Never turn
            // that key into a draft submission or a destructive clear.
            self.interrupted = matches!(selection.mode, Mode::Keyboard | Mode::Complete { .. });
            self.active = None;
            return;
        }

        if !matches!(selection.mode, Mode::Pressed) {
            let style = theme::text_selection();
            for glyph in &self.visible.cells[range] {
                frame.buffer_mut().set_style(glyph.area, style);
            }
        }
    }

    fn release_click(&mut self, index: usize, auto_copy: bool) -> SelectionAction {
        let previous = self
            .last_click
            .take()
            .filter(|click| click.index == index && click.time.elapsed() <= MULTI_CLICK_INTERVAL);
        let unit = previous.map(|click| click.next);
        let next = match unit {
            None => Some(ClickUnit::Word),
            Some(ClickUnit::Word) => Some(ClickUnit::Paragraph),
            Some(ClickUnit::Paragraph) => None,
        };
        self.last_click = next.map(|next| LastClick {
            index,
            time: Instant::now(),
            next,
        });

        let Some(unit) = unit else {
            return SelectionAction::Pass;
        };

        self.active = self.visible.click_selection(index, unit);
        self.finish(auto_copy)
    }

    fn finish(&mut self, copy_requested: bool) -> SelectionAction {
        let Some(selection) = self.active.take() else {
            return SelectionAction::Pass;
        };

        let Some(text) = self.visible.selected_text(selection) else {
            return SelectionAction::Handled;
        };
        if text.trim().is_empty() {
            return SelectionAction::Handled;
        }

        self.active = Some(Selection {
            mode: Mode::Complete { copy_requested },
            ..selection
        });
        if copy_requested {
            SelectionAction::Copy(text.to_owned())
        } else {
            SelectionAction::Handled
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SelectionAction {
    Pass,
    Handled,
    Copy(String),
}

impl Assistant {
    pub(crate) fn chat_selection_requested_copy(&self) -> bool {
        self.selection.borrow().active.is_some_and(|selection| {
            matches!(
                selection.mode,
                Mode::Complete {
                    copy_requested: true
                }
            )
        })
    }

    pub(crate) fn clear_chat_selection(&mut self) {
        let state = self.selection.get_mut();
        state.active = None;
        state.interrupted = false;
        state.last_click = None;
    }

    pub(crate) fn begin_chat_click(&mut self, point: Position) {
        let state = self.selection.get_mut();
        state.active = None;
        state.interrupted = false;

        if let Some(click) = &state.last_click
            && state.visible.hit(point) != Some(click.index)
        {
            state.last_click = None;
        }
    }

    pub(crate) fn press_chat_text(&mut self, point: Position) {
        let state = self.selection.get_mut();
        state.active = state.visible.hit(point).map(|index| Selection {
            anchor: index,
            head: index,
            mode: Mode::Pressed,
        });
    }

    pub(crate) fn pressed_chat_text(&self) -> Option<Position> {
        let state = self.selection.borrow();
        let selection = state.active?;
        if !matches!(selection.mode, Mode::Pressed) {
            return None;
        }

        Some(state.visible.cells[selection.anchor].area.as_position())
    }

    pub(crate) fn drag_chat_text(
        &mut self,
        kind: MouseEventKind,
        point: Position,
        auto_copy: bool,
    ) -> SelectionAction {
        let state = self.selection.get_mut();
        let Some(selection) = state.active.as_mut() else {
            return SelectionAction::Pass;
        };
        if !matches!(selection.mode, Mode::Pressed | Mode::Dragging) {
            return SelectionAction::Pass;
        }

        match kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                // A terminal may report a drag within a single cell. Even
                // then the next click must be free to activate a citation.
                state.last_click = None;
                selection.mode = Mode::Dragging;
                if let Some(index) = state.visible.endpoint(point) {
                    selection.head = index;
                }
                SelectionAction::Handled
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if matches!(selection.mode, Mode::Pressed) {
                    let anchor = selection.anchor;
                    state.active = None;
                    if state.visible.hit(point) == Some(anchor) {
                        return state.release_click(anchor, auto_copy);
                    }

                    state.last_click = None;
                    return SelectionAction::Pass;
                }

                // A reply can grow into the empty cells under a stationary pointer.
                // Only a held drag may extend the highlighted range.
                if selection.head != selection.anchor
                    && state
                        .visible
                        .endpoint(point)
                        .is_some_and(|index| index != selection.anchor)
                {
                    return state.finish(auto_copy);
                }

                state.active = None;
                SelectionAction::Handled
            }
            _ => SelectionAction::Pass,
        }
    }

    pub(crate) fn start_chat_selection(&mut self) {
        self.clear_citation_focus();
        let state = self.selection.get_mut();
        state.interrupted = false;
        if !state.visible.cells.is_empty() {
            state.active = Some(Selection {
                anchor: 0,
                head: 0,
                mode: Mode::Keyboard,
            });
        }
    }

    pub(crate) fn selecting_text(&self) -> bool {
        self.selection.borrow().selecting()
    }

    pub(crate) fn chat_selection_key(&mut self, key: KeyEvent) -> SelectionAction {
        let state = self.selection.get_mut();
        state.last_click = None;

        if state.interrupted {
            match (key.code, key.modifiers) {
                (
                    KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::Home
                    | KeyCode::End,
                    KeyModifiers::NONE | KeyModifiers::SHIFT,
                ) => return SelectionAction::Handled,
                (KeyCode::Enter | KeyCode::Esc, KeyModifiers::NONE)
                | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                    state.interrupted = false;
                    return SelectionAction::Handled;
                }
                _ => state.interrupted = false,
            }
        }

        let Some(selection) = state.active.as_mut() else {
            return SelectionAction::Pass;
        };

        if matches!(selection.mode, Mode::Pressed) {
            state.active = None;
            return SelectionAction::Pass;
        }

        match (key.code, key.modifiers) {
            (KeyCode::Esc, KeyModifiers::NONE) => state.active = None,
            (KeyCode::Enter, KeyModifiers::NONE) | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                if matches!(selection.mode, Mode::Keyboard | Mode::Complete { .. }) {
                    return state.finish(true);
                }
                state.active = None;
            }
            (
                code @ (KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Home
                | KeyCode::End),
                KeyModifiers::NONE | KeyModifiers::SHIFT,
            ) if matches!(selection.mode, Mode::Keyboard) => {
                selection.head = state.visible.step(selection.head, code);
                if key.modifiers.is_empty() {
                    selection.anchor = selection.head;
                }
            }
            _ => {
                state.active = None;
                return SelectionAction::Pass;
            }
        }

        SelectionAction::Handled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::{
        citations::Citations,
        panel::{Conversation, DraftRows, draw_transcript},
    };
    use ratatui::{Terminal, backend::TestBackend};

    const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
    const RELEASE: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

    fn paint(assistant: &Assistant, width: u16, answer: &str) -> TestBackend {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal
            .draw(|frame| {
                let visible = draw_transcript(
                    frame,
                    frame.area(),
                    &Conversation::default(),
                    &[],
                    Some(("What did they count?", Some(answer))),
                    false,
                    &mut Citations::default(),
                );
                assistant.selection.borrow_mut().update(frame, visible);
            })
            .unwrap();
        terminal.backend().clone()
    }

    fn endpoints(assistant: &Assistant) -> (Position, Position) {
        let state = assistant.selection.borrow();
        let cells = &state.visible.cells;
        (
            cells.first().unwrap().area.as_position(),
            cells.last().unwrap().area.as_position(),
        )
    }

    fn click(assistant: &mut Assistant, point: Position) -> SelectionAction {
        assistant.begin_chat_click(point);
        assistant.press_chat_text(point);
        assistant.drag_chat_text(RELEASE, point, true)
    }

    #[test]
    fn repeated_clicks_select_a_word_then_the_wrapped_reply_paragraph() {
        let mut assistant = Assistant::default();
        let answer = "They counted **photons**.\n\nAnother paragraph.";
        paint(&assistant, 17, answer);
        let point = {
            let state = assistant.selection.borrow();
            let offset = state.visible.text.find("photons").unwrap();
            let glyph = state
                .visible
                .cells
                .iter()
                .find(|cell| cell.bytes.start == offset)
                .unwrap();
            glyph.area.as_position()
        };

        assert_eq!(click(&mut assistant, point), SelectionAction::Pass);
        assert_eq!(
            click(&mut assistant, point),
            SelectionAction::Copy("photons".into())
        );

        let screen = paint(&assistant, 17, answer);
        assert_eq!(screen.buffer()[point].bg, theme::TEXT_SELECTION);
        assert_ne!(
            screen.buffer()[Position::new(point.x + "photons".len() as u16, point.y)].bg,
            theme::TEXT_SELECTION
        );

        assert_eq!(
            click(&mut assistant, point),
            SelectionAction::Copy("They counted photons.".into())
        );
        assert_eq!(click(&mut assistant, point), SelectionAction::Pass);
    }

    #[test]
    fn draft_clicks_preserve_combining_marks_and_stop_at_a_real_newline() {
        let mut assistant = Assistant::default();
        let draft = DraftRows::new("界 e\u{301}abc\nnext", 0, 4);
        let visible = &mut assistant.selection.get_mut().visible;
        draft.map_selection(visible, Rect::new(0, 0, 7, 4), 0, 4);
        let point = visible.cells[2].area.as_position();

        assert_eq!(click(&mut assistant, point), SelectionAction::Pass);
        assert_eq!(
            click(&mut assistant, point),
            SelectionAction::Copy("e\u{301}abc".into())
        );
        assert_eq!(
            click(&mut assistant, point),
            SelectionAction::Copy("界 e\u{301}abc".into())
        );
    }

    #[test]
    fn only_consecutive_clicks_on_the_same_glyph_count() {
        let mut assistant = Assistant::default();
        paint(&assistant, 40, "One");
        let (start, end) = endpoints(&assistant);
        assert_eq!(click(&mut assistant, start), SelectionAction::Pass);
        assert_eq!(click(&mut assistant, end), SelectionAction::Pass);

        let last = assistant.selection.get_mut().last_click.as_mut().unwrap();
        last.time -= MULTI_CLICK_INTERVAL;
        assert_eq!(click(&mut assistant, end), SelectionAction::Pass);

        paint(&assistant, 40, "Two");
        assert_eq!(click(&mut assistant, end), SelectionAction::Pass);
        paint(&assistant, 40, "Two more");
        assert_eq!(
            click(&mut assistant, end),
            SelectionAction::Copy("Two".into())
        );
    }

    #[test]
    fn mixed_chat_selection_preserves_ink_and_emphasis_across_wraps() {
        let mut assistant = Assistant::default();
        let answer = "They counted **photons** with `sensor`. See [source](https://example.test).";
        let original = paint(&assistant, 22, answer);
        let (start, end) = endpoints(&assistant);

        for (anchor, head) in [(start, end), (end, start)] {
            assistant.press_chat_text(anchor);
            assistant.drag_chat_text(DRAG, head, false);
            let during = paint(&assistant, 22, answer);
            assistant.drag_chat_text(RELEASE, head, false);

            let selected = paint(&assistant, 22, answer);
            assert_eq!(during.buffer(), selected.buffer());
            for glyph in &assistant.selection.borrow().visible.cells {
                let at = glyph.area.as_position();
                let plain = &original.buffer()[at];
                let marked = &selected.buffer()[at];
                assert_eq!(marked.symbol(), plain.symbol());
                assert_eq!(marked.fg, plain.fg, "lost ink at {at:?}");
                assert_eq!(marked.modifier, plain.modifier);
                assert_ne!(marked.bg, plain.bg);
            }

            assistant.clear_chat_selection();
            assert_eq!(paint(&assistant, 22, answer).buffer(), original.buffer());
        }
    }

    #[test]
    fn reverse_drag_uses_visible_markdown_and_only_logical_breaks() {
        let mut assistant = Assistant::default();
        let answer = "They counted **photons**.\n\n```rust\nlet n = 42;\n  n + 1\n```";
        paint(&assistant, 17, answer);
        let (start, end) = endpoints(&assistant);

        assistant.press_chat_text(end);
        assert_eq!(
            assistant.drag_chat_text(DRAG, start, true),
            SelectionAction::Handled
        );
        let screen = paint(&assistant, 17, answer);
        assert_eq!(screen.buffer()[start].bg, theme::TEXT_SELECTION);
        assert_eq!(screen.buffer()[end].bg, theme::TEXT_SELECTION);

        let expected =
            "What did they count?\nThey counted photons.\n\n```rust\nlet n = 42;\n  n + 1\n```";
        assert_eq!(
            assistant.drag_chat_text(RELEASE, start, true),
            SelectionAction::Copy(expected.into())
        );
        assert_eq!(
            assistant.drag_chat_text(RELEASE, start, true),
            SelectionAction::Pass
        );
    }

    #[test]
    fn selecting_wrapped_math_prices_and_links_keeps_visible_text_and_hard_breaks() {
        let mut assistant = Assistant::default();
        let source = concat!(
            r"**Compare** $\frac{x_i}{\sigma^2}$ and $5–$10.",
            "\n\n",
            r"[Data](https://example.org/a_b) and `$x_1$`.",
        );
        let expected = concat!(
            "What did they count?\nCompare xᵢ/σ² and $5–$10.\n\n",
            "Data (https://example.org/a_b) and $x_1$.",
        );

        for width in [22, 44, 84] {
            paint(&assistant, width, source);
            let (start, end) = endpoints(&assistant);
            assistant.press_chat_text(end);
            assistant.drag_chat_text(DRAG, start, true);
            let copied = assistant.drag_chat_text(RELEASE, start, true);
            assert_eq!(copied, SelectionAction::Copy(expected.to_owned()));
        }
    }

    #[test]
    fn manual_copy_keeps_the_mouse_range_without_reporting_an_automatic_write() {
        for key in [
            KeyEvent::from(KeyCode::Enter),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut assistant = Assistant::default();
            paint(&assistant, 40, "Photons");
            let (start, end) = endpoints(&assistant);

            assistant.press_chat_text(start);
            assistant.drag_chat_text(DRAG, end, false);
            assert_eq!(
                assistant.drag_chat_text(RELEASE, end, false),
                SelectionAction::Handled
            );
            assert!(!assistant.chat_selection_requested_copy());

            assert_eq!(
                assistant.chat_selection_key(key),
                SelectionAction::Copy("What did they count?\nPhotons".into())
            );
            assert!(assistant.chat_selection_requested_copy());
        }
    }

    #[test]
    fn clicks_gutters_and_releases_outside_the_chat_never_copy() {
        let mut assistant = Assistant::default();
        paint(&assistant, 30, "An answer");
        let (start, end) = endpoints(&assistant);
        let gutter = Position::new(0, start.y);

        assistant.press_chat_text(start);
        assert_eq!(
            assistant.drag_chat_text(RELEASE, start, true),
            SelectionAction::Pass
        );

        assistant.press_chat_text(gutter);
        assert_eq!(
            assistant.drag_chat_text(DRAG, end, true),
            SelectionAction::Pass
        );
        assert_eq!(
            assistant.drag_chat_text(RELEASE, end, true),
            SelectionAction::Pass
        );

        assistant.press_chat_text(start);
        assistant.drag_chat_text(DRAG, end, true);
        assert_eq!(
            assistant.drag_chat_text(RELEASE, Position::new(31, end.y), true),
            SelectionAction::Handled
        );
    }

    #[test]
    fn streaming_can_append_but_reflow_cancels_stale_ranges() {
        let mut assistant = Assistant::default();
        paint(&assistant, 40, "One");
        let (start, end) = endpoints(&assistant);
        assistant.press_chat_text(start);
        assistant.drag_chat_text(DRAG, end, true);
        paint(&assistant, 40, "One more word");
        let expected = "What did they count?\nOne";
        assert_eq!(
            assistant.drag_chat_text(RELEASE, end, true),
            SelectionAction::Copy(expected.into())
        );

        assistant.press_chat_text(start);
        assistant.drag_chat_text(DRAG, end, true);
        paint(&assistant, 12, "One more word");
        assert_eq!(
            assistant.drag_chat_text(RELEASE, end, true),
            SelectionAction::Pass
        );
    }

    #[test]
    fn release_after_a_stream_append_copies_only_the_painted_drag() {
        for automatic in [true, false] {
            let mut assistant = Assistant::default();
            paint(&assistant, 40, "λa");
            let (_, last) = endpoints(&assistant);
            let first = Position::new(last.x - 1, last.y);
            let beyond = Position::new(last.x + 7, last.y);
            assistant.press_chat_text(first);
            assistant.drag_chat_text(DRAG, beyond, automatic);

            let screen = paint(&assistant, 40, "λabc");
            assert_eq!(screen.buffer()[last].bg, theme::TEXT_SELECTION);
            assert_ne!(
                screen.buffer()[(last.x + 1, last.y)].bg,
                theme::TEXT_SELECTION
            );

            let released = assistant.drag_chat_text(RELEASE, beyond, automatic);
            let copied = if automatic {
                released
            } else {
                assert_eq!(released, SelectionAction::Handled);
                assistant
                    .chat_selection_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
            };
            assert_eq!(copied, SelectionAction::Copy("λa".to_owned()));
        }
    }

    #[test]
    fn another_held_drag_can_include_new_streamed_text() {
        let mut assistant = Assistant::default();
        paint(&assistant, 40, "λa");
        let (_, last) = endpoints(&assistant);
        let first = Position::new(last.x - 1, last.y);
        let beyond = Position::new(last.x + 7, last.y);
        assistant.press_chat_text(first);
        assistant.drag_chat_text(DRAG, beyond, true);

        paint(&assistant, 40, "λabc");
        assistant.drag_chat_text(DRAG, beyond, true);
        assert_eq!(
            assistant.drag_chat_text(RELEASE, beyond, true),
            SelectionAction::Copy("λabc".to_owned())
        );
    }

    #[test]
    fn scrolling_replaces_the_selection_map_with_visible_rows_only() {
        let mut assistant = Assistant::default();
        let mut terminal = Terminal::new(TestBackend::new(32, 3)).unwrap();
        let conversation = Conversation::default();

        for offset in [None, Some(0), Some(3)] {
            if let Some(offset) = offset {
                conversation.transcript.borrow_mut().scroll_to(offset);
            }

            terminal
                .draw(|frame| {
                    let visible = draw_transcript(
                        frame,
                        frame.area(),
                        &conversation,
                        &[],
                        Some(("Question", Some("first\nsecond\nthird\nfourth"))),
                        true,
                        &mut Citations::default(),
                    );
                    assistant.selection.borrow_mut().update(frame, visible);
                })
                .unwrap();

            if offset == Some(0) {
                let (start, end) = endpoints(&assistant);
                assistant.press_chat_text(start);
                assistant.drag_chat_text(DRAG, end, true);
            }
        }

        let (start, end) = endpoints(&assistant);
        assert_eq!(
            assistant.drag_chat_text(RELEASE, end, true),
            SelectionAction::Pass
        );

        assistant.press_chat_text(start);
        assistant.drag_chat_text(DRAG, end, true);
        assert_eq!(
            assistant.drag_chat_text(RELEASE, end, true),
            SelectionAction::Copy("second\nthird\nfourth".into())
        );
    }

    #[test]
    fn only_the_visible_paste_label_is_selectable() {
        use ratatui::style::Color;

        let mut assistant = Assistant::default();
        let id = crate::paper::PaperId::new("2611.01234", 1.try_into().unwrap());
        assistant.select_paper(Some(&id));
        assistant.paste_into_draft(&"λ".repeat(1001));

        let mut terminal = Terminal::new(TestBackend::new(22, 12)).unwrap();
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();

        let (start, end) = endpoints(&assistant);
        assistant.press_chat_text(start);
        assistant.drag_chat_text(DRAG, end, true);
        let label = "[Pasted Content 1001 chars]";
        assert_eq!(
            assistant.drag_chat_text(RELEASE, end, true),
            SelectionAction::Copy(label.into())
        );
        assert_eq!(assistant.conversation().unwrap().draft, label);
    }

    #[test]
    fn wrapped_notice_does_not_copy_the_status_marker() {
        let mut terminal = Terminal::new(TestBackend::new(12, 3)).unwrap();
        let mut visible = VisibleText::default();
        let notice = "Request cancelled.";
        terminal
            .draw(|frame| {
                let area = frame.area();
                frame.render_widget(super::super::wrapped(format!("– {notice}")), area);
                visible.notice(frame, area, notice, 2);
            })
            .unwrap();

        assert_eq!(visible.text, notice);
        assert_eq!(visible.hit(Position::new(0, 0)), None);
    }

    #[test]
    fn draft_wrap_and_keyboard_selection_preserve_graphemes_and_exclude_track() {
        let mut assistant = Assistant::default();
        let text = "界e\u{301}abc\n\nλ\nhidden";
        let draft = DraftRows::new(text, 0, 4);
        let visible = &mut assistant.selection.get_mut().visible;
        draft.map_selection(visible, Rect::new(0, 0, 7, 4), 0, 4);
        assert_eq!(visible.text, "界e\u{301}abc\n\nλ");
        assert_eq!(visible.hit(Position::new(3, 0)), Some(0));
        assert_eq!(visible.hit(Position::new(6, 0)), None);

        assistant.start_chat_selection();
        let mut key =
            |code, modifiers| assistant.chat_selection_key(KeyEvent::new(code, modifiers));
        assert_eq!(
            key(KeyCode::Right, KeyModifiers::SHIFT),
            SelectionAction::Handled
        );
        assert_eq!(
            key(KeyCode::Enter, KeyModifiers::NONE),
            SelectionAction::Copy("界e\u{301}".into())
        );
        assert_eq!(
            key(KeyCode::Esc, KeyModifiers::NONE),
            SelectionAction::Handled
        );
        assert_eq!(
            key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            SelectionAction::Pass
        );
    }
}
