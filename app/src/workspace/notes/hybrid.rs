use std::{borrow::Cow, collections::HashMap};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::Style,
    widgets::{Clear, Widget},
};
use ratatui_textarea::{CursorMove, DataCursor, TextArea};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    markdown::{Markdown, RowLink, SourceLabel, SourceLine},
    paper::{Paper, PaperId},
    theme,
    workspace::{
        notebook_sources::SourceLink,
        text::{align_caret, byte_at, draw_caret_row, truncate},
    },
};

use super::{draw_editor, editor_widget, gutter, vim::Selection};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Cursor {
    Hidden,
    Block,
    Insert,
}

impl Cursor {
    fn draw(self, frame: &mut Frame, area: Rect, raw: &mut TextArea<'_>) {
        if self == Self::Insert {
            // Keep the insertion point visible even when the terminal hides its caret.
            raw.set_cursor_style(Style::new().fg(theme::GREEN).bold().underlined());
            frame.render_widget(&*raw, area);
        } else {
            draw_editor(frame, area, raw, self == Self::Block);
        }

        // Rendering updates the viewport when only the tail of a long line fits.
        let caret = raw.screen_cursor();
        let (top, left) = raw.scroll_offset();
        let y = caret.row.saturating_sub(usize::from(top));
        if y >= usize::from(area.height) || area.is_empty() {
            return;
        }

        let bounds = Rect::new(area.x, area.y + y as u16, area.width, 1);
        let corrected = draw_joined_glyphs(frame, bounds, raw, caret.row);
        if self != Self::Insert {
            return;
        }

        let column = caret.col.saturating_sub(usize::from(left));
        if let Some(x) = corrected {
            frame.set_cursor_position((x, bounds.y));
        } else if column < usize::from(bounds.width) {
            frame.set_cursor_position((bounds.x + column as u16, bounds.y));
        }
    }
}

