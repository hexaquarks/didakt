use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{self, Write},
    num::NonZeroU32,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use image::DynamicImage;
use lru::LruCache;
use ratatui::{
    Frame,
    layout::{Position, Rect, Size},
};

use crate::{
    library::ReadingPosition,
    pdf::{PdfDocument, search::Search},
};

mod annotations;
mod backdrop;
mod clipboard;
mod drag;
mod herdr;
mod highlights;
mod layout;
mod links;
mod picker;
mod plain;
mod raster;
mod selection;
mod terminal;
mod thumbnail;
mod worker;

pub(crate) use annotations::Ink;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HighlightId(Arc<annotations::Passage>);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SavedHighlight {
    pub(crate) id: HighlightId,
    pub(crate) page: usize,
    pub(crate) color: Ink,
    pub(crate) underline: bool,
}

impl SavedHighlight {
    pub(crate) fn regions(&self) -> &[crate::pdf::search::Region] {
        &self.id.0[&self.page]
    }
}

use herdr::HerdrPlacement;
use layout::{DocumentLayout, PageHit, PageKey, Viewport, Zoom};
pub(crate) use picker::PaletteAction;
pub(crate) use selection::PassageAction;
#[cfg(all(test, unix))]
pub(crate) use terminal::tmux_tests;
use terminal::{GraphicsBackend, PreparedPage, TmuxPassthrough};
pub(crate) use terminal::{KITTY_PLACEHOLDER, UploadCheck, sync_frame};
pub(crate) use thumbnail::{IconDimming, PdfRevision, Thumbnail, ThumbnailRenderer};
use worker::RasterJob;

// Retain a few recent prepared pages in addition to the pinned viewport and neighbors.
const PREPARED_HISTORY_PAGES: usize = 2;
// A pair of seam pages or a visible render alongside a cancelling worker.
const MAX_RASTER_JOBS: usize = 2;
// Give tmux time to verify the next upload while the last few rows scroll by.
const SEAM_UPLOAD_LEAD_ROWS: u16 = 6;
const SEAM_PREFETCH_DELAY: Duration = Duration::from_millis(40);
// Farther out, let rapid turns and resizes finish before sending a bitmap.
const IDLE_UPLOAD_DELAY: Duration = Duration::from_millis(180);
const PAN_STEP_COLUMNS: i32 = 4;

// Uploading an intermediate page can block later placements in Herdr for
// over a second. Allow another key repeat while the sharp raster is prepared.
const ZOOM_UPLOAD_DELAY: Duration = Duration::from_millis(120);

#[derive(Debug, PartialEq, Eq)]
pub enum GraphicsStatus {
    Loading,
    Failed,
    Pdf,
}

/// A lightweight return point, independent of the renderer and its cached images.
#[derive(Clone)]
pub(crate) struct ViewAnchor {
    focused_mark: Option<Arc<annotations::Passage>>,
    pub(crate) position: ReadingPosition,
    zoom: Zoom,
    pub(crate) left_fraction: f64,
}

/// Document geometry to resume after a detour. Raster jobs and terminal images stay with the renderer.
pub(crate) struct PdfViewport {
    path: PathBuf,
    layout: DocumentLayout,
    anchor: Option<ViewAnchor>,
    focused_mark: Option<Arc<annotations::Passage>>,
    original: bool,
}

// A terminal gives us whole rows, often many in one read. Bound the
// catch-up time even if a slow upload costs several animation frames.
const WHEEL_ROW_MS: u64 = 8;
const MAX_WHEEL_DURATION: Duration = Duration::from_millis(128);

struct TmuxLookahead {
    first: PageKey,
    distance: u16,
    second: Option<PageKey>,
}

struct WheelScroll {
    from: ReadingPosition,
    target: ReadingPosition,
    burst_started: Instant,
    started: Instant,
}

impl WheelScroll {
    fn sustained(&self) -> bool {
        self.started.duration_since(self.burst_started) >= MAX_WHEEL_DURATION
    }
}

struct StagedUpload {
    key: PageKey,
    required: bool,
    start_at: Instant,
}

pub struct PageGraphics {
    backend: GraphicsBackend,
    plain: Option<plain::TextReader>,
    occluded: bool,
    backdrop: backdrop::Backdrop,
    drag_pages: HashMap<PageKey, drag::DragPage>,
    path: Option<PathBuf>,
    initial_zoom: Zoom,
    layout: Option<DocumentLayout>,
    displayed: Option<Viewport>,
    resumed_anchor: Option<ViewAnchor>,
    presented: bool,
    wheel_scroll: Option<WheelScroll>,
    zoom_preview_until: Option<Instant>,
    displayed_area: Rect,
    pub(crate) drawer_right: u16,
    pub(crate) sidebar_sliding: bool,
    painted_area: Rect,
    focused_link: Option<(usize, usize)>,
    annotations: annotations::Annotations,
    pub(crate) ink: Ink,
    pub(crate) palette: Option<PaletteAction>,
    pub(crate) palette_anchor: Option<Position>,
    pub(crate) palette_area: Rect,
    pending_drags: VecDeque<(selection::Selection, annotations::HighlightRequest)>,
    selection: selection::Selection,
    picker_image: Option<picker::PickerImage>,
    theme: crate::theme::ThemeName,
    wheel_anchor: Option<(Position, PageHit)>,
    rasters: HashMap<usize, Arc<DynamicImage>>,
    slowest_raster: Option<(PageKey, Duration)>,
    prepared: LruCache<PageKey, PreparedPage>,
    failed: HashSet<PageKey>,
    can_retry: bool,
    jobs: Vec<RasterJob>,
    last_requested: ReadingPosition,
    prefetch_previous: bool,
    staged_uploads: Vec<StagedUpload>,
    failed_prefetch: HashSet<PageKey>,
    retired: Vec<NonZeroU32>,
    herdr_screen: Size,
    herdr_placements: Vec<HerdrPlacement>,
    _tmux_passthrough: Option<TmuxPassthrough>,
}

impl Default for PageGraphics {
    fn default() -> Self {
        Self::with_backend(GraphicsBackend::unprobed())
    }
}

impl PageGraphics {
    /// Probe before the event loop starts reading terminal input.
    pub fn detect() -> Self {
        let (backend, tmux_passthrough) = GraphicsBackend::detect();

        Self {
            _tmux_passthrough: tmux_passthrough,
            plain: matches!(backend, GraphicsBackend::Halfblocks { .. })
                .then(plain::TextReader::default),
            ..Self::with_backend(backend)
        }
    }

    pub(crate) fn requires_pdf_fallback(&self) -> bool {
        self.plain.is_some()
    }

    pub(crate) fn visible_page_top(&self) -> Option<Rect> {
        let first = self.displayed.as_ref()?.slices.first()?;
        if first.skip != 0 || first.key != first.prepared_key {
            return None;
        }

        let paper = first.area(self.painted_area);
        (paper.height > 1).then_some(Rect { height: 1, ..paper })
    }

