use std::ops::Range;

use ratatui::text::Line;

use super::{
    Link, REPLY_PREVIEW_ROWS, Reply, SEPARATOR_AND_FIRST_LINE, SoftWraps, Turn, append_prompt,
    append_reply_rows,
};

// Completed turns are immutable. A saved-history merge either leaves the
// conversation alone or adds turns. Reflow only when that history or its
// wrapping geometry changes, never on each keystroke or streaming delta.
#[derive(Default)]
pub(super) struct History {
    width: usize,
    compact: bool,
    turns: usize,
    last_question: Range<usize>,
    pub rows: Vec<Line<'static>>,
    pub wraps: SoftWraps,
    pub links: Vec<Link>,
}

impl History {
    pub fn matches(&self, turns: &[Turn], width: usize, compact: bool) -> bool {
        self.turns == turns.len() && self.width == width && self.compact == compact
    }

    pub fn new(turns: &[Turn], width: usize, compact: bool) -> Self {
        let mut history = Self {
            width,
            compact,
            turns: turns.len(),
            ..Self::default()
        };

        for turn in turns {
            history.last_question = history.append_question(&turn.question);

            append_reply_rows(
                &mut history.rows,
                &mut history.wraps,
                &mut history.links,
                Reply::Complete(turn),
                width,
            );
        }

        history
    }

    fn append_question(&mut self, question: &str) -> Range<usize> {
        if !self.rows.is_empty() {
            self.rows.push(Line::default());
        }
        let start = self.rows.len();
        append_prompt(
            &mut self.rows,
            &mut self.wraps,
            question,
            self.width,
            self.compact,
        );
        start..self.rows.len()
    }

    pub fn append_pending(&mut self, question: &str, preview: Option<&str>) {
        self.append_question(question);

        // Only final, validated turns supply clickable citations.
        if let Some(source) = preview {
            append_reply_rows(
                &mut self.rows,
                &mut self.wraps,
                &mut Vec::new(),
                Reply::Partial(source),
                self.width,
            );
        }
    }

    pub fn discard_pending(&mut self, completed_rows: usize) {
        self.rows.truncate(completed_rows);
        self.wraps.split_off(&completed_rows);
    }

    // Restored conversations open at the last question with room for a reply.
    pub fn opening_offset(&self, height: u16) -> usize {
        let height = usize::from(height);
        let question_tail = 1 + usize::from(!self.compact);
        let mut preview_rows = height.saturating_sub(question_tail).min(REPLY_PREVIEW_ROWS);
        if self.rows.len() > self.last_question.end {
            preview_rows = preview_rows.max(SEPARATOR_AND_FIRST_LINE);
        }

        let first_preview = (self.last_question.end + preview_rows).saturating_sub(height);
        self.last_question.start.max(first_preview)
    }
}
