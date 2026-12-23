use ratatui::{Frame, buffer::CellWidth, layout::Rect, style::Style, text::Line};

use crate::assistant::{citations, prompt::Turn};
use crate::theme;

#[derive(Default)]
pub(in crate::assistant) struct Transcript {
    pub offset: usize,
    pub bottom: usize,
    pub button: Rect,
    pub new_activity: bool,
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
    pub fn open_saved_history(&mut self) {
        self.position = TranscriptPosition::SavedHistory;
    }

    pub fn paused(&self) -> bool {
        matches!(self.position, TranscriptPosition::Paused(_))
    }

    pub fn finish_reply(&mut self, turn: &Turn, preview: &str) {
        if !self.paused() || self.new_activity {
            return;
        }

        // Validation adds page links even when the entire answer was streamed.
        let body = turn
            .answer
            .lines()
            .filter(|line| citations::validated_pages(line, &turn.cited_pages).is_none());
        self.new_activity = body
            .flat_map(str::split_whitespace)
            .ne(preview.split_whitespace());
    }

    pub fn follow(&mut self) {
        self.offset = self.bottom;
        self.position = TranscriptPosition::Following;
        self.new_activity = false;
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

    pub fn layout(&mut self, rows: &[Line<'_>], height: u16, saved_history_start: usize) -> usize {
        self.bottom = rows.len().saturating_sub(usize::from(height));
        self.starts.clear();

        // Markers, padding and whitespace between wrapped words vary with pane width.
        let link_style = citations::link_style();
        let mut character = 0;
        for row in rows {
            self.starts.push(character);
            for span in row.spans.iter().skip(1) {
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
    }

    pub fn draw_button(&mut self, frame: &mut Frame, gap: Rect) {
        self.button = Rect::default();
        if !self.paused() || self.offset >= self.bottom || gap.is_empty() {
            return;
        }

        let labels: &[&str] = if self.new_activity {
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
