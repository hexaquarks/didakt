//! Visual draft rows borrow byte ranges so wrapping and clicks never rewrite the question.

use std::ops::Range;

use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Padding},
};
use unicode_segmentation::UnicodeSegmentation;

use super::{Conversation, display_question_text};
use crate::scrollbar::{ListRows, ListScroll};
use crate::theme;

pub(super) const PROMPT: &str = "› ";

pub(super) fn input_block(padding: u16) -> Block<'static> {
    let inset = u16::from(padding > 0);
    Block::default().padding(Padding::new(
        PROMPT.cell_width() + inset,
        inset,
        padding,
        padding,
    ))
}

pub(in crate::assistant) struct DraftRows<'a> {
    text: &'a str,
    rows: Vec<Range<usize>>,
    caret_row: usize,
    caret_column: u16,
    first_visible: usize,
}

impl<'a> DraftRows<'a> {
    pub(in crate::assistant) fn new(text: &'a str, caret: usize, width: u16) -> Self {
        let mut rows = Vec::new();
        let mut line_start = 0;

        for line in text.split('\n') {
            let caret_at_end = caret == line_start + line.len();
            wrap_line(&mut rows, line, line_start, width.max(1), caret_at_end);
            line_start += line.len() + 1;
        }

        let caret_row = rows.partition_point(|row| row.start <= caret) - 1;
        let before_caret = &text[rows[caret_row].start..caret];
        let caret_column = before_caret.graphemes(true).map(draft_cell_width).sum();

        Self {
            text,
            rows,
            caret_row,
            caret_column,
            first_visible: 0,
        }
    }