    fn with_backend(backend: GraphicsBackend) -> Self {
        Self {
            backend,
            plain: None,
            occluded: false,
            backdrop: backdrop::Backdrop::default(),
            drag_pages: HashMap::new(),
            path: None,
            initial_zoom: Zoom::default(),
            layout: None,
            displayed: None,
            resumed_anchor: None,
            presented: false,
            wheel_scroll: None,
            zoom_preview_until: None,
            displayed_area: Rect::ZERO,
            drawer_right: 0,
            sidebar_sliding: false,
            painted_area: Rect::ZERO,
            focused_link: None,
            annotations: annotations::Annotations::default(),
            ink: Ink::default(),
            palette: None,
            palette_anchor: None,
            palette_area: Rect::ZERO,
            pending_drags: VecDeque::new(),
            selection: selection::Selection::default(),
            picker_image: None,
            theme: crate::theme::ThemeName::default(),
            wheel_anchor: None,
            rasters: HashMap::new(),
            slowest_raster: None,
            prepared: LruCache::unbounded(),
            failed: HashSet::new(),
            can_retry: false,
            jobs: Vec::new(),
            last_requested: ReadingPosition::default(),
            prefetch_previous: false,
            staged_uploads: Vec::new(),
            failed_prefetch: HashSet::new(),
            retired: Vec::new(),
            herdr_screen: Size::ZERO,
            herdr_placements: Vec::new(),
            _tmux_passthrough: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn plain_for_test() -> Self {
        Self {
            plain: Some(plain::TextReader::default()),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self::for_test_with_cell(10, 20)
    }

    #[cfg(test)]
    pub(crate) fn for_test_with_cell(width: u16, height: u16) -> Self {
        Self::with_backend(GraphicsBackend::Kitty(terminal::KittyTerminal {
            cell: ratatui_image::FontSize::new(width, height),
            tmux: false,
            compress: false,
            recovery_client: None,
        }))
    }

    #[cfg(test)]
    pub(crate) fn for_tmux_test(directory: &std::path::Path) -> Self {
        let mut graphics = Self::for_test();
        let GraphicsBackend::Kitty(backend) = &mut graphics.backend else {
            unreachable!();
        };

        let socket = directory.join("viewer.sock");
        backend.tmux = true;
        backend.recovery_client = Some(terminal::TmuxGraphicsClient::disconnected(&socket, false));
        graphics
    }

    #[cfg(test)]
    pub(crate) fn save_mark_for_test(&mut self, page: usize, top: f32) {
        let line = crate::pdf::search::Region {
            left: 0.1,
            top,
            right: 0.4,
            bottom: top + 0.03,
        };
        self.annotations
            .update([(page, vec![line])].into(), Some(Ink::Green))
            .unwrap();
    }

    #[cfg(test)]
    pub(crate) fn focused_mark_for_test(&self) -> Option<usize> {
        self.annotations.focused_index()
    }

    #[cfg(test)]
    pub(crate) fn focused_mark_visible_for_test(&self) -> bool {
        let Some(view) = &self.displayed else {
            return false;
        };
        let Some(mark) = &view.focused_mark else {
            return false;
        };

        view.slices.iter().any(|slice| {
            let (slice, area) = slice.beside_drawer(self.displayed_area, self.drawer_right);
            if area.is_empty() {
                return false;
            }

            let visible = slice.visible_region(area.width);
            mark.get(&slice.key.page)
                .is_some_and(|lines| lines.iter().any(|line| line.intersects(visible)))
        })
    }

    #[cfg(test)]
    pub(crate) fn fail_page_for_test(&mut self, page: usize) {
        let mut key = self.layout.as_ref().unwrap().key(page).unwrap();
        key.annotations = self.annotations.revision(page);
        self.prepared.pop(&key);
        self.rasters.remove(&page);
        for job in &self.jobs {
            if job.key == key {
                job.cancel();
            }
        }

        self.failed.insert(key);
    }

    pub(crate) fn thumbnail_renderer(&self) -> ThumbnailRenderer {
        ThumbnailRenderer::new(&self.backend)
    }

    pub(crate) fn uses_ghostty_tmux(&self) -> bool {
        matches!(&self.backend, GraphicsBackend::Kitty(terminal) if terminal.recovery_client.is_some())
    }

    pub fn can_retry(&self) -> bool {
        self.can_retry
    }

    pub fn retry(&mut self) {
        self.failed.clear();
        self.can_retry = false;
    }

    pub(crate) fn scroll(&mut self, position: ReadingPosition, rows: i32) -> ReadingPosition {
        self.stop_following_selection();
        if let (Some(page), Some(layout)) = (self.text_page(), &self.layout) {
            return page.scroll(position, rows, layout.area.height, layout.page_count());
        }

        self.layout
            .as_mut()
            .map_or(position, |layout| layout.scroll(position, rows))
    }

    pub(crate) fn animate_wheel(&mut self, previous: ReadingPosition, target: ReadingPosition) {
        let Some(displayed) = &self.displayed else {
            return;
        };

        // Don't animate from an unrelated page while a jump is still loading.
        if self.reading_text()
            || previous == target
            || (self.wheel_scroll.is_none() && displayed.requested_position != previous)
        {
            return;
        }

        let started = Instant::now();
        let burst_started = self
            .wheel_scroll
            .as_ref()
            .map_or(started, |scroll| scroll.burst_started);
        self.wheel_scroll = Some(WheelScroll {
            from: displayed.requested_position,
            target,
            burst_started,
            started,
        });
    }

    pub(crate) fn finish_wheel_scroll(&mut self) -> bool {
        self.wheel_scroll.take().is_some()
    }

    fn wheel_frame(&mut self, position: ReadingPosition) -> ReadingPosition {
        let Some(scroll) = &self.wheel_scroll else {
            return position;
        };

        if scroll.target != position || self.occluded {
            self.wheel_scroll = None;
            return position;
        }

        // Include one tick immediately. A delayed tmux frame must not spend
        // the whole remaining swipe catching up in a single placement.
        let elapsed = scroll.started.elapsed().min(MAX_WHEEL_DURATION);
        let mut progress_ms = elapsed.as_millis() as u64 + WHEEL_ROW_MS;
        // Repeated batches restart interpolation from the last visible row.
        // Shorten the catch-up time once input outlasts a single swipe.
        let sustained = self.uses_ghostty_tmux() && scroll.sustained();
        if sustained {
            progress_ms *= 2;
        }

        let layout = self.layout.as_ref().expect("reader layout");
        let frame = layout.scroll_frame(scroll.from, position, progress_ms);

        // A cold seam can delay presentation. Keep the animation alive until
        // draw_viewport has actually accepted the last frame.
        if self.uses_ghostty_tmux()
            && let Some(displayed) = &self.displayed
            && displayed.requested_position != position
        {
            return layout.limit_wheel_step(
                scroll.from,
                position,
                displayed.requested_position,
                frame,
                sustained,
            );
        }

        if frame == position {
            self.wheel_scroll = None;
        }

        frame
    }

    pub(crate) fn displayed_anchor(&self) -> Option<ViewAnchor> {
        // A resumed tab can receive jumps before its first repaint.
        let Some(view) = &self.displayed else {
            return self.resumed_anchor.clone();
        };

        Some(ViewAnchor {
            focused_mark: view.focused_mark.clone(),
            position: view.resume_position(),
            zoom: view.zoom,
            left_fraction: view.left_fraction,
        })
    }

    pub(crate) fn presented_request(&self, requested: ReadingPosition) -> bool {
        self.presented
            && self.displayed.as_ref().is_some_and(|view| {
                view.requested_position == requested
                    && view.focused_mark == self.annotations.focused
            })
    }

    pub(crate) fn at_anchor(&self, anchor: &ViewAnchor) -> bool {
        let (Some(layout), Some(current)) = (&self.layout, self.displayed_anchor()) else {
            return false;
        };

        let position = self
            .displayed_position()
            .unwrap_or_else(|| layout.position(current.position));
        let target = anchor
            .focused_mark
            .as_deref()
            .filter(|mark| self.annotations.contains(mark));
        let focused = current
            .focused_mark
            .as_deref()
            .filter(|mark| self.annotations.contains(mark));
        if target != focused {
            return false;
        }
        if target.is_some() {
            return current.zoom == anchor.zoom;
        }

        if let Some(page) = self.text_page() {
            return position.page == anchor.position.page
                && page.position(anchor.position, layout.area.height) == position;
        }

        current.zoom == anchor.zoom
            && layout.position(anchor.position) == position
            && layout.same_column(position.page, current.left_fraction, anchor.left_fraction)
    }

    pub(crate) fn show_section(&mut self, target: crate::pdf::outline::Destination) {
        self.stop_following_selection();
        self.wheel_scroll = None;
        self.wheel_anchor = None;
        if let Some(layout) = &mut self.layout {
            layout.left_fraction = target.left;
        }
    }

    pub(crate) fn restore_anchor(&mut self, document: &PdfDocument, anchor: &ViewAnchor) {
        self.stop_following_selection();
        self.annotations.focus(anchor.focused_mark.clone());
        self.wheel_scroll = None;
        self.wheel_anchor = None;

        if let Some(layout) = &self.layout {
            self.reflow(document, layout.area, anchor.position.page, anchor.zoom);
            self.layout.as_mut().unwrap().left_fraction = anchor.left_fraction;
        }
    }

    pub(crate) fn saved_highlights(&self) -> impl Iterator<Item = SavedHighlight> + '_ {
        (0..self.highlight_count()).map(|index| {
            let (pages, pen) = self.annotations.destination(index).unwrap();
            SavedHighlight {
                id: HighlightId(Arc::new(pages.clone())),
                page: *pages.first_key_value().unwrap().0,
                color: pen.color,
                underline: pen.underline,
            }
        })
    }

    pub(crate) fn reveal_highlight(&mut self, id: &HighlightId) -> Option<ReadingPosition> {
        let (&page, lines) = id.0.first_key_value()?;
        let layout = self.layout.as_mut()?;
        if page > layout.page_count() || !self.annotations.contains(&id.0) {
            return None;
        }

        let position = layout.reveal(page, lines[0]);
        self.stop_following_selection();
        self.wheel_scroll = None;
        self.wheel_anchor = None;
        self.annotations.focus(Some(id.0.clone()));
        Some(position)
    }

    pub(crate) fn has_focused_highlight(&self) -> bool {
        self.annotations.focused.is_some()
    }

    pub(crate) fn presented_highlight_position(&self) -> Option<ReadingPosition> {
        let view = self.displayed.as_ref()?;
        let focused = self.annotations.focused.as_ref()?;
        (self.presented && view.focused_mark.as_ref() == Some(focused))
            .then_some(view.requested_position)
    }

    pub(crate) fn displayed_position(&self) -> Option<ReadingPosition> {
        self.displayed.as_ref().map(|view| view.position)
    }

    /// A cold turn can leave the previous page visible until its replacement is ready.
    pub(crate) fn visible_page_for(&self, requested: ReadingPosition) -> Option<usize> {
        if self.occluded || self.displayed_area.is_empty() {
            return None;
        }

        let view = self
            .displayed
            .as_ref()
            .filter(|view| view.requested_position == requested)?;
        if self.reading_text() {
            return Some(view.position.page);
        }

        view.slices
            .iter()
            .max_by_key(|slice| slice.rows)
            .map(|slice| slice.key.page)
    }

    pub(crate) fn displayed_resume_position(&self) -> Option<ReadingPosition> {
        self.displayed.as_ref().map(Viewport::resume_position)
    }

    pub(crate) fn displayed_resume_position_for(
        &self,
        requested: ReadingPosition,
    ) -> Option<ReadingPosition> {
        self.displayed
            .as_ref()
            .filter(|view| view.requested_position == requested)
            .map(Viewport::resume_position)
    }

    /// Acknowledge navigation immediately while the worker prepares new pixels.
    /// During a swipe or a failed turn, keep tracking the frame on screen.
    pub(crate) fn toolbar_values(&self, requested: ReadingPosition) -> (usize, Option<u16>) {
        if (self.wheel_scroll.is_some()
            || self.can_retry
            || self.staged_uploads.iter().any(|upload| upload.required))
            && let Some(view) = &self.displayed
        {
            return (view.position.page, Some(view.percent));
        }

        let page = requested.page;
        let percent = self.layout.as_ref().map(|layout| layout.zoom_percent(page));
        (page, percent)
    }

    pub(crate) fn can_zoom(&self, page: usize, increase: bool) -> bool {
        self.layout
            .as_ref()
            .is_some_and(|layout| layout.step_zoom(page, increase) != layout.zoom)
    }

    pub(crate) fn zoom(
        &mut self,
        document: &PdfDocument,
        position: ReadingPosition,
        increase: bool,
    ) -> ReadingPosition {
        self.stop_following_selection();
        let Some(layout) = &self.layout else {
            return position;
        };

        // Older positions contain only a row. Give it a reference height
        // before changing scale so it continues to point at the same content.
        let anchor = if position.pdf_scroll_page_rows == 0 {
            layout.position(position)
        } else {
            position
        };

        let zoom = layout.step_zoom(anchor.page, increase);
        self.reflow(document, layout.area, anchor.page, zoom);
        anchor
    }

    pub(crate) fn zoom_at(
        &mut self,
        document: &PdfDocument,
        point: Position,
        increase: bool,
    ) -> Option<ReadingPosition> {
        let hit = self.displayed.as_ref()?.hit(self.painted_area, point)?;
        let layout = self.layout.as_ref()?;
        let zoom = layout.step_zoom(hit.key.page, increase);
        if zoom == layout.zoom {
            return None;
        }

        // Repeated ticks should keep the same source point, even when each
        // individual step rounds to a terminal cell. A clamped edge can expose a new point.
        let anchor = match self.wheel_anchor {
            Some((previous, anchor)) if previous == point && anchor.still_under(hit) => anchor,
            _ => hit,
        };
        self.wheel_anchor = Some((point, anchor));

        self.reflow(document, layout.area, hit.key.page, zoom);
        let pointer = Position::new(point.x - self.painted_area.x, point.y - self.painted_area.y);
        Some(self.layout.as_mut()?.anchor_at(anchor, pointer))
    }

    pub(crate) fn fit(&mut self, document: &PdfDocument, page: usize, width: bool) {
        if let Some(layout) = &self.layout {
            let zoom = if width {
                Zoom::default()
            } else {
                Zoom::FitPage
            };
            self.reflow(document, layout.area, page, zoom);
            self.reset_pan();
        }
    }

    pub(crate) fn pan(&mut self, page: usize, right: bool) {
        self.stop_following_selection();
        if let Some(layout) = &mut self.layout {
            let columns = if right {
                PAN_STEP_COLUMNS
            } else {
                -PAN_STEP_COLUMNS
            };
            layout.pan(page, columns);
        }
    }

    pub(crate) fn reset_pan(&mut self) {
        if let Some(layout) = &mut self.layout {
            layout.reset_pan();
        }
    }

    pub(crate) fn tmux_scroll_pending(&self) -> bool {
        self.wheel_scroll.is_some() && self.uses_ghostty_tmux()
    }

    pub fn is_pending(&self) -> bool {
        !self.pending_drags.is_empty()
            || self.plain.as_ref().is_some_and(plain::TextReader::pending)
            || self.selection.pending()
            || !self.jobs.is_empty()
            || self.wheel_scroll.is_some()
            || self.zoom_preview_until.is_some()
            || (!self.staged_uploads.is_empty()
                && !self.occluded
                && !self.displayed_area.is_empty())
    }

    pub(crate) fn take_viewport(&mut self) -> Option<PdfViewport> {
        let anchor = self.displayed_anchor();
        let path = self.path.take()?;
        let layout = self.layout.take()?;

        Some(PdfViewport {
            path,
            layout,
            anchor,
            focused_mark: self.annotations.focused.take(),
            original: self.prefers_original(),
        })
    }

    pub(crate) fn restore_viewport(&mut self, viewport: PdfViewport) {
        self.path = Some(viewport.path);
        self.layout = Some(viewport.layout);
        self.resumed_anchor = viewport.anchor;
        self.annotations.focused = viewport.focused_mark;
        if let Some(reader) = &mut self.plain {
            reader.original = viewport.original;
        }
    }

    pub(crate) fn open_highlights(
        &mut self,
        directory: Option<&std::path::Path>,
        id: &crate::paper::PaperId,
    ) {
        self.palette = None;
        self.palette_area = Rect::ZERO;
        let focused = self.annotations.focused.take();
        self.annotations = directory
            .map(|path| annotations::Annotations::open(path, id))
            .unwrap_or_default();
        self.annotations.focus(focused);
    }

    pub fn clear(&mut self) {
        if let Some(reader) = &mut self.plain {
            *reader = plain::TextReader::default();
        }
        self.focused_link = None;
        self.wheel_scroll = None;
        self.path = None;
        self.layout = None;
        self.displayed = None;
        self.resumed_anchor = None;
        self.annotations.focus(None);
        self.zoom_preview_until = None;
        self.wheel_anchor = None;
        self.painted_area = Rect::ZERO;
        self.displayed_area = Rect::ZERO;
        self.staged_uploads.clear();
        self.failed_prefetch.clear();
        self.pending_drags.clear();
        self.clear_selection();
        self.retire_picker();
        self.retry();
        self.rasters.clear();
        self.slowest_raster = None;

        self.last_requested = ReadingPosition::default();
        self.prefetch_previous = false;

        for job in &self.jobs {
            job.cancel();
        }

        self.retired.extend(
            self.prepared
                .iter()
                .filter_map(|(_, page)| page.uploaded_id()),
        );
        self.prepared.clear();

        self.retired.extend(
            self.backdrop
                .pages
                .values()
                .filter_map(PreparedPage::uploaded_id),
        );
        self.backdrop = backdrop::Backdrop::default();
        self.retire_drag_pages();
    }

    pub(crate) fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        self.backdrop.regions.clear();

        if occluded {
            self.palette = None;
            self.dismiss_picker();
            self.painted_area = Rect::ZERO;
            self.end_drag();
        }
    }

    pub(crate) fn begin_frame(&mut self, screen: Size) {
        self.drawer_right = 0;
        self.presented = false;
        self.displayed_area = Rect::ZERO;

        // Either picker can claim the cached image again before flush retires it.
        if let Some(image) = &mut self.picker_image {
            image.area = Rect::ZERO;
        }

        if !matches!(self.backend, GraphicsBackend::Herdr(_)) || self.herdr_screen == screen {
            return;
        }

        // Ratatui clears the terminal on resize. Herdr can reclaim regular images at that point.
        self.dismiss_picker();
        self.retire_picker();
        self.herdr_screen = screen;
        self.herdr_placements.clear();
        for page in self
            .prepared
            .iter_mut()
            .map(|(_, page)| page)
            .chain(self.backdrop.pages.values_mut())
        {
            if let PreparedPage::Herdr { image, .. } = page {
                image.invalidate_upload();
            }
        }
    }

    pub(crate) fn is_occluded(&self) -> bool {
        self.occluded
    }

    fn backdrop_view(&self) -> Option<&Viewport> {
        self.displayed.as_ref().filter(|_| self.occluded)
    }

    /// A citation must never show the previous page under a new reference.
    pub(crate) fn draw_citation(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        document: &PdfDocument,
        page: usize,
    ) -> GraphicsStatus {
        if area.is_empty() {
            return GraphicsStatus::Pdf;
        }

        if self
            .displayed_position()
            .is_some_and(|position| position.page != page)
        {
            self.displayed = None;
        }
        self.set_document(document);
        if self
            .backdrop_view()
            .is_some_and(|view| view.size == area.as_size())
        {
            return self.paint_displayed(frame, area);
        }

        self.reflow(document, area.as_size(), page, Zoom::FitPage);
        self.poll_rasters();

        let position = ReadingPosition {
            page,
            ..ReadingPosition::default()
        };
        let layout = self.layout.as_ref().expect("layout for the citation");
        let mut desired = layout.viewport(position);
        // The continuous reader can fit part of the next page below a short page.
        desired.slices.truncate(1);
        let candidates = [desired.slices[0].key];
        self.draw_viewport(frame, area, document, desired, &candidates, None)
    }

    #[cfg(test)]
    pub(crate) fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        document: &PdfDocument,
        position: ReadingPosition,
    ) -> GraphicsStatus {
        self.draw_reader(frame, area, document, position, None)
    }

