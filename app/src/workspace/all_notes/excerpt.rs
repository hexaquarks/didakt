use std::{borrow::Cow, ops::Range};

use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    paper::Paper,
    theme,
    workspace::{
        notebook_sources::SourceLink,
        notes::{display_excerpt, excerpt_source_label},
        text::{trailing_excerpt, truncate},
    },
};

use super::{Entry, Source};

const MARKUP: [char; 3] = ['#', '>', ' '];

pub(super) struct ReferenceExcerpt {
    text: String,
    inline: Vec<InlineSource>,
}

struct InlineSource {
    label: Range<usize>,
    source: SourceLink,
}

impl ReferenceExcerpt {
    // Resolve references across the whole note. Only actual inline sources
    // can be shortened later, even if a visible label looks like Markdown.
    pub(super) fn parse(text: &str) -> Option<Self> {
        if !text.contains("]:") {
            return None;
        }

        let parser = Parser::new_ext(text, crate::markdown::parser_options());
        parser.reference_definitions().iter().next()?;

        let mut visible = String::new();
        let mut inline = Vec::new();
        let mut inactive = 0;
        let mut events = parser.into_offset_iter();
        while let Some((event, range)) = events.next() {
            match event {
                Event::Start(Tag::Image { .. } | Tag::Strikethrough) => inactive += 1,
                Event::End(TagEnd::Image | TagEnd::Strikethrough) => inactive -= 1,
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    ..
                }) => {
                    let source = SourceLink::parse_destination(&dest_url);
                    if link_type == LinkType::Inline && (inactive > 0 || source.is_none()) {
                        visible.push_str(&text[range]);
                        events.find(|(event, _)| matches!(event, Event::End(TagEnd::Link)));
                        continue;
                    }

                    let start = visible.len();
                    for (event, _) in events.by_ref() {
                        if matches!(event, Event::End(TagEnd::Link)) {
                            break;
                        }
                        append_visible(&mut visible, event);
                    }

                    if link_type == LinkType::Inline
                        && let Some(source) = source
                    {
                        inline.push(InlineSource {
                            label: start..visible.len(),
                            source,
                        });
                    }
                }
                event => append_visible(&mut visible, event),
            }
        }

        Some(Self {
            text: visible,
            inline,
        })
    }

    fn display(&self, paper: Option<&Paper>, query: &str, width: usize) -> Cow<'_, str> {
        if self.inline.is_empty() {
            return Cow::Borrowed(&self.text);
        }

        let mut visible = String::new();
        let mut start = 0;
        for link in &self.inline {
            let label = &self.text[link.label.clone()];
            if !query.is_empty() && match_range(label, query).is_some() {
                continue;
            }

            visible.push_str(&self.text[start..link.label.start]);
            visible.push_str(&excerpt_source_label(paper, &link.source, width));
            start = link.label.end;
        }
        visible.push_str(&self.text[start..]);
        Cow::Owned(visible)
    }
}

fn append_visible(visible: &mut String, event: Event<'_>) {
    match event {
        Event::Text(value)
        | Event::Code(value)
        | Event::InlineMath(value)
        | Event::DisplayMath(value)
        | Event::Html(value)
        | Event::InlineHtml(value) => visible.push_str(&value),
        Event::TaskListMarker(checked) => visible.push_str(if checked { "[x] " } else { "[ ] " }),
        Event::SoftBreak
        | Event::HardBreak
        | Event::End(
            TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::Item
            | TagEnd::CodeBlock
            | TagEnd::TableCell,
        ) => visible.push('\n'),
        _ => {}
    }
}

impl Entry {
    pub(super) fn excerpt(&self, query: &str, width: usize) -> Line<'static> {
        let paper = match &self.source {
            Source::Paper(paper) | Source::Draft(paper, _) => Some(paper.as_ref()),
            Source::Notebook(_) => None,
        };
        let text = match &self.references {
            Some(references) => references.display(paper, query, width),
            None => Cow::Borrowed(self.text.as_str()),
        };
        let lines = text.lines().map(str::trim);

