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
mod herdr;
mod highlights;
mod layout;
mod links;
mod picker;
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
use terminal::{GraphicsBackend, PreparedPage, TmuxPassthrough, UploadCheck};
pub(crate) use terminal::{KITTY_PLACEHOLDER, sync_frame};
pub(crate) use thumbnail::{PdfRevision, Thumbnail, ThumbnailRenderer};
use worker::RasterJob;

// Retain a few recent prepared pages in addition to the pinned viewport and neighbors.
const PREPARED_HISTORY_PAGES: usize = 2;
// One visible render can start while a cancelled worker finishes and reaps its child.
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
    started: Instant,
}

struct StagedUpload {
    key: PageKey,
    required: bool,
    start_at: Instant,
}

pub struct PageGraphics {
    backend: GraphicsBackend,
    occluded: bool,
    backdrop: backdrop::Backdrop,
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
    painted_area: Rect,
    focused_link: Option<(usize, usize)>,
    annotations: annotations::Annotations,
    pub(crate) ink: Ink,
    pub(crate) palette: Option<PaletteAction>,
    pub(crate) palette_anchor: Option<Position>,
    pub(crate) palette_area: Rect,
    pending_drags: VecDeque<(selection::Selection, Option<Ink>)>,
    selection: selection::Selection,
    picker_image: Option<picker::PickerImage>,
    wheel_anchor: Option<(Position, PageHit)>,
    rasters: HashMap<usize, Arc<DynamicImage>>,
    prepared: LruCache<PageKey, PreparedPage>,
    failed: HashSet<PageKey>,
    can_retry: bool,
    jobs: Vec<RasterJob>,
    last_requested: ReadingPosition,
    prefetch_previous: bool,
    staged_upload: Option<StagedUpload>,
    failed_prefetch: Option<PageKey>,
    retired: Vec<NonZeroU32>,
    herdr_screen: Size,
    herdr_placements: Vec<HerdrPlacement>,
    _tmux_passthrough: Option<TmuxPassthrough>,
}

impl Default for PageGraphics {
    fn default() -> Self {
        Self::with_backend(GraphicsBackend::fallback())
    }
}

impl PageGraphics {
    /// Probe before the event loop starts reading terminal input.
    pub fn detect() -> Self {
        let (backend, tmux_passthrough) = GraphicsBackend::detect();

        Self {
            _tmux_passthrough: tmux_passthrough,
            ..Self::with_backend(backend)
        }
    }

