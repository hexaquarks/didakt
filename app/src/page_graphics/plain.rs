//! Reflow the existing PDF text layer when the terminal has no image protocol.
//! Keep the physical page and its original preview available, including on scans.
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};

use super::{
    PageGraphics, PdfDocument, ReadingPosition, Search, Viewport, terminal::KITTY_PLACEHOLDER,
};
use crate::{
    pdf::{TextState, search::HighlightKey},
    theme,
};

#[derive(Default)]
pub(super) struct TextReader {
    pub(super) original: bool,
    pub(super) page: Option<TextPage>,
    source: Source,
}

#[derive(Default)]
enum Source {
    #[default]
    Unavailable,
    Loading(PdfDocument),
    Failed,
    Ready,
}

impl TextReader {
    pub(super) fn pending(&self) -> bool {
        matches!(self.source, Source::Loading(_))
    }

    pub(super) fn poll(&mut self) -> bool {
        let Source::Loading(document) = &self.source else {
            return false;
        };
        if matches!(document.display_text_state(), TextState::Loading) {
            return false;
        }

        self.source = Source::Unavailable;
        true
    }

    fn page_text<'a>(&mut self, document: &'a PdfDocument, page: usize) -> Option<&'a str> {
        let (source, content) = match document.display_text_state() {
            TextState::Ready(pages) => {
                let text = pages.get(page - 1).map_or("", |text| text.trim());
                if text.chars().any(|c| printable(c) && !c.is_whitespace()) {
                    (Source::Ready, Some(text))
                } else {
                    (Source::Unavailable, None)
                }
            }
            TextState::Loading => (Source::Loading(document.clone()), None),
            TextState::Failed => (Source::Failed, None),
            TextState::Replaced => (Source::Unavailable, None),
        };

        self.source = source;
        content.filter(|_| !self.original)
    }

    fn reflow(
        &mut self,
        number: usize,
        width: u16,
        text: &str,
        search: Option<&Search>,
    ) -> &mut TextPage {
        let highlight = search
            .and_then(|search| search.highlight(number))
            .map(|(key, _)| key);
        if self.page.as_ref().is_none_or(|page| {
            page.number != number || page.width != width || page.highlight != highlight
        }) {
            let query = search.map_or("", |search| search.query.as_str());
            self.page = Some(TextPage::new(number, width, text, highlight, query));
        }

        self.page.as_mut().expect("reflowed text page")
    }
}

fn printable(character: char) -> bool {
    !character.is_control() && character != KITTY_PLACEHOLDER
}

impl PageGraphics {
    pub(crate) fn reading_text(&self) -> bool {
        self.text_page().is_some()
    }

    pub(super) fn text_page(&self) -> Option<&TextPage> {
        self.plain.as_ref()?.page.as_ref()
    }

