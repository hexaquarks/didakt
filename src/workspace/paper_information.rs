use std::cell::{Cell, RefCell};

use crossterm::event::{Event, KeyCode, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    style::Style,
    text::Line,
    widgets::{Block, Clear, Paragraph},
};

use super::{text::search_paste, view};
use crate::{
    paper::{PaperId, Publication},
    scrollbar::{ListRows, ListScroll, Scroll},
    theme,
};

const WIDTH: u16 = 76;
const HEIGHT: u16 = 26;
const WHEEL_ROWS: usize = 3;

#[derive(Default)]
pub(super) struct Dialog {
    paragraphs: Vec<(String, Style)>,
    area: Cell<Rect>,
    pub(super) close: Cell<Rect>,
    scroll: Cell<usize>,
    limit: Cell<usize>,
    page: Cell<usize>,
    scrollbar: RefCell<ListScroll>,
}

impl Dialog {
    pub(super) fn new(preview: super::library::PaperPreview<'_>) -> Self {
        let paper = preview.paper;
        let mut dialog = Self::default();
        dialog.space();

        let title = search_paste(&paper.title);
        let heading = if title.is_empty() {
            "Untitled paper"
        } else {
            &title
        };
        dialog.push(heading, theme::dialog().bold());
        dialog.push(&paper.authors.join(", "), theme::muted());
        dialog.space();

        if let Some(publication) = &paper.publication {
            dialog.publication(publication);
        }

        if !paper.id.has_pdf() {
            dialog.push(
                preview.notice(WIDTH).unwrap_or("No readable PDF"),
                theme::muted(),
            );
        }

        let (source, date_label) = match &paper.id {
            PaperId::ArxivRecord { .. } => {
                (format!("https://arxiv.org/abs/{}", paper.id), "Submitted")
            }
            PaperId::Record { record_id } => {
                let url = if record_id.starts_with('W') {
                    format!("https://openalex.org/{record_id}")
                } else if let Some(id) = record_id.strip_prefix("MED") {
                    format!("https://europepmc.org/article/MED/{id}")
                } else {
                    format!("https://europepmc.org/article/PMC/{record_id}")
                };
                (url, "Published")
            }
            PaperId::Arxiv { .. } => (paper.id.label(), "Submitted"),
            PaperId::EuropePmc { pmcid, .. } => (format!("Europe PMC {pmcid}"), "Published"),
            PaperId::OpenAlex { openalex_id, .. } => {
                (format!("OpenAlex {openalex_id}"), "Published")
            }
        };
        if let Some(date) = paper.published_at {
            dialog.push(&format!("{date_label}  {}", date.date()), theme::dialog());
        }
        dialog.push(&source, theme::muted());
        if !paper.categories.is_empty() {
            dialog.push(
                &format!("Subjects  {}", paper.categories.join(", ")),
                theme::dialog().fg(theme::ACCENT),
            );
        }

        if !paper.summary.trim().is_empty() {
            dialog.space();
            dialog.push("Abstract", theme::title(true));
            dialog.space();
            dialog.push(&paper.summary, theme::dialog());
        }
        dialog
    }

    fn publication(&mut self, publication: &Publication) {
        fn present(value: &Option<String>) -> Option<&str> {
            value
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
        }

        if let Some(venue) = present(&publication.venue) {
            self.push(venue, theme::dialog().italic());
        }

        let mut citation = Vec::new();
        if let Some(volume) = present(&publication.volume) {
            citation.push(format!("Vol. {volume}"));
        }
        if let Some(issue) = present(&publication.issue) {
            citation.push(format!("Issue {issue}"));
        }
        match (
            present(&publication.first_page),
            present(&publication.last_page),
        ) {
            (Some(first), Some(last)) if first != last => {
                citation.push(format!("Pages {first}–{last}"))
            }
            (Some(first), _) => citation.push(format!("Page {first}")),
            (None, Some(last)) => citation.push(format!("Last page {last}")),
            (None, None) => {}
        }
        self.push(&citation.join("   "), theme::dialog());

        if let Some(doi) = present(&publication.doi) {
            self.push(&format!("DOI  {doi}"), theme::dialog());
        }
    }