fn draw_joined_glyphs(
    frame: &mut Frame,
    bounds: Rect,
    raw: &TextArea<'_>,
    row: usize,
) -> Option<u16> {
    let line = &raw.lines()[raw.cursor().0];
    if line.is_ascii() {
        return None;
    }

    // Use the editor's wrap boundaries and redraw only the active screen row.
    // A joined emoji can also change the screen column of the insertion point.
    let start = raw.screen_to_data(row, 0);
    let end = raw.screen_to_data(row, usize::MAX);
    let text = &line[byte_at(line, start.1)..byte_at(line, end.1)];
    if !text.graphemes(true).any(|glyph| glyph.chars().count() > 1) {
        return None;
    }

    frame.render_widget(Clear, bounds);
    draw_caret_row(frame, bounds, raw, start, text)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LineNumbers {
    Hidden,
    Muted,
    Vim,
}

#[derive(Default)]
pub(super) struct Hybrid {
    pub(super) hits: super::selection::Hits,
    width: u16,
    first_line: usize,
    rendered: Vec<SourceLine>,
    paper: Option<LinkedPaper>,
    pub(super) link_hits: Vec<(Rect, String)>,
    height: u16,
    top_line: usize,
    top_wrap: usize,
    wrapped_line: Option<(usize, TextArea<'static>)>,
}

#[derive(Clone)]
pub(super) struct LinkedPaper {
    id: PaperId,
    title: String,
    pages: Option<usize>,
}

pub(super) fn source_label(
    paper: Option<&LinkedPaper>,
    destination: &str,
    markdown: &str,
    width: usize,
) -> Option<String> {
    let link = SourceLink::parse_destination(destination)?;
    // Keep citation labels readable even when metadata contains Markdown punctuation.
    let mut label = String::new();
    for event in pulldown_cmark::Parser::new(markdown) {
        if let pulldown_cmark::Event::Text(text) | pulldown_cmark::Event::Code(text) = event {
            label.push_str(&text);
        }
    }

    if let Some(paper) = paper
        && link.paper_id() == &paper.id
        && let Some(page) = link.page()
    {
        let fallback = paper.label(&link, width)?;

        // Ordinary page links use the title. Quotes carry their own edition and page range.
        let edition = format!(", {}, PDF ", paper.id);
        let quoted_pages = label.rsplit_once(&edition).map(|(_, pages)| pages);
        let quote = quoted_pages.is_some_and(|pages| {
            pages == format!("p. {page}") || pages.starts_with(&format!("pp. {page}–"))
        });
        if !quote {
            return Some(fallback);
        }
    }

    if label.trim().is_empty() {
        return Some(link.paper_id().to_string());
    }
    Some(label)
}

impl LinkedPaper {
    pub(super) fn new(paper: &Paper, pages: Option<usize>) -> Self {
        let title = paper.title.split_whitespace().collect::<Vec<_>>().join(" ");

        Self {
            id: paper.id.clone(),
            title,
            pages,
        }
    }

    pub(super) fn label(&self, source: &SourceLink, width: usize) -> Option<String> {
        let page = source.page()?;
        if source.paper_id() != &self.id || self.pages.is_some_and(|count| page.get() > count) {
            return None;
        }

        // Cap long titles in wide splits and keep the page number together in narrow ones.
        const MAX_TITLE_COLUMNS: usize = 28;
        let suffix = format!(", p. {page}");
        let title_width = width.saturating_sub(suffix.len()).min(MAX_TITLE_COLUMNS);
        if title_width == 0 {
            return Some(format!("p. {page}"));
        }

        let mut title = truncate(&self.title, title_width);
        if title != self.title
            && let Some(prefix) = title.strip_suffix('…')
            && !self.title[prefix.len()..].starts_with(' ')
            && let Some((words, _)) = prefix.rsplit_once(' ')
        {
            title = format!("{words}…");
        }

        Some(format!("{title}{suffix}"))
    }
}

impl Hybrid {
    pub(super) fn new(paper: &Paper, page_count: Option<usize>) -> Self {
        Self {
            paper: Some(LinkedPaper::new(paper, page_count)),
            ..Self::default()
        }
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        widget: &TextArea<'_>,
        cursor: Cursor,
        numbers: LineNumbers,
        selection: Option<&Selection>,
    ) {
        let vim = numbers == LineNumbers::Vim;
        let gutter =
            gutter::Gutter::new(area, widget.lines().len(), numbers != LineNumbers::Hidden);
        let area = gutter.text;
        self.link_hits.clear();
        self.hits.reset(area);
        self.height = area.height;
        self.update_markdown(widget, area.width);

        // TextArea learns its wrap width during rendering. Use that same width
        // for the editing buffer and the visible projection of its active line.
        let scratch_area = Rect::new(0, 0, area.width, 1);
        let mut scratch = Buffer::empty(scratch_area);
        widget.render(scratch_area, &mut scratch);

        let DataCursor(source_line, column) = widget.cursor();
        let active = source_line - self.first_line;
        let source = &widget.lines()[source_line];

        // Project Standard and Vim selections through the same source rows. The
        // per-line editor only knows the caret row of a multiline selection.
        let standard = widget
            .selection_range()
            .filter(|(start, end)| start != end)
            .map(|(start, end)| Selection::Characters(start.into()..end.into()));
        let selection = selection.or(standard.as_ref());
        let selecting = selection.is_some();
        let labels = if selecting {
            &[][..]
        } else {
            &self.rendered[active].links
        };
        let normal = vim && cursor != Cursor::Insert;
        let (mut source, column, links) = project_links(source, column, labels, normal);

        // TextArea treats punctuation as a separate word. In plain Standard
        // notes, replace only separating spaces in the display copy with line
        // breaks. Each character still corresponds to one source character.
        if !vim && !selecting && links.is_empty() && !source.contains('\t') {
            textwrap::fill_inplace(source.to_mut(), usize::from(area.width));
        }

        // An insertion point just past the right edge needs a cell on the next
        // wrap. Pad only the displayed line, leaving the draft untouched.
        let needs_caret = cursor == Cursor::Insert || !links.is_empty();
        if needs_caret && column == source.chars().count() {
            source.to_mut().push(' ');
        }

        let mut raw = editor_widget(&source);
        (&raw).render(scratch_area, &mut scratch);
        raw.move_cursor(CursorMove::Bottom);
        raw.move_cursor(CursorMove::End);
        let raw_height = raw.screen_cursor().row + 1;
        move_to_column(&mut raw, column);

        let mut selected = self.selected_source(widget, active, selection, &mut scratch);
        let starts = self.row_starts(active, raw_height, &selected);
        let height = usize::from(area.height);
        let offset = self.keep_cursor_visible(&starts, active, raw.screen_cursor().row, height);
        let mut y = area.y;

        for (index, line) in self.rendered.iter().enumerate().skip(self.top_line) {
            let skipped = offset.saturating_sub(starts[index]);
            let remaining = starts[index + 1] - starts[index] - skipped;
            let visible = remaining.min(usize::from(area.bottom() - y)) as u16;
            let line_area = Rect::new(area.x, y, area.width, visible);
            let source = self.first_line + index;
            gutter.draw(frame, line_area, source, skipped, vim && index == active);

            if index == active {
                cursor.draw(frame, line_area, &mut raw);
                self.hits.raw(
                    &raw,
                    source,
                    visible,
                    &links,
                    &line.links,
                    &widget.lines()[source],
                );
                draw_active_links(frame, line_area, &raw, &links, &mut self.link_hits);
                if vim || selecting {
                    gutter::highlight(
                        frame,
                        line_area,
                        &raw,
                        vim,
                        selection,
                        source,
                        &line.source_styles,
                    );
                }
            } else if let Some(raw) = selected.get_mut(&index) {
                // A clipped first line should show its tail. Other selected lines
                // start at the top, including a partially visible final line.
                if skipped == 0 {
                    raw.move_cursor(CursorMove::Head);
                }
                draw_editor(frame, line_area, raw, false);
                self.hits
                    .raw(raw, source, visible, &[], &[], &widget.lines()[source]);
                gutter::highlight(
                    frame,
                    line_area,
                    raw,
                    false,
                    selection,
                    source,
                    &line.source_styles,
                );
            } else {
                self.hits
                    .rendered(source, &widget.lines()[source], line, skipped, visible);
                for ((row, links), y) in line.rows.iter().skip(skipped).zip(y..line_area.bottom()) {
                    let bounds = Rect::new(area.x, y, area.width, 1);
                    frame.render_widget(row, bounds);
                    for link in links {
                        self.link_hits
                            .push((link.bounds(bounds), link.destination.clone()));
                    }
                }
            }

            y = line_area.bottom();
            if y == area.bottom() {
                break;
            }
        }

        self.wrapped_line = (raw.lines().len() > 1).then_some((source_line, raw));
    }

    // Use the same rows for arrow keys and wheel events as for drawing.
    // The source editor still handles crossing a hard line break.
    pub(super) fn move_vertical(&mut self, widget: &mut TextArea<'_>, down: bool) {
        let movement = if down {
            CursorMove::Down
        } else {
            CursorMove::Up
        };

        let DataCursor(line, column) = widget.cursor();
        if let Some((source_line, wrapped)) = &mut self.wrapped_line
            && *source_line == line
            && widget.selection_range().is_none()
            && let Some(target) = wrapped_target(wrapped, column, movement)
            && let Ok(line) = u16::try_from(line)
        {
            widget.move_cursor(CursorMove::Jump(line, target));
        } else {
            widget.move_cursor(movement);
        }

        align_caret(widget);
    }

    pub(super) fn page_rows(&self) -> usize {
        usize::from(self.height.max(1))
    }

    pub(super) fn page(&self, widget: &mut TextArea<'_>, down: bool) {
        let height = i16::try_from(self.page_rows()).unwrap_or(i16::MAX);
        let rows = if down { height } else { -height };
        widget.scroll((rows, 0));
        align_caret(widget);
    }

    pub(super) fn set_page_count(&mut self, count: usize) {
        if let Some(paper) = &mut self.paper {
            paper.pages = Some(count);
            self.invalidate();
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.wrapped_line = None;
        self.hits.reset(Rect::ZERO);
        self.rendered.clear();
        self.link_hits.clear();
    }

    fn update_markdown(&mut self, widget: &TextArea<'_>, width: u16) {
        // Each source line occupies at least one display row. One page on either
        // side covers every possible viewport containing the cursor.
        let active = widget.cursor().0;
        let count = widget.lines().len();
        let page = self.page_rows();
        let start = active.saturating_sub(page);
        let end = (active + page + 1).min(count);

        if self.width == width
            && start >= self.first_line
            && end <= self.first_line + self.rendered.len()
        {
            return;
        }

        // Keep another page on each side so scrolling normally reuses the cache.
        let window = start.saturating_sub(page)..(end + page).min(count);
        let source = widget.lines().join("\n");
        let top_source_line = self.first_line + self.top_line;
        self.first_line = window.start;
        self.top_line = top_source_line.saturating_sub(self.first_line);
        self.rendered =
            Markdown::linked_source_rows(&source, usize::from(width), window, |dest, markdown| {
                source_label(self.paper.as_ref(), dest, markdown, usize::from(width))
            });
        self.width = width;
    }

    // Reveal the Markdown source inside a selected range. The cache already
    // bounds this projection to a few pages even for a whole-document selection.
    fn selected_source(
        &self,
        widget: &TextArea<'_>,
        active: usize,
        selection: Option<&Selection>,
        scratch: &mut Buffer,
    ) -> HashMap<usize, TextArea<'static>> {
        let mut selected = HashMap::new();
        let Some(selection) = selection else {
            return selected;
        };

        for index in 0..self.rendered.len() {
            let row = self.first_line + index;
            let text = &widget.lines()[row];
            if index == active || selection.row_columns(row, text).is_none() {
                continue;
            }

            let mut line = editor_widget(text);
            (&line).render(scratch.area, scratch);
            line.move_cursor(CursorMove::End);
            selected.insert(index, line);
        }

        selected
    }

    fn row_starts(
        &self,
        active: usize,
        raw_height: usize,
        selected: &HashMap<usize, TextArea<'_>>,
    ) -> Vec<usize> {
        let mut starts = Vec::with_capacity(self.rendered.len() + 1);
        let mut next = 0;

        for (index, line) in self.rendered.iter().enumerate() {
            starts.push(next);
            next += if index == active {
                raw_height
            } else if let Some(line) = selected.get(&index) {
                line.screen_cursor().row + 1
            } else {
                line.rows.len()
            };
        }

        starts.push(next);
        starts
    }

    fn keep_cursor_visible(
        &mut self,
        starts: &[usize],
        active: usize,
        raw_caret_row: usize,
        height: usize,
    ) -> usize {
        let active_start = starts[active];
        let active_end = starts[active + 1];

        // Anchor the viewport to source so swaps between raw and rendered wraps
        // above the viewport do not shift the visible part of the document.
        let top = self.top_line.min(self.rendered.len() - 1);
        let last_row = starts[self.rendered.len()];
        let previous = (starts[top] + self.top_wrap)
            .min(starts[top + 1] - 1)
            .min(last_row.saturating_sub(height));
        let offset = if active_end - active_start <= height {
            previous.clamp(active_end.saturating_sub(height), active_start)
        } else {
            active_start + raw_caret_row.saturating_sub(height - 1)
        };

        self.top_line = starts.partition_point(|&start| start <= offset) - 1;
        self.top_wrap = offset - starts[self.top_line];

        offset
    }
}

// Keep the editor's Markdown intact. Reveal the source when editing inside a link
// or selecting text, so each editable character still has a visible position.
fn project_links<'a>(
    source: &'a str,
    column: usize,
    links: &[SourceLabel],
    vim_normal: bool,
) -> (Cow<'a, str>, usize, Vec<RowLink>) {
    if links.is_empty() {
        return (source.into(), column, Vec::new());
    }

    let mut text = String::new();
    let mut caret = column;
    let mut projected = Vec::new();
    let mut previous = 0;
    let mut columns = 0;

    for link in links {
        let prefix = &source[previous..link.bytes.start];
        text.push_str(prefix);
        let start = columns + prefix.chars().count();

        let original = &source[link.bytes.clone()];
        let end = start + original.chars().count();
        // Vim leaves its block cursor on the closing parenthesis after a paste.
        let on_closing = vim_normal && caret == end - 1;
        if start < caret && caret < end && !on_closing {
            text.push_str(original);
            columns = end;
        } else {
            text.push_str(&link.label);
            columns = start + link.label.chars().count();
            if on_closing {
                caret = columns - 1;
            } else if caret >= end {
                caret = caret - end + columns;
            }
        }

        projected.push(RowLink {
            columns: start..columns,
            destination: link.destination.clone(),
        });
        previous = link.bytes.end;
    }

    text.push_str(&source[previous..]);
    (text.into(), caret, projected)
}

fn draw_active_links(
    frame: &mut Frame,
    area: Rect,
    raw: &TextArea<'_>,
    links: &[RowLink],
    hits: &mut Vec<(Rect, String)>,
) {
    let top = usize::from(raw.scroll_offset().0);
    for link in links {
        for y in area.top()..area.bottom() {
            let row = top + usize::from(y - area.y);
            let mut cells = gutter::selected_cells(raw, row, area.width, &link.columns);
            // A word wrap can leave unused cells before the next part of the link.
            while !cells.is_empty()
                && frame.buffer_mut()[(area.x + cells.end - 1, y)].symbol() == " "
            {
                cells.end -= 1;
            }
            if cells.is_empty() {
                continue;
            }

            let bounds = Rect::new(area.x + cells.start, y, cells.end - cells.start, 1);
            hits.push((bounds, link.destination.clone()));
            for point in bounds.positions() {
                let cell = &mut frame.buffer_mut()[point];
                if cell.bg != theme::FOCUS && cell.fg != theme::GREEN {
                    cell.set_style(Style::new().fg(theme::ACCENT).underlined());
                }
            }
        }
    }
}

fn wrapped_target(raw: &mut TextArea<'_>, column: usize, movement: CursorMove) -> Option<u16> {
    move_to_column(raw, column);
    let before = raw.cursor();
    raw.move_cursor(movement);
    if raw.cursor() == before {
        return None;
    }

    // Each displayed line break replaces one space in the editable line.
    let DataCursor(row, offset) = raw.cursor();
    let preceding: usize = raw.lines()[..row]
        .iter()
        .map(|text| text.chars().count() + 1)
        .sum();

    u16::try_from(preceding + offset).ok()
}

fn move_to_column(raw: &mut TextArea<'_>, column: usize) {
    let mut remaining = column;
    for (row, line) in raw.lines().iter().enumerate() {
        let length = line.chars().count();
        if remaining <= length {
            raw.move_cursor(CursorMove::Jump(row as u16, remaining as u16));
            break;
        }

        remaining -= length + 1;
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::LineNumbers::{Hidden, Muted, Vim};
    use super::*;

    fn render(
        hybrid: &mut Hybrid,
        widget: &TextArea<'_>,
        size: (u16, u16),
        numbers: LineNumbers,
        selection: Option<&Selection>,
    ) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        terminal
            .draw(|frame| {
                hybrid.draw(
                    frame,
                    frame.area(),
                    widget,
                    Cursor::Block,
                    numbers,
                    selection,
                )
            })
            .unwrap();

        terminal.backend().buffer().clone()
    }

    #[test]
    fn empty_citation_has_a_visible_vim_cursor_target() {
        let destination = "didakt://arxiv/2501.01234/v1";
        let source = format!("[]({destination})");
        let labels = [SourceLabel {
            bytes: 0..source.len(),
            label: source_label(None, destination, &source, 80).unwrap(),
            destination: destination.into(),
        }];

        let (text, caret, _) = project_links(&source, source.len() - 1, &labels, true);
        assert!(text.contains("2501.01234"));
        assert_eq!(caret + 1, text.chars().count());
    }

    #[test]
    fn page_link_filling_the_row_keeps_the_standard_caret_on_the_next_row() {
        let mut hybrid = Hybrid {
            paper: Some(LinkedPaper {
                id: PaperId::new("2501.01234", std::num::NonZeroU32::MIN),
                title: "Survey".into(),
                pages: Some(2),
            }),
            ..Hybrid::default()
        };
        let mut widget = editor_widget("[link](didakt://arxiv/2501.01234/v1?p=2)");
        widget.move_cursor(CursorMove::End);

        let width = "Survey, p. 2".len() as u16;
        let buffer = render(&mut hybrid, &widget, (width, 2), Hidden, None);

        assert_eq!(buffer[(0, 1)].bg, theme::FOCUS);
        assert_eq!(hybrid.link_hits.len(), 1);
        assert_eq!(hybrid.link_hits[0].0, Rect::new(0, 0, width, 1));
    }

    #[test]
    fn resizing_prose_keeps_punctuation_with_its_word_and_preserves_source() {
        let sentence = "The survey records a rise of 14 percent after correction for distance. ";
        let source = format!("{}Final observation.", sentence.repeat(5));
        let mut widget = editor_widget(&source);
        widget.move_cursor(CursorMove::End);
        let mut hybrid = Hybrid::default();

        for width in [57, 58] {
            let buffer = render(&mut hybrid, &widget, (width, 12), Hidden, None);
            let rows: Vec<String> = buffer
                .content
                .chunks(usize::from(width))
                .map(|row| row.iter().map(|cell| cell.symbol()).collect())
                .take_while(|row: &String| !row.trim().is_empty())
                .collect();

            assert!(
                rows.iter().all(|row| !row.starts_with(['.', ' '])),
                "{rows:?}"
            );
            let words = rows.iter().map(|row| row.trim_end()).collect::<Vec<_>>();
            assert_eq!(words.join(" "), source);
            assert_eq!(widget.lines(), &[source.as_str()]);

            widget.move_cursor(CursorMove::Head);
            let mut column = 0;
            for word_row in words.iter().take(words.len() - 1) {
                column += word_row.chars().count() + 1;
                hybrid.move_vertical(&mut widget, true);
                assert_eq!(widget.cursor(), (0, column));
            }
        }
    }

    #[test]
    fn vertical_motion_keeps_the_caret_visible_and_insertions_outside_joined_glyphs() {
        let cases = [("a", "e\u{301}", 1), ("AB", "👩‍🔬", 2), ("ABC", "🧑🏽‍🔬", 2)];
        for (first, glyph, width) in cases {
            for down in [true, false] {
                let mut hybrid = Hybrid::default();
                let mut widget = editor_widget(&format!("{first}\n{glyph}Z\n{first}"));
                if !down {
                    widget.move_cursor(CursorMove::Bottom);
                }
                widget.move_cursor(CursorMove::End);
                render(&mut hybrid, &widget, (24, 3), Hidden, None);

                hybrid.move_vertical(&mut widget, down);
                let buffer = render(&mut hybrid, &widget, (24, 3), Hidden, None);
                assert_eq!(buffer[(width, 1)].symbol(), "Z");
                assert_eq!(buffer[(width, 1)].bg, theme::FOCUS);

                widget.insert_char('X');
                assert_eq!(widget.lines()[1], format!("{glyph}XZ"));
            }
        }
    }

    #[test]
    fn wrapped_notes_keep_joined_glyphs_intact_under_the_caret() {
        let mut hybrid = Hybrid::default();
        let mut widget = editor_widget("First Cafe\u{301}👩‍🔬!");
        widget.move_cursor(CursorMove::Jump(0, 9));

        let buffer = render(&mut hybrid, &widget, (9, 3), Hidden, None);
        assert_eq!(buffer[(3, 1)].symbol(), "e\u{301}");
        assert_eq!(buffer[(3, 1)].bg, theme::FOCUS);

        widget.move_cursor(CursorMove::Jump(0, 11));
        let buffer = render(&mut hybrid, &widget, (24, 2), Hidden, None);
        assert_eq!(buffer[(10, 0)].symbol(), "👩‍🔬");
        assert_eq!(buffer[(10, 0)].bg, theme::FOCUS);
        assert_eq!(buffer[(12, 0)].symbol(), "!");
        assert_eq!(widget.lines(), &["First Cafe\u{301}👩‍🔬!"]);
    }

    #[test]
    fn insertion_after_joined_glyphs_uses_their_visible_width() {
        let mut raw = editor_widget("\t👩‍🔬!");
        raw.move_cursor(CursorMove::Jump(0, 4));
        let mut terminal = Terminal::new(TestBackend::new(24, 2)).unwrap();
        terminal
            .draw(|frame| Cursor::Insert.draw(frame, frame.area(), &mut raw))
            .unwrap();

        let backend = terminal.backend();
        let caret = backend.cursor_position();
        assert_eq!(caret.x, u16::from(raw.tab_length()) + 2);
        assert_eq!(backend.buffer()[caret].symbol(), "!");
        assert_eq!(backend.buffer()[caret].fg, theme::GREEN);
    }

    #[test]
    fn insert_caret_stays_visible_at_a_wrap_boundary() {
        let mut widget = editor_widget("abcdefgh");
        widget.move_cursor(CursorMove::End);
        let mut hybrid = Hybrid::default();
        let mut terminal = Terminal::new(TestBackend::new(10, 2)).unwrap();
        terminal
            .draw(|frame| {
                hybrid.draw(frame, frame.area(), &widget, Cursor::Insert, Vim, None);
            })
            .unwrap();

        let backend = terminal.backend();
        assert!(backend.cursor_visible());
        assert_eq!(widget.lines(), &["abcdefgh"]);
        let cell = &backend.buffer()[backend.cursor_position()];
        assert_eq!(cell.symbol(), " ");
        assert_eq!(cell.fg, theme::GREEN);
    }

    #[test]
    fn source_numbers_skip_wraps_and_follow_resize_and_mode_changes() {
        let widget = editor_widget("alpha beta gamma\n\ntail");
        let mut hybrid = Hybrid::default();

        let wrapped = render(&mut hybrid, &widget, (10, 6), Vim, None);
        assert_eq!(wrapped[(0, 0)].symbol(), "1");
        for y in 1..3 {
            assert_eq!(wrapped[(0, y)].symbol(), " ");
            assert_eq!(wrapped[(9, y)].bg, theme::ELEVATED);
        }
        assert_eq!(wrapped[(0, 3)].symbol(), "2");
        assert_eq!(wrapped[(0, 4)].symbol(), "3");
        assert_eq!(wrapped[(2, 0)].bg, theme::FOCUS);

        let muted = render(&mut hybrid, &widget, (10, 6), Muted, None);
        assert_eq!(muted[(0, 0)].symbol(), "1");
        assert_eq!(muted[(0, 1)].symbol(), " ");
        assert_eq!(muted[(0, 3)].symbol(), "2");
        assert_eq!(muted[(0, 4)].symbol(), "3");
        assert_ne!(muted[(9, 0)].bg, theme::ELEVATED);

        let wide = render(&mut hybrid, &widget, (25, 4), Vim, None);
        assert_eq!(wide[(0, 1)].symbol(), "2");
        let standard = render(&mut hybrid, &widget, (25, 4), Hidden, None);
        assert_eq!(standard[(0, 0)].symbol(), "a");
        assert_ne!(standard[(24, 0)].bg, theme::ELEVATED);

        let tiny = render(&mut hybrid, &widget, (3, 1), Vim, None);
        assert_eq!(tiny[(0, 0)].symbol(), "a");
    }

    #[test]
    fn viewport_shows_absolute_numbers_and_omits_a_clipped_wrap_label() {
        let text = format!("{}alpha beta gamma", "row\n".repeat(99));
        let mut widget = editor_widget(&text);
        let mut hybrid = Hybrid::default();
        widget.move_cursor(CursorMove::Bottom);
        widget.move_cursor(CursorMove::Head);

        let bottom = render(&mut hybrid, &widget, (30, 3), Vim, None);
        assert_eq!(bottom[(0, 2)].symbol(), "1");
        assert_eq!(bottom[(1, 2)].symbol(), "0");
        assert_eq!(bottom[(2, 2)].symbol(), "0");
        assert_eq!(bottom[(1, 1)].symbol(), "9");

        widget.move_cursor(CursorMove::End);
        let clipped = render(&mut hybrid, &widget, (12, 2), Vim, None);
        assert_eq!(clipped[(2, 0)].symbol(), " ");
        assert_eq!(clipped[(2, 1)].symbol(), " ");
        assert_eq!(clipped[(4, 1)].symbol(), "g");
    }

    #[test]
    fn standard_selection_shows_the_full_range_and_restores_markdown() {
        let mut widget = editor_widget("start\n**middle**\nfinish");
        let mut hybrid = Hybrid::default();
        let first = (0, 2);
        let last = (2, 3);

        for (anchor, head) in [(first, last), (last, first)] {
            widget.move_cursor(CursorMove::Jump(anchor.0, anchor.1));
            let original = render(&mut hybrid, &widget, (17, 4), Hidden, None);
            widget.start_selection();
            widget.move_cursor(CursorMove::Jump(head.0, head.1));

            let selected = render(&mut hybrid, &widget, (17, 4), Hidden, None);
            let fill = selected[(3, 0)].bg;
            assert_ne!(fill, selected[(1, 0)].bg);
            assert_ne!(fill, theme::FOCUS);
            assert_eq!(selected[(0, 1)].symbol(), "*");
            assert_eq!(selected[(0, 1)].bg, fill);
            assert_eq!(selected[(9, 1)].bg, fill);
            assert_eq!(selected[(2, 2)].bg, fill);
            assert_ne!(selected[(4, 2)].bg, fill);
            let caret = if head == first {
                theme::LAVENDER
            } else {
                theme::FOCUS
            };
            assert_eq!(selected[(head.1, head.0)].bg, caret);

            widget.cancel_selection();
            widget.move_cursor(CursorMove::Jump(anchor.0, anchor.1));
            assert_eq!(
                render(&mut hybrid, &widget, (17, 4), Hidden, None),
                original
            );
        }
    }

    #[test]
    fn selected_source_keeps_markdown_styles_after_a_wide_character() {
        use ratatui::style::Modifier;

        let source = "## Title\n界 **bold** [link](https://example.test)\n`code`\nend";
        let mut widget = editor_widget(source);
        widget.start_selection();
        widget.move_cursor(CursorMove::Bottom);
        let mut hybrid = Hybrid::default();
        let selected = render(&mut hybrid, &widget, (48, 5), Hidden, None);

        assert_eq!(selected[(3, 0)].fg, theme::ACCENT);
        assert_eq!(selected[(5, 1)].symbol(), "b");
        assert!(selected[(5, 1)].modifier.contains(Modifier::BOLD));
        let link = &selected[(13, 1)];
        assert_eq!(link.fg, theme::ACCENT);
        assert!(link.modifier.contains(Modifier::UNDERLINED));
        assert_eq!(selected[(1, 2)].fg, theme::TEAL);
        assert_eq!(selected[(1, 2)].bg, theme::TEXT_SELECTION);
        assert_eq!(widget.lines().join("\n"), source);
    }

    #[test]
    fn standard_selection_after_a_combining_mark_matches_the_next_edit() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut widget = editor_widget("e\u{301}fox");
        widget.move_cursor(CursorMove::Jump(0, 2));
        widget.input(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));

        let mut hybrid = Hybrid::default();
        let selected = render(&mut hybrid, &widget, (8, 2), Hidden, None);
        assert_eq!(selected[(1, 0)].symbol(), "f");
        assert_eq!(selected[(1, 0)].bg, theme::TEXT_SELECTION);
        assert_ne!(selected[(0, 0)].bg, theme::TEXT_SELECTION);

        widget.insert_char('X');
        assert_eq!(widget.lines(), &["e\u{301}Xox"]);
    }

    #[test]
    fn selection_after_a_joined_emoji_matches_replacement_in_both_directions() {
        use ratatui::style::Modifier;

        for (start, direction) in [(3, CursorMove::Forward), (4, CursorMove::Back)] {
            let mut widget = editor_widget("👩‍🔬fox");
            widget.move_cursor(CursorMove::Jump(0, start));
            widget.start_selection();
            widget.move_cursor(direction);

            let mut hybrid = Hybrid::default();
            let mut selected = render(&mut hybrid, &widget, (24, 2), Hidden, None);
            assert_eq!(selected[(2, 0)].symbol(), "f");
            assert_ne!(selected[(4, 0)].bg, theme::TEXT_SELECTION);

            theme::apply_monochrome(&mut selected);
            let highlight = selected[(2, 0)].modifier;
            assert!(highlight.contains(Modifier::REVERSED | Modifier::UNDERLINED));
            assert_ne!(highlight, selected[(3, 0)].modifier);

            widget.insert_char('X');
            assert_eq!(widget.lines(), &["👩‍🔬Xox"]);
        }
    }

    #[test]
    fn selection_at_a_word_wrap_does_not_mark_the_previous_rows_padding() {
        let mut widget = editor_widget("one hello");
        widget.move_cursor(CursorMove::Jump(0, 4));
        widget.start_selection();
        widget.move_cursor(CursorMove::Forward);

        let mut hybrid = Hybrid::default();
        let selected = render(&mut hybrid, &widget, (6, 3), Hidden, None);
        assert_eq!(selected[(0, 1)].symbol(), "h");
        assert_eq!(selected[(0, 1)].bg, theme::TEXT_SELECTION);
        for x in 4..6 {
            assert_ne!(selected[(x, 0)].bg, theme::TEXT_SELECTION);
        }
    }

    #[test]
    fn reverse_selection_is_visible_even_when_only_the_cursor_cell_is_selected() {
        let mut widget = editor_widget("notes");
        let mut hybrid = Hybrid::default();
        widget.move_cursor(CursorMove::Jump(0, 1));
        let ordinary = render(&mut hybrid, &widget, (12, 2), Hidden, None);

        widget.move_cursor(CursorMove::Forward);
        widget.start_selection();
        widget.move_cursor(CursorMove::Back);
        let selected = render(&mut hybrid, &widget, (12, 2), Hidden, None);

        assert_ne!(selected[(1, 0)], ordinary[(1, 0)]);
        assert_eq!(selected[(0, 0)], ordinary[(0, 0)]);
        assert_eq!(selected[(2, 0)], ordinary[(2, 0)]);
        widget.insert_char('X');
        assert_eq!(widget.lines(), &["nXtes"]);
    }

    #[test]
    fn visual_block_uses_source_columns_across_wide_glyphs_and_wraps() {
        let mut widget = editor_widget("abc界efghij\nabcdefghij");
        widget.move_cursor(CursorMove::Jump(1, 6));
        let selection = Selection::Block {
            rows: 0..2,
            columns: 3..7,
        };
        let selected = theme::TEXT_SELECTION;
        let mut hybrid = Hybrid::default();
        let buffer = render(&mut hybrid, &widget, (8, 5), Vim, Some(&selection));

        let highlighted: String = buffer
            .content()
            .iter()
            .filter(|cell| cell.bg == selected || cell.bg == theme::LAVENDER)
            .map(|cell| cell.symbol().trim())
            .collect();
        assert_eq!(highlighted, "界efgdefg");
    }

    #[test]
    fn visual_selection_reveals_source_and_highlights_only_selected_cells() {
        let mut widget = editor_widget("**bold**\nnext\n**last**");
        widget.move_cursor(CursorMove::Jump(1, 1));
        let mut hybrid = Hybrid::default();
        let range = Selection::Characters(DataCursor(0, 2)..DataCursor(1, 2));
        let selected = theme::TEXT_SELECTION;

        let buffer = render(&mut hybrid, &widget, (20, 4), Vim, Some(&range));
        assert_eq!(buffer[(2, 0)].symbol(), "*");
        assert_ne!(buffer[(3, 0)].bg, selected);
        assert_eq!(buffer[(4, 0)].bg, selected);
        assert_eq!(buffer[(2, 1)].bg, selected);
        assert_eq!(buffer[(3, 1)].bg, theme::LAVENDER);
        assert_eq!(buffer[(4, 1)].bg, theme::ELEVATED);
        assert_eq!(buffer[(2, 2)].symbol(), "l");

        let lines = Selection::Lines(0..2);
        let buffer = render(&mut hybrid, &widget, (20, 4), Vim, Some(&lines));
        assert_eq!(buffer[(19, 0)].bg, selected);
        assert_eq!(buffer[(19, 1)].bg, selected);
        assert_ne!(buffer[(19, 2)].bg, selected);
    }
}
