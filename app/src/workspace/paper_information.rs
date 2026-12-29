use std::cell::{Cell, RefCell};

use crossterm::event::{Event, KeyCode, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    style::Style,
    text::Line,
    widgets::Paragraph,
};

use super::{text::search_paste, view};
use crate::{
    page_graphics::PageGraphics,
    paper::{Paper, PaperId, Publication},
    scrollbar::{ListRows, ListScroll, Scroll},
    theme,
};

const WIDTH: u16 = 76;
const HEIGHT: u16 = 26;
const WHEEL_ROWS: usize = 3;

pub(super) struct Dialog {
    pub(super) paper: Paper,
    paragraphs: Vec<(String, Style)>,
    area: Cell<Rect>,
    pub(super) cite: Cell<Rect>,
    pub(super) close: Cell<Rect>,
    pub(super) copy: Cell<Rect>,
    doi_link: Option<String>,
    copy_requested: bool,
    scroll: Cell<usize>,
    limit: Cell<usize>,
    page: Cell<usize>,
    scrollbar: RefCell<ListScroll>,
}

impl Dialog {
    pub(super) fn new(preview: super::library::PaperPreview<'_>) -> Self {
        let notice = preview.notice(WIDTH).unwrap_or("No readable PDF");
        Self::with_availability(preview.paper, notice)
    }

    pub(super) fn with_availability(paper: &Paper, availability: &str) -> Self {
        let mut dialog = Self {
            paper: paper.clone(),
            paragraphs: Vec::new(),
            area: Cell::default(),
            cite: Cell::default(),
            close: Cell::default(),
            copy: Cell::default(),
            doi_link: None,
            copy_requested: false,
            scroll: Cell::default(),
            limit: Cell::default(),
            page: Cell::default(),
            scrollbar: RefCell::default(),
        };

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
            dialog.push(availability, theme::muted());
        }

