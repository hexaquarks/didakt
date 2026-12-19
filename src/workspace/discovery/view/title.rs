use ratatui::{
    style::Style,
    text::{Line, Span},
};
use unicase::UniCase;
use unicode_segmentation::UnicodeSegmentation;

use crate::{theme, workspace::text::wrapped_excerpt};

pub(super) fn lines(
    title: &str,
    width: usize,
    height: usize,
    folded_terms: &[String],
    base: Style,
) -> Vec<Line<'static>> {
    let rows = wrapped_excerpt(title, width, height);
    if folded_terms.is_empty() {
        return rows
            .into_iter()
            .map(|row| Line::from(Span::styled(row, base)))
            .collect();
    }

    // Match before wrapping so a word split across rows still matches on both sides.
    let matched = matching_bytes(title, folded_terms);
    let highlight = base.fg(theme::ATTENTION).bold();
    let mut remaining = title;
    let mut lines = Vec::new();

    for row in rows {
        // Wrapping drops spaces between words and can append a clipping ellipsis.
        if !row.starts_with(char::is_whitespace) {
            remaining = remaining.trim_start();
        }

        let mut line = Line::default();
        for symbol in row.graphemes(true) {
            let Some(rest) = remaining.strip_prefix(symbol) else {
                line.push_span(Span::styled(symbol.to_owned(), base));
                continue;
            };

            let start = title.len() - remaining.len();
            remaining = rest;
            let style = if matched[start] { highlight } else { base };

            if let Some(span) = line.spans.last_mut().filter(|span| span.style == style) {
                span.content.to_mut().push_str(symbol);
            } else {
                line.push_span(Span::styled(symbol.to_owned(), style));
            }
        }
        lines.push(line);
    }

    lines
}

fn matching_bytes(title: &str, folded_terms: &[String]) -> Vec<bool> {
    // Keep original byte offsets at complete grapheme boundaries. For example,
    // ß folds to ss, so neither half alone should match a search for s.
    let mut folded = String::with_capacity(title.len());
    let mut boundaries = Vec::new();
    for (original, symbol) in title.grapheme_indices(true) {
        boundaries.push((folded.len(), original));
        if symbol.is_ascii() {
            folded.extend(symbol.chars().map(|c| c.to_ascii_lowercase()));
        } else {
            folded.push_str(&UniCase::new(symbol).to_folded_case());
        }
    }
    boundaries.push((folded.len(), title.len()));

    let mut matched = vec![false; title.len()];
    for &(start, original) in &boundaries {
        for term in folded_terms {
            if !folded[start..].starts_with(term) {
                continue;
            }

            let end = start + term.len();
            if let Ok(index) = boundaries.binary_search_by_key(&end, |&(offset, _)| offset) {
                let original_end = boundaries[index].1;
                matched[original..original_end].fill(true);
            }
        }
    }

    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn highlighted(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .filter(|span| span.style.fg == Some(theme::ATTENTION))
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn title_matches_preserve_graphemes_spelling_and_literal_overlaps() {
        let title = "銀河 Straße STRASSE e\u{301} banana a+b axb";
        let terms = ["strasse", "e\u{301}", "ana", "a+b"].map(String::from);
        let rows = lines(title, 60, 1, &terms, Style::default());

        assert_eq!(rows[0].to_string(), title);
        assert_eq!(rows[0].width(), Line::raw(title).width());
        assert_eq!(highlighted(&rows[0]), "StraßeSTRASSEe\u{301}ananaa+b");
    }

    #[test]
    fn title_matches_require_complete_case_fold_expansions() {
        for (term, expected) in [
            ("s", "S"),
            ("as", ""),
            ("se", ""),
            ("ss", "ß"),
            ("strasse", "Straße"),
        ] {
            let rows = lines("Straße", 12, 1, &[term.to_owned()], Style::default());
            assert_eq!(highlighted(&rows[0]), expected, "search for {term}");
        }
    }

    #[test]
    fn title_matches_cross_wraps_and_stop_before_the_clipping_marker() {
        let terms = ["keyboard".to_owned()];
        let rows = lines("鍵盤 KeyBoard longer", 4, 3, &terms, Style::default());

        assert_eq!(rows[0].to_string(), "鍵盤");
        assert_eq!(highlighted(&rows[1]), "KeyB");
        assert_eq!(highlighted(&rows[2]), "oar");
        assert_eq!(rows[2].to_string(), "oar…");
    }
}