    /// Draw all visible page slices together. A cold page never partially replaces a frame.
    pub(crate) fn draw_reader(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        document: &PdfDocument,
        position: ReadingPosition,
        mut search: Option<&mut Search>,
    ) -> GraphicsStatus {
        if area != self.painted_area {
            self.palette = None;
            self.dismiss_picker();
            self.end_drag();
        }
        self.painted_area = Rect::ZERO;

        if area.is_empty() {
            self.clear_link_focus();
            return GraphicsStatus::Pdf;
        }

        // A page turn may still be pending. Resize the page the user can see
        // without advancing to the requested page behind the dialog.
        let position = if let Some(displayed) = self.backdrop_view() {
            if displayed.size == area.as_size() && !self.reading_text() {
                return self.paint_displayed(frame, area);
            }

            displayed.requested_position
        } else {
            position
        };

        self.update_layout(area, document, position.page);
        self.poll_rasters();

        if self.plain.is_some()
            && self.draw_plain(frame, area, document, position, search.as_deref_mut())
        {
            return GraphicsStatus::Pdf;
        }

        let position = self.wheel_frame(position);
        let layout = self.layout.as_mut().expect("layout for the visible pane");
        let previous_pan = layout.left_fraction;
        let reveal = search
            .as_deref()
            .filter(|_| !self.occluded)
            .and_then(Search::reveal);
        let requested = reveal.map_or(position, |(page, region)| layout.reveal(page, region));
        let focused = self.annotations.focused.as_ref().filter(|_| !self.occluded);
        let centered = focused
            .and_then(|mark| mark.first_key_value())
            .filter(|&(&page, _)| page <= layout.page_count())
            .map(|(&page, lines)| layout.reveal(page, lines[0]));
        let mut desired = layout.viewport(centered.unwrap_or(requested));
        desired.focused_mark = focused.cloned();

        if let Some(search) = search.as_deref_mut() {
            search.visible_pages(desired.slices.iter().map(|slice| slice.key.page));
            for slice in &mut desired.slices {
                slice.key.highlight = search.highlight(slice.key.page).map(|(key, _)| key);
                slice.prepared_key = slice.key;
            }
        }

        for slice in &mut desired.slices {
            slice.key.link = self
                .focused_link
                .filter(|(page, _)| *page == slice.key.page)
                .map(|(_, index)| index);
            slice.key.annotations = self.annotations.revision(slice.key.page);
            // Keep the displayed page stable for drags and double-clicked words.
            // Other protocols still composite the selection into the page.
            if !self.uses_selection_rows() {
                slice.key.selection = self.selection.span(slice.key.page);
            }
            slice.prepared_key = slice.key;
        }

        let candidates = self.candidate_pages(&desired);
        let visible = desired.slices.len();
        let status = self.draw_viewport(
            frame,
            area,
            document,
            desired,
            &candidates,
            search.as_deref(),
        );

        if status == GraphicsStatus::Pdf && !self.occluded {
            self.clear_offscreen_link_focus(document);
        }

        // A cold or failed jump must leave both axes and the ordinal on the previous frame.
        if let Some(search) = search
            && reveal.is_some()
        {
            let presented = self.displayed.as_ref().is_some_and(|view| {
                view.requested_position == requested
                    && view.size == area.as_size()
                    && view
                        .slices
                        .iter()
                        .map(|slice| slice.key)
                        .eq(candidates[..visible].iter().copied())
            });
            if presented && status == GraphicsStatus::Pdf {
                search.finish_reveal(true);
                search.presented = Some(requested);
            } else {
                self.layout.as_mut().unwrap().left_fraction = previous_pan;
                if status == GraphicsStatus::Failed {
                    search.finish_reveal(false);
                }
            }
        }
        status
    }

