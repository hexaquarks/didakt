use ratatui::{Frame, buffer::CellWidth, layout::Rect, style::Style, text::Line};

use crate::assistant::{citations, prompt::Turn};
use crate::markdown::SoftWraps;
use crate::scrollbar::{ListRows, ListScroll};
use crate::theme;

#[derive(Default)]
pub(in crate::assistant) struct Transcript {
    pub offset: usize,
    pub bottom: usize,
    pub button: Rect,
    pub scrollbar: ListScroll,
    pub(super) history: Option<super::history::History>,
    unread_reply: bool,
    unread_preview: bool,
    position: TranscriptPosition,
    starts: Vec<usize>,
}

#[derive(Default)]
enum TranscriptPosition {
    SavedHistory,
    #[default]
    Following,
    Paused(Anchor),
}

// A wrap can move the first visible word into the middle of a row. Keep the
// original position until the reader scrolls again, even across repeated resizes.
struct Anchor {
    character: usize,
    blank_rows: usize,
}

impl Transcript {
    pub fn leave_tab(&mut self) {
        self.history = None;
        self.hide_controls();
    }

    pub fn open_saved_history(&mut self) {
        self.position = TranscriptPosition::SavedHistory;
    }

    pub fn paused(&self) -> bool {
        matches!(self.position, TranscriptPosition::Paused(_))
    }

    pub fn note_preview_activity(&mut self) {
        self.unread_preview |= self.paused();
    }

    pub fn discard_preview_activity(&mut self) {
        self.unread_preview = false;
    }

    pub fn has_new_activity(&self) -> bool {
        self.unread_reply || self.unread_preview
    }

    pub fn finish_reply(&mut self, turn: &Turn, preview: &str) {
        self.unread_reply |= self.unread_preview;
        self.discard_preview_activity();
        if !self.paused() || self.unread_reply {
            return;
        }

        // Validation adds page links even when the entire answer was streamed.
        let body = turn
            .answer
            .lines()
            .filter(|line| citations::validated_pages(line, &turn.cited_pages).is_none());
        self.unread_reply = body
            .flat_map(str::split_whitespace)
            .ne(preview.split_whitespace());
    }

    pub fn follow(&mut self) {
        self.offset = self.bottom;
        self.position = TranscriptPosition::Following;
        self.unread_reply = false;
        self.discard_preview_activity();
        self.button = Rect::default();
    }

    pub fn scroll_to(&mut self, offset: usize) {
        if offset >= self.bottom {
            self.follow();
            return;
        }

        self.offset = offset;
        let character = self.starts[offset];
        let blank_rows = self.starts[offset + 1..]
            .iter()
            .take_while(|&&start| start == character)
            .count();
        self.position = TranscriptPosition::Paused(Anchor {
            character,
            blank_rows,
        });
    }

    pub fn layout(
        &mut self,
        rows: &[Line<'_>],
        wraps: &SoftWraps,
        height: u16,
        saved_history_start: usize,
    ) -> usize {
        self.bottom = rows.len().saturating_sub(usize::from(height));
        self.starts.clear();

        // Markers, padding and whitespace between wrapped words vary with pane width.
        let link_style = citations::link_style();
        let mut character = 0;
        for (index, row) in rows.iter().enumerate() {
            self.starts.push(character);
            let mut indent = wraps.get(&index).map_or(0, |wrap| wrap.indent);
            for span in row.spans.iter().skip(1) {
                // Wrapped quote rules and hanging indents are full spans added before the text.
                if indent > 0 {
                    indent = indent.saturating_sub(span.width());
                    continue;
                }

                // A completed passage may gain links above the visible text.
                if span.style != link_style {
                    character += span.content.chars().filter(|c| !c.is_whitespace()).count();
                }
            }
        }

        let anchor = match &self.position {
            TranscriptPosition::SavedHistory => return saved_history_start.min(self.bottom),
            TranscriptPosition::Following => return self.bottom,
            TranscriptPosition::Paused(anchor) => anchor,
        };

        let next = self
            .starts
            .partition_point(|&start| start <= anchor.character);
        next.saturating_sub(1 + anchor.blank_rows).min(self.bottom)
    }

    pub fn apply_layout(&mut self, requested: usize, offset: usize) {
        // Citation navigation can move the viewport independently of the wheel.
        if offset != requested {
            self.scroll_to(offset);
        } else {
            self.offset = offset;
        }

        if self.offset == self.bottom {
            self.unread_reply = false;
            self.discard_preview_activity();
        }
    }

    pub fn hide_controls(&mut self) {
        self.button = Rect::default();
        self.scrollbar.clear_geometry();
        self.scrollbar.cancel_drag();
    }

    pub fn draw_controls(&mut self, frame: &mut Frame, history: Rect, gap: Rect, focused: bool) {
        if history.is_empty() || self.bottom == 0 {
            self.hide_controls();
            return;
        }

        let rows = ListRows::single_lines(self.starts.len(), history.height);
        self.scrollbar
            .draw(frame, history, rows, self.offset, focused);

        self.button = Rect::default();
        if !self.paused() || self.offset >= self.bottom || gap.is_empty() {
            return;
        }

        let labels: &[&str] = if self.has_new_activity() {
            &[
                "↓ Back to bottom  New activity",
                "↓ Bottom  New activity",
                "↓ New activity",
            ]
        } else {
            &["↓ Back to bottom", "↓ Bottom"]
        };
        let label = labels
            .iter()
            .copied()
            .find(|label| label.cell_width() <= gap.width)
            .unwrap_or("↓");
        let width = label.cell_width();
        let left = gap.x + (gap.width - width) / 2;
        self.button = Rect::new(left, gap.y, width, 1);

        let style = Style::new().fg(theme::PRIMARY_ACTION).bg(theme::ELEVATED);
        frame.render_widget(Line::styled(label, style), self.button);
    }
}
