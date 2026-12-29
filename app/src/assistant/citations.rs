//! Chat links come only from validated passage endings, never from rendered Markdown.

use std::borrow::Cow;
use std::num::NonZeroUsize;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
};

use super::Assistant;
use crate::theme;

const PDF_CITATION_PREFIX: &str = "[PDF p. ";

pub(super) fn validated_pages(line: &str, cited_pages: &[usize]) -> Option<Vec<NonZeroUsize>> {
    let mut pages = Vec::new();
    for label in line.strip_suffix(']')?.split("] ") {
        let number = label.strip_prefix(PDF_CITATION_PREFIX)?;
        let page = number.parse::<NonZeroUsize>().ok()?;
        if number != page.to_string() || !cited_pages.contains(&page.get()) {
            return None;
        }

        if !pages.contains(&page) {
            pages.push(page);
        }
    }

    Some(pages)
}

// Bare numbers have no provenance. Only collapse a complete, ordered page list
// at the end of plain prose. Keep short lists and possible literal answers.
pub(super) fn chat_prose<'a>(
    passage: &'a str,
    pages: &[NonZeroUsize],
    question: &str,
) -> Cow<'a, str> {
    let original = Cow::Borrowed(passage);
    let Some((prose, numbers)) = passage.strip_suffix("].").and_then(|s| s.rsplit_once(" ["))
    else {
        return original;
    };

    const MIN_PAGE_LIST: usize = 3;
    let expected = pages.iter().map(ToString::to_string);
    if pages.len() < MIN_PAGE_LIST || numbers.split(", ").ne(expected) {
        return original;
    }

    if !prose.ends_with(char::is_alphabetic) || prose.contains(['[', ']', '`', '~', '$', '>', '"'])
    {
        return original;
    }

    if ambiguous_page_list(question, prose) {
        return original;
    }

    // In particular, indented code can look exactly like an ordinary sentence.
    for event in Parser::new_ext(passage, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) => {}
            Event::Text(_) | Event::SoftBreak => {}
            _ => return original,
        }
    }

    Cow::Owned(format!("{prose}."))
}

fn ambiguous_page_list(question: &str, prose: &str) -> bool {
    // A literal result or bibliography can coincide with the supporting pages.
    let last_word = prose.split_whitespace().next_back().unwrap_or_default();
    let introduces_value = matches!(
        last_word,
        "is" | "are" | "was" | "were" | "returns" | "outputs" | "equals" | "predicts" | "gives"
    );
    if introduces_value || question.contains('[') {
        return true;
    }

    let page_terms = ["page", "pages", "pp", "pagination"];
    let reference_terms = [
        "ref",
        "refs",
        "reference",
        "references",
        "cite",
        "cited",
        "citation",
        "citations",
    ];
    let data_terms = [
        "array", "vector", "list", "values", "indices", "sequence", "numbers",
    ];
    let related_work = [
        "prior",
        "previous",
        "studies",
        "papers",
        "see",
        "bibliography",
        "al",
    ];

    [question, prose].into_iter().any(|text| {
        let lowercase = text.to_ascii_lowercase();
        lowercase.split(|c: char| !c.is_alphabetic()).any(|word| {
            page_terms.contains(&word)
                || reference_terms.contains(&word)
                || data_terms.contains(&word)
                || related_work.contains(&word)
        })
    })
}

pub(super) struct Placement {
    pub continues_section: bool,
    pub inline: bool,
}