    fn draw_viewport(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        document: &PdfDocument,
        desired: Viewport,
        candidates: &[PageKey],
        search: Option<&Search>,
    ) -> GraphicsStatus {
        // Intermediate widths only need a placement, never a new raster job.
        if !self.sidebar_sliding || self.displayed.is_none() {
            self.start_job(document, &desired, candidates, search);
        }

        self.can_retry = desired
            .slices
            .iter()
            .any(|slice| self.failed.contains(&slice.key));

        let ready = self.can_present(&desired);
        if !ready && let Some(preview) = self.sidebar_preview(&desired) {
            self.displayed = Some(preview);
        } else if let Some(preview) = self.zoom_preview(&desired, ready) {
            self.displayed = Some(preview);
        } else {
            self.zoom_preview_until = None;
            if ready {
                self.stage_approaching_page(&desired);

                // A resize under a dialog can reveal a staged neighbor. Once
                // visible, it must use normal recovery even after dismissal.
                self.staged_uploads
                    .retain(|upload| !desired.slices.iter().any(|slice| slice.key == upload.key));

                self.presented = !self.can_retry && !self.occluded;
                self.resumed_anchor = None;
                if self
                    .wheel_scroll
                    .as_ref()
                    .is_some_and(|scroll| scroll.target == desired.requested_position)
                {
                    self.wheel_scroll = None;
                }
                self.displayed = Some(desired);
            }
        }

        self.keep_pages(candidates);

        let status = self.paint_displayed(frame, area);
        if self.can_retry {
            self.painted_area = Rect::ZERO;
            self.end_drag();
            return GraphicsStatus::Failed;
        }

        status
    }

