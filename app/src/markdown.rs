// Adapted from Texo 0.4.0 chat_markdown.rs. See the repository LICENSE.

mod chat_math;
mod chat_table;
mod words;

pub(crate) use words::word_count;

use std::{borrow::Cow, ops::Range};

use crate::math::{self, MathMode};
use crate::theme;
use pulldown_cmark::{
    BlockQuoteKind, CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use ratatui::buffer::CellWidth;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

const TAB_SPACES: &str = "    ";
const LIST_INDENT: &str = "  ";
const WIDE_GRAPHEME_CELLS: usize = 2;
const QUOTE_INDENT: &str = "│ ";
const BLOCK_BREAKS: usize = 2;

const TITLE_TEXT: Color = theme::CANVAS;
const TITLE_BACKGROUND: Color = theme::LAVENDER;
const SECTION_TEXT: Color = theme::ACCENT;
const MINOR_HEADING_TEXT: Color = theme::TEAL;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Presentation {
    #[default]
    Document,
    Partial,
    Chat,
}

#[derive(Clone)]
pub(crate) struct Markdown {
    pub(crate) text: String,
    styles: Vec<StyledText>,
    /// Byte offsets in `text` where a fitted display math row begins.
    fitted_row_starts: Vec<usize>,
    chat_prefixes: Vec<Range<usize>>,
    links: Vec<RenderedLink>,
}

#[derive(Clone)]
struct RenderedLink {
    bytes: Range<usize>,
    destination: String,
}

#[derive(Default)]
pub(crate) struct PreviewRows {
    pub text: String,
    pub lines: Vec<(Line<'static>, Vec<RowLink>)>,
    pub ranges: Vec<Range<usize>>,
    pub title_padding: Vec<usize>,
}

pub(crate) struct SourceLine {
    /// Original character range at each terminal cell, excluding title padding.
    pub(crate) columns: Vec<Vec<Range<usize>>>,
    pub(crate) rows: Vec<(Line<'static>, Vec<RowLink>)>,
    pub(crate) links: Vec<SourceLabel>,
    /// Styles keyed by source bytes, before Markdown markers and destinations are hidden.
    pub(crate) source_styles: Vec<StyledText>,
}

pub(crate) struct SourceLabel {
    pub(crate) bytes: Range<usize>,
    pub(crate) label: String,
    pub(crate) destination: String,
}

pub(crate) struct RowLink {
    pub(crate) columns: Range<usize>,
    pub(crate) destination: String,
}

impl RowLink {
    pub(crate) fn bounds(&self, row: Rect) -> Rect {
        let start = self.columns.start.min(usize::from(row.width)) as u16;
        let end = self.columns.end.min(usize::from(row.width)) as u16;
        Rect::new(row.x + start, row.y, end - start, 1)
    }
}

#[derive(Clone)]
pub(crate) struct StyledText {
    pub(crate) bytes: Range<usize>,
    pub(crate) style: Style,
}

/// Visual rows split from a single logical line. Keep wrap whitespace and
/// distinguish repeated hanging indents from the text the reader can copy.
pub(crate) type SoftWraps = std::collections::BTreeMap<usize, Continuation>;

pub(crate) struct Continuation {
    pub(crate) gap: String,
    pub(crate) indent: usize,
}

impl Markdown {
    pub(crate) fn rows(&self, width: usize) -> Vec<Line<'static>> {
        wrap_text(&self.text, width, &self.styles, &self.fitted_row_starts)
    }

    pub(crate) fn append_chat_rows(
        &self,
        width: usize,
        rows: &mut Vec<Line<'static>>,
        wraps: &mut SoftWraps,
    ) {
        // Greedy wrapping keeps earlier lines in place as new words arrive.
        let options = textwrap::Options::new(width)
            .word_splitter(textwrap::WordSplitter::NoHyphenation)
            .wrap_algorithm(textwrap::WrapAlgorithm::FirstFit)
            .break_words(false);

        let mut prefixes = self.chat_prefixes.iter().peekable();
        let mut next_line = 0;

        for physical_line in self.text.split_inclusive('\n') {
            let line_start = next_line;
            next_line += physical_line.len();

            let end = line_start + physical_line.trim_end_matches('\n').len();
            let prefix = prefixes.next_if(|range| range.start == line_start);
            if self.fitted_row_starts.binary_search(&line_start).is_ok() {
                rows.push(styled_row(&self.text, &self.styles, line_start, end, width));
                continue;
            }

            let prefix_end = prefix.map_or(line_start, |range| range.end);
            self.wrap_chat_line(rows, wraps, line_start..end, prefix_end, &options);
        }
    }

    fn wrap_chat_line(
        &self,
        rows: &mut Vec<Line<'static>>,
        wraps: &mut SoftWraps,
        line: Range<usize>,
        prefix_end: usize,
        options: &textwrap::Options<'_>,
    ) {
        // Only hang prefixes emitted by the parser. Marker-like code stays literal.
        let prefix = &self.text[line.start..prefix_end];
        let prefix_width = usize::from(prefix.cell_width());

        // A hanging indent must leave room for a full-width character.
        let available = options.width.saturating_sub(prefix_width);
        let body = if available >= WIDE_GRAPHEME_CELLS {
            prefix_end
        } else {
            line.start
        };

        let mut wrapping = options.clone();
        if body > line.start {
            wrapping.width = available;
        }

        let ranges = paragraph_rows(&self.text[body..line.end], &wrapping);
        let mut previous_end = line.start;
        for (index, range) in ranges.into_iter().enumerate() {
            let start = if index == 0 {
                line.start
            } else {
                body + range.start
            };
            let end = body + range.end;
            let mut row = styled_row(&self.text, &self.styles, start, end, options.width);

            if index > 0 {
                let gap = self.text[previous_end..start].to_owned();
                let indent = if body > line.start { prefix_width } else { 0 };
                wraps.insert(rows.len(), Continuation { gap, indent });
            }
            previous_end = end;

            if index > 0 && body > line.start {
                let indent = prefix.trim_start_matches(QUOTE_INDENT);
                let rules_end = body - indent.len();
                let mut continuation = styled_row(
                    &self.text,
                    &self.styles,
                    line.start,
                    rules_end,
                    options.width,
                );

                if !indent.is_empty() {
                    let padding = " ".repeat(usize::from(indent.cell_width()));
                    continuation.push_span(Span::raw(padding));
                }

                continuation.spans.append(&mut row.spans);
                row = continuation;
            }

            rows.push(row);
        }
    }

    pub(crate) fn parse(source: &str, width: usize) -> Self {
        Self::parse_with_options(source, width, Presentation::Document, None, |_, _| None)
    }

    pub(crate) fn parse_partial(source: &str, width: usize) -> Self {
        Self::parse_with_options(source, width, Presentation::Partial, None, |_, _| None)
    }

    pub(crate) fn parse_chat(source: &str, width: usize) -> Self {
        let source = chat_math::escape_prices(source);
        let source = chat_math::protect_unfinished(&source);
        Self::parse_with_options(&source, width, Presentation::Chat, None, |_, _| None)
    }

    pub(crate) fn parse_linked(source: &str, width: usize, follow: fn(&str) -> bool) -> Self {
        Self::parse_with_options(
            source,
            width,
            Presentation::Document,
            Some(follow),
            |_, _| None,
        )
    }

    #[cfg(test)]
    fn rows_by_source_line(
        source: &str,
        width: usize,
        lines: Range<usize>,
    ) -> Vec<Vec<Line<'static>>> {
        Self::linked_source_rows(source, width, lines, |_, _| None)
            .into_iter()
            .map(|line| line.rows.into_iter().map(|(row, _)| row).collect())
            .collect()
    }

    pub(crate) fn linked_source_rows(
        source: &str,
        width: usize,
        lines: Range<usize>,
        label: impl Fn(&str, &str) -> Option<String>,
    ) -> Vec<SourceLine> {
        let mut source_lines = SourceLines::new(source);
        let start = source_lines.starts[lines.start];
        let end = source_lines
            .starts
            .get(lines.end)
            .copied()
            .unwrap_or(source.len());

        let options = parser_options();
        let parser_source = normalize_tex_delimiters(source, options);
        let mut renderer = Renderer {
            source,
            width,
            keep_source_lines: true,
            ..Renderer::default()
        };

        // Parse the whole document for reference definitions. Render complete intersecting
        // blocks so a window starting inside a list or fence inherits its context.
        let mut depth = 0;
        let mut include_block = false;
        let mut replacing_label = false;
        for (event, range) in Parser::new_ext(&parser_source, options).into_offset_iter() {
            if depth == 0 {
                if range.start >= end {
                    break;
                }
                include_block = range.end > start;
            }

            match event {
                Event::Start(_) => depth += 1,
                Event::End(_) => depth -= 1,
                _ => {}
            }

            if !include_block {
                continue;
            }

            // Keep the original byte range for editing. Only the rendered label changes.
            if replacing_label {
                if matches!(event, Event::End(TagEnd::Link)) {
                    replacing_label = false;
                }
                continue;
            }

            if matches!(event, Event::Start(Tag::Link { .. })) {
                source_lines
                    .remember_style(range.clone(), Style::new().fg(theme::ACCENT).underlined());
            }

            if let Event::Start(Tag::Link { dest_url, .. }) = &event
                && renderer.destinations.is_empty()
                && !renderer.struck_out()
                && !source[range.clone()].contains('\n')
                && let Some(label) = label(dest_url, &source[range.clone()])
            {
                source_lines.move_to(range.start, renderer.text.len());
                let line = source_lines.current;
                let start = source_lines.starts[line];
                let before = renderer.text.len();
                renderer.write_link(&label, dest_url.to_string());
                source_lines.source_bytes.push((before, range.clone()));
                source_lines.labels[line].push(SourceLabel {
                    bytes: range.start - start..range.end - start,
                    label,
                    destination: dest_url.to_string(),
                });
                replacing_label = true;
                continue;
            }

            let has_content = matches!(
                event,
                Event::Text(_) | Event::Code(_) | Event::InlineMath(_) | Event::DisplayMath(_)
            );
            let before = renderer.text.len();
            source_lines.render(&mut renderer, event, range.clone());
            if has_content
                && renderer.text.len() > before
                && let Some(span) = renderer.styles.last()
                && span.style != Style::default()
            {
                source_lines.remember_style(range, span.style);
            }
        }

        source_lines.rows(source, renderer.finish(), width, lines)
    }

    #[cfg(test)]
    pub(crate) fn linked_rows(self, width: usize) -> Vec<(Line<'static>, Vec<RowLink>)> {
        self.preview_rows(width, false).lines
    }

    pub(crate) fn preview_rows(self, width: usize, fit_labels: bool) -> PreviewRows {
        let ranges = wrapped_ranges(&self.text, width, &self.fitted_row_starts, fit_labels);
        let lines = ranges
            .iter()
            .map(|row| self.linked_row(row.clone(), width))
            .collect();
        let title_padding = self
            .styles
            .iter()
            .filter_map(|span| {
                let start = span.bytes.start;
                let at_start = start == 0 || self.text[..start].ends_with('\n');
                (at_start
                    && span.style.bg == Some(TITLE_BACKGROUND)
                    && self.text[start..].starts_with(' '))
                .then_some(start)
            })
            .collect();
        PreviewRows {
            title_padding,
            text: self.text,
            lines,
            ranges,
        }
    }

    fn linked_row(&self, row: Range<usize>, width: usize) -> (Line<'static>, Vec<RowLink>) {
        let line = styled_row(&self.text, &self.styles, row.start, row.end, width);
        let links = self
            .links
            .iter()
            .filter_map(|link| {
                let start = link.bytes.start.max(row.start);
                let end = link.bytes.end.min(row.end);
                if start >= end {
                    return None;
                }

                let start_column = math::display_width(&self.text[row.start..start]);
                let end_column = math::display_width(&self.text[row.start..end]);
                Some(RowLink {
                    columns: start_column..end_column,
                    destination: link.destination.clone(),
                })
            })
            .collect();

        (line, links)
    }

    pub(crate) fn labeled_rows(
        source: &str,
        width: usize,
        label: impl Fn(&str, &str) -> Option<String>,
    ) -> PreviewRows {
        let markdown = Self::parse_with_options(source, width, Presentation::Document, None, label);
        let fit_labels = !markdown.links.is_empty();
        markdown.preview_rows(width, fit_labels)
    }

    fn parse_with_options(
        source: &str,
        width: usize,
        presentation: Presentation,
        follow: Option<fn(&str) -> bool>,
        label: impl Fn(&str, &str) -> Option<String>,
    ) -> Self {
        let options = parser_options();
        let parser_source = normalize_tex_delimiters(source, options);
        let mut renderer = Renderer {
            source,
            width,
            presentation,
            follow,
            ..Renderer::default()
        };

        let mut events = Parser::new_ext(&parser_source, options).into_offset_iter();
        while let Some((event, range)) = events.next() {
            if presentation == Presentation::Chat
                && let Event::Start(Tag::Table(alignments)) = &event
                && renderer.lists.is_empty()
                && renderer.quote_colors.is_empty()
            {
                renderer.chat_table(alignments, &mut events);
                continue;
            }

            if let Event::Start(Tag::Link { dest_url, .. }) = &event
                && renderer.destinations.is_empty()
                && !renderer.struck_out()
                && let Some(label) = label(dest_url, &source[range.clone()])
            {
                renderer.write_link(&label, dest_url.to_string());
                events.find(|(event, _)| matches!(event, Event::End(TagEnd::Link)));
                continue;
            }

            renderer.render(event, range);
        }

        renderer.finish()
    }

    pub(crate) fn literal(source: &str) -> Self {
        let mut renderer = Renderer::default();
        renderer.write(source);
        renderer.finish()
    }
}

struct SourceLines {
    starts: Vec<usize>,
    rendered: Vec<Range<usize>>,
    labels: Vec<Vec<SourceLabel>>,
    source_styles: Vec<Vec<StyledText>>,
    source_bytes: Vec<(usize, Range<usize>)>,
    current: usize,
}

impl SourceLines {
    fn new(source: &str) -> Self {
        let starts: Vec<_> = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        let rendered = vec![0..0; starts.len()];

        Self {
            source_bytes: Vec::new(),
            labels: (0..starts.len()).map(|_| Vec::new()).collect(),
            source_styles: vec![Vec::new(); starts.len()],
            starts,
            rendered,
            current: 0,
        }
    }

    fn remember_style(&mut self, bytes: Range<usize>, mut style: Style) {
        // A title's inverse ink belongs on its original fill. Use the title
        // color as ink instead when a selection supplies the background.
        if style.fg == Some(TITLE_TEXT) && style.bg == Some(TITLE_BACKGROUND) {
            style.fg = Some(TITLE_BACKGROUND);
        }
        style.bg = None;

        let first = self.starts.partition_point(|&start| start <= bytes.start) - 1;
        for line in first..self.starts.len() {
            let start = self.starts[line];
            if start >= bytes.end {
                break;
            }

            let end = self.starts.get(line + 1).map_or(bytes.end, |next| next - 1);
            let range = bytes.start.max(start)..bytes.end.min(end);
            if !range.is_empty() {
                self.source_styles[line].push(StyledText {
                    bytes: range.start - start..range.end - start,
                    style,
                });
            }
        }
    }

    fn render<'a>(&mut self, renderer: &mut Renderer<'a>, event: Event<'a>, range: Range<usize>) {
        let offset = match event {
            Event::End(_) => range.end.saturating_sub(1),
            _ => range.start,
        };
        self.move_to(offset, renderer.text.len());

        // Fenced code and HTML can deliver several physical lines in one event.
        if let Event::Text(text) | Event::Html(text) = &event
            && text.contains('\n')
            && self
                .starts
                .get(self.current + 1)
                .is_some_and(|&next| next <= range.end)
        {
            let mut line = self.current;
            for chunk in text.split_inclusive('\n') {
                self.move_to(self.starts[line], renderer.text.len());
                let before = renderer.text.len();
                renderer.write(chunk);
                let start = self.starts[line];
                let end = self
                    .starts
                    .get(line + 1)
                    .copied()
                    .unwrap_or(renderer.source.len());
                self.map_text(renderer, before, start..end, chunk);
                line = (line + 1).min(self.starts.len() - 1);
            }
            return;
        }

        let before = renderer.text.len();
        if let Event::InlineMath(body) | Event::DisplayMath(body) = &event {
            let body = body.clone();
            renderer.render(event, range.clone());
            let rendered = renderer.text[before..].trim();
            if !rendered.is_empty() && renderer.source[range.clone()].contains(rendered) {
                self.map_text(renderer, before, range, rendered);
            } else if !rendered.is_empty() {
                // Transformed math has no one-to-one glyph mapping. Select the
                // expression as a unit, leaving its delimiters intact.
                let original = &renderer.source[range.clone()];
                let bytes = match original.find(body.as_ref()) {
                    Some(start) => range.start + start..range.start + start + body.len(),
                    None => range,
                };
                self.source_bytes.push((before, bytes));
            }
            return;
        }

        let content = match &event {
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) | Event::Code(text) => {
                Some(text.clone())
            }
            _ => None,
        };
        renderer.render(event, range.clone());
        if let Some(text) = content {
            self.map_text(renderer, before, range, &text);
        } else if before < renderer.text.len() {
            self.source_bytes.push((before, offset..offset + 1));
        }
    }

    // Parser offsets survive hidden delimiters and decoded entities. Text is
    // written after any generated prefix, with each tab expanded by write().
    fn map_text(
        &mut self,
        renderer: &Renderer<'_>,
        before: usize,
        range: Range<usize>,
        text: &str,
    ) {
        let rendered = &renderer.text[before..];
        if rendered.is_empty() {
            return;
        }
        let original = &renderer.source[range.clone()];
        let entity = original.starts_with('&') && original.ends_with(';') && text != original;
        let Some(start) = original.find(text).filter(|_| !entity) else {
            self.source_bytes.push((before, range));
            return;
        };

        let mut end = renderer.text.len();
        let first = self.source_bytes.len();
        for (byte, ch) in text.char_indices().rev() {
            let width = match ch {
                '\t' => TAB_SPACES.len(),
                '\n' => 1,
                ch if ch.is_control() => '�'.len_utf8(),
                _ => ch.len_utf8(),
            };
            end = end.saturating_sub(width).max(before);
            let source = range.start + start + byte;
            self.source_bytes
                .push((end, source..source + ch.len_utf8()));
        }
        self.source_bytes[first..].reverse();
    }

    fn move_to(&mut self, source_offset: usize, rendered_offset: usize) {
        let line = self.starts.partition_point(|&start| start <= source_offset) - 1;
        if line > self.current {
            self.rendered[self.current].end = rendered_offset;
            self.rendered[line].start = rendered_offset;
            self.current = line;
        }
    }

    fn rows(
        mut self,
        source: &str,
        markdown: Markdown,
        width: usize,
        lines: Range<usize>,
    ) -> Vec<SourceLine> {
        self.rendered[self.current].end = markdown.text.len();
        lines
            .map(|line| {
                let links = std::mem::take(&mut self.labels[line]);
                let source_styles = std::mem::take(&mut self.source_styles[line]);
                let range = self.rendered[line].clone();
                let slice = &markdown.text[range.clone()];
                let text = slice.trim_matches('\n');
                if text.is_empty() {
                    return SourceLine {
                        columns: vec![Vec::new()],
                        rows: vec![(Line::default(), Vec::new())],
                        links,
                        source_styles,
                    };
                }

                let start = range.start + slice.len() - slice.trim_start_matches('\n').len();
                let end = start + text.len();
                let fitted_rows: Vec<_> = markdown
                    .fitted_row_starts
                    .iter()
                    .copied()
                    .filter(|offset| (start..end).contains(offset))
                    .map(|offset| offset - start)
                    .collect();

                let line_start = self.starts[line];
                let line_end = self
                    .starts
                    .get(line + 1)
                    .map_or(source.len(), |next| next - 1);
                let offsets: Vec<_> = source[line_start..line_end]
                    .char_indices()
                    .map(|(byte, _)| line_start + byte)
                    .collect();
                let mut rows = Vec::new();
                let mut columns = Vec::new();
                for row in wrapped_ranges(text, width, &fitted_rows, !links.is_empty()) {
                    let mut cells = Vec::new();
                    for (byte, glyph) in text[row.clone()].grapheme_indices(true) {
                        let rendered = start + row.start + byte;
                        let index = self
                            .source_bytes
                            .partition_point(|&(offset, _)| offset <= rendered);
                        let bytes = self.source_bytes[..index]
                            .last()
                            .map_or(line_start..line_start, |(_, bytes)| bytes.clone());
                        let first = offsets.partition_point(|&offset| offset < bytes.start);
                        let end = offsets.partition_point(|&offset| offset < bytes.end);
                        cells.extend(std::iter::repeat_n(
                            first..end,
                            usize::from(glyph.cell_width()),
                        ));
                    }
                    columns.push(cells);
                    rows.push(markdown.linked_row(start + row.start..start + row.end, width));
                }

                SourceLine {
                    columns,
                    rows,
                    links,
                    source_styles,
                }
            })
            .collect()
    }
}

