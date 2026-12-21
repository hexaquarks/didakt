use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::Conversation;
use crate::assistant::panel::DraftRows;

const INLINE_PASTE_CHARS: usize = 1_000;

// Only these tracked ranges expand. Identical text typed by the user stays literal.
pub(super) struct Paste {
    range: Range<usize>,
    text: String,
    count: usize,
    ordinal: usize,
}

impl Conversation {
    pub(super) fn clear_draft(&mut self) {
        self.draft.clear();
        self.pastes.clear();
        self.caret = 0;
        self.draft_scroll = Default::default();
        self.preferred_column = None;
    }

    pub(in crate::assistant) fn paste_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.pastes.iter().map(|paste| paste.range.clone())
    }

    pub(super) fn expanded_question(&self) -> String {
        let mut question = String::new();
        let mut start = 0;

        for paste in &self.pastes {
            question.push_str(&self.draft[start..paste.range.start]);
            question.push_str(&paste.text);
            start = paste.range.end;
        }

        question.push_str(&self.draft[start..]);
        question
    }

    pub(super) fn insert_paste(&mut self, text: &str) {
        let text = normalize_paste(text);
        let count = text.chars().count();

        if count <= INLINE_PASTE_CHARS {
            self.insert_text(&text);
            return;
        }

        let ordinal = self
            .pastes
            .iter()
            .filter(|paste| paste.count == count)
            .map(|paste| paste.ordinal)
            .max()
            .unwrap_or_default()
            + 1;
        let mut label = format!("[Pasted Content {count} chars]");
        if ordinal > 1 {
            label.push_str(&format!(" #{ordinal}"));
        }

        let start = self.caret;
        let index = self.insert_text(&label);
        self.pastes.insert(
            index,
            Paste {
                range: start..self.caret,
                text,
                count,
                ordinal,
            },
        );
    }

    pub(super) fn push_character(&mut self, character: char) {
        if !character.is_control() {
            self.insert_text(&character.to_string());
        }
    }

    // Keep paste ranges in display order, including when inserting between two labels.
    pub(super) fn insert_text(&mut self, text: &str) -> usize {
        let index = self
            .pastes
            .partition_point(|paste| paste.range.end <= self.caret);
        for paste in &mut self.pastes[index..] {
            paste.range.start += text.len();
            paste.range.end += text.len();
        }

        self.draft.insert_str(self.caret, text);
        self.caret += text.len();
        index
    }

    pub(super) fn move_vertically(&mut self, down: bool) -> bool {
        let width = self.draft_width.get();
        if width == 0 || self.draft.is_empty() {
            return false;
        }

        self.draft_scroll.get_mut().reveal_selection();
        let rows = DraftRows::new(&self.draft, self.caret, width);
        let Some(byte) = rows.vertical_target(down, &mut self.preferred_column) else {
            return false;
        };

        self.caret = self.paste_boundary(byte, down);
        true
    }

    pub(super) fn edit_or_cycle_level(&mut self, forward: bool) {
        if self.draft.is_empty() {
            self.cycle_level(forward);
        } else {
            self.caret = self.adjacent_grapheme(forward);
        }
    }

    pub(super) fn delete_grapheme(&mut self, forward: bool) {
        let adjacent = self.adjacent_grapheme(forward);
        let start = self.caret.min(adjacent);
        let end = self.caret.max(adjacent);

        self.pastes.retain_mut(|paste| {
            if paste.range.start >= end {
                paste.range.start -= end - start;
                paste.range.end -= end - start;
                true
            } else {
                paste.range.end <= start
            }
        });

        self.draft.replace_range(start..end, "");
        self.caret = start;
    }

    pub(in crate::assistant) fn snap_caret(&mut self, byte: usize) {
        self.preferred_column = None;
        self.draft_scroll.get_mut().reveal_selection();
        self.caret = self.paste_boundary(byte, false);
    }

    fn paste_boundary(&self, byte: usize, forward: bool) -> usize {
        let Some(paste) = self
            .pastes
            .iter()
            .find(|paste| paste.range.start < byte && byte < paste.range.end)
        else {
            return byte;
        };

        if forward {
            paste.range.end
        } else {
            paste.range.start
        }
    }

    fn adjacent_grapheme(&self, forward: bool) -> usize {
        // Combining marks beside a label belong to editable text, never to the paste.
        let index = self
            .pastes
            .partition_point(|paste| paste.range.end <= self.caret);
        if forward {
            let end = self
                .pastes
                .get(index)
                .map_or(self.draft.len(), |paste| paste.range.start);
            if end == self.caret && end < self.draft.len() {
                return self.pastes[index].range.end;
            }

            let next = self.draft[self.caret..end].graphemes(true).next();
            return self.caret + next.map_or(0, str::len);
        }

        let previous = self.pastes[..index].last();
        let start = previous.map_or(0, |paste| paste.range.end);
        if let Some(paste) = previous.filter(|paste| paste.range.end == self.caret) {
            return paste.range.start;
        }

        let last = self.draft[start..self.caret].graphemes(true).next_back();
        self.caret - last.map_or(0, str::len)
    }
}

fn normalize_paste(text: &str) -> String {
    let mut insertion = String::new();
    let mut characters = text.chars().peekable();

    while let Some(character) = characters.next() {
        let character = match character {
            // Terminals can send pasted line breaks as CR, LF, or CRLF.
            '\r' => {
                characters.next_if_eq(&'\n');
                '\n'
            }
            '\n' | '\t' => character,
            character if character.is_control() => continue,
            character => character,
        };

        insertion.push(character);
    }

    insertion
}