    pub(super) fn height(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn fit_viewport(&mut self, height: u16, scroll: &ListScroll) {
        let height = usize::from(height.max(1));
        if scroll.position().detached {
            self.first_visible = scroll.start().min(self.height().saturating_sub(height));
            return;
        }

        let earliest = (self.caret_row + 1).saturating_sub(height);
        let latest = self.caret_row.min(self.height().saturating_sub(height));

        // Moving the caret within the visible rows should leave the clicked text in place.
        self.first_visible = scroll.start().clamp(earliest, latest);
    }

    pub(super) fn byte_at(&self, input: Rect, padding: u16, point: Position) -> Option<usize> {
        let content = input_block(padding).inner(input);
        if content.is_empty()
            || !input.contains(point)
            || !(content.top()..content.bottom()).contains(&point.y)
        {
            return None;
        }

        let visual_row = self.first_visible + usize::from(point.y - content.y);
        self.byte_in_row(visual_row, point.x.saturating_sub(content.x))
    }

    // Caret clicks snap to the nearest boundary. A close button needs a painted cell.
    pub(super) fn glyph_at(&self, input: Rect, padding: u16, point: Position) -> Option<usize> {
        let content = input_block(padding).inner(input);
        if !content.contains(point) {
            return None;
        }

        let visual_row = self.first_visible + usize::from(point.y - content.y);
        let byte = self.byte_in_row(visual_row, point.x - content.x)?;
        (byte < self.rows[visual_row].end).then_some(byte)
    }

    pub(in crate::assistant) fn vertical_target(
        &self,
        down: bool,
        preferred_column: &mut Option<u16>,
    ) -> Option<usize> {
        let row = if down {
            self.caret_row + 1
        } else {
            self.caret_row.checked_sub(1)?
        };
        let column = *preferred_column.get_or_insert(self.caret_column);
        let byte = self.byte_in_row(row, column)?;

        // A soft wrap shares its end byte with the start of the following row.
        if self
            .rows
            .get(row + 1)
            .is_some_and(|next| next.start == byte)
        {
            let line = &self.text[self.rows[row].clone()];
            return line
                .graphemes(true)
                .next_back()
                .map(|last| byte - last.len());
        }

        Some(byte)
    }

    fn byte_in_row(&self, visual_row: usize, click_column: u16) -> Option<usize> {
        let row = self.rows.get(visual_row)?;
        let mut column = 0;

        for (offset, grapheme) in self.text[row.clone()].grapheme_indices(true) {
            column += draft_cell_width(grapheme);
            if click_column < column {
                return Some(row.start + offset);
            }
        }

        Some(row.end)
    }

    pub(super) fn map_selection(
        &self,
        visible: &mut super::VisibleText,
        input: Rect,
        padding: u16,
        width: u16,
    ) {
        let mut content = input_block(padding).inner(input);
        content.width = content.width.min(width);
        let mut previous_end = None;

        for (area, bytes) in content.rows().zip(&self.rows[self.first_visible..]) {
            let gap = if previous_end == Some(bytes.start) {
                ""
            } else {
                "\n"
            };
            let text = display_question_text(&self.text[bytes.clone()]);
            visible.row(area, &text, 0, gap);
            previous_end = Some(bytes.end);
        }
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        input: Rect,
        padding: u16,
        conversation: &Conversation,
        focused: bool,
        cursor: Option<theme::ThemeName>,
    ) {
        let mut scroll = conversation.draft_scroll.borrow_mut();
        scroll.clear_geometry();
        if input.is_empty() {
            return;
        }

        let block = input_block(padding);
        let content = block.inner(input);

        let prompt = Rect::new(
            input.x + u16::from(padding > 0),
            content.y,
            PROMPT.cell_width().min(input.width),
            1,
        );
        frame.render_widget(Span::styled(PROMPT, theme::focus_rail(focused)), prompt);

        if content.is_empty() {
            return;
        }

        let first = self.first_visible;
        if self.text.is_empty() {
            // Leave the block cursor clear of the first letter.
            let placeholder = if focused {
                "  Type a question"
            } else {
                "Type a question"
            };
            frame.render_widget(Line::styled(placeholder, theme::muted()), content);
        } else {
            for (y, bytes) in (content.top()..content.bottom()).zip(&self.rows[first..]) {
                let area = Rect::new(content.x, y, content.width, 1);
                frame.render_widget(self.styled_row(bytes, conversation), area);
            }
        }

        if self.height() > usize::from(content.height) {
            let track = Rect::new(input.x, content.y, input.width, content.height);
            let rows = ListRows::single_lines(self.height(), content.height);
            scroll.draw(frame, track, rows, first, focused);
        }

        if focused
            && let Some(name) = cursor
            && (first..first + usize::from(content.height)).contains(&self.caret_row)
        {
            let column = self.caret_column.min(content.width - 1);
            let row = (self.caret_row - first) as u16;
            let position = Position::new(content.x + column, content.y + row);
            if name.palette().needs_dark_caret() {
                frame.buffer_mut()[position]
                    .set_style(Style::new().fg(theme::CANVAS).bg(theme::TEXT));
            } else {
                frame.set_cursor_position(position);
            }
        }
    }

    fn styled_row(&self, row: &Range<usize>, conversation: &Conversation) -> Line<'a> {
        let mut spans = Vec::new();
        let mut start = row.start;

        for (paste, quote) in conversation.paste_ranges() {
            if paste.start >= row.end {
                break;
            }
            if paste.end <= start {
                continue;
            }

            if start < paste.start {
                let plain = &self.text[start..paste.start];
                spans.push(Span::raw(display_question_text(plain)));
            }

            let label = &self.text[start.max(paste.start)..row.end.min(paste.end)];
            let style = if quote {
                Style::new().fg(theme::TEXT).bg(theme::SELECTION)
            } else {
                Style::new().fg(theme::LAVENDER)
            };
            spans.push(Span::styled(label, style));
            start = paste.end;
        }

        if start < row.end {
            spans.push(Span::raw(display_question_text(&self.text[start..row.end])));
        }
        Line::from(spans).style(Style::new().fg(theme::TEXT))
    }
}

fn draft_cell_width(grapheme: &str) -> u16 {
    display_question_text(grapheme).cell_width()
}

fn wrap_line(
    rows: &mut Vec<Range<usize>>,
    line: &str,
    line_start: usize,
    width: u16,
    caret_at_end: bool,
) {
    let word_starts: Vec<_> = line
        .split_word_bound_indices()
        .map(|(byte, _)| byte)
        .collect();
    let mut row_start = line_start;
    let mut columns = 0;
    let mut word_break = None;

    // Word boundaries can fall inside a grapheme. Only consider breaks at whole visible characters.
    for (offset, grapheme) in line.grapheme_indices(true) {
        let byte = line_start + offset;
        if byte > row_start && word_starts.binary_search(&offset).is_ok() {
            word_break = Some((byte, columns));
        }

        let cells = draft_cell_width(grapheme);
        if columns > 0 && columns + cells > width {
            if let Some((next_word, prefix_width)) = word_break.take() {
                rows.push(row_start..next_word);
                row_start = next_word;
                columns -= prefix_width;
            }

            // An unbroken word or whitespace run can itself be wider than the composer.
            if columns > 0 && columns + cells > width {
                rows.push(row_start..byte);
                row_start = byte;
                columns = 0;
            }
        }

        columns += cells;
    }

    let end = line_start + line.len();
    rows.push(row_start..end);

    // A full last row needs another cell to display the caret after its final grapheme.
    if caret_at_end && columns >= width {
        rows.push(end..end);
    }
}