    fn push(&mut self, value: &str, style: Style) {
        let value = search_paste(value);
        if !value.is_empty() {
            self.paragraphs.push((value, style));
        }
    }

    fn space(&mut self) {
        self.paragraphs.push((String::new(), theme::dialog()));
    }

    fn lines(&self, width: u16) -> Vec<Line<'_>> {
        let mut lines = Vec::new();
        for (text, style) in &self.paragraphs {
            for line in textwrap::wrap(text, usize::from(width.max(1))) {
                lines.push(Line::styled(line, *style));
            }
        }
        lines
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let screen = frame.area();
        let width = WIDTH.min(screen.width.saturating_sub(2));
        let max_height = HEIGHT.min(screen.height.saturating_sub(2));
        let bounds = Rect::new(0, 0, width, max_height);
        let [available, _, _] = view::shortcut_rows(view::dialog_content(bounds), 1, 1);
        let mut lines = self.lines(available.width);
        let unused = usize::from(available.height).saturating_sub(lines.len());
        let area = screen.centered(
            Constraint::Length(width),
            Constraint::Length(max_height - unused as u16),
        );
        self.area.set(area);
        let block = Block::bordered()
            .border_style(theme::focus_rail(true))
            .style(theme::dialog())
            .title(Line::styled(" Paper information ", theme::dialog_title()));

        frame.render_widget(Clear, area);
        frame.render_widget(block, area);

        let [content, rule, footer] = view::shortcut_rows(view::dialog_content(area), 1, 1);
        let body = ListRows::single_lines(lines.len(), content.height).body(content);
        if body.width != content.width {
            lines = self.lines(body.width);
        }

        let rows = ListRows::single_lines(lines.len(), content.height);
        let page = usize::from(content.height);
        self.page.set(page);
        self.limit.set(lines.len().saturating_sub(page));
        let start = self.scroll.get().min(self.limit.get());
        self.scroll.set(start);

        let visible: Vec<_> = lines.into_iter().skip(start).take(page).collect();
        frame.render_widget(Paragraph::new(visible), body);
        self.scrollbar
            .borrow_mut()
            .draw(frame, content, rows, start, true);

        view::draw_footer_rule(frame, rule);
        let close = theme::keycap_action("Esc", "Close", theme::dialog());
        self.close.set(Rect {
            width: footer.width.min(close.width() as u16),
            ..footer
        });
        frame.render_widget(close, footer);
    }

    /// Return true when the reader should regain control.
    pub(super) fn handle(&mut self, event: Event) -> bool {
        let start = self.scroll.get();
        let next = match event {
            Event::Key(key) => {
                self.scrollbar.get_mut().cancel_drag();
                match key.code {
                    KeyCode::Esc => return true,
                    KeyCode::Up | KeyCode::Char('k') => start.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => start + 1,
                    KeyCode::PageUp => start.saturating_sub(self.page.get()),
                    KeyCode::PageDown => start + self.page.get(),
                    KeyCode::Home => 0,
                    KeyCode::End => self.limit.get(),
                    _ => return false,
                }
            }
            Event::Mouse(mouse) => {
                if let Some(update) = self.scrollbar.get_mut().mouse(mouse) {
                    if let Scroll::To(window) = update {
                        self.scroll.set(window.start);
                    }
                    return false;
                }
                match mouse.kind {
                    MouseEventKind::ScrollUp => start.saturating_sub(WHEEL_ROWS),
                    MouseEventKind::ScrollDown => start + WHEEL_ROWS,
                    MouseEventKind::Down(MouseButton::Left) => {
                        let point = Position::new(mouse.column, mouse.row);
                        return !self.area.get().contains(point)
                            || self.close.get().contains(point);
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
        self.scroll.set(next.min(self.limit.get()));
        false
    }
}