        if !query.is_empty() {
            for line in lines.clone() {
                let Some(range) = match_range(line, query) else {
                    continue;
                };
                if self.references.is_some() || !line.contains("didakt://") {
                    return passage(line, range, width);
                }

                // Shorten source links before clipping, even when the hit is inside one.
                let visible = display_excerpt(line, paper, width);
                if let Some(range) = match_range(&visible, query) {
                    return passage(&visible, range, width);
                }

                if let Some(label) = matching_source_label(line, query, width) {
                    return label;
                }
            }
        }

        let first = lines
            .map(|line| line.trim_start_matches(MARKUP))
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        let text = if self.references.is_some() {
            first.to_owned()
        } else {
            display_excerpt(first, paper, width)
        };
        Line::styled(truncate(&text, width), theme::muted())
    }
}

// A compact paper or page reference can replace the very label that matched.
fn matching_source_label(line: &str, query: &str, width: usize) -> Option<Line<'static>> {
    let mut label = String::new();
    let mut in_source = false;
    for event in Parser::new_ext(line, crate::markdown::parser_options()) {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                in_source = dest_url.starts_with("didakt://");
                label.clear();
            }
            Event::Text(text) | Event::Code(text) if in_source => label.push_str(&text),
            Event::End(TagEnd::Link) if in_source => {
                if let Some(range) = match_range(&label, query) {
                    return Some(passage(&label, range, width));
                }
                in_source = false;
            }
            _ => {}
        }
    }

    None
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

        // A zero-cell suffix can survive even when the gap no longer fits.
        let candidate = format!("…{context}{gap}");
        if !context.is_empty() && Span::raw(&candidate).width() <= left {
            candidate
        } else {
            "…".to_owned()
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
    use ratatui::{buffer::Buffer, layout::Rect, style::Modifier, widgets::Widget};

    use super::*;

    #[test]
    fn all_notes_resolves_reference_labels_before_clipping() {
        let source = concat!(
            "[ref]: didakt://arxiv/2610.90001/v1?p=7\n\n",
            "See [**銀河e\u{301}** \\[x\\]][ref] and [Orbit](didakt://arxiv/2610.90001/v1)."
        );
        let references = ReferenceExcerpt::parse(source).unwrap();
        let visible = references.display(None, "orbit", 50);
        assert_eq!(visible.trim(), "See 銀河e\u{301} [x] and Orbit.");
        let range = match_range(&visible, "銀河e").unwrap();
        let excerpt = passage(&visible, range, 5);
        assert_eq!(excerpt.width(), 5);
        assert_eq!(excerpt.to_string(), "銀河e\u{301}");
    }

    #[test]
    fn all_notes_keeps_the_full_hit_after_a_one_cell_prefix() {
        let hit = "İ12345678901234567890";
        let query = hit.to_lowercase();
        let area = Rect::new(0, 0, 22, 1);
        let width = usize::from(area.width);

        for separator in ["", "\u{200b}"] {
            let text = format!("abc{separator} {hit}");
            let range = match_range(&text, &query).unwrap();
            let link = format!("[abc{separator} **{hit}**](didakt://arxiv/astro-ph%2F0601001/v2)");
            let plain = passage(&text, range, width);
            let formatted = matching_source_label(&link, &query, width).unwrap();

            for line in [plain, formatted] {
                assert_eq!(line.width(), width);
                let mut buffer = Buffer::empty(area);
                line.render(area, &mut buffer);

                let highlighted: String = buffer
                    .content()
                    .iter()
                    .filter(|cell| cell.fg == theme::ATTENTION)
                    .filter(|cell| cell.modifier.contains(Modifier::BOLD))
                    .map(|cell| cell.symbol())
                    .collect();
                assert_eq!(buffer[(0, 0)].symbol(), "…");
                assert_eq!(highlighted, hit);
            }
        }
    }

    #[test]
    fn all_notes_reserves_right_context_after_a_zero_width_space() {
        let text = "abc\u{200b} hitxyz";
        let range = match_range(text, "hit").unwrap();
        assert_eq!(passage(text, range.clone(), 4).to_string(), "hit…");
        assert_eq!(passage(text, range, 5).to_string(), "…hit…");
    }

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