pub(crate) fn parser_options() -> Options {
    Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
}

/// CommonMark treats TeX's bracket delimiters as escaped punctuation. Only
/// translate matching escapes in prose, leaving code and link destinations intact.
fn normalize_tex_delimiters(source: &str, options: Options) -> Cow<'_, str> {
    if !source.contains(r"\(") && !source.contains(r"\[") {
        return Cow::Borrowed(source);
    }

    let mut normalized = Cow::Borrowed(source);
    let mut opening = None;
    let mut in_source_label = false;

    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Text(_) => {}
            Event::Start(Tag::Link { dest_url, .. }) => {
                in_source_label = dest_url.starts_with("didakt://");
                opening = None;
                continue;
            }
            Event::End(TagEnd::Link) => {
                in_source_label = false;
                opening = None;
                continue;
            }
            // Operators such as a*b*c can resemble emphasis inside a formula.
            Event::SoftBreak
            | Event::HardBreak
            | Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
            | Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough) => continue,
            _ => {
                opening = None;
                continue;
            }
        }

        let Some((start, delimiter)) =
            tex_delimiter_at_text_start(source, range.start, in_source_label)
        else {
            continue;
        };

        match delimiter {
            r"\(" => opening = Some((start, r"\)")),
            r"\[" => opening = Some((start, r"\]")),
            closing => {
                let Some((open, expected)) = opening.take() else {
                    continue;
                };
                if closing != expected {
                    continue;
                }

                let open_end = open + closing.len();
                let body = &source[open_end..start];
                // A raw dollar at either edge can merge into the replacement delimiter.
                if body.starts_with('$') || ends_with_unescaped_dollar(body) {
                    continue;
                }

                // Two dollars keep byte offsets identical so the renderer
                // can recover the original math mode and delimiters.
                let text = normalized.to_mut();
                text.replace_range(open..open_end, "$$");
                text.replace_range(start..start + closing.len(), "$$");
            }
        }
    }

    normalized
}