    pub(crate) fn text_action(&self) -> Option<&'static str> {
        let reader = self.plain.as_ref()?;
        matches!(reader.source, Source::Ready).then_some(if reader.original {
            "Text"
        } else {
            "PDF"
        })
    }

    pub(crate) fn text_failed(&self) -> bool {
        self.plain
            .as_ref()
            .is_some_and(|reader| matches!(reader.source, Source::Failed))
    }

    pub(crate) fn prefers_original(&self) -> bool {
        self.plain.as_ref().is_some_and(|reader| reader.original)
    }

    pub(crate) fn resume_original(&mut self, document: &PdfDocument) {
        // The first draw of a different document clears its text reader.
        self.set_document(document);
        self.show_original();
    }

    pub(crate) fn show_original(&mut self) {
        if let Some(reader) = &mut self.plain {
            reader.original = true;
        }
    }

    pub(crate) fn toggle_text(&mut self) {
        let Some(reader) = self
            .plain
            .as_mut()
            .filter(|reader| matches!(reader.source, Source::Ready))
        else {
            return;
        };

        reader.original = !reader.original;
        self.stop_following_selection();
        // An accepted highlight can still be extracting its passage. Keep
        // that write and any previous write failure available for retry.
        self.preserve_pending_highlight();
        if !self.highlight_needs_attention() {
            self.clear_selection();
        }
        self.clear_link_focus();
        self.finish_wheel_scroll();
    }

    pub(super) fn draw_plain(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        document: &PdfDocument,
        position: ReadingPosition,
        mut search: Option<&mut Search>,
    ) -> bool {
        let reveal = search
            .as_deref()
            .filter(|_| !self.occluded)
            .and_then(Search::reveal);
        let number = reveal.map_or(position.page, |(page, _)| page);

        // Coordinates for links, highlights and text selection refer to the original PDF.
        let selecting = self.selection_status().is_some_and(|(_, active)| active);
        if self.annotations.focused.is_some()
            || selecting
            || self.dragging_text()
            || self.focused_link.is_some()
        {
            self.show_original();
        }

        let reader = self.plain.as_mut().expect("text fallback enabled");
        let Some(source) = reader.page_text(document, number) else {
            if reader.page.take().is_some() {
                self.displayed = None;
            }
            return false;
        };

        if let Some(search) = search.as_deref_mut() {
            search.visible_pages(std::iter::once(number));
        }

        let padding = theme::PANEL_PADDING.min(area.width / 20);
        let body = area.inner(Margin::new(padding, 0));
        let page = reader.reflow(number, body.width, source, search.as_deref());
        let requested = if let Some((_, region)) = reveal {
            let row = page
                .current
                .unwrap_or((region.top * page.rows as f32) as u32);
            page.at(row.saturating_sub(u32::from(area.height) / 2), area.height)
        } else {
            position
        };
        let displayed = page.position(requested, area.height);
        page.draw(frame, body, displayed.pdf_scroll_row);
        self.present_text(area, requested, displayed);

        self.palette_area = self.palette_bounds(area);
        if let Some(focused) = self.palette {
            self.draw_palette(frame, focused);
        }

        if let Some(search) = search
            && reveal.is_some()
        {
            search.finish_reveal(true);
            search.presented = Some(requested);
        }
        true
    }

    fn present_text(&mut self, area: Rect, requested: ReadingPosition, displayed: ReadingPosition) {
        // Share page history and saving with the image view. No image slices
        // means a click on reflowed prose cannot activate a link under it.
        let layout = self.layout.as_ref().expect("reader layout");
        self.displayed = Some(Viewport {
            focused_mark: None,
            zoom: layout.zoom,
            left_fraction: layout.left_fraction,
            size: area.as_size(),
            requested_position: requested,
            position: displayed,
            percent: layout.zoom_percent(displayed.page),
            slices: Vec::new(),
        });
        if !self.occluded {
            self.painted_area = area;
        }
        self.displayed_area = area;
        self.presented = !self.occluded;
        self.resumed_anchor = None;
        self.wheel_scroll = None;
        self.can_retry = false;
    }
}

pub(super) struct TextPage {
    number: usize,
    width: u16,
    highlight: Option<HighlightKey>,
    body: Paragraph<'static>,
    rows: u32,
    current: Option<u32>,
}

const WRAP: Wrap = Wrap { trim: true };