// Never infer a new source for a sentence. Only merge adjacent prose with
// identical evidence. Keep standalone results and quotes beside their source.
pub(super) fn placement(passage: &str) -> Placement {
    let mut continues_section = true;
    let mut specific = false;
    let mut in_prose = false;
    let mut ends_in_prose = false;

    for event in Parser::new_ext(passage, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Heading { .. }) | Event::Rule => continues_section = false,
            Event::Start(Tag::BlockQuote(_)) => specific = true,
            Event::Start(Tag::Paragraph | Tag::Item) => in_prose = true,
            Event::Start(Tag::CodeBlock(_)) => in_prose = false,
            Event::Text(text) if in_prose => {
                specific |= text.contains(['"', '“', '”']) || text.contains(char::is_numeric);
            }
            Event::End(tag) => {
                if matches!(tag, TagEnd::Paragraph | TagEnd::Item) {
                    in_prose = false;
                }

                ends_in_prose = matches!(
                    tag,
                    TagEnd::Paragraph | TagEnd::BlockQuote(_) | TagEnd::List(_)
                );
            }
            _ => {}
        }
    }

    // The last row of a display can be a denominator or an operator limit.
    let end = passage.trim_end();
    let ends_in_equation = end.ends_with("$$") || end.ends_with(r"\]");
    Placement {
        continues_section: continues_section && !specific,
        inline: specific && ends_in_prose && !ends_in_equation,
    }
}

#[derive(Clone)]
pub(super) struct Link {
    page: NonZeroUsize,
    row: usize,
    column: usize,
    width: usize,
}

impl Link {
    pub(super) fn place_in_transcript(&mut self, start: usize, indent: usize) {
        self.row += start;
        self.column += indent;
    }

    fn area(&self, history: Rect, offset: usize) -> Option<Rect> {
        let row = self.row.checked_sub(offset)?;
        if row >= usize::from(history.height)
            || self.column + self.width > usize::from(history.width)
        {
            return None;
        }

        Some(Rect::new(
            history.x + self.column as u16,
            history.y + row as u16,
            self.width as u16,
            1,
        ))
    }
}

pub(super) fn link_style() -> Style {
    Style::new().fg(theme::REFERENCE_TEXT).underlined()
}

pub(super) fn append_links(
    rows: &mut Vec<Line<'static>>,
    links: &mut Vec<Link>,
    pages: &[NonZeroUsize],
    width: usize,
    inline: bool,
) {
    let style = link_style();
    if !inline || rows.is_empty() {
        rows.push(Line::default());
    }

    for page in pages {
        let label = format!("[p. {page}]");
        let line = rows.last_mut().unwrap();
        if line.width() > 0 {
            if line.width() + 1 + label.len() > width {
                rows.push(Line::default());
            } else {
                line.push_span(" ");
            }
        }

        let row = rows.len() - 1;
        let line = &mut rows[row];
        links.push(Link {
            page: *page,
            row,
            column: line.width(),
            width: label.len(),
        });
        line.push_span(Span::styled(label, style));
    }
}

#[derive(Default)]
pub(super) struct Citations {
    links: Vec<Link>,
    history: Rect,
    offset: usize,
    first_visible: usize,
    focused: Option<usize>,
    pressed: Option<usize>,
}

impl Citations {
    pub(super) fn has_focus(&self) -> bool {
        self.focused.is_some_and(|index| self.area(index).is_some())
    }

    pub(super) fn hide(&mut self) {
        self.history = Rect::default();
        self.pressed = None;
    }