fn ends_with_unescaped_dollar(body: &str) -> bool {
    let Some(prefix) = body.strip_suffix('$') else {
        return false;
    };

    let backslashes = prefix
        .bytes()
        .rev()
        .take_while(|&byte| byte == b'\\')
        .count();
    backslashes.is_multiple_of(2)
}

fn tex_delimiter_at_text_start(
    source: &str,
    offset: usize,
    in_source_label: bool,
) -> Option<(usize, &str)> {
    // CommonMark omits the consumed backslash from the text event's range.
    let start = offset.checked_sub(1)?;
    let delimiter = source.get(start..=offset)?;

    // Generated source labels escape literal title brackets.
    match delimiter {
        r"\[" | r"\]" if in_source_label => None,
        r"\(" | r"\[" | r"\)" | r"\]" => Some((start, delimiter)),
        _ => None,
    }
}

#[derive(Default)]
struct Renderer<'a> {
    source: &'a str,
    width: usize,
    presentation: Presentation,
    keep_source_lines: bool,
    text: String,
    styles: Vec<StyledText>,
    fitted_row_starts: Vec<usize>,
    chat_prefixes: Vec<Range<usize>>,
    style_stack: Vec<Style>,
    destinations: Vec<Destination<'a>>,
    links: Vec<RenderedLink>,
    follow: Option<fn(&str) -> bool>,
    lists: Vec<ListLevel>,
    quote_colors: Vec<Color>,
    pending_breaks: usize,
    pending_heading: Option<HeadingLevel>,
    table_cells: usize,
    visible_fence: Option<VisibleFence<'a>>,
}

