use std::ops::Range;

use ratatui::{
    style::Style,
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    theme,
    workspace::{
        notes::display_excerpt,
        text::{trailing_excerpt, truncate},
    },
};

use super::{Entry, Source};

const MARKUP: [char; 3] = ['#', '>', ' '];

impl Entry {
    pub(super) fn excerpt(&self, query: &str, width: usize) -> Line<'static> {
        let paper = match &self.source {
            Source::Paper(paper) => Some(paper.as_ref()),
            Source::Notebook(_) => None,
        };
        let lines = self.text.lines().map(str::trim);

        if !query.is_empty() {
            for line in lines.clone() {
                let Some(range) = match_range(line, query) else {
                    continue;
                };
                if !line.contains("didakt://") {
                    return passage(line, range, width);
                }

                // Shorten source links before clipping, even when the hit is inside one.
                let visible = display_excerpt(line, paper, width);
                if let Some(range) = match_range(&visible, query) {
                    return passage(&visible, range, width);
                }
            }
        }

        let first = lines
            .map(|line| line.trim_start_matches(MARKUP))
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        let text = display_excerpt(first, paper, width);
        Line::styled(truncate(&text, width), theme::muted())
    }
}

// Lowercasing can change byte lengths. Map the hit back to whole original graphemes.
fn match_range(text: &str, query: &str) -> Option<Range<usize>> {
    let start = text.to_lowercase().find(query)?;
    let end = start + query.len();
    let mut offset = 0;
    let mut first = 0;
    for (index, grapheme) in text.grapheme_indices(true) {
        if offset <= start {
            first = index;
        }

        offset += grapheme
            .chars()
            .flat_map(char::to_lowercase)
            .map(char::len_utf8)
            .sum::<usize>();
        if offset >= end {
            return Some(first..index + grapheme.len());
        }
    }

    None
}

fn passage(text: &str, range: Range<usize>, width: usize) -> Line<'static> {
    let before = text[..range.start].trim_start_matches(MARKUP);
    let hit = &text[range.clone()];
    let after = &text[range.end..];
    let hit_style = Style::new().fg(theme::ATTENTION).bold();
    let hit_width = Span::raw(hit).width();
    if hit_width >= width {
        return Line::styled(truncate(hit, width), hit_style);
    }

    let available = width - hit_width;
    let left = (available / 2).max(available.saturating_sub(Span::raw(after).width()));
    let prefix = if Span::raw(before).width() <= left {
        before.to_owned()
    } else if left == 0 {
        String::new()
    } else {
        let gap = if before.ends_with(char::is_whitespace) {
            " "
        } else {
            ""
        };
        let context = trailing_excerpt(before, left.saturating_sub(1 + gap.len()));
        if context.is_empty() {
            "…".to_owned()
        } else {
            format!("…{context}{gap}")
        }
    };

    let remaining = available - Span::raw(&prefix).width();
    Line::from(vec![
        Span::styled(prefix, theme::muted()),
        Span::styled(hit.to_owned(), hit_style),
        Span::styled(truncate(after, remaining), theme::muted()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_notes_keeps_original_graphemes_within_the_excerpt_width() {
        let text = "İstanbul and the distant cluster 銀河e\u{301} beyond";
        let range = match_range(text, "銀河e").unwrap();
        assert_eq!(&text[range.clone()], "銀河e\u{301}");

        for width in 0..=Span::raw(text).width() {
            let line = passage(text, range.clone(), width);
            assert!(line.width() <= width);
            if width >= 5 {
                assert!(line.to_string().contains("銀河e\u{301}"));
            }
        }
    }
}
