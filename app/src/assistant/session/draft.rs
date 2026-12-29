use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::{Conversation, ExplanationLevel};
use crate::assistant::panel::DraftRows;

const QUOTE_PREVIEW_GRAPHEMES: usize = 48;
const INLINE_PASTE_CHARS: usize = 1_000;

// Only these tracked ranges expand. Identical text typed by the user stays literal.
pub(super) struct Paste {
    range: Range<usize>,
    text: String,
    kind: PasteKind,
}

enum PasteKind {
    Clipboard { count: usize, ordinal: usize },
    Quote { close_offset: usize },
}

pub(super) struct SubmittedDraft {
    text: String,
    pastes: Vec<Paste>,
    caret: usize,
}

impl Conversation {
    // Keep the editable form, including collapsed pastes and PDF quotes, for a retry.
    pub(super) fn take_draft(&mut self) -> SubmittedDraft {
        let submitted = SubmittedDraft {
            text: std::mem::take(&mut self.draft),
            pastes: std::mem::take(&mut self.pastes),
            caret: self.caret,
        };

        self.clear_draft();
        submitted
    }

    pub(super) fn restore_draft(&mut self, submitted: SubmittedDraft) {
        let follow_up = self.take_draft();
        self.draft = submitted.text;
        self.pastes = submitted.pastes;
        self.caret = submitted.caret;

        if follow_up.text.is_empty() {
            return;
        }

        // Keep the new draft visible after the interrupted question. A leading
        // space or newline already separates a pasted continuation.
        self.caret = self.draft.len();
        if !self.draft.ends_with(char::is_whitespace)
            && !follow_up.text.starts_with(char::is_whitespace)
        {
            self.insert_text("\n");
        }

        // Reinsert collapsed pastes so equal-length labels get distinct ordinals.
        let mut start = 0;
        for paste in follow_up.pastes {
            self.insert_text(&follow_up.text[start..paste.range.start]);
            self.insert_paste(&paste.text);
            start = paste.range.end;
        }
        self.insert_text(&follow_up.text[start..]);
    }

    pub(super) fn clear_draft(&mut self) {
        self.draft.clear();
        self.pastes.clear();
        self.caret = 0;
        self.draft_scroll = Default::default();
        self.preferred_column = None;
    }

    pub(in crate::assistant) fn paste_ranges(
        &self,
    ) -> impl Iterator<Item = (Range<usize>, bool)> + '_ {
        self.pastes.iter().map(|paste| {
            let quote = matches!(paste.kind, PasteKind::Quote { .. });
            (paste.range.clone(), quote)
        })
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

    pub(super) fn append_quote(&mut self, source: &str, passage: &str) {
        let excerpt = passage.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut graphemes = excerpt.graphemes(true);
        let mut preview = graphemes
            .by_ref()
            .take(QUOTE_PREVIEW_GRAPHEMES)
            .collect::<String>();
        if graphemes.next().is_some() {
            preview.push('…');
        }

        let header = format!("{source}  ");
        let label = format!("{header}×\n“{preview}”\n");
        let start = self.draft.len();
        self.draft.push_str(&label);

        self.pastes.push(Paste {
            range: start..self.draft.len(),
            text: format!("{source}\n“{passage}”\n"),
            kind: PasteKind::Quote {
                close_offset: header.len(),
            },
        });

        self.update_quote_separator(self.pastes.len() - 1);
        self.caret = self.draft.len();
    }

    // The quote owns its leading newline so removing it restores the original prose.
    // Editing immediately before a quote can change whether that newline is needed.
    fn update_quote_separator(&mut self, index: usize) {
        let Some((quote, following)) = self.pastes[index..].split_first_mut() else {
            return;
        };
        let PasteKind::Quote { close_offset } = &mut quote.kind else {
            return;
        };

        let start = quote.range.start;
        let needs_break = start > 0 && !self.draft[..start].ends_with('\n');
        if needs_break == quote.text.starts_with('\n') {
            return;
        }

        if needs_break {
            self.draft.insert(start, '\n');
            quote.text.insert(0, '\n');
            *close_offset += 1;
            quote.range.end += 1;
        } else {
            self.draft.remove(start);
            quote.text.remove(0);
            *close_offset -= 1;
            quote.range.end -= 1;
        }

        for paste in following {
            if needs_break {
                paste.range.start += 1;
                paste.range.end += 1;
            } else {
                paste.range.start -= 1;
                paste.range.end -= 1;
            }
        }
    }

    pub(in crate::assistant) fn remove_quote_at(&mut self, byte: usize) -> bool {
        let Some(range) = self.pastes.iter().find_map(|paste| {
            let PasteKind::Quote { close_offset } = paste.kind else {
                return None;
            };
            (paste.range.start + close_offset == byte).then(|| paste.range.clone())
        }) else {
            return false;
        };

        let caret = self.caret;
        let original_len = self.draft.len();
        self.caret = range.start;
        self.delete_grapheme(true);
        if caret >= range.end {
            self.caret = caret - (original_len - self.draft.len());
        } else if caret < range.start {
            self.caret = caret;
        }
        self.snap_caret(self.caret);
        true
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
            .filter_map(|paste| match paste.kind {
                PasteKind::Clipboard {
                    count: size,
                    ordinal,
                } if size == count => Some(ordinal),
                _ => None,
            })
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
                kind: PasteKind::Clipboard { count, ordinal },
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
        self.update_quote_separator(index);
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

    pub(super) fn edit_or_cycle_level(&mut self, forward: bool, default_level: ExplanationLevel) {
        if self.draft.is_empty() {
            self.cycle_level(forward, default_level);
        } else {
            self.caret = self.adjacent_grapheme(forward);
        }
    }

    pub(super) fn delete_grapheme(&mut self, forward: bool) {
        let adjacent = self.adjacent_grapheme(forward);
        let start = self.caret.min(adjacent);
        let end = self.caret.max(adjacent);

        // Keep prose on separate lines when removing a quote between two parts of a draft.
        let between_lines = start > 0
            && end < self.draft.len()
            && !self.draft[..start].ends_with('\n')
            && !self.draft[end..].starts_with('\n');
        let keep_break = between_lines
            && self.pastes.iter().any(|paste| {
                paste.range == (start..end) && matches!(paste.kind, PasteKind::Quote { .. })
            });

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

        let next = self
            .pastes
            .partition_point(|paste| paste.range.end <= start);
        let before_quote = self.pastes.get(next).is_some_and(|paste| {
            paste.range.start == start && matches!(paste.kind, PasteKind::Quote { .. })
        });
        if before_quote {
            self.update_quote_separator(next);
        } else if keep_break {
            self.insert_text("\n");
        }
    }

    pub(in crate::assistant) fn snap_caret(&mut self, byte: usize) {
        self.preferred_column = None;
        self.draft_scroll.get_mut().reveal_selection();
        self.caret = self.paste_boundary(byte, false);
    }

    pub(super) fn paste_boundary(&self, byte: usize, forward: bool) -> usize {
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