struct ListLevel {
    next_number: Option<u64>,
    indent: usize,
}

struct Destination<'a> {
    text: CowStr<'a>,
    label_start: usize,
    image: bool,
    followed: bool,
}

struct VisibleFence<'a> {
    opening: &'a str,
    opening_markers: &'a str,
    content_end: usize,
    content: String,
    is_mermaid: bool,
}

impl<'a> Renderer<'a> {
    fn render(&mut self, event: Event<'a>, range: Range<usize>) {
        // A streamed heading marker alone should not reveal an empty reply.
        if let Some(level) = self.pending_heading.take() {
            if matches!(event, Event::End(TagEnd::Heading(_))) {
                return;
            }

            self.start_heading(level);
        }

        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag, range.end),
            Event::Text(text) => {
                if let Some(fence) = &mut self.visible_fence {
                    fence.content_end = range.end;
                    fence.content.push_str(&text);
                } else {
                    let in_source_label = self.destinations.last().is_some_and(|destination| {
                        !destination.image && destination.text.starts_with("didakt://")
                    });
                    if tex_delimiter_at_text_start(self.source, range.start, in_source_label)
                        .is_some()
                    {
                        self.write("\\");
                    }
                    self.write(&text);
                }
            }
            Event::Html(text) | Event::InlineHtml(text) => self.write(&text),
            Event::Code(code) => self.write_styled(&code, code_style()),
            Event::InlineMath(body) => self.write_math(&body, MathMode::Inline, range),
            Event::DisplayMath(body) => {
                let mode = if self.source[range.clone()].starts_with(r"\(") {
                    MathMode::Inline
                } else if self.lists.is_empty() && self.quote_colors.is_empty() {
                    MathMode::Display
                } else {
                    MathMode::NestedDisplay
                };
                self.write_math(&body, mode, range);
            }
            Event::SoftBreak | Event::HardBreak => self.write("\n"),
            Event::Rule => {
                self.space_after_block();
                self.write("───");
                self.space_after_block();
            }
            Event::TaskListMarker(checked) => {
                self.write(if checked { "[x] " } else { "[ ] " });
            }
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'a>, range: Range<usize>) {
        match tag {
            Tag::Heading { level, .. } => self.pending_heading = Some(level),
            Tag::BlockQuote(kind) => self.start_quote(kind),
            Tag::CodeBlock(kind) => self.start_code_block(kind, range),
            Tag::List(first) => {
                if !self.lists.is_empty() && !self.text.is_empty() {
                    self.pending_breaks = 1;
                }
                self.lists.push(ListLevel {
                    next_number: first,
                    indent: LIST_INDENT.len(),
                });
            }
            Tag::Item => self.start_item(),
            Tag::Emphasis => self.push_style(Style::new().add_modifier(Modifier::ITALIC)),
            Tag::Strong => {
                let mut style = Style::new().bold();
                if self.presentation == Presentation::Chat {
                    style = style.fg(theme::CHAT_STRONG);
                }

                self.push_style(style);
            }
            Tag::Strikethrough => self.push_style(Style::new().add_modifier(Modifier::CROSSED_OUT)),
            Tag::Link { dest_url, .. } => self.start_destination(dest_url, true),
            Tag::Image { dest_url, .. } => self.start_destination(dest_url, false),
            Tag::TableHead => {
                self.table_cells = 0;
                self.push_style(Style::new().add_modifier(Modifier::BOLD));
            }
            Tag::TableRow => self.table_cells = 0,
            Tag::TableCell => {
                if self.table_cells > 0 {
                    self.write(" | ");
                }
                self.table_cells += 1;
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd, offset: usize) {
        match tag {
            TagEnd::Heading(_) => {
                self.style_stack.pop();
                self.space_after_block();
            }
            TagEnd::Paragraph | TagEnd::HtmlBlock | TagEnd::Table => self.space_after_block(),
            TagEnd::BlockQuote(_) => {
                self.quote_colors.pop();
                self.space_after_block();
            }
            TagEnd::CodeBlock => {
                self.finish_visible_fence(offset);
                self.style_stack.pop();
                self.space_after_block();
            }
            TagEnd::List(_) => {
                self.lists.pop();
                if self.lists.is_empty() {
                    self.space_after_block();
                } else {
                    self.pending_breaks = 1;
                }
            }
            TagEnd::Item | TagEnd::TableRow => self.pending_breaks = 1,
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.style_stack.pop();
            }
            TagEnd::Link | TagEnd::Image => self.end_destination(),
            TagEnd::TableHead => {
                self.style_stack.pop();
                self.pending_breaks = 1;
            }
            _ => {}
        }
    }