    // Reuse the visible page at the moving pane's scale until the final raster arrives.
    fn sidebar_preview(&self, desired: &Viewport) -> Option<Viewport> {
        let current = self.displayed.as_ref()?;
        let finishing_slide = current.size != desired.size
            && current.zoom == desired.zoom
            && current
                .slices
                .iter()
                .any(|slice| slice.prepared_key != slice.key);
        if !self.sidebar_sliding && !finishing_slide {
            return None;
        }

        // A narrower viewport can expose a neighbor. Scale the visible page
        // immediately and let the final render fill any newly exposed rows.
        let mut preview = desired.clone();
        preview.slices.retain_mut(|slice| {
            let key = slice.key;
            let Some(source) = current.slices.iter().find(|old| old.key.page == key.page) else {
                return false;
            };

            let prepared = source.prepared_key;
            let resized = PageKey {
                cells: key.cells,
                ..prepared
            };
            if prepared.crop.is_some() || resized != key {
                return false;
            }

            slice.prepared_key = prepared;
            true
        });
        if preview.slices.is_empty() {
            return None;
        }

        Some(preview)
    }

    // Herdr can crop an existing upload while the worker prepares sharp pixels.
    // Delay only the new transfer, even if a reversal already warmed the raster.
    fn zoom_preview(&mut self, desired: &Viewport, ready: bool) -> Option<Viewport> {
        let displayed = self.displayed.as_ref()?;
        if !matches!(self.backend, GraphicsBackend::Herdr(_))
            || self.can_retry
            || displayed.size != desired.size
        {
            return None;
        }

        let zoom_changed = displayed.percent != desired.percent;
        if !zoom_changed && self.zoom_preview_until.is_none() {
            // Continue panning a slow preview after the upload delay expires.
            let previewing = displayed
                .slices
                .iter()
                .any(|slice| slice.prepared_key != slice.key);
            if ready || !previewing {
                return None;
            }
        }

        let mut preview = desired.clone();
        let mut reused = false;
        for slice in &mut preview.slices {
            if self
                .prepared
                .peek(&slice.key)
                .and_then(PreparedPage::uploaded_id)
                .is_some()
            {
                continue;
            }

            // Zooming out can bring a previously visited neighbor back into view.
            let (key, _) = self
                .prepared
                .iter()
                .filter(|(key, page)| {
                    key.page == slice.key.page
                        && key.highlight == slice.key.highlight
                        && key.link == slice.key.link
                        && key.annotations == slice.key.annotations
                        && key.selection == slice.key.selection
                        && page.uploaded_id().is_some()
                })
                .max_by_key(|(key, _)| key.cells.width)?;

            slice.prepared_key = *key;
            reused = true;
        }

        if !reused {
            return None;
        }

        if zoom_changed {
            self.zoom_preview_until = Some(Instant::now() + ZOOM_UPLOAD_DELAY);
        }

        Some(preview)
    }

    fn tmux_lookahead(&self, desired: &Viewport) -> Option<TmuxLookahead> {
        if !self.uses_ghostty_tmux() {
            return None;
        }

        let (neighbor, distance) = if self.prefetch_previous {
            let top = desired.slices.first()?;
            (top.key.page - 1, top.skip)
        } else {
            let bottom = desired.slices.last()?;
            let remaining = bottom.key.cells.height - bottom.skip - bottom.rows;
            (bottom.key.page + 1, remaining)
        };

        let screen = desired.size.height;
        let crossing = desired.slices.len() > 1;
        let lead = if crossing {
            screen.saturating_mul(2)
        } else {
            screen
        };
        if distance > SEAM_UPLOAD_LEAD_ROWS.max(lead) {
            return None;
        }

        // A fast swipe can expose two seams before tmux verifies even one
        // transfer. Only look past the neighbor when it fits in two screens.
        let first = self.neighbor_key(neighbor)?;
        let second = if first.cells.height > screen.saturating_mul(2) {
            None
        } else if self.prefetch_previous {
            self.neighbor_key(neighbor - 1)
        } else {
            self.neighbor_key(neighbor + 1)
        };

        Some(TmuxLookahead {
            first,
            distance,
            second,
        })
    }