    pub(super) fn update(
        &mut self,
        links: Vec<Link>,
        history: Rect,
        offset: usize,
        rows: &[Line<'_>],
    ) -> (usize, usize) {
        self.links = links;
        self.focused = self.focused.filter(|&index| index < self.links.len());
        let offset = self.visible_offset(history, offset);

        // The switcher already has a gap. Trim leading separators when painting,
        // preserving shaded prompt padding and the logical scroll position.
        let leading_blanks = rows
            .iter()
            .skip(offset)
            .take_while(|row| {
                let unshaded = |style: Style| style.bg.is_none_or(|bg| bg == theme::BACKGROUND);
                unshaded(row.style)
                    && row
                        .spans
                        .iter()
                        .all(|span| span.content.trim().is_empty() && unshaded(span.style))
            })
            .count();
        let first_visible = offset + leading_blanks;

        if self.history != history || self.offset != offset || self.first_visible != first_visible {
            self.pressed = None;
        }

        self.history = history;
        self.offset = offset;
        self.first_visible = first_visible;
        (offset, first_visible)
    }

    // Reflow can move the focused link. Keep Enter bound to it even with a draft.
    fn visible_offset(&self, history: Rect, offset: usize) -> usize {
        let Some(index) = self.focused else {
            return offset;
        };

        let row = self.links[index].row;
        let first_visible = (row + 1).saturating_sub(usize::from(history.height));
        offset.clamp(first_visible, row)
    }

    fn area(&self, index: usize) -> Option<Rect> {
        self.links
            .get(index)?
            .area(self.history, self.first_visible)
    }

    fn at(&self, point: Position) -> Option<usize> {
        (0..self.links.len())
            .find(|&index| self.area(index).is_some_and(|area| area.contains(point)))
    }

    pub(super) fn paint_focus(&self, frame: &mut Frame) {
        if let Some(area) = self.focused.and_then(|index| self.area(index)) {
            frame
                .buffer_mut()
                .set_style(area, theme::selected_control(theme::ACCENT));
        }
    }

    fn move_focus(&mut self, forward: bool) -> Option<usize> {
        if self.history.is_empty() || self.links.is_empty() {
            return None;
        }

        let last = self.links.len() - 1;
        let index = match self.focused {
            None => self
                .links
                .partition_point(|link| link.row < self.offset)
                .min(last),
            Some(index) if forward => (index + 1).min(last),
            Some(index) => index.saturating_sub(1),
        };
        self.focused = Some(index);
        Some(self.visible_offset(self.history, self.offset))
    }
}

pub(crate) enum CitationKey {
    Pass,
    Handled,
    Open(NonZeroUsize),
}

impl Assistant {
    pub(crate) fn hover_citations(&self, frame: &mut Frame, hover: &theme::Hover) {
        if self.command_suggestions_open() {
            return;
        }

        let citations = self.citations.borrow();
        let visible = (0..citations.links.len()).filter_map(|index| citations.area(index));
        hover.paint_all(frame, visible);

        if let Some(chat) = self.conversation() {
            hover.paint(frame, chat.transcript.borrow().button);
        }
    }

    pub(crate) fn clear_citation_focus(&mut self) {
        let citations = self.citations.get_mut();
        citations.focused = None;
        citations.pressed = None;
    }

    pub(crate) fn press_citation(&mut self, point: Position) {
        self.clear_citation_focus();
        if !self.command_suggestions_open() {
            let citations = self.citations.get_mut();
            citations.pressed = citations.at(point);
        }
    }

    pub(crate) fn release_citation(&mut self, point: Position) -> Option<NonZeroUsize> {
        let citations = self.citations.get_mut();
        let index = citations.pressed.take()?;
        if citations.at(point) != Some(index) {
            return None;
        }

        Some(citations.links[index].page)
    }

    pub(crate) fn citation_key(&mut self, key: KeyEvent) -> CitationKey {
        if self.command_suggestions_open() {
            return CitationKey::Pass;
        }

        let citations = self.citations.get_mut();
        let forward = match (key.code, key.modifiers) {
            _ if citations.focused.is_none() => return CitationKey::Pass,
            (KeyCode::Left | KeyCode::Up, KeyModifiers::NONE) => false,
            (KeyCode::Right | KeyCode::Down, KeyModifiers::NONE) => true,
            (KeyCode::Enter, KeyModifiers::NONE) if key.kind == KeyEventKind::Press => {
                let index = citations.focused.take().unwrap();
                // A resize can hide the focused link. Consume this confirmation
                // without opening an invisible target or submitting a draft.
                if citations.area(index).is_none() {
                    return CitationKey::Handled;
                }

                return CitationKey::Open(citations.links[index].page);
            }
            (KeyCode::Esc, KeyModifiers::NONE) | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                self.clear_citation_focus();
                return CitationKey::Handled;
            }
            _ => {
                self.clear_citation_focus();
                return CitationKey::Pass;
            }
        };

        self.move_citation_focus(forward);
        CitationKey::Handled
    }

    pub(crate) fn move_citation_focus(&mut self, forward: bool) {
        if let Some(offset) = self.citations.get_mut().move_focus(forward) {
            self.set_chat_scroll(offset);
        }
    }
}