    fn start_heading(&mut self, level: HeadingLevel) {
        if self.presentation == Presentation::Chat {
            let color = match level {
                HeadingLevel::H1 | HeadingLevel::H2 => theme::ACCENT,
                _ => theme::REFERENCE_TEXT,
            };
            self.push_style(Style::new().fg(color).bold());
            return;
        }

        if level == HeadingLevel::H1 {
            self.push_style(Style::new().fg(TITLE_TEXT).bg(TITLE_BACKGROUND).bold());
            self.write(" ");
            return;
        }

        let style = if level == HeadingLevel::H6 {
            Style::new().fg(MINOR_HEADING_TEXT)
        } else {
            Style::new().fg(SECTION_TEXT).bold()
        };

        self.push_style(style);
        let markers = "#".repeat(level as usize);
        self.write(&format!("{markers} "));
    }

    fn start_quote(&mut self, kind: Option<BlockQuoteKind>) {
        self.space_after_block();
        let Some(kind) = kind else {
            self.quote_colors.push(theme::MUTED);
            return;
        };

        let (label, color) = match kind {
            BlockQuoteKind::Note => ("Note", theme::ACCENT),
            BlockQuoteKind::Tip => ("Tip", theme::TEAL),
            BlockQuoteKind::Important => ("Important", theme::LAVENDER),
            BlockQuoteKind::Warning => ("Warning", theme::ERROR),
            BlockQuoteKind::Caution => ("Caution", theme::ERROR),
        };
        self.quote_colors.push(color);
        self.write_styled(label, Style::new().fg(color).add_modifier(Modifier::BOLD));
        self.pending_breaks = 1;
    }

    fn start_code_block(&mut self, kind: CodeBlockKind<'a>, range: Range<usize>) {
        self.space_after_block();
        self.push_style(code_style());

        let CodeBlockKind::Fenced(info) = kind else {
            return;
        };
        let block = &self.source[range.clone()];
        // Chat keeps the same fence rows during streaming and after validation.
        let is_mermaid = info.split_whitespace().next() == Some("mermaid");
        if self.keep_source_lines || (!is_mermaid && self.presentation == Presentation::Document) {
            return;
        }

        let opening = block
            .lines()
            .next()
            .expect("fenced code has an opening line");
        let marker = opening.as_bytes()[0];
        let marker_count = opening.bytes().take_while(|&byte| byte == marker).count();
        self.visible_fence = Some(VisibleFence {
            opening,
            opening_markers: &opening[..marker_count],
            content_end: range.start + opening.len(),
            content: String::new(),
            is_mermaid,
        });
    }

    fn finish_visible_fence(&mut self, offset: usize) {
        let Some(fence) = self.visible_fence.take() else {
            return;
        };

        // CommonMark also ends an unfinished block at EOF. Look for real closing markers
        // after its last text event so a partial delimiter remains part of the source.
        let closing = fence.closing_marker(self.source, offset);
        if fence.is_mermaid
            && closing.is_some()
            && let Ok(diagram) = crate::mermaid::render(&fence.content, self.block_width())
        {
            self.write(&diagram);
            return;
        }

        self.write(fence.opening);
        if !fence.content.is_empty() {
            self.pending_breaks = 1;
            self.write(&fence.content);
        }
        if let Some(closing) = closing {
            self.pending_breaks = 1;
            self.write(closing);
        }
    }