    fn stage_approaching_page(&mut self, desired: &Viewport) {
        // Replan only unsent transfers. Once sent, even an off-screen page
        // must finish its discard check before we can reuse it.
        let unsent = self.staged_uploads.iter().position(|upload| {
            self.prepared
                .peek(&upload.key)
                .is_some_and(PreparedPage::needs_staged_upload)
        });
        let pending = unsent.map(|index| self.staged_uploads.remove(index));

        // Overlap the discard checks of two successive seams only during a swipe.
        let capacity = if self.tmux_scroll_pending() { 2 } else { 1 };
        if self.staged_uploads.len() >= capacity {
            return;
        }

        let Some(plan) = self.tmux_lookahead(desired) else {
            return;
        };

        let Some(page) = self.prepared.peek(&plan.first) else {
            return;
        };
        let key = if page.needs_staged_upload() {
            plan.first
        } else if let Some(second) = plan.second {
            second
        } else {
            return;
        };

        if self.failed_prefetch.contains(&key)
            || !self
                .prepared
                .peek(&key)
                .is_some_and(PreparedPage::needs_staged_upload)
        {
            return;
        }

        let near_seam = key == plan.first && plan.distance <= SEAM_UPLOAD_LEAD_ROWS;
        let pending = pending.filter(|upload| upload.key == key);
        let start_at = self.upload_start(key.page, near_seam, pending);

        self.staged_uploads.push(StagedUpload {
            key,
            required: false,
            start_at,
        });
    }

    fn upload_start(&self, page: usize, near_seam: bool, pending: Option<StagedUpload>) -> Instant {
        let now = Instant::now();
        if let Some(scroll) = &self.wheel_scroll {
            // Keep feeding a sustained swipe. A brief flick can finish on a cached
            // page without blocking those frames on a transfer past its destination.
            if near_seam || scroll.sustained() {
                return now;
            }

            let layout = self.layout.as_ref().expect("reader layout");
            let target = layout.viewport(scroll.target);
            let reaches_page = if self.prefetch_previous {
                target.position.page <= page
            } else {
                target
                    .slices
                    .last()
                    .is_some_and(|bottom| bottom.key.page >= page)
            };
            if reaches_page {
                return now;
            }
        } else if near_seam {
            // Key repeats must not keep postponing a transfer at the seam.
            let deadline = now + SEAM_PREFETCH_DELAY;
            return pending.map_or(deadline, |upload| deadline.min(upload.start_at));
        }

        now + IDLE_UPLOAD_DELAY
    }

    fn can_present(&mut self, desired: &Viewport) -> bool {
        // Staging the original tmux upload is paused under a dialog. The
        // backdrop sends its own dimmed images once all slices are ready.
        if self.occluded {
            return desired
                .slices
                .iter()
                .all(|slice| self.prepared.contains(&slice.key));
        }

        // A fast swipe can cross a seam in one frame. Keep a file transfer
        // off the draw path even if only the incoming page now fits.
        let local_files = matches!(
            &self.backend,
            GraphicsBackend::Kitty(terminal) if terminal.supports_local_files()
        );
        let stage_before_draw =
            desired.slices.len() > 1 || (local_files && self.wheel_scroll.is_some());

        self.staged_uploads.retain_mut(|upload| {
            let visible = desired.slices.iter().any(|slice| slice.key == upload.key);
            upload.required = visible && stage_before_draw;
            // Explicit page turns still use normal visible-page recovery.
            !visible || upload.required
        });
        if self.staged_uploads.iter().any(|upload| upload.required) {
            return false;
        }

        if desired
            .slices
            .iter()
            .any(|slice| !self.prepared.contains(&slice.key))
        {
            return false;
        }

        // During a seam scroll, keep the already visible pages in place while
        // tmux forwards the new bitmap and checks for discarded output.
        if let Some(displayed) = &self.displayed
            && displayed.size == desired.size
            && stage_before_draw
            && let Some(incoming) = desired.slices.iter().find(|slice| {
                let already_visible = displayed.slices.iter().any(|page| page.key == slice.key);
                !already_visible
                    && self
                        .prepared
                        .peek(&slice.key)
                        .is_some_and(PreparedPage::needs_staged_upload)
            })
        {
            // Give a cold seam priority without reusing an unchecked bitmap.
            self.staged_uploads.retain(|upload| {
                !self
                    .prepared
                    .peek(&upload.key)
                    .is_some_and(PreparedPage::needs_staged_upload)
            });
            if self.staged_uploads.len() >= 2 {
                let offscreen = self.staged_uploads.last().expect("two uploads").key;
                self.retire_page(offscreen);
            }

            self.staged_uploads.push(StagedUpload {
                key: incoming.key,
                required: true,
                start_at: Instant::now(),
            });
            return false;
        }

        true
    }

    fn paint_displayed(&mut self, frame: &mut Frame, area: Rect) -> GraphicsStatus {
        self.palette_area = self.palette_bounds(area);
        let picker = self.overlay_bounds();
        let Some(displayed) = &self.displayed else {
            return GraphicsStatus::Loading;
        };

        let right = if self.occluded { 0 } else { self.drawer_right };
        for slice in &displayed.slices {
            let (slice, slice_area) = slice.beside_drawer(area, right);
            if slice_area.is_empty() {
                continue;
            }

            let image = self
                .prepared
                .get_mut(&slice.prepared_key)
                .expect("displayed page retained");

            if self.occluded {
                self.backdrop
                    .draw(frame, slice_area, slice, &self.backend, image);
            } else if slice.prepared_key != slice.key {
                if let GraphicsBackend::Kitty(terminal) = &self.backend
                    && let Some(id) = image.uploaded_id()
                {
                    terminal.draw_scaled(frame, slice_area, slice, id);
                } else {
                    image.draw_zoom_preview(frame, slice_area, slice);
                }
            } else if picker.intersects(slice_area) {
                self.backdrop.draw_around_picker(
                    frame,
                    slice_area,
                    slice,
                    &self.backend,
                    image,
                    picker,
                );
            } else {
                image.draw(frame, slice_area, slice.skip, slice.left);
            }
        }

        self.draw_drag(frame, area);

        if let Some(focused) = self.palette {
            self.draw_palette(frame, focused);
        } else if !picker.is_empty() {
            self.draw_picker(
                frame,
                picker,
                self.selection.picker_label,
                self.selection.active_row,
            );
        }

        if !self.occluded {
            self.painted_area = area;
        }
        self.displayed_area = area;
        GraphicsStatus::Pdf
    }

    fn set_document(&mut self, document: &PdfDocument) {
        if self.path.as_deref() != Some(document.path()) {
            self.clear();
            self.path = Some(document.path().to_owned());
        }
    }

    pub(crate) fn set_initial_fit_page(&mut self, fit_page: bool) {
        self.initial_zoom = if fit_page {
            Zoom::FitPage
        } else {
            Zoom::default()
        };
    }

    fn update_layout(&mut self, area: Rect, document: &PdfDocument, page: usize) {
        self.set_document(document);
        let zoom = self
            .layout
            .as_ref()
            .map_or(self.initial_zoom, |layout| layout.zoom);
        self.reflow(document, area.as_size(), page, zoom);
    }