        let (source, date_label) = match &paper.id {
            PaperId::Zotero { .. } => (String::new(), "Published"),
            PaperId::ArxivRecord { .. } => (paper.id.source_url(), "Submitted"),
            PaperId::Repository { .. } => (paper.id.label(), "Posted"),
            PaperId::Record { .. }
                if matches!(
                    paper.id.provider(),
                    Some(crate::discovery::Provider::Repository(_))
                ) =>
            {
                (paper.id.source_url(), "Posted")
            }
            PaperId::Record { .. } => (paper.id.source_url(), "Published"),
            PaperId::Arxiv { .. } => (paper.id.label(), "Submitted"),
            PaperId::Doaj { doaj_id, .. } => (format!("DOAJ {doaj_id}"), "Published"),
            PaperId::EuropePmc { pmcid, .. } => (format!("Europe PMC {pmcid}"), "Published"),
            PaperId::OpenAlex { openalex_id, .. } => {
                (format!("OpenAlex {openalex_id}"), "Published")
            }
        };
        if let Some(date) = paper.published_at {
            let published = if matches!(paper.id, PaperId::Zotero { .. }) {
                date.year().to_string()
            } else {
                date.date().to_string()
            };
            dialog.push(&format!("{date_label}  {published}"), theme::dialog());
        } else if let Some(year) = paper.publication_year() {
            dialog.push(&format!("{date_label}  {year}"), theme::dialog());
        }
        if let Some(indexed) = paper
            .publication
            .as_ref()
            .and_then(|details| details.indexed_at)
        {
            dialog.push(&format!("Indexed  {}", indexed.date()), theme::dialog());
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
        if let Some(number) = present(&publication.report_number) {
            citation.push(format!("Report {number}"));
        }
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

        self.doi_link = publication.doi.as_deref().and_then(doi_link);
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

    pub(super) fn draw(&self, frame: &mut Frame, feedback: Option<&str>) {
        let screen = frame.area();
        let width = WIDTH.min(screen.width.saturating_sub(2));
        let max_height = HEIGHT.min(screen.height.saturating_sub(2));
        let bounds = Rect::new(0, 0, width, max_height);
        let inner = view::dialog_content(bounds);
        let close = theme::keycap_action("Esc", "Close", theme::dialog());
        let cite = theme::keycap_action(super::cite::HINT, "Cite", theme::dialog());
        let copy = theme::keycap_action("d", "Copy DOI link", theme::dialog());
        let gap = 1;
        let first_row = close.width() + gap + cite.width();
        let stacked =
            self.doi_link.is_some() && usize::from(inner.width) < first_row + gap + copy.width();
        let footer_rows = if stacked { 2 } else { 1 };

        let [available, _, _] = view::shortcut_rows(inner, footer_rows, 1);
        let mut lines = self.lines(available.width);
        let unused = usize::from(available.height).saturating_sub(lines.len());
        let area = screen.centered(
            Constraint::Length(width),
            Constraint::Length(max_height - unused as u16),
        );
        self.area.set(area);
        theme::draw_dialog(frame, area, "Paper information");

        let [content, rule, footer] =
            view::shortcut_rows(view::dialog_content(area), footer_rows, 1);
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
        let close_area = Rect::new(
            footer.x,
            footer.y,
            footer.width.min(close.width() as u16),
            footer.height.min(1),
        );
        self.close.set(close_area);
        frame.render_widget(close, close_area);

        let cite_x = close_area.right().saturating_add(gap as u16);
        let cite_width = cite.width() as u16;
        let cite_area = if footer.right().saturating_sub(cite_x) >= cite_width {
            Rect::new(cite_x, footer.y, cite_width, close_area.height)
        } else {
            Rect::new(cite_x, footer.y, 0, 0)
        };
        self.cite.set(cite_area);
        frame.render_widget(cite, cite_area);

        if self.limit.get() > 0 {
            let reserved = if self.doi_link.is_some() && !stacked {
                copy.width() as u16 + 1
            } else {
                0
            };
            let x = cite_area.right() + reserved + 2;
            let rest = Rect::new(
                x,
                footer.y,
                footer.right().saturating_sub(x),
                close_area.height,
            );
            theme::draw_keys(frame, rest, &[("↑/↓", "Scroll")], false);
        }

        self.copy.set(Rect::default());
        if self.doi_link.is_none() || footer.height < footer_rows {
            return;
        }

        let x = if stacked {
            footer.x
        } else {
            cite_area.right() + gap as u16
        };
        let width = (footer.right() - x).min(copy.width() as u16);
        let compact = theme::keycap_action("d", "Copy DOI", theme::dialog());
        if usize::from(width) < compact.width() {
            return;
        }

        let copy_area = Rect::new(x, footer.bottom() - 1, width, 1);
        let label = if self.copy_requested
            && let Some(message) = feedback
        {
            theme::keycap_action("d", message, theme::dialog())
        } else if width < copy.width() as u16 {
            compact
        } else {
            copy
        };

        self.copy.set(copy_area);
        frame.render_widget(label, copy_area);
    }

    fn copy_link(&mut self, graphics: &mut PageGraphics) {
        if !self.copy.get().is_empty()
            && let Some(link) = &self.doi_link
        {
            graphics.copy_doi_link(link.clone());
            self.copy_requested = true;
        }
    }

    /// Return true when the reader should regain control.
    pub(super) fn handle(&mut self, event: Event, graphics: &mut PageGraphics) -> bool {
        let start = self.scroll.get();
        let next = match event {
            Event::Key(key) => {
                self.scrollbar.get_mut().cancel_drag();
                match key.code {
                    KeyCode::Esc => return true,
                    KeyCode::Char('d') if key.modifiers.is_empty() => {
                        self.copy_link(graphics);
                        return false;
                    }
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
                        if self.copy.get().contains(point) {
                            self.copy_link(graphics);
                            return false;
                        }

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

fn doi_link(value: &str) -> Option<String> {
    let value = value.trim_matches(' ');
    let lower = value.to_ascii_lowercase();
    let prefixes = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ];
    let doi = prefixes
        .iter()
        .find(|prefix| lower.starts_with(**prefix))
        .map_or(value, |prefix| {
            value[prefix.len()..].trim_start_matches(' ')
        });

    let (registrant, suffix) = doi.strip_prefix("10.")?.split_once('/')?;
    const REGISTRANT_DIGITS: std::ops::RangeInclusive<usize> = 4..=9;
    if !REGISTRANT_DIGITS.contains(&registrant.len())
        || !registrant.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }

    // Accept literal path segments only. Escapes and dot segments can change
    // the resolved identifier, and queries and fragments are not part of it.
    if suffix
        .split('/')
        .any(|part| matches!(part, "" | "." | ".."))
        || !suffix
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:@/".contains(ch))
    {
        return None;
    }

    Some(format!("https://doi.org/{doi}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_only_literal_doi_paths() {
        for prefix in ["", "DOI: ", "HTTPS://DOI.ORG/", "http://dx.doi.org/"] {
            let input = format!(" {prefix}10.1234/Study.v1(A)/b ");
            assert_eq!(
                doi_link(&input).as_deref(),
                Some("https://doi.org/10.1234/Study.v1(A)/b")
            );
        }

        for invalid in [
            "",
            "10.1/x",
            "10.123A/x",
            "10.1234/",
            "10.1234/../x",
            "10.1234/%2E%2E/x",
            "10.1234/x?query",
            "10.1234/x#frag",
            "10.1234/x\\y",
            "10.1234/x y",
            "10.1234/x\ny",
            "10.1234/x\x1b",
            "https://doi.org.example/10.1234/x",
        ] {
            assert_eq!(doi_link(invalid), None, "{invalid:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn paper_information_copies_by_key_and_retries_by_mouse() {
        use std::{env, fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

        use crossterm::event::{KeyEvent, KeyModifiers, MouseEvent};
        use ratatui::{Terminal, backend::TestBackend};

        // Restrict clipboard helpers to the child process's private PATH.
        let Some(directory) = env::var_os("DIDAKT_DOI_TEST_DIR") else {
            let directory = tempfile::tempdir().unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .arg("paper_information_copies_by_key_and_retries_by_mouse")
                .env("DIDAKT_DOI_TEST_DIR", directory.path())
                .env("PATH", directory.path())
                .env("WAYLAND_DISPLAY", "test")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        };

        let directory = Path::new(&directory);
        assert_eq!(env::var_os("PATH").unwrap(), directory);
        let mut graphics = PageGraphics::default();
        let paper = Paper {
            id: PaperId::record("W22").unwrap(),
            title: "DOI copy test".into(),
            authors: Vec::new(),
            summary: String::new(),
            categories: Vec::new(),
            pdf_url: String::new(),
            pdf_check_failed: false,
            published_at: None,
            publication: None,
        };
        let mut dialog = Dialog::with_availability(&paper, "No readable PDF");
        let key = Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        let mut terminal = Terminal::new(TestBackend::new(26, 12)).unwrap();

        for doi in [None, Some("invalid")] {
            dialog.publication(&Publication {
                doi: doi.map(str::to_owned),
                ..Default::default()
            });
            terminal.draw(|frame| dialog.draw(frame, None)).unwrap();
            assert!(!dialog.handle(key.clone(), &mut graphics));
            assert!(dialog.copy.get().is_empty());
            assert!(!graphics.is_pending());
        }

        dialog.publication(&Publication {
            doi: Some("doi:10.1234/Study".into()),
            ..Default::default()
        });
        let cite = Event::Key(KeyEvent::from(KeyCode::Char('y')));
        for (width, height) in [(26, 5), (10, 6)] {
            terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| dialog.draw(frame, None)).unwrap();
            assert!(dialog.copy.get().is_empty());
            let shows_cite = terminal.backend().to_string().contains("y  Cite");
            assert_eq!(shows_cite, width == 26);
            assert_eq!(
                crate::workspace::cite::requested(&cite, dialog.cite.get()),
                shows_cite
            );
            assert!(!dialog.handle(key.clone(), &mut graphics));
            assert!(!dialog.copy_requested);
            assert!(!graphics.is_pending());
        }

        terminal = Terminal::new(TestBackend::new(26, 6)).unwrap();
        terminal.draw(|frame| dialog.draw(frame, None)).unwrap();
        assert!(!dialog.handle(key, &mut graphics));
        let compact = terminal.backend().to_string();
        assert!(compact.contains("Copy DOI link"));
        assert!(crate::workspace::cite::requested(&cite, dialog.cite.get()));
        assert!(compact.contains("Close"));
        wait_for_feedback(&mut graphics, "Copy failed");

        let helper = if cfg!(target_os = "macos") {
            "pbcopy"
        } else {
            "wl-copy"
        };
        let helper = directory.join(helper);
        fs::write(
            &helper,
            "#!/bin/sh\n/bin/cat > \"$DIDAKT_DOI_TEST_DIR/link\"\n",
        )
        .unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();

        terminal
            .draw(|frame| dialog.draw(frame, graphics.doi_feedback()))
            .unwrap();
        assert!(terminal.backend().to_string().contains("Copy failed"));
        let target = dialog.copy.get();
        let click = Event::Mouse(MouseEvent {
            column: target.x,
            row: target.y,
            kind: MouseEventKind::Down(MouseButton::Left),
            modifiers: KeyModifiers::NONE,
        });
        assert!(!dialog.handle(click, &mut graphics));
        wait_for_feedback(&mut graphics, "Copied");
        terminal
            .draw(|frame| dialog.draw(frame, graphics.doi_feedback()))
            .unwrap();
        assert!(terminal.backend().to_string().contains("Copied"));
        assert!(dialog.handle(Event::Key(KeyCode::Esc.into()), &mut graphics));
        assert_eq!(
            fs::read_to_string(directory.join("link")).unwrap(),
            "https://doi.org/10.1234/Study"
        );
    }

    #[cfg(unix)]
    fn wait_for_feedback(graphics: &mut PageGraphics, expected: &str) {
        use std::time::{Duration, Instant};

        let deadline = Instant::now() + Duration::from_secs(5);
        while graphics.doi_feedback().is_none() {
            assert!(Instant::now() < deadline);
            graphics.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(graphics.doi_feedback(), Some(expected));
    }
}