    fn start_item(&mut self) {
        self.flush_breaks();
        let start = self.text.len();
        let Some((current, ancestors)) = self.lists.split_last_mut() else {
            return;
        };

        let indent = " ".repeat(ancestors.iter().map(|level| level.indent).sum());
        let marker = match &mut current.next_number {
            Some(number) => {
                let marker = format!("{number}. ");
                *number = number.saturating_add(1);
                marker
            }
            None => "• ".into(),
        };

        if self.presentation == Presentation::Chat {
            current.indent = usize::from(marker.as_str().cell_width());
        }

        self.write_quote_prefix();
        self.append(&indent);

        if self.presentation == Presentation::Chat {
            self.push_style(Style::new().fg(theme::REFERENCE_TEXT));
            self.append(&marker);
            self.style_stack.pop();
            self.chat_prefixes.push(start..self.text.len());
        } else {
            self.append(&marker);
        }
    }

    fn struck_out(&self) -> bool {
        self.style_stack
            .last()
            .is_some_and(|style| style.add_modifier.contains(Modifier::CROSSED_OUT))
    }

    fn write_link(&mut self, label: &str, destination: String) {
        self.flush_breaks();
        self.write_prefix();
        let start = self.text.len();
        self.write_styled(label, Style::new().fg(theme::ACCENT).underlined());
        self.links.push(RenderedLink {
            bytes: start..self.text.len(),
            destination,
        });
    }

    fn start_destination(&mut self, text: CowStr<'a>, clickable: bool) {
        self.flush_breaks();
        self.write_prefix();

        let style = if clickable {
            Style::new()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::UNDERLINED)
        } else {
            Style::new()
        };

        let followed = clickable
            && !self.struck_out()
            && self.follow.is_some_and(|follow| follow(&text))
            && !self.destinations.iter().any(|parent| parent.image);
        self.push_style(style);
        self.destinations.push(Destination {
            text,
            label_start: self.text.len(),
            image: !clickable,
            followed,
        });
    }

    fn end_destination(&mut self) {
        let Some(destination) = self.destinations.pop() else {
            return;
        };
        let label = &self.text[destination.label_start..];

        if label.is_empty() {
            self.write(&destination.text);
        } else if !destination.followed
            && !destination.text.is_empty()
            && label != destination.text.as_ref()
        {
            self.write(" (");
            self.write(&destination.text);
            self.write(")");
        }

        if destination.followed {
            self.links.push(RenderedLink {
                bytes: destination.label_start..self.text.len(),
                destination: destination.text.into_string(),
            });
        }
        self.style_stack.pop();
    }

    fn push_style(&mut self, style: Style) {
        let parent = self.style_stack.last().copied().unwrap_or_default();
        self.style_stack.push(parent.patch(style));
    }

    fn space_after_block(&mut self) {
        self.pending_breaks = BLOCK_BREAKS;
    }

    fn flush_breaks(&mut self) {
        let pending = std::mem::take(&mut self.pending_breaks);
        if pending == 0 || self.text.is_empty() {
            return;
        }

        let existing = self
            .text
            .bytes()
            .rev()
            .take(pending)
            .take_while(|&byte| byte == b'\n')
            .count();
        self.append(&"\n".repeat(pending - existing));
    }

    fn write_prefix(&mut self) {
        if self.text.is_empty() || self.text.ends_with('\n') {
            let start = self.text.len();
            self.write_quote_prefix();
            let indent = " ".repeat(self.list_indent());
            self.append(&indent);

            if self.presentation == Presentation::Chat && self.text.len() > start {
                self.chat_prefixes.push(start..self.text.len());
            }
        }
    }

    fn write_quote_prefix(&mut self) {
        for index in 0..self.quote_colors.len() {
            let color = self.quote_colors[index];
            self.push_style(Style::new().fg(color));
            self.append(QUOTE_INDENT);
            self.style_stack.pop();
        }
    }

    fn write_styled(&mut self, text: &str, style: Style) {
        self.push_style(style);
        self.write(text);
        self.style_stack.pop();
    }

    fn write_math(&mut self, body: &str, mode: MathMode, range: Range<usize>) {
        let style = Style::new().fg(theme::TEAL);
        let inline = mode.is_inline();
        let mode = match (self.presentation, mode) {
            (Presentation::Chat, MathMode::Inline) => MathMode::ChatInline,
            (Presentation::Chat, MathMode::Display) => MathMode::ChatDisplay,
            _ => mode,
        };

        let (open, close) = match self.source[range.clone()].get(..2) {
            Some(r"\(") => (r"\(", r"\)"),
            Some(r"\[") => (r"\[", r"\]"),
            Some("$$") => ("$$", "$$"),
            _ if inline => ("$", "$"),
            _ => ("$$", "$$"),
        };

        // A lone dollar beside the event can belong to an unfinished display opener or closer.
        let complete_delimiters = open.starts_with('\\')
            || (!self.source[..range.start].ends_with('$')
                && !self.source[range.end..].starts_with('$'));

        if complete_delimiters && let Some(layout) = math::render(body, mode) {
            let width = layout
                .required_width
                .unwrap_or_else(|| math::display_width(&layout.text));
            let available = self.block_width();

            if width <= available && (!inline || !layout.text.contains('\n')) {
                if inline {
                    self.write_styled(&layout.text, style);
                } else {
                    self.write_display_math(&layout.text, (available - width) / 2, style);
                }
                return;
            }
        }

        // The parser retains TeX escapes and strips surrounding quote or list markers.
        let source = format!("{open}{body}{close}");
        self.write_styled(&source, style);
    }

    fn write_display_math(&mut self, text: &str, left_padding: usize, style: Style) {
        self.space_after_block();
        self.flush_breaks();
        let padding = " ".repeat(left_padding);

        for (index, line) in text.lines().enumerate() {
            if index > 0 {
                self.append("\n");
            }

            let line = line.trim_end();
            if line.is_empty() {
                // Leave separators blank even inside quotes and lists.
                continue;
            }

            self.fitted_row_starts.push(self.text.len());
            self.write_styled(&format!("{padding}{line}"), style);
        }

        self.space_after_block();
    }

    fn list_indent(&self) -> usize {
        self.lists.iter().map(|level| level.indent).sum()
    }

    fn block_width(&self) -> usize {
        let quotes = self.quote_colors.len() * usize::from(QUOTE_INDENT.cell_width());
        self.width.saturating_sub(quotes + self.list_indent())
    }

    fn write(&mut self, text: &str) {
        self.flush_breaks();

        for line in text.split_inclusive('\n') {
            if line != "\n" && line != "\r\n" {
                self.write_prefix();
            }

            // Terminal control characters in provider text and HTML stay inert.
            let mut start = 0;
            for (index, character) in line.char_indices() {
                if character == '\n' || !character.is_control() {
                    continue;
                }

                self.append(&line[start..index]);
                match character {
                    '\t' => self.append(TAB_SPACES),
                    '\r' if &line[index..] == "\r\n" => {}
                    _ => self.append("�"),
                }
                start = index + character.len_utf8();
            }
            self.append(&line[start..]);
        }
    }

    fn append(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }

        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        let style = self.style_stack.last().copied().unwrap_or_default();

        if let Some(previous) = self.styles.last_mut()
            && previous.style == style
        {
            previous.bytes.end = end;
        } else {
            self.styles.push(StyledText {
                bytes: start..end,
                style,
            });
        }
    }

    fn finish(mut self) -> Markdown {
        // A style boundary can fall between a base character and a combining mark.
        // Keep each displayed grapheme together and give it the style of its first character.
        let mut boundaries = self
            .text
            .grapheme_indices(true)
            .map(|(byte, _)| byte)
            .peekable();
        let mut start = 0;

        for span in &mut self.styles {
            while boundaries.next_if(|byte| *byte < span.bytes.end).is_some() {}

            let end = boundaries.peek().copied().unwrap_or(self.text.len());
            span.bytes = start..end;
            start = end;
        }
        self.styles.retain(|span| !span.bytes.is_empty());

        Markdown {
            text: self.text,
            styles: self.styles,
            fitted_row_starts: self.fitted_row_starts,
            chat_prefixes: self.chat_prefixes,
            links: self.links,
        }
    }
}