impl TextPage {
    fn new(
        number: usize,
        width: u16,
        source: &str,
        highlight: Option<HighlightKey>,
        query: &str,
    ) -> Self {
        let mut lines = Vec::new();
        let mut current = None;
        let mut found = 0;
        let query = query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .flat_map(char::to_lowercase)
            .collect::<String>();

        for block in source.split("\n\n") {
            let (text, breaks) = reflow_block(block);
            if text.is_empty() {
                continue;
            }
            if !lines.is_empty() {
                lines.push(Line::default());
            }

            let Some(key) = highlight.filter(|_| !query.is_empty()) else {
                lines.push(Line::raw(text));
                continue;
            };

            let mut line = Line::default();
            let mut previous = 0;
            for (start, end) in matches(&text, &breaks, &query) {
                if start < previous {
                    continue;
                }
                line.push_span(Span::raw(text[previous..start].to_owned()));
                let value = text[start..end].to_owned();
                if key.current == Some(found) {
                    let above = Paragraph::new(lines.clone()).wrap(WRAP).line_count(width);
                    let prefix = Paragraph::new(&text[..end]).wrap(WRAP).line_count(width);
                    current = Some((above + prefix.saturating_sub(1)) as u32);
                    line.push_span(Span::styled(value, theme::primary_action()));
                } else {
                    line.push_span(Span::raw(value).fg(theme::FOCUS).underlined());
                }
                found += 1;
                previous = end;
            }
            line.push_span(Span::raw(text[previous..].to_owned()));
            lines.push(line);
        }

        let body = Paragraph::new(lines).style(theme::text()).wrap(WRAP);
        let rows = body.line_count(width).max(1) as u32;
        Self {
            number,
            width,
            highlight,
            body,
            rows,
            current,
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, row: u32) {
        let offset = u16::try_from(row).unwrap_or(u16::MAX);
        self.body = std::mem::take(&mut self.body).scroll((offset, 0));
        frame.render_widget(&self.body, area);
    }

    fn at(&self, row: u32, height: u16) -> ReadingPosition {
        ReadingPosition {
            page: self.number,
            pdf_scroll_row: row.min(self.rows.saturating_sub(u32::from(height))),
            pdf_scroll_page_rows: self.rows,
        }
    }

    pub(super) fn position(&self, requested: ReadingPosition, height: u16) -> ReadingPosition {
        let old = requested.pdf_scroll_page_rows;
        let row = if old == 0 {
            requested.pdf_scroll_row
        } else {
            (u64::from(requested.pdf_scroll_row) * u64::from(self.rows) / u64::from(old)) as u32
        };
        self.at(row, height)
    }

    pub(super) fn scroll(
        &self,
        position: ReadingPosition,
        rows: i32,
        height: u16,
        count: usize,
    ) -> ReadingPosition {
        if position.page != self.number {
            return position;
        }

        let current = self.position(position, height);
        let next = self.at(current.pdf_scroll_row.saturating_add_signed(rows), height);
        if current != next {
            return next;
        }
        if rows > 0 && self.number < count {
            return ReadingPosition {
                page: self.number + 1,
                ..ReadingPosition::default()
            };
        }
        if rows < 0 && self.number > 1 {
            // Resolve the previous page's bottom at its own width and height.
            return ReadingPosition {
                page: self.number - 1,
                pdf_scroll_row: u32::MAX,
                pdf_scroll_page_rows: 0,
            };
        }
        position
    }
}

// Display a wrapped identifier such as ViT-L/16 intact, but remember the
// break because PDF Find counts a space between lines in its text layer.
fn reflow_block(block: &str) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut breaks = Vec::new();
    for line in block.lines() {
        for (index, word) in line.split_whitespace().enumerate() {
            if index == 0 && text.ends_with('-') {
                breaks.push(text.len());
            } else if !text.is_empty() {
                text.push(' ');
            }
            text.extend(word.chars().filter(|&c| printable(c)));
        }
    }

    (text, breaks)
}

