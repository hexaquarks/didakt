// Preview controls adapted from Texo 0.4.0 workspace_view.rs and pdf_toolbar.rs. See LICENSE.

use std::{
    cell::{Cell, RefCell},
    io,
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Position, Rect},
    style::Stylize,
    text::Line,
    widgets::Paragraph,
};

use crate::library::ReadingPosition;
use crate::math::render_prose;
use crate::page_graphics::{GraphicsStatus, PageGraphics};
use crate::paper::Paper;
use crate::paper_source::PaperSource;
use crate::pdf::PdfDocument;
use crate::theme;

use super::library::{Dashboard, REMOVING_STATUS, SAVED_STATUS};
use super::pdf_loading::{PdfLoading, Surface};
use super::view::draw_empty_state;

mod history;
mod pages;
mod search;
mod toolbar;

pub(super) use toolbar::ToolbarInput;

const MIN_COMPACT_PDF_ROWS: u16 = 3;
const HEADER_GAP_ROWS: u16 = 1;
const TOOLBAR_ROWS: u16 = 1;
const MAX_TITLE_ROWS: u16 = 2;

fn title_lines(title: &str, width: u16, gutter: u16, rows: u16) -> Vec<Line<'static>> {
    // Mirror the bookmark gutter when the whole title still fits centered.
    let title = render_prose(title);
    let width = usize::from(width);
    let gutter = usize::from(gutter);
    let options = textwrap::Options::new(width).wrap_algorithm(textwrap::WrapAlgorithm::FirstFit);

    let centered_width = width.saturating_sub(2 * gutter);
    let needs_wrap = Line::raw(title.as_ref()).width() > width - gutter;
    if centered_width >= gutter || (centered_width > 0 && needs_wrap) {
        let mirrored = " ".repeat(2 * gutter);
        let centered = textwrap::wrap(&title, options.clone().initial_indent(&mirrored));
        if centered.len() <= usize::from(rows) {
            return centered
                .into_iter()
                .map(|line| Line::raw(line.trim_start().to_owned()))
                .collect();
        }
    }

    // Longer titles can use the full width below the bookmark.
    let indent = " ".repeat(gutter);
    let options = options.initial_indent(&indent);

    super::text::wrapped_excerpt(&title, options, usize::from(rows))
        .into_iter()
        .map(|line| Line::raw(line.trim_start().to_owned()))
        .collect()
}

pub(super) struct ReaderPresentation {
    pub(super) focused: bool,
    pub(super) pages_visible: bool,
    pub(super) pane: Rect,
    pub(super) stacked_above_chat: bool,
}

pub(super) struct Reader {
    history: history::History,
    pub(super) search: RefCell<Option<crate::pdf::search::Search>>,
    pub(super) search_field: Option<search::SearchField>,
    pub paper: Paper,
    pub position: ReadingPosition,
    pub last_presented_request: ReadingPosition,
    pub(super) activity_visit: Option<super::activity::VisitCursor>,
    pub(super) restoring: bool,
    pub(super) original_page: bool,
    pub(super) focus_notes_on_open: bool,
    pub(super) sidebar_override: Option<bool>,
    pub(super) sidebar_slide: Option<(Rect, super::slide::Slide)>,
    pub(super) opened_at: Option<time::OffsetDateTime>,
    state: LoadState,
    purpose: ReaderPurpose,
    pub(super) pages: RefCell<pages::Pages>,
    pub(super) toolbar_focus: Cell<Option<KeyCode>>,
    pub(super) viewer: super::pdf_viewer::PdfViewer,
    pub(super) notice_space: Cell<Rect>,
    toolbar_order: RefCell<Vec<KeyCode>>,
    toolbar_keys: RefCell<Vec<(Rect, KeyCode)>>,
}

enum ReaderPurpose {
    Reading,
    Pinned(Box<PaperSource>),
}