fn code_style() -> Style {
    Style::new().fg(theme::TEAL).bg(theme::ELEVATED)
}

impl VisibleFence<'_> {
    fn closing_marker<'a>(&self, source: &'a str, block_end: usize) -> Option<&'a str> {
        let suffix = source[self.content_end..block_end].trim_end();
        let line = suffix.lines().last()?;
        let marker = line.trim_start_matches([' ', '\t', '>']);

        if marker.starts_with(self.opening_markers)
            && marker
                .bytes()
                .all(|byte| byte == self.opening_markers.as_bytes()[0])
        {
            Some(marker)
        } else {
            None
        }
    }
}

pub(crate) fn wrap_text(
    text: &str,
    width: usize,
    styles: &[StyledText],
    fitted_row_starts: &[usize],
) -> Vec<Line<'static>> {
    wrapped_ranges(text, width, fitted_row_starts, false)
        .into_iter()
        .map(|bytes| styled_row(text, styles, bytes.start, bytes.end, width))
        .collect()
}

pub(crate) fn wrapped_ranges(
    text: &str,
    width: usize,
    fitted_row_starts: &[usize],
    fit_labels: bool,
) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let mut line_start = 0;
    let options = textwrap::Options::new(width)
        .word_splitter(textwrap::WordSplitter::NoHyphenation)
        .break_words(false);

    // Balanced wrapping may move a page number onto the next line even when the
    // entire label fits. Fill the row first when labels were sized for this pane.
    let options = if fit_labels {
        options.wrap_algorithm(textwrap::WrapAlgorithm::FirstFit)
    } else {
        options
    };

    for physical_line in text.split_inclusive('\n') {
        let paragraph = physical_line.trim_end_matches('\n');
        if fitted_row_starts.binary_search(&line_start).is_ok() {
            // Preserve math rows already fitted to the terminal's grapheme widths.
            rows.push(line_start..line_start + paragraph.len());
        } else {
            for bytes in paragraph_rows(paragraph, &options) {
                rows.push(line_start + bytes.start..line_start + bytes.end);
            }
        }

        line_start += physical_line.len();
    }

    rows
}

fn paragraph_rows(paragraph: &str, options: &textwrap::Options<'_>) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let mut source_graphemes = paragraph.grapheme_indices(true).peekable();
    let mut next_byte = 0;

    for wrapped in textwrap::wrap(paragraph, options) {
        // With no inserted hyphens or indentation, each wrapped row is a source slice.
        let skipped = paragraph[next_byte..]
            .find(wrapped.as_ref())
            .expect("wrapped transcript text is a source slice");
        let start = next_byte + skipped;
        let end = start + wrapped.len();
        next_byte = end;

        // Skip only whole clusters when word wrapping has trimmed whitespace.
        while source_graphemes
            .next_if(|(offset, grapheme)| offset + grapheme.len() <= start)
            .is_some()
        {}
        let graphemes =
            std::iter::from_fn(|| source_graphemes.next_if(|(offset, _)| *offset < end));
        append_grapheme_rows(&mut rows, graphemes, options.width);
    }

    if rows.is_empty() {
        rows.push(0..0);
    }

    rows
}

fn append_grapheme_rows<'a>(
    rows: &mut Vec<Range<usize>>,
    graphemes: impl Iterator<Item = (usize, &'a str)>,
    width: usize,
) {
    let mut graphemes = graphemes.peekable();
    let Some(&(start, _)) = graphemes.peek() else {
        return;
    };

    let mut current = start..start;
    let mut columns = 0;

    for (offset, grapheme) in graphemes {
        let grapheme_width = usize::from(grapheme.cell_width());
        if columns > 0 && columns + grapheme_width > width {
            rows.push(current);
            current = offset..offset;
            columns = 0;
        }

        current.end = offset + grapheme.len();
        columns += grapheme_width;
    }

    rows.push(current);
}

fn styled_row(
    text: &str,
    styles: &[StyledText],
    start: usize,
    end: usize,
    width: usize,
) -> Line<'static> {
    if styles.is_empty() {
        return Line::raw(text[start..end].to_owned());
    }

    let first = styles.partition_point(|span| span.bytes.end <= start);
    let spans = styles[first..]
        .iter()
        .take_while(|span| span.bytes.start < end)
        .map(|span| {
            let start = span.bytes.start.max(start);
            let end = span.bytes.end.min(end);

            Span::styled(text[start..end].to_owned(), span.style)
        })
        .collect::<Vec<_>>();
    let mut line = Line::from(spans);

    // Glow fills wrapped title rows and leaves a single cell after the
    // final word. Add padding after wrapping so links never include it.
    let is_title = line
        .spans
        .iter()
        .any(|span| span.style.bg == Some(TITLE_BACKGROUND));
    if is_title {
        let remaining = width.saturating_sub(line.width());
        let continues = end < text.len() && !text[end..].starts_with('\n');
        let padding = if continues {
            remaining
        } else {
            remaining.min(1)
        };

        if padding > 0 {
            line.push_span(Span::styled(
                " ".repeat(padding),
                Style::new().bg(TITLE_BACKGROUND),
            ));
        }
    }

    line
}