// Case folding can change UTF-8 length. Map each matched byte back to
// the original character so highlighting never splits a code point.
fn matches(text: &str, breaks: &[usize], query: &str) -> Vec<(usize, usize)> {
    let mut folded = String::new();
    let mut source = Vec::new();
    let mut breaks = breaks.iter().copied().peekable();
    for (offset, character) in text.char_indices() {
        if breaks.next_if_eq(&offset).is_some() {
            folded.push(' ');
            source.push(offset);
        }
        for lower in character.to_lowercase() {
            folded.push(lower);
            source.extend(std::iter::repeat_n(offset, lower.len_utf8()));
        }
    }
    folded
        .match_indices(query)
        .map(|(start, value)| {
            let first = source[start];
            let last = source[start + value.len() - 1];
            let end = last + text[last..].chars().next().unwrap().len_utf8();
            (first, end)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{buffer::Buffer, widgets::Widget};
    use uuid::Uuid;

    #[test]
    fn scroll_reflows_without_dropping_the_saved_anchor() {
        let body = "One two three four five six seven eight nine ten.";
        let wide = TextPage::new(1, 24, body, None, "");
        let narrow = TextPage::new(1, 8, body, None, "");
        let start = ReadingPosition::default();
        let saved = wide.scroll(start, 1, 1, 2);
        assert_eq!(saved.pdf_scroll_row, 1);
        assert!(narrow.rows > wide.rows);
        assert_eq!(
            narrow.position(saved, 1).pdf_scroll_row,
            narrow.rows / wide.rows
        );
        assert_eq!(wide.position(saved, 1), saved);
        assert_eq!(wide.scroll(start, -1, 1, 2), start);
    }

    #[test]
    fn scroll_through_a_short_page_then_return_to_the_previous_bottom() {
        let first = TextPage::new(1, 12, "one\n\ntwo\n\nthree", None, "");
        let second = TextPage::new(2, 12, "four", None, "");
        let bottom = first.at(first.rows, 2);
        let next = first.scroll(bottom, 1, 2, 2);
        assert_eq!(next.page, 2);
        assert_eq!(first.scroll(next, 1, 2, 2), next);
        assert_eq!(next.pdf_scroll_row, 0);
        assert_eq!(second.scroll(next, 1, 2, 2), next);

        let previous = second.scroll(next, -1, 2, 2);
        assert_eq!(previous.page, 1);
        assert_eq!(first.position(previous, 2), bottom);
    }

    #[test]
    fn search_highlights_the_original_characters_after_an_expanding_lowercase() {
        let key = HighlightKey {
            query: Uuid::new_v4(),
            current: Some(1),
        };
        let page = TextPage::new(1, 20, "İ Élan\n\nİ Élan", Some(key), "élan");
        assert_eq!(page.current, Some(2));

        let mut buffer = Buffer::empty(Rect::new(0, 0, 20, 3));
        page.body.render(buffer.area, &mut buffer);
        assert_eq!(buffer[(2, 2)].symbol(), "É");
        assert_eq!(buffer[(2, 2)].bg, theme::PRIMARY_ACTION);
        assert_ne!(buffer[(2, 0)].bg, theme::PRIMARY_ACTION);
    }

    #[test]
    fn find_uses_the_same_word_breaks_and_case_as_pdf_search() {
        let key = HighlightKey {
            query: Uuid::new_v4(),
            current: Some(0),
        };
        let page = TextPage::new(1, 30, "ViT-\nL/16 then ViT-L/16", Some(key), "ViT-L/16");
        let mut buffer = Buffer::empty(Rect::new(0, 0, 30, 1));
        page.body.render(buffer.area, &mut buffer);
        assert_ne!(buffer[(0, 0)].bg, theme::PRIMARY_ACTION);
        assert_eq!(buffer[(14, 0)].bg, theme::PRIMARY_ACTION);

        let greek = TextPage::new(1, 20, "ΟΣ", Some(key), "ΟΣ");
        assert_eq!(greek.current, Some(0));
    }

    #[test]
    fn text_never_emits_control_characters_or_image_placeholders() {
        let page = TextPage::new(1, 24, "A\u{1b}\u{10eeee}BC\t研究 👩‍🔬 ViT-\nL/16", None, "");
        let mut buffer = Buffer::empty(Rect::new(0, 0, 24, 1));
        page.body.render(buffer.area, &mut buffer);
        let line: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(line.starts_with("ABC 研 究  👩‍🔬  ViT-L/16"), "{line:?}");
    }
}
