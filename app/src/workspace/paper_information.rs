mod layout;
mod selection;

pub(super) use layout::Layout;
pub(super) use selection::Selection;
use std::{
    cell::{Cell, RefCell},
    io,
    thread::JoinHandle,
    time::Instant,
};

use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
};

use super::{text::search_paste, view};
use crate::{
    page_graphics::PageGraphics,
    paper::{Paper, PaperId, Publication},
    scrollbar::{ListRows, ListScroll, Scroll},
    theme,
};

const WIDTH: u16 = 114;
const HEIGHT: u16 = 36;
const WHEEL_ROWS: usize = 3;
const SPACIOUS_ROWS: u16 = 20;

struct Detail {
    label: String,
    value: String,
    link: Option<String>,
}

pub(super) struct Dialog {
    pub(super) paper: Paper,
    title: String,
    authors: String,
    summary: String,
    availability: String,
    details: Vec<Detail>,
    focused_link: Option<usize>,
    pressed_link: Option<(Position, String)>,
    pending_link: Option<(Instant, String)>,
    launch: Option<JoinHandle<io::Result<()>>>,
    link_failed: bool,
    #[cfg(test)]
    opened: Option<String>,
    layout: RefCell<Layout>,
    selection: Selection,
    pub(super) copy_text: Cell<Rect>,
    pub(super) auto_copy: bool,
    text_requested: bool,
    can_copy_text: Cell<bool>,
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
        let notice = preview
            .notice(WIDTH)
            .unwrap_or(if preview.paper.id.has_pdf() {
                "PDF available"
            } else {
                "No readable PDF"
            });
        Self::with_availability(preview.paper, notice)
    }

    pub(super) fn with_availability(paper: &Paper, availability: &str) -> Self {
        let mut dialog = Self {
            paper: paper.clone(),
            title: search_paste(&paper.title),
            authors: search_paste(&paper.authors.join(", ")),
            summary: paper
                .summary
                .lines()
                .map(search_paste)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            availability: availability.to_owned(),
            details: Vec::new(),
            focused_link: None,
            pressed_link: None,
            pending_link: None,
            launch: None,
            link_failed: false,
            #[cfg(test)]
            opened: None,
            layout: RefCell::default(),
            selection: Selection::default(),
            copy_text: Cell::default(),
            auto_copy: false,
            text_requested: false,
            can_copy_text: Cell::default(),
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

        if dialog.title.is_empty() {
            dialog.title = "Untitled paper".into();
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
            dialog.detail(&format!("◷ {date_label}"), &published);
        } else if let Some(year) = paper.publication_year() {
            dialog.detail(&format!("◷ {date_label}"), &year.to_string());
        }
        if let Some(indexed) = paper
            .publication
            .as_ref()
            .and_then(|details| details.indexed_at)
        {
            dialog.detail("◷ Indexed", &indexed.date().to_string());
        }
        dialog.link_detail("↗ Source", &source, Some(paper.id.source_url()));
        if let Some(publication) = &paper.publication {
            dialog.publication(publication);
        }
        let subjects = paper
            .categories
            .iter()
            .map(|code| {
                let label = crate::taxonomy::Taxonomy::bundled().subject_label(code);
                if label != *code && !code.contains(':') {
                    format!("{label} ({code})")
                } else {
                    label.into_owned()
                }
            })
            .collect::<Vec<_>>();
        dialog.detail("◇ Subjects", &subjects.join(", "));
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
            self.detail("▤ Venue", venue);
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
        self.detail("§ Citation", &citation.join("   "));

        self.doi_link = publication.doi.as_deref().and_then(doi_link);
        if let Some(doi) = present(&publication.doi) {
            self.link_detail("# DOI", doi, self.doi_link.clone());
        }
    }

    fn detail(&mut self, label: &str, value: &str) {
        self.link_detail(label, value, None);
    }

    fn link_detail(&mut self, label: &str, value: &str, link: Option<String>) {
        let text = search_paste(value);
        if !text.is_empty() {
            self.details.push(Detail {
                label: label.to_owned(),
                value: text,
                link: link.filter(|url| url.starts_with("https://")),
            });
            self.layout.get_mut().bounds = Rect::default();
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame, feedback: Option<&str>) {
        let screen = frame.area();
        let width = WIDTH.min(screen.width.saturating_sub(2));
        let max_height = HEIGHT.min(screen.height.saturating_sub(2));
        let bounds = Rect::new(0, 0, width, max_height);
        let inner = view::dialog_content(bounds);
        let selecting = self.selection.active;
        let close = theme::keycap_action(
            "Esc",
            if selecting { "Clear" } else { "Close" },
            theme::dialog(),
        );
        let cite = theme::keycap_action(super::cite::HINT, "Cite", theme::dialog());
        let copy = theme::keycap_action("d", "Copy DOI link", theme::dialog());
        let gap = 1;
        let first_row = close.width() + gap + cite.width();
        let stacked =
            self.doi_link.is_some() && usize::from(inner.width) < first_row + gap + copy.width();
        let base_rows = if stacked { 2 } else { 1 };
        let first_width = if self.doi_link.is_some() && !stacked {
            first_row + gap + copy.width()
        } else {
            first_row
        };
        let feedback_width = theme::keycap_action("Enter", "Copy failed", theme::dialog()).width();
        let needs_row = usize::from(inner.width) < first_width + 2 + feedback_width;
        self.can_copy_text.set(
            usize::from(inner.width) >= feedback_width
                && inner.height > base_rows + u16::from(needs_row),
        );
        let own_row = selecting && needs_row && self.can_copy_text.get();
        let footer_rows = base_rows + u16::from(own_row);

        let [available, _, _] = view::shortcut_rows(inner, footer_rows, 1);
        let mut layout = self.layout.borrow_mut();
        let reflow = layout.bounds.width != available.width;
        let resized = layout.bounds != available;
        let compact = available.height < SPACIOUS_ROWS;
        if resized {
            *layout = Layout::new(self, available.width, compact);
        }
        let unused = usize::from(available.height).saturating_sub(layout.height);
        let area = screen.centered(
            Constraint::Length(width),
            Constraint::Length(max_height - unused as u16),
        );
        self.area.set(area);
        let heading = if self.link_failed {
            "Paper information — Could not open link"
        } else {
            "Paper information"
        };
        theme::draw_dialog(frame, area, heading);

        let [content, rule, footer] =
            view::shortcut_rows(view::dialog_content(area), footer_rows, 1);
        let body = ListRows::single_lines(layout.height, content.height).body(content);
        if resized && body.width != content.width {
            *layout = Layout::new(self, body.width, compact);
        }
        layout.bounds = available;
        layout.area = body;
        let rows = ListRows::single_lines(layout.height, content.height);
        let page = usize::from(content.height);
        self.page.set(page);
        self.limit.set(layout.height.saturating_sub(page));
        let selected = self.selection.range(&layout);
        let mut start = self.scroll.get().min(self.limit.get());
        if reflow && let Some(row) = self.selection.cursor_row(&layout) {
            start = row.saturating_sub(page / 2).min(self.limit.get());
        }
        if let Some((range, _)) = self.focused_link.and_then(|index| layout.links.get(index))
            && let Some(first) = layout.glyphs.get(range.start)
        {
            let last = layout.glyphs[range.end - 1].row;
            start = start
                .max((last + 1).saturating_sub(page))
                .min(first.row)
                .min(self.limit.get());
        }
        self.scroll.set(start);
        layout.draw(frame, start, selected, self.focused_link);
        drop(layout);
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

        let reserved = if self.doi_link.is_some() && !stacked {
            copy.width() as u16 + 1
        } else {
            0
        };
        let x = cite_area.right() + reserved + 2;
        let mut rest = Rect::new(
            x,
            footer.y,
            footer.right().saturating_sub(x),
            close_area.height,
        );
        if own_row && footer.height == footer_rows {
            rest = Rect::new(footer.x, footer.bottom() - 1, footer.width, 1);
        }
        self.copy_text.set(Rect::default());
        if selecting && self.can_copy_text.get() {
            let label = feedback.filter(|_| self.text_requested).unwrap_or("Copy");
            let action = theme::keycap_action("Enter", label, theme::dialog());
            if usize::from(rest.width) >= action.width() {
                let target = Rect {
                    width: action.width() as u16,
                    ..rest
                };
                self.copy_text.set(target);
                frame.render_widget(action, target);
            }
        } else if self.limit.get() > 0 {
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

        let copy_area = Rect::new(x, footer.y + base_rows - 1, width, 1);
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
            graphics.copy_paper_text(link.clone());
            self.copy_requested = true;
            self.text_requested = false;
        }
    }

    fn copy_selected(&mut self, graphics: &mut PageGraphics) {
        if self.can_copy_text.get()
            && let Some(text) = self.selection.text(self.layout.get_mut())
        {
            graphics.copy_paper_text(text);
            self.text_requested = true;
            self.copy_requested = false;
        }
    }

    fn dismiss(&mut self) -> bool {
        let close = !self.selection.active;
        self.selection = Selection::default();
        close
    }

    fn navigate_links(&mut self, key: crossterm::event::KeyEvent) -> bool {
        let links = &self.layout.get_mut().links;
        if self.selection.active || links.is_empty() {
            return false;
        }

        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            let reverse =
                key.code == KeyCode::BackTab || key.modifiers.contains(KeyModifiers::SHIFT);
            let count = links.len();
            self.focused_link = Some(if reverse {
                (self.focused_link.unwrap_or(0) + count - 1) % count
            } else {
                self.focused_link.map_or(0, |index| (index + 1) % count)
            });
            return true;
        }

        if key.code == KeyCode::Enter
            && key.modifiers.is_empty()
            && let Some((_, url)) = self.focused_link.and_then(|index| links.get(index))
        {
            if self.launch.is_none() {
                self.link_failed = false;
                self.pending_link = Some((Instant::now(), url.clone()));
            }
            return true;
        }
        self.focused_link = None;
        false
    }

    fn release_link(&mut self, point: Position, start: usize) {
        let layout = self.layout.get_mut();
        if let Some((pressed, url)) = self.pressed_link.take()
            && pressed == point
            && let Some(index) = layout.hit(point, start, false)
            && layout.link_at(index) == Some(url.as_str())
        {
            // A second click within this interval selects a word instead.
            self.pending_link = Some((Instant::now() + selection::CLICK_INTERVAL, url));
        }
    }

    pub(super) fn poll(&mut self, now: Instant) -> bool {
        if self.launch.as_ref().is_some_and(JoinHandle::is_finished) {
            let launch = self.launch.take().expect("finished link launch");
            self.link_failed = !matches!(launch.join(), Ok(Ok(())));
            return true;
        }

        if self
            .pending_link
            .as_ref()
            .is_some_and(|(deadline, _)| now >= *deadline)
        {
            let (_, url) = self.pending_link.take().expect("pending link");
            #[cfg(test)]
            {
                self.opened = Some(url);
            }
            #[cfg(not(test))]
            {
                self.launch = Some(open::that_in_background(url));
            }
            return true;
        }
        self.scroll_drag(now)
    }

    pub(super) fn cancel_drag(&mut self) {
        self.pressed_link = None;
        self.pending_link = None;
        self.selection.drag = None;
        self.scrollbar.get_mut().cancel_drag();
    }

    /// Return true when the reader should regain control.
    pub(super) fn handle(&mut self, event: Event, graphics: &mut PageGraphics) -> bool {
        let start = self.scroll.get();
        let next = match event {
            Event::Key(key) => {
                self.cancel_drag();
                if self.navigate_links(key) {
                    return false;
                }
                if self.move_selection(key) {
                    self.text_requested = false;
                    return false;
                }
                match key.code {
                    KeyCode::Esc => return self.dismiss(),
                    KeyCode::Enter if key.modifiers.is_empty() => {
                        self.copy_selected(graphics);
                        return false;
                    }
                    KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => {
                        self.copy_selected(graphics);
                        return false;
                    }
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
                let point = Position::new(mouse.column, mouse.row);
                if !matches!(mouse.kind, MouseEventKind::Moved | MouseEventKind::Up(_)) {
                    self.focused_link = None;
                    self.pending_link = None;
                    self.pressed_link = None;
                }
                if self.selection.drag.is_some()
                    && matches!(
                        mouse.kind,
                        MouseEventKind::Drag(MouseButton::Left)
                            | MouseEventKind::Up(MouseButton::Left)
                    )
                {
                    // Clearing a selection may move the text under a stationary pointer.
                    if self.selection.drag != Some(point) {
                        self.selection.extend(self.layout.get_mut(), point, start);
                    }
                    if mouse.kind == MouseEventKind::Up(MouseButton::Left) {
                        self.selection.drag = None;
                        if mouse.modifiers.is_empty() {
                            self.release_link(point, start);
                        }
                        if self.auto_copy && self.layout.get_mut().area.contains(point) {
                            self.copy_selected(graphics);
                        }
                    } else {
                        self.selection.drag = Some(point);
                    }
                    return false;
                }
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
                        if self.copy.get().contains(point) {
                            self.copy_link(graphics);
                        } else if self.copy_text.get().contains(point) {
                            self.copy_selected(graphics);
                        } else if self.close.get().contains(point) {
                            return self.dismiss();
                        } else if !self.area.get().contains(point) {
                            return true;
                        } else {
                            let layout = self.layout.get_mut();
                            self.text_requested = false;
                            if let Some(index) = layout.hit(point, start, false) {
                                let clearing = self.selection.active;
                                self.selection.press(layout, index, point);
                                if !clearing
                                    && !self.selection.active
                                    && mouse.modifiers.is_empty()
                                    && self.launch.is_none()
                                    && let Some(url) = layout.link_at(index)
                                {
                                    self.pressed_link = Some((point, url.to_owned()));
                                    self.link_failed = false;
                                }
                            } else {
                                self.selection = Selection::default();
                            }
                        }
                        return false;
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
            .draw(|frame| dialog.draw(frame, graphics.paper_feedback()))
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
            .draw(|frame| dialog.draw(frame, graphics.paper_feedback()))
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
        while graphics.paper_feedback().is_none() {
            assert!(Instant::now() < deadline);
            graphics.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(graphics.paper_feedback(), Some(expected));
    }
}