    fn reflow(&mut self, document: &PdfDocument, area: Size, page: usize, zoom: Zoom) {
        if self
            .layout
            .as_ref()
            .is_some_and(|layout| layout.area == area && layout.zoom == zoom)
        {
            return;
        }

        let crop_in_worker = matches!(self.backend, GraphicsBackend::Fixed(_));
        let mut layout = DocumentLayout::new(
            area,
            self.backend.cell(),
            document.dimensions(),
            zoom,
            crop_in_worker,
        );

        if let Some(previous) = &self.layout {
            layout.restore_pan(previous, page);
        }

        self.layout = Some(layout);
    }

    fn neighbor_key(&self, page: usize) -> Option<PageKey> {
        let mut key = self.layout.as_ref()?.key(page)?;
        key.annotations = self.annotations.revision(page);
        Some(key)
    }

    fn candidate_pages(&mut self, desired: &Viewport) -> Vec<PageKey> {
        // Interpolation restarts at the last painted row on each wheel report.
        // While a seam is cold, successive frames can move backwards even as
        // the target advances. Don't cancel the next raster on a false reversal.
        let requested = match &self.wheel_scroll {
            Some(scroll) if self.uses_ghostty_tmux() => scroll.target,
            _ => desired.position,
        };
        let last = self.last_requested;
        let previous_position = (last.page, last.pdf_scroll_row);
        let requested_position = (requested.page, requested.pdf_scroll_row);

        if requested_position != previous_position {
            self.prefetch_previous = requested_position < previous_position;
            self.last_requested = requested;
        }

        let mut keys: Vec<_> = desired.slices.iter().map(|slice| slice.key).collect();
        let previous = self.neighbor_key(desired.position.page - 1);
        let next = keys
            .last()
            .and_then(|last| self.neighbor_key(last.page + 1));
        let neighbors = if self.prefetch_previous {
            [previous, next]
        } else {
            [next, previous]
        };

        // While straddling a seam, prepare the next pair before spending a
        // worker on the page behind the swipe.
        keys.extend(neighbors[0]);
        keys.extend(self.tmux_lookahead(desired).and_then(|plan| plan.second));
        keys.extend(neighbors[1]);

        keys
    }

    fn keep_pages(&mut self, candidates: &[PageKey]) {
        let mut keep: HashSet<_> = candidates.iter().copied().collect();
        if let Some(displayed) = &self.displayed {
            keep.extend(displayed.slices.iter().map(|slice| slice.prepared_key));
        }

        let mut history: Vec<_> = self
            .prepared
            .iter()
            .filter(|(key, _)| !keep.contains(key))
            .map(|(key, page)| (*key, page.uploaded_id().is_some()))
            .collect();

        // Neighbor prefetch finishes after the visible page. Keep recently used
        // tmux uploads ahead of those speculative pages when reversing zoom.
        if let GraphicsBackend::Kitty(terminal) = &self.backend
            && terminal.tmux
        {
            // A complex page can take longer to render than the entire lead
            // on a return swipe. Give it one of the existing history slots.
            let slowest = self.slowest_raster.map(|(key, _)| key);
            history.sort_by_key(|(key, uploaded)| (!uploaded, Some(*key) != slowest));
        }

        for (key, _) in history.into_iter().skip(PREPARED_HISTORY_PAGES) {
            self.retire_page(key);
        }

        // Keep one source per physical page across widths. A speculative completion
        // must not evict pixels needed by either viewport or the retained history.
        let mut source_pages: HashSet<_> = keep.iter().map(|key| key.page).collect();
        source_pages.extend(self.prepared.iter().map(|(key, _)| key.page));
        self.rasters.retain(|page, _| source_pages.contains(page));

        self.failed.retain(|key| keep.contains(key));
        self.failed_prefetch.retain(|key| keep.contains(key));
    }

    fn retire_page(&mut self, key: PageKey) {
        self.slowest_raster.take_if(|(slowest, _)| *slowest == key);
        self.staged_uploads.retain(|upload| upload.key != key);
        self.backdrop.sources.remove(&key);

        if let Some(id) = self
            .backdrop
            .pages
            .remove(&key)
            .and_then(|page| page.uploaded_id())
        {
            self.retired.push(id);
        }

        if let Some(id) = self.prepared.pop(&key).and_then(|page| page.uploaded_id()) {
            self.retired.push(id);
        }
    }

    pub fn poll(&mut self) -> bool {
        // The footer reads selection state before the page paints. Advancing
        // it during paint could consume a copy confirmation without a redraw.
        let selection_changed = self.selection.poll(self.path.as_deref());
        let saved = self.poll_pending_drags();
        let text_ready = self.plain.as_mut().is_some_and(plain::TextReader::poll);
        self.poll_rasters() || selection_changed || saved || text_ready
    }

    fn poll_rasters(&mut self) -> bool {
        // A completed raster may be waiting only for the last key repeat.
        let upload_due = self
            .zoom_preview_until
            .take_if(|deadline| Instant::now() >= *deadline)
            .is_some();
        let outstanding = self.jobs.len();
        let tmux = self.uses_ghostty_tmux();

        self.jobs.retain(|job| {
            let Some(output) = job.try_finish() else {
                return true;
            };

            if job.is_cancelled() {
                return false;
            }

            match output {
                Ok(result) => {
                    if tmux
                        && result.raster_time > MAX_WHEEL_DURATION
                        && self
                            .slowest_raster
                            .is_none_or(|(_, time)| result.raster_time > time)
                    {
                        self.slowest_raster = Some((job.key, result.raster_time));
                    }

                    self.backdrop.sources.insert(job.key, result.pixels);
                    self.rasters.insert(job.key.page, result.raster);
                    self.prepared.put(job.key, result.page);
                }
                Err(_) => {
                    self.failed.insert(job.key);
                }
            }

            false
        });

        // Expire even if the reader is hidden or too small to paint.
        let scrolling = self.wheel_scroll.is_some();
        let timeout = if tmux {
            // Allow bounded catch-up after a delayed frame, even across a seam.
            MAX_WHEEL_DURATION * 2
        } else {
            MAX_WHEEL_DURATION
        };
        self.wheel_scroll
            .take_if(|scroll| scroll.started.elapsed() >= timeout);

        upload_due || scrolling || self.jobs.len() != outstanding
    }

    fn start_job(
        &mut self,
        document: &PdfDocument,
        desired: &Viewport,
        candidates: &[PageKey],
        search: Option<&Search>,
    ) {
        let needs_page = |key: &PageKey| !self.prepared.contains(key) && !self.failed.contains(key);
        let mut missing = candidates.iter().copied().filter(needs_page);
        let Some(first) = missing.next() else {
            // A brief return to fully cached pages should not restart prefetch
            // when the reader crosses the same seam again.
            return;
        };

        let waiting_for_pixels = desired.slices.iter().any(|slice| needs_page(&slice.key));
        let scrolling = self.tmux_scroll_pending();
        let mut pending = vec![first];
        if scrolling
            && let Some(second) = missing.next()
            && (desired.slices.iter().any(|slice| slice.key == second)
                || self
                    .tmux_lookahead(desired)
                    .is_some_and(|plan| second == plan.first || Some(second) == plan.second))
        {
            pending.push(second);
        }

        for job in self.jobs.iter().filter(|job| !job.is_cancelled()) {
            // Across widths, only wait for a source raster we still need.
            let missing_source = !self.rasters.contains_key(&job.key.page);
            let helps_viewport = desired.slices.iter().any(|slice| {
                slice.key == job.key
                    || (missing_source && slice.key.page == job.key.page && needs_page(&slice.key))
            });

            // When both neighbors are cold, a reversal changes which one comes first.
            if helps_viewport || pending.contains(&job.key) {
                if !scrolling {
                    return;
                }

                pending.retain(|key| key.page != job.key.page);
            } else {
                job.cancel();
            }
        }

        // Don't queue speculative work behind cancelled workers.
        if !waiting_for_pixels && self.jobs.iter().any(RasterJob::is_cancelled) {
            return;
        }

        for key in pending.into_iter().take(MAX_RASTER_JOBS - self.jobs.len()) {
            self.start_raster(document, key, search);
        }
    }