enum LoadState {
    Loading { downloading: bool },
    Ready(PdfDocument),
    Failed(OpenFailure),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Recovery {
    Retry,
    Abstract,
    Back,
}

impl Recovery {
    pub(super) fn control(self) -> (KeyCode, &'static str, &'static str) {
        match self {
            Self::Retry => (KeyCode::Char('r'), "r", "Retry"),
            Self::Abstract => (KeyCode::Char('i'), "i", "Abstract"),
            Self::Back => (KeyCode::Esc, "Esc", "Back"),
        }
    }
}

struct OpenFailure {
    message: String,
    retry: bool,
}

impl OpenFailure {
    fn new(paper: &Paper, error: io::Error) -> Self {
        use crate::pdf::{DamagedCopy, RepairStatus, has_download_url};
        use io::ErrorKind;

        let source = has_download_url(&paper.pdf_url);
        let cache_miss = error
            .get_ref()
            .is_some_and(|cause| cause.is::<super::pdf_loads::CacheMiss>());
        let damage = error
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<DamagedCopy>());
        let (message, retry) = if let Some(cause) = crate::pdf::MutoolFailure::cause(&error) {
            let message = if cause == ErrorKind::PermissionDenied {
                "Cannot run the PDF reader. Check execution permissions."
            } else if cfg!(windows) && cause == ErrorKind::NotFound {
                crate::pdf::MutoolFailure::MISSING_BUNDLED_READER
            } else {
                "Cannot run mutool. Check the MuPDF installation."
            };
            (message, true)
        } else if matches!(paper.id, crate::paper::PaperId::Zotero { .. }) {
            (
                "Local PDF unavailable. Check the original or import it again.",
                false,
            )
        } else if let Some(damage) = damage {
            match damage.repair {
                RepairStatus::Available if source => (
                    "Local PDF damaged. Retry checks a new copy before replacing it.",
                    true,
                ),
                RepairStatus::Rejected => (
                    "Replacement failed validation. The local file was kept.",
                    true,
                ),
                _ => ("Local PDF damaged. No replacement available.", false),
            }
        } else {
            match error.kind() {
                ErrorKind::NotFound if cache_miss && source => ("PDF not saved locally.", true),
                ErrorKind::NotFound | ErrorKind::InvalidInput | ErrorKind::PermissionDenied => {
                    ("PDF unavailable.", false)
                }
                ErrorKind::InvalidData => ("PDF could not be verified.", false),
                ErrorKind::WouldBlock => ("PDF unavailable right now. Retry later.", true),
                ErrorKind::ConnectionAborted | ErrorKind::TimedOut => (
                    "Download failed. Check your connection or retry later.",
                    true,
                ),
                _ if !source => ("PDF unavailable.", false),
                _ => ("Could not open PDF.", true),
            }
        };

        Self {
            message: message.into(),
            retry,
        }
    }
}

pub(super) enum Action {
    ToggleBookmark,
    Retry,
    RetryGraphics,
}

impl Reader {
    pub(super) fn new(paper: Paper) -> Self {
        Self {
            paper,
            history: history::History::default(),
            search: RefCell::default(),
            search_field: None,
            pages: RefCell::default(),
            toolbar_focus: Cell::default(),
            viewer: Default::default(),
            notice_space: Cell::default(),
            toolbar_order: RefCell::default(),
            toolbar_keys: RefCell::default(),
            state: LoadState::Loading { downloading: false },
            purpose: ReaderPurpose::Reading,
            position: ReadingPosition::default(),
            last_presented_request: ReadingPosition::default(),
            opened_at: None,
            activity_visit: None,
            restoring: false,
            original_page: false,
            focus_notes_on_open: false,
            sidebar_override: None,
            sidebar_slide: None,
        }
    }

    pub(super) fn for_source(source: PaperSource) -> Self {
        let mut reader = Self::new(source.opening_paper());
        reader.purpose = ReaderPurpose::Pinned(Box::new(source));
        reader
    }

    pub(super) fn tracks_reading_position(&self) -> bool {
        matches!(self.purpose, ReaderPurpose::Reading)
    }

    pub(super) fn is_loading(&self) -> bool {
        matches!(self.state, LoadState::Loading { .. })
    }

    fn reset_navigation(&mut self) {
        self.viewer = Default::default();
        self.history = history::History::default();
        self.pages.replace(Default::default());
        self.search_field = None;
        self.search.replace(None);
    }

    pub(super) fn begin_retry(&mut self) {
        self.reset_navigation();
        self.state = LoadState::Loading { downloading: false };
    }