#[cfg(test)]
mod source_line_tests {
    use super::*;

    #[test]
    fn section_markers_and_styles_survive_wrapping_in_previews_and_hybrid_notes() {
        let width = 14;

        for level in 2..=6 {
            let markers = "#".repeat(level);
            let source = format!("{markers} Survey findings");
            let preview = Markdown::parse(&source, width).rows(width);
            let hybrid = Markdown::rows_by_source_line(&source, width, 0..1);

            assert_eq!(hybrid[0], preview);
            assert_eq!(preview.len(), 2);
            assert_eq!(preview[0].to_string(), format!("{markers} Survey"));
            assert_eq!(preview[1].to_string(), "findings");

            let style = preview[0].spans[0].style;
            assert_eq!(preview[1].spans[0].style, style);

            let expected = if level == 6 {
                Style::new().fg(MINOR_HEADING_TEXT)
            } else {
                Style::new().fg(SECTION_TEXT).bold()
            };
            assert_eq!(style, expected);
        }
    }

    #[test]
    fn wrapped_titles_fill_the_first_row_and_pad_after_inline_code() {
        let width = 12;
        let rows = Markdown::parse("# Survey results `x`", width).rows(width);

        assert_eq!(rows[0].to_string(), " Survey     ");
        assert_eq!(rows[1].to_string(), "results x ");
        assert_eq!(
            rows[1].spans.last().unwrap().style.bg,
            Some(TITLE_BACKGROUND)
        );
    }

    #[test]
    fn a_full_title_does_not_wrap_its_padding_or_color_the_setext_delimiter() {
        let source = "Title\n=====";
        let rows = Markdown::rows_by_source_line(source, 6, 0..2);

        assert_eq!(rows[0].len(), 1);
        assert_eq!(rows[0][0].to_string(), " Title");
        assert_eq!(rows[1], [Line::default()]);
    }

    #[test]
    fn heading_markers_alone_do_not_start_a_streamed_reply() {
        for source in ["# ", "## ", "###### "] {
            assert!(Markdown::parse_partial(source, 40).text.is_empty());
        }
    }

    #[test]
    fn notebook_citation_brackets_are_literal_between_real_formulas() {
        let destination = "didakt://arxiv/astro-ph%2F0601001/v1";
        let source = format!(r"\(a+b\) [Atlas \[x\], 1970]({destination}) \[c+d\]");

        for width in [28, 96] {
            let markdown = Markdown::parse_linked(&source, width, |_| true);
            let rows = markdown.linked_rows(width);
            let (line, links) = &rows[0];

            assert_eq!(line.to_string().trim_end(), "a+b Atlas [x], 1970");
            assert_eq!(links.len(), 1);
            assert_eq!(links[0].destination, destination);
            assert_eq!(links[0].columns, 4..19);

            let (formula, links) = rows.last().unwrap();
            assert_eq!(formula.to_string().trim(), "c+d");
            assert!(formula.to_string().starts_with(' '));
            assert!(links.is_empty());
        }
    }

    #[test]
    fn title_padding_and_section_markers_keep_links_on_their_labels() {
        let width = 40;
        let source = "# See [plot](paper)\n## See [plot](paper)";
        let markdown = Markdown::parse_linked(source, width, |_| true);
        let rows = markdown.linked_rows(width);
        let (title, title_links) = &rows[0];

        assert_eq!(title.to_string(), " See plot ");
        let title_style = title.spans[0].style;
        assert_eq!(title_style.bg, Some(TITLE_BACKGROUND));
        assert_eq!(title_style.add_modifier, Modifier::BOLD);

        let link_style = title.spans[1].style;
        assert!(link_style.add_modifier.contains(Modifier::UNDERLINED));
        assert_eq!(title_links[0].columns, 5..9);

        let (section, section_links) = &rows[2];
        assert_eq!(section.to_string(), "## See plot");
        assert_eq!(section_links[0].columns, 7..11);
    }

    #[test]
    fn emphasis_composes_with_strong_and_links_without_leaking_into_code() {
        let source = "- *one* _two_ **three** ***four*** `*five*` [_six_](paper)";
        let width = 60;
        let markdown = Markdown::parse_linked(source, width, |_| true);
        let rows = markdown.linked_rows(width);
        let (line, links) = &rows[0];

        assert_eq!(line.to_string(), "• one two three four *five* six");

        let style = |word: &str| {
            line.spans
                .iter()
                .find(|span| span.content == word)
                .unwrap()
                .style
        };

        assert_eq!(style("one").add_modifier, Modifier::ITALIC);
        assert_eq!(style("two"), style("one"));
        assert_eq!(style("three").add_modifier, Modifier::BOLD);
        assert_eq!(
            style("four").add_modifier,
            Modifier::BOLD | Modifier::ITALIC
        );
        assert_eq!(style("*five*"), code_style());

        assert_eq!(
            style("six").add_modifier,
            Modifier::UNDERLINED | Modifier::ITALIC
        );
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].destination, "paper");
        assert_eq!(links[0].columns, 28..31);
    }

    #[test]
    fn windows_match_full_rows_inside_blocks_and_across_reference_definitions() {
        let source = concat!(
            "# Survey\n\n",
            "1. **First**\n",
            "2. [Second][plot]\n",
            "   - nested item\n\n",
            "```rust\n",
            "    let signal = 1;\n",
            "    let noise = 2;\n",
            "```\n\n",
            "> A quote\n",
            "> over two lines\n\n",
            "[plot]: https://example.org/figure\n",
        );
        let count = source.split('\n').count();
        let width = 12;
        let full = Markdown::rows_by_source_line(source, width, 0..count);

        for (line, expected) in full.iter().enumerate() {
            let window = Markdown::rows_by_source_line(source, width, line..line + 1);
            assert_eq!(&window[0], expected, "source line {line}");
        }
    }

    #[test]
    fn keeps_wrapped_rows_and_blank_lines_at_their_source_line() {
        let source =
            "# Heading\n\n**first** second third\nsoft break\n\n```\n  alpha\n  beta\n```\n";
        let count = source.split('\n').count();
        let lines = Markdown::rows_by_source_line(source, 12, 0..count);
        let text: Vec<Vec<_>> = lines
            .iter()
            .map(|rows| rows.iter().map(ToString::to_string).collect())
            .collect();

        assert_eq!(
            text,
            [
                vec![" Heading "],
                vec![""],
                vec!["first second", "third"],
                vec!["soft break"],
                vec![""],
                vec![""],
                vec!["  alpha"],
                vec!["  beta"],
                vec![""],
                vec![""],
            ]
        );
    }
}