    fn with_backend(backend: GraphicsBackend) -> Self {
        Self {
            backend,
            occluded: false,
            backdrop: backdrop::Backdrop::default(),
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
            wheel_anchor: None,
            rasters: HashMap::new(),
            prepared: LruCache::unbounded(),
            failed: HashSet::new(),
            can_retry: false,
            jobs: Vec::new(),
            last_requested: ReadingPosition::default(),
            prefetch_previous: false,
            staged_upload: None,
            failed_prefetch: None,
            retired: Vec::new(),
            herdr_screen: Size::ZERO,
            herdr_placements: Vec::new(),
            _tmux_passthrough: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self::with_backend(GraphicsBackend::Kitty(terminal::KittyTerminal {
            cell: ratatui_image::FontSize::new(10, 20),
            tmux: false,
            compress: false,
            recovery_client: None,
        }))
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
        self.layout
            .as_mut()
            .map_or(position, |layout| layout.scroll(position, rows))
    }

    pub(crate) fn animate_wheel(&mut self, previous: ReadingPosition, target: ReadingPosition) {
        let Some(displayed) = &self.displayed else {
            return;
        };

        // Don't animate from an unrelated page while a jump is still loading.
        if previous == target
            || (self.wheel_scroll.is_none() && displayed.requested_position != previous)
        {
            return;
        }

        self.wheel_scroll = Some(WheelScroll {
            from: displayed.requested_position,
            target,
            started: Instant::now(),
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

        // Include one tick immediately, then follow real time even if a redraw was late.
        let elapsed = scroll.started.elapsed().min(MAX_WHEEL_DURATION);
        let progress_ms = elapsed.as_millis() as u64 + WHEEL_ROW_MS;
        let layout = self.layout.as_ref().expect("reader layout");
        let frame = layout.scroll_frame(scroll.from, position, progress_ms);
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
            let (pages, color) = self.annotations.destination(index).unwrap();
            SavedHighlight {
                id: HighlightId(Arc::new(pages.clone())),
                page: *pages.first_key_value().unwrap().0,
                color,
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

        self.displayed
            .as_ref()
            .filter(|view| view.requested_position == requested)
            .and_then(|view| view.slices.iter().max_by_key(|slice| slice.rows))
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
        if (self.wheel_scroll.is_some() || self.can_retry)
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
            || self.selection.pending()
            || !self.jobs.is_empty()
            || self.wheel_scroll.is_some()
            || self.zoom_preview_until.is_some()
            || (self.staged_upload.is_some() && !self.occluded && !self.displayed_area.is_empty())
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
        })
    }

    pub(crate) fn restore_viewport(&mut self, viewport: PdfViewport) {
        self.path = Some(viewport.path);
        self.layout = Some(viewport.layout);
        self.resumed_anchor = viewport.anchor;
        self.annotations.focused = viewport.focused_mark;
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
        self.staged_upload = None;
        self.failed_prefetch = None;
        self.pending_drags.clear();
        self.clear_selection();
        self.retire_picker();
        self.retry();
        self.rasters.clear();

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
            if displayed.size == area.as_size() {
                return self.paint_displayed(frame, area);
            }

            displayed.requested_position
        } else {
            position
        };

        self.update_layout(area, document, position.page);
        self.poll_rasters();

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
            slice.key.selection = self.selection.span(slice.key.page);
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
        self.start_job(document, &desired, candidates, search);

        self.can_retry = desired
            .slices
            .iter()
            .any(|slice| self.failed.contains(&slice.key));

        let ready = self.can_present(&desired);
        if let Some(preview) = self.zoom_preview(&desired, ready) {
            self.displayed = Some(preview);
        } else {
            self.zoom_preview_until = None;
            if ready {
                self.stage_approaching_page(&desired);

                // A resize under a dialog can reveal a staged neighbor. Once
                // visible, it must use normal recovery even after dismissal.
                if let Some(upload) = &self.staged_upload
                    && desired.slices.iter().any(|slice| slice.key == upload.key)
                {
                    self.staged_upload = None;
                }

                self.presented = !self.can_retry && !self.occluded;
                self.resumed_anchor = None;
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
        let second = if crossing || first.cells.height > screen.saturating_mul(2) {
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
        if let Some(upload) = &self.staged_upload
            && !self
                .prepared
                .peek(&upload.key)
                .is_some_and(PreparedPage::needs_staged_upload)
        {
            return;
        }

        let pending = self.staged_upload.take();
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

        if self.failed_prefetch == Some(key)
            || !self
                .prepared
                .peek(&key)
                .is_some_and(PreparedPage::needs_staged_upload)
        {
            return;
        }

        let now = Instant::now();
        let mut start_at = now + IDLE_UPLOAD_DELAY;
        if self.wheel_scroll.is_some() {
            // Continuous swipes can cross the next seam before the first idle frame.
            start_at = now;
        } else if key == plan.first && plan.distance <= SEAM_UPLOAD_LEAD_ROWS {
            // Key repeats must not keep postponing a transfer at the seam.
            start_at = now + SEAM_PREFETCH_DELAY;
            if let Some(upload) = pending
                && upload.key == key
            {
                start_at = start_at.min(upload.start_at);
            }
        }

        self.staged_upload = Some(StagedUpload {
            key,
            required: false,
            start_at,
        });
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

        if let Some(upload) = &mut self.staged_upload {
            let key = upload.key;
            let visible = desired.slices.iter().any(|slice| slice.key == key);

            if visible && desired.slices.len() > 1 {
                upload.required = true;
                return false;
            }

            if visible {
                // A full-page turn uses normal visible-page recovery, even mid-upload.
                self.staged_upload = None;
            } else {
                upload.required = false;
            }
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
            && desired.slices.len() > 1
            && let Some(incoming) = desired.slices.iter().find(|slice| {
                let already_visible = displayed.slices.iter().any(|page| page.key == slice.key);
                !already_visible
                    && self
                        .prepared
                        .peek(&slice.key)
                        .is_some_and(PreparedPage::needs_staged_upload)
            })
        {
            // Keep an off-screen transfer across a warm seam. Only a cold
            // seam needs its slot, and an unchecked upload cannot be reused.
            if let Some(upload) = self.staged_upload.take() {
                self.retire_page(upload.key);
            }

            self.staged_upload = Some(StagedUpload {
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
                image.draw_zoom_preview(frame, slice_area, slice);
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
        // A fast swipe can return to the displayed frame without ever painting
        // the far page. Remember the last motion across worker completion redraws.
        let last = self.last_requested;
        let previous_position = (last.page, last.pdf_scroll_row);
        let requested_position = (desired.position.page, desired.position.pdf_scroll_row);

        if requested_position != previous_position {
            self.prefetch_previous = requested_position < previous_position;
            self.last_requested = desired.position;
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

        keys.extend(neighbors.into_iter().flatten());
        if let Some(second) = self.tmux_lookahead(desired).and_then(|plan| plan.second) {
            keys.push(second);
        }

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
            history.sort_by_key(|(_, uploaded)| !uploaded);
        }

        for (key, _) in history.into_iter().skip(PREPARED_HISTORY_PAGES) {
            if self
                .staged_upload
                .as_ref()
                .is_some_and(|upload| upload.key == key)
            {
                self.staged_upload = None;
            }

            self.retire_page(key);
        }

        // Keep one source per physical page across widths. A speculative completion
        // must not evict pixels needed by either viewport or the retained history.
        let mut source_pages: HashSet<_> = keep.iter().map(|key| key.page).collect();
        source_pages.extend(self.prepared.iter().map(|(key, _)| key.page));
        self.rasters.retain(|page, _| source_pages.contains(page));

        self.failed.retain(|key| keep.contains(key));
    }

    fn retire_page(&mut self, key: PageKey) {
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
        self.poll_rasters() || selection_changed || saved
    }

    fn poll_rasters(&mut self) -> bool {
        // A completed raster may be waiting only for the last key repeat.
        let upload_due = self
            .zoom_preview_until
            .take_if(|deadline| Instant::now() >= *deadline)
            .is_some();
        let outstanding = self.jobs.len();

        self.jobs.retain(|job| {
            let Some(output) = job.try_finish() else {
                return true;
            };

            if job.is_cancelled() {
                return false;
            }

            match output {
                Ok((raster, pixels, prepared)) => {
                    self.backdrop.sources.insert(job.key, pixels);
                    self.rasters.insert(job.key.page, raster);
                    self.prepared.put(job.key, prepared);
                }
                Err(_) => {
                    self.failed.insert(job.key);
                }
            }

            false
        });

        // Expire even if the reader is hidden or too small to paint.
        let scrolling = self.wheel_scroll.is_some();
        self.wheel_scroll
            .take_if(|scroll| scroll.started.elapsed() >= MAX_WHEEL_DURATION);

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
        let Some(&key) = candidates.iter().find(|key| needs_page(key)) else {
            // A brief return to fully cached pages should not restart prefetch
            // when the reader crosses the same seam again.
            return;
        };

        let waiting_for_pixels = desired.slices.iter().any(|slice| needs_page(&slice.key));
        if let Some(job) = self.jobs.iter().find(|job| !job.is_cancelled()) {
            // Across widths, only wait for a source raster we still need.
            let missing_source = !self.rasters.contains_key(&job.key.page);
            let helps_viewport = desired.slices.iter().any(|slice| {
                slice.key == job.key
                    || (missing_source && slice.key.page == job.key.page && needs_page(&slice.key))
            });

            // When both neighbors are cold, a reversal changes which one comes first.
            if helps_viewport || job.key == key {
                return;
            }

            job.cancel();
        }

        // Only visible work can overlap cancellation. When both slots are busy,
        // poll triggers a redraw for the latest request as soon as either is free.
        if self.jobs.len() >= MAX_RASTER_JOBS || (!waiting_for_pixels && !self.jobs.is_empty()) {
            return;
        }

        let raster = self.rasters.get(&key.page).cloned();
        let matches = key
            .highlight
            .and_then(|_| search?.highlight(key.page).map(|(_, hits)| hits));

        // Notebook citations share this renderer but have no reader annotation key.
        let saved = match key.annotations {
            Some(_) => self.annotations.lines(key.page),
            None => Vec::new(),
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

        for slice in &displayed.slices {
            if slice.area(self.displayed_area).is_empty() {
                continue;
            }

            let page = if self.occluded {
                self.backdrop.pages.get_mut(&slice.prepared_key)
            } else {
                self.prepared.peek_mut(&slice.key)
            };
            if let Some(page) = page {
                replayed |= page.check_upload(writer, now)? == UploadCheck::Replayed;
            }
        }

        if let Some(picker) = &mut self.picker_image {
            replayed |= picker.page.check_upload(writer, now)? == UploadCheck::Replayed;
        }

        // Send off-screen pixels after the synchronized frame. A large transfer
        // must not hold the visible scroll behind it or lose the frame terminator.
        if !self.occluded
            && let Some(upload) = &self.staged_upload
            && (upload.required || now >= upload.start_at)
        {
            let key = upload.key;
            let required = upload.required;
            let page = self.prepared.peek_mut(&key).expect("staged page retained");

            if page.needs_staged_upload() {
                page.stage_upload(writer)?;
                writer.flush()?;
            }

            match page.check_upload(writer, now)? {
                UploadCheck::Waiting => {}
                UploadCheck::Replayed => replayed = true,
                UploadCheck::Settled => {
                    self.staged_upload = None;
                    staging_finished = true;
                }
                UploadCheck::Failed => {
                    self.staged_upload = None;
                    self.retire_page(key);
                    if required {
                        self.failed.insert(key);
                    } else {
                        // Rebuilding the neighbor must not start an idle retry loop.
                        self.failed_prefetch = Some(key);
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