    pub(super) fn set_downloading(&mut self, started: bool) -> bool {
        let LoadState::Loading { downloading } = &mut self.state else {
            return false;
        };

        let changed = *downloading != started;
        *downloading = started;
        changed
    }

    pub(super) fn finish_open(&mut self, result: io::Result<PdfDocument>, resume: ReadingPosition) {
        self.reset_navigation();
        let result = result.map_err(|error| OpenFailure::new(&self.paper, error));
        let result = match &self.purpose {
            ReaderPurpose::Pinned(source) => result
                .map_err(|mut failure| {
                    failure.message = format!("{source}: {}", failure.message);
                    failure
                })
                .and_then(|document| {
                    let page = source.page_in(&document).map_err(|error| OpenFailure {
                        message: error.to_string(),
                        retry: false,
                    })?;
                    let position = ReadingPosition {
                        page: page.get(),
                        ..ReadingPosition::default()
                    };
                    Ok((document, position))
                }),
            _ => result.map(|document| (document, resume)),
        };

        self.state = match result {
            Ok((document, resume)) => {
                self.position = ReadingPosition {
                    page: resume.page.clamp(1, document.page_count()),
                    ..resume
                };
                // A shorter replacement needs a position write once the clamped page is visible.
                self.last_presented_request = resume;
                self.restoring = false;

                LoadState::Ready(document)
            }
            Err(error) => LoadState::Failed(error),
        };
    }

    pub(super) fn open_in_viewer(&mut self) {
        if let LoadState::Ready(document) = &self.state {
            self.viewer.open(document);
        }
    }

    pub(super) fn document(&self) -> Option<&PdfDocument> {
        match &self.state {
            LoadState::Ready(document) => Some(document),
            _ => None,
        }
    }

    pub(super) fn failed(&self) -> bool {
        matches!(self.state, LoadState::Failed(_))
    }

    pub(super) fn recovery(&self) -> Option<Recovery> {
        let LoadState::Failed(failure) = &self.state else {
            return None;
        };

        if failure.retry {
            Some(Recovery::Retry)
        } else if !self.paper.summary.trim().is_empty() {
            Some(Recovery::Abstract)
        } else {
            Some(Recovery::Back)
        }
    }

    pub(super) fn handle_key(
        &mut self,
        key: KeyCode,
        graphics: &mut PageGraphics,
    ) -> Option<Action> {
        if key == KeyCode::Char('r') && self.recovery() == Some(Recovery::Retry) {
            return Some(Action::Retry);
        }

        if matches!(key, KeyCode::Char('[' | ']' | '+' | '=' | '-' | '0' | 'w')) {
            graphics.show_original();
            self.manual_move(self.position);
        }

        let document = self.document()?;
        let previous = self.position;
        let page_count = document.page_count();

        match key {
            KeyCode::Char('m') => graphics.toggle_text(),
            KeyCode::Char('b') => self.traverse(history::Jump::Back, graphics),
            KeyCode::Char('f') => self.traverse(history::Jump::Forward, graphics),
            KeyCode::Char('+' | '=' | '-') => {
                self.position = graphics.zoom(document, previous, key != KeyCode::Char('-'));
            }
            KeyCode::Char('0' | 'w') => {
                graphics.stop_following_selection();
                graphics.fit(document, previous.page, key == KeyCode::Char('w'));
                self.position = ReadingPosition {
                    page: previous.page,
                    ..ReadingPosition::default()
                };
            }
            KeyCode::Char('[') => graphics.pan(previous.page, false),
            KeyCode::Char(']') => graphics.pan(previous.page, true),
            KeyCode::Char('s') => return Some(Action::ToggleBookmark),
            KeyCode::Char('r') => {
                if graphics.text_failed() {
                    document.retry_text();
                }
                return Some(Action::RetryGraphics);
            }
            KeyCode::Left | KeyCode::PageUp | KeyCode::Char('h') if previous.page > 1 => {
                self.history.finish();
                self.set_page(previous.page - 1, graphics);
            }
            KeyCode::Right | KeyCode::PageDown | KeyCode::Char('l')
                if previous.page < page_count =>
            {
                self.history.finish();
                self.set_page(previous.page + 1, graphics);
            }
            KeyCode::Down | KeyCode::Up | KeyCode::Char('j' | 'k') => {
                let rows = if matches!(key, KeyCode::Down | KeyCode::Char('j')) {
                    1
                } else {
                    -1
                };
                self.manual_move(graphics.scroll(previous, rows));
            }
            _ => {}
        }

        None
    }