    fn start_raster(&mut self, document: &PdfDocument, key: PageKey, search: Option<&Search>) {
        let raster = self.rasters.get(&key.page).cloned();
        let matches = key
            .highlight
            .and_then(|_| search?.highlight(key.page).map(|(_, hits)| hits));

        // Notebook citations share this renderer but have no reader annotation key.
        let (saved, underlines) = match key.annotations {
            Some(_) => (
                self.annotations.lines(key.page),
                self.annotations.underlines(key.page),
            ),
            None => Default::default(),
        };
        let outline = key
            .annotations
            .and_then(|_| self.annotations.focused.as_ref()?.get(&key.page))
            .cloned()
            .unwrap_or_default();
        let marks = highlights::Marks {
            link: key.link.map(|index| document.links(key.page)[index].source),
            outline,
            saved,
            underlines,
            matches,
            selection: self.selection.highlights(key),
        };

        match RasterJob::start(document, key, self.backend.clone(), raster, marks) {
            Ok(job) => self.jobs.push(job),
            Err(_) => {
                self.failed.insert(key);
            }
        }
    }

    /// Called in the synchronized frame after Ratatui publishes the terminal buffer.
    pub fn flush(&mut self, writer: &mut impl Write) -> io::Result<()> {
        if self
            .picker_image
            .as_ref()
            .is_some_and(|image| image.area.is_empty())
        {
            self.retire_picker();
        }

        for upload in self.backdrop.uploads.drain(..) {
            writer.write_all(upload.as_bytes())?;
        }

        if matches!(self.backend, GraphicsBackend::Herdr(_)) {
            self.flush_herdr_placements(writer)?;
        }

        if let GraphicsBackend::Kitty(terminal) | GraphicsBackend::Herdr(terminal) = &self.backend {
            for id in self.retired.drain(..) {
                terminal.delete(writer, id)?;
            }
        }

        writer.flush()
    }

    fn flush_herdr_placements(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let mut next = Vec::new();
        let mut place = |page: &mut PreparedPage, area, slice, index| -> io::Result<()> {
            let PreparedPage::Herdr { image, .. } = page else {
                unreachable!("displayed Herdr page retained");
            };

            let placement = image.placement(area, slice, index);
            if !self.herdr_placements.contains(&placement) {
                image.upload(writer)?;
                placement.show(writer)?;
            }
            next.push(placement);
            Ok(())
        };

        if self.occluded {
            for (index, &(slice, area)) in self.backdrop.regions.iter().enumerate() {
                if let Some(page) = self.backdrop.pages.get_mut(&slice.prepared_key) {
                    place(page, area, slice, index)?;
                }
            }
        } else if let Some(displayed) = &self.displayed {
            let picker = self.overlay_bounds();
            for slice in &displayed.slices {
                let (slice, area) = slice.beside_drawer(self.displayed_area, self.drawer_right);
                if !area.is_empty() {
                    let page = self
                        .prepared
                        .peek_mut(&slice.prepared_key)
                        .expect("displayed Herdr page retained");
                    for (index, region) in picker::uncovered(area, picker).enumerate() {
                        let mut clipped = slice;
                        clipped.left += region.x - area.x;
                        clipped.skip += region.y - area.y;
                        place(page, region, clipped, index)?;
                    }
                }
            }
        }

        if let Some(picker) = &mut self.picker_image
            && let PreparedPage::Herdr { image, .. } = &mut picker.page
        {
            let placement = image.full_placement(picker.area);
            if !self.herdr_placements.contains(&placement) {
                image.upload(writer)?;
                placement.show(writer)?;
            }
            next.push(placement);
        }

        for previous in &self.herdr_placements {
            if !next.iter().any(|current| current.same_slot(previous)) {
                previous.hide(writer)?;
            }
        }
        self.herdr_placements = next;

        Ok(())
    }

    pub(crate) fn recover_uploads(&mut self, writer: &mut impl Write) -> io::Result<bool> {
        // A failed turn disables pointer hits while the previous PDF stays visible.
        if self.displayed_area.is_empty() {
            return Ok(false);
        }

        let GraphicsBackend::Kitty(terminal) = &self.backend else {
            return Ok(false);
        };
        if terminal.recovery_client.is_none() {
            return Ok(false);
        }

        let Some(displayed) = &self.displayed else {
            return Ok(false);
        };
        let now = Instant::now();
        let mut replayed = false;
        let mut staging_finished = false;

        // All uploads in this frame share a tmux viewer. Query its discard
        // count at most once, even if the drag spans many rows.
        let viewer_cache = std::cell::OnceCell::new();

        for slice in &displayed.slices {
            if slice.area(self.displayed_area).is_empty() {
                continue;
            }

            let page = if self.occluded {
                self.backdrop.pages.get_mut(&slice.prepared_key)
            } else {
                self.prepared.peek_mut(&slice.prepared_key)
            };
            if let Some(page) = page {
                replayed |= page.check_upload(writer, now, &viewer_cache)? == UploadCheck::Replayed;
            }
        }

        for page in self.drag_pages.values_mut() {
            replayed |= page.recover_uploads(writer, now, &viewer_cache)?;
        }

        if let Some(picker) = &mut self.picker_image {
            replayed |=
                picker.page.check_upload(writer, now, &viewer_cache)? == UploadCheck::Replayed;
        }

        // Send off-screen pixels after the synchronized frame. A large transfer
        // must not hold the visible scroll behind it or lose the frame terminator.
        let scrolling = self.tmux_scroll_pending();
        for index in (0..self.staged_uploads.len()).rev() {
            let upload = &self.staged_uploads[index];
            if self.occluded || (!upload.required && now < upload.start_at) {
                continue;
            }

            let key = upload.key;
            let required = upload.required;
            let page = self.prepared.peek_mut(&key).expect("staged page retained");

            match page.advance_staged_upload(writer, now, scrolling)? {
                UploadCheck::Waiting => {}
                UploadCheck::Replayed => replayed = true,
                UploadCheck::Settled => {
                    self.staged_uploads.remove(index);
                    staging_finished = true;
                }
                UploadCheck::Failed => {
                    self.retire_page(key);
                    if required {
                        self.failed.insert(key);
                    } else {
                        // Rebuilding the neighbor must not start an idle retry loop.
                        self.failed_prefetch.insert(key);
                    }
                    staging_finished = true;
                }
            }
        }

        if replayed {
            writer.flush()?;
        }

        Ok(staging_finished)
    }

    pub fn shutdown(&mut self, writer: &mut impl Write) -> io::Result<()> {
        self.selection.finish_copy();
        self.clear();
        self.jobs.clear();
        self.flush(writer)
    }
}

#[cfg(test)]
mod tests;