    pub(super) fn link_key(&mut self, key: KeyEvent, graphics: &mut PageGraphics) -> bool {
        if self.search_field.is_some()
            || self.toolbar_focus.get().is_some()
            || self.pages.borrow().focused
            || !graphics.accepts_link_keys(self.position)
            || graphics.selection_status().is_some()
        {
            return false;
        }
        let Some(document) = self.document() else {
            return false;
        };

        match (key.code, key.modifiers) {
            (KeyCode::Char('v'), KeyModifiers::NONE) => graphics.step_link(document, false),
            (KeyCode::Char('V'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                graphics.step_link(document, true)
            }
            (KeyCode::Esc, KeyModifiers::NONE) => return graphics.clear_link_focus(),
            (KeyCode::Enter, KeyModifiers::NONE) => {
                let Some(target) = graphics.take_link(document) else {
                    return false;
                };
                self.follow_link(target, graphics);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn follow_link(
        &mut self,
        target: crate::pdf::Destination,
        graphics: &mut PageGraphics,
    ) {
        self.history.begin(history::Jump::Link, graphics);
        self.release_search();
        self.position = graphics.reveal_link(target);
    }

    pub(super) fn scroll_rows(&mut self, rows: i32, graphics: &mut PageGraphics) {
        if self.document().is_some() {
            self.manual_move(graphics.scroll(self.position, rows));
        }
    }

    pub(super) fn go_to_page(&mut self, page: usize, graphics: &mut PageGraphics) {
        if let Some(document) = self.document() {
            let page = page.clamp(1, document.page_count());
            self.jump_to_page(page, graphics);
        }
    }

    pub(super) fn outline_open(&self) -> bool {
        self.pages.borrow().outline_open()
    }

    /// The current Find match, where a caret can start.
    pub(super) fn found_text(&self) -> Option<(usize, crate::pdf::search::Region)> {
        self.search.borrow().as_ref()?.reveal()
    }

    fn set_page(&mut self, page: usize, graphics: &mut PageGraphics) {
        self.release_search();
        graphics.stop_following_selection();
        graphics.reset_pan();
        self.position = ReadingPosition {
            page,
            ..ReadingPosition::default()
        };
    }

    pub(super) fn zoom_at(
        &mut self,
        graphics: &mut PageGraphics,
        point: Position,
        increase: bool,
    ) -> bool {
        let Some(document) = self.document() else {
            return false;
        };
        let Some(position) = graphics.zoom_at(document, point, increase) else {
            return false;
        };

        self.manual_move(position);
        graphics.stop_following_selection();
        true
    }

    pub(super) fn minimum_compact_height(&self, dashboard: &Dashboard) -> u16 {
        let header_rows = HEADER_GAP_ROWS + TOOLBAR_ROWS + MAX_TITLE_ROWS;
        header_rows + self.minimum_compact_body_height(dashboard)
    }

    fn minimum_compact_body_height(&self, dashboard: &Dashboard) -> u16 {
        let notice_rows = u16::from(dashboard.write_error(&self.paper.id).is_some());
        MIN_COMPACT_PDF_ROWS + notice_rows
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        presentation: ReaderPresentation,
        dashboard: &Dashboard,
        graphics: &mut PageGraphics,
        loading: &PdfLoading,
    ) {
        self.notice_space.set(Rect::default());
        self.toolbar_keys.borrow_mut().clear();
        self.toolbar_order.borrow_mut().clear();
        if area.is_empty() {
            self.toolbar_focus.set(None);
            return;
        }

        let save_status = dashboard.save_status(&self.paper.id);
        let (save, saved) = if super::terminal_icons::ghostty_icons_available() {
            ("", "")
        } else {
            ("Save", SAVED_STATUS)
        };

        let (label, style) = match save_status {
            Some(SAVED_STATUS) => (saved, theme::text().fg(theme::PRIMARY_ACTION)),
            Some(message) => (message, theme::muted()),
            None if self.document().is_some() => (save, theme::text()),
            None => (save, theme::muted()),
        };
        let bookmark = theme::keycap_action("s", label, style);
        let width = bookmark.width() as u16;

        // The action includes one trailing space. Keep the title clear of the keycap too.
        let right_padding = theme::PANEL_PADDING.saturating_sub(1);
        let available_width = area.width.saturating_sub(1);
        let action_width = (width + right_padding).min(available_width);

        // Reserve room for the widest bookmark state so a write cannot reflow the title.
        let removing_width =
            theme::keycap_action("s", REMOVING_STATUS, theme::muted()).width() as u16;
        let gutter = (removing_width + right_padding + theme::PANEL_PADDING).min(available_width);

        let body_rows = if presentation.stacked_above_chat {
            self.minimum_compact_body_height(dashboard)
        } else {
            1
        };
        let header_space = area.height.saturating_sub(body_rows + TOOLBAR_ROWS);
        let header_space = if self.document().is_some() {
            pages::Pages::header_budget(presentation.pane, header_space)
        } else {
            header_space
        };
        let gap_rows = HEADER_GAP_ROWS.min(header_space.saturating_sub(1));
        let title = title_lines(
            &self.paper.title,
            area.width,
            gutter,
            MAX_TITLE_ROWS.min(header_space - gap_rows),
        );
        let title_rows = title.len() as u16;

        let document_gap = HEADER_GAP_ROWS.min(header_space.saturating_sub(title_rows + gap_rows));
        let [heading, gap, toolbar, margin, body] = Layout::vertical([
            Constraint::Length(title_rows),
            Constraint::Length(gap_rows),
            Constraint::Length(TOOLBAR_ROWS),
            Constraint::Length(document_gap),
            Constraint::Fill(1),
        ])
        .areas(area);

        // Only the document body shares space with thumbnails. The title and
        // toolbar always span the entire reader, including the Pages column.
        let mut heading = heading;
        let mut body = body;
        let mut pages_visible = false;
        if self.document().is_some() {
            let mut pages = self.pages.borrow_mut();
            let width = pages.layout(
                presentation.pane,
                toolbar.bottom(),
                body.y,
                presentation.pages_visible,
            );
            pages_visible = width > 0;
            body.x += width;
            body.width = body.width.saturating_sub(width);
            pages
                .drawer
                .extend_header(frame, &mut heading, presentation.focused);
            graphics.drawer_right = pages.drawer.right();
        } else {
            self.pages.replace(Default::default());
        }

        let title = if heading.width > area.width {
            title_lines(&self.paper.title, heading.width, gutter, title_rows)
        } else {
            title
        };
        for (row, line) in title.into_iter().enumerate() {
            let mut line_area = Rect::new(heading.x, heading.y + row as u16, heading.width, 1);
            if row == 0 && line.width() + 2 * usize::from(gutter) > usize::from(heading.width) {
                line_area.width -= gutter;
            }
            frame.render_widget(
                line.centered().style(theme::title(presentation.focused)),
                line_area,
            );
        }

        if !heading.is_empty() && width <= action_width {
            let rect = Rect::new(heading.right() - action_width, heading.y, width, 1);
            frame.render_widget(bookmark, rect);
            if self.document().is_some() && matches!(save_status, None | Some(SAVED_STATUS)) {
                self.toolbar_keys
                    .borrow_mut()
                    .push((rect, KeyCode::Char('s')));
            }
        }

        let status = match &self.state {
            LoadState::Loading { downloading } => {
                graphics.clear();
                let message = if *downloading {
                    "Downloading PDF…"
                } else {
                    "Opening PDF…"
                };
                if !graphics.is_occluded() {
                    loading.draw(frame, body, Surface::Reader, &self.paper.id, Some(message));
                }
                GraphicsStatus::Loading
            }
            LoadState::Ready(document) => {
                self.draw_page(frame, body, document, dashboard, graphics, loading)
            }
            LoadState::Failed(error) => {
                graphics.clear();
                if body.height == 1
                    && let ReaderPurpose::Pinned(source) = &self.purpose
                {
                    let location = format!(
                        "{} / page {}",
                        source.paper().id.edition_hint(),
                        source.page()
                    );
                    draw_empty_state(frame, body, &location);
                } else {
                    draw_empty_state(frame, body, &error.message);
                }
                GraphicsStatus::Failed
            }
        };

        let action = self.recovery().or_else(|| {
            (graphics.can_retry() || graphics.text_failed()).then_some(Recovery::Retry)
        });

        let message = if let Some(action) = action {
            let (_, caption, label) = action.control();
            theme::keycap_action(caption, label, theme::primary_action())
        } else if status == GraphicsStatus::Failed {
            Line::raw("PDF failed").fg(theme::ERROR)
        } else if let Some((message, _)) = graphics.selection_status() {
            Line::styled(message, theme::title(false))
        } else if graphics.highlights_unreadable() {
            Line::raw("Annotations unavailable").fg(theme::ERROR)
        } else {
            Line::default()
        };

        // Share the controls row when there is no spacer above it. Keep the page in place.
        let (controls, feedback) = if gap.is_empty() && message.width() > 0 {
            let width = toolbar.width.min(message.width() as u16);
            let [controls, feedback] =
                Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(toolbar);
            (controls, feedback)
        } else {
            (toolbar, gap)
        };

        if !gap.is_empty() {
            // A missing file can trigger Retry and a viewer error in the same frame.
            let used = gap.width.min(message.width() as u16);
            self.notice_space.set(Rect {
                x: gap.x + used,
                width: gap.width - used,
                ..gap
            });
        }

        let viewer = if !graphics.requires_pdf_fallback()
            || graphics.drawer_right > body.x
            || !graphics.overlay_bounds().is_empty()
            || graphics.is_occluded()
        {
            Rect::ZERO
        } else if graphics.reading_text() {
            // Extracted prose has no paper margin. Keep the first sentence intact.
            Rect {
                x: body.x,
                width: body.width,
                ..margin
            }
        } else {
            // Only cover the top edge of the character preview, never scrolled text.
            graphics.visible_page_top().unwrap_or_default()
        };
        self.draw_toolbar(frame, controls, graphics, pages_visible, viewer);

        if self.document().is_none()
            && matches!(self.purpose, ReaderPurpose::Pinned(_))
            && action != Some(Recovery::Back)
        {
            let back = theme::keycap_action("Esc", "Back", theme::text());
            let rect = Rect {
                width: controls.width.min(back.width() as u16),
                ..controls
            };
            frame.render_widget(back, rect);
            self.toolbar_keys.borrow_mut().push((rect, KeyCode::Esc));
        }

        let rect = Rect {
            width: feedback.width.min(message.width() as u16),
            ..feedback
        };
        frame.render_widget(message, rect);
        if let Some(action) = action {
            let (key, _, _) = action.control();
            self.toolbar_keys.borrow_mut().push((rect, key));
        }
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let controls = self.toolbar_keys.borrow();
        hover.paint_all(frame, controls.iter().map(|&(area, _)| area));
    }

    pub(super) fn toolbar_key(&self, point: Position) -> Option<KeyCode> {
        self.toolbar_keys
            .borrow()
            .iter()
            .find(|(rect, _)| rect.contains(point))
            .map(|(_, key)| *key)
    }

    fn draw_page(
        &self,
        frame: &mut Frame,
        area: Rect,
        document: &PdfDocument,
        dashboard: &Dashboard,
        graphics: &mut PageGraphics,
        loading: &PdfLoading,
    ) -> GraphicsStatus {
        let page_area = if let Some(error) = dashboard.write_error(&self.paper.id) {
            let [notice, page] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
            frame.render_widget(Paragraph::new(error).fg(theme::ERROR), notice);
            page
        } else {
            area
        };

        let status = graphics.draw_reader(
            frame,
            page_area,
            document,
            self.position,
            self.search.borrow_mut().as_mut(),
        );
        match status {
            GraphicsStatus::Loading if !graphics.is_occluded() => {
                loading.draw(
                    frame,
                    page_area,
                    Surface::Reader,
                    &self.paper.id,
                    Some("Rendering PDF…"),
                );
            }
            GraphicsStatus::Failed if graphics.displayed_position().is_none() => {
                draw_empty_state(
                    frame,
                    page_area,
                    "Could not render PDF. Rendering requires MuPDF (mutool).",
                );
            }
            _ => {}
        }

        status
    }
}
