use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    time::{Duration, Instant},
};

use crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};

use super::{
    PageGraphics, PageHit, PageKey,
    annotations::{HighlightEdit, HighlightRequest},
};
use crate::{
    action_picker,
    library::ReadingPosition,
    pdf::search::{
        Region,
        selection::{self, Extraction, Page, Span},
    },
    pdf::{Destination, PdfDocument},
};

const ACTIONS_WITHOUT_CHAT: &str = "Highlight\nUnderline\nCopy\nAdd to notes\nQuote with source";
pub(super) const PASSAGE_ACTIONS: &str =
    "Ask AI chat\nHighlight\nUnderline\nCopy\nAdd to notes\nQuote with source";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PassageAction {
    Ask {
        source: String,
        passage: String,
    },
    Highlight,
    Underline,
    RemoveHighlight,
    Copy,
    AddToNotes(String),
    QuoteWithSource {
        first: usize,
        last: usize,
        passage: String,
    },
}

const COPY_FEEDBACK_DURATION: Duration = Duration::from_secs(2);
const COPYING: &str = "Copying…";
const CLICK_INTERVAL: Duration = Duration::from_millis(450);
const EDGE_INTERVAL: Duration = Duration::from_millis(90);

#[derive(Clone, Copy, PartialEq)]
struct Point {
    page: usize,
    cell: Region,
}

impl Point {
    fn link(self, document: &PdfDocument) -> Option<Destination> {
        let mut links = document
            .links(self.page)
            .iter()
            .filter(|link| link.source.intersects(self.cell));
        let first = links.next()?;

        // A terminal cell can cover two adjacent citation numbers.
        links
            .all(|link| link.target == first.target)
            .then_some(first.target)
    }
}

impl From<PageHit> for Point {
    fn from(hit: PageHit) -> Self {
        let width = f32::from(hit.key.cells.width);
        let height = hit.image_rows;
        let x = f32::from(hit.cell.x);
        let y = f32::from(hit.cell.y);

        Self {
            page: hit.key.page,
            cell: Region {
                left: x / width,
                top: y / height,
                right: (x + 1.0) / width,
                bottom: ((y + 1.0) / height).min(1.0),
            },
        }
    }
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Cursor {
    page: usize,
    index: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Click {
    Single,
    Double,
    Triple,
}

struct LastClick {
    point: Point,
    time: Instant,
    click: Click,
}

struct Drag {
    link: Option<Destination>,
    start: Point,
    pointer: Position,
    moved: bool,
    next_scroll: Instant,
}

#[derive(Default)]
pub(super) struct Selection {
    last_click: Option<LastClick>,
    drag: Option<Drag>,
    pub(super) picker: Rect,
    pub(super) active_row: Option<usize>,
    pub(super) picker_label: &'static str,
    removal: Option<super::HighlightId>,
    pending_note: bool,
    pages: BTreeMap<usize, Page>,
    job: Option<Extraction>,
    request: Option<Request>,
    range: Option<(Cursor, Cursor)>,
    pub(super) word_selected: bool,
    message: Option<&'static str>,
    copied_until: Option<Instant>,
    chat_copied_until: Option<Instant>,
    note_feedback: Option<(&'static str, Instant)>,
    paper_feedback: Option<(&'static str, Instant)>,
    citation_result: Option<bool>,
    copy: Option<CopyJob>,
    queued_copies: VecDeque<ClipboardWrite>,
    visible_pages: VecDeque<(usize, Region)>,
    actions: VecDeque<SelectionAction>,
    unsaved_drags: VecDeque<HighlightEdit>,
    failed_edit: Option<HighlightEdit>,
    follow_keyboard: bool,
    reveal: Option<(usize, Region)>,
    /// Motions move a one-letter caret instead of extending the range.
    caret: bool,
    moving_caret: bool,
    /// Vertical motions keep whole lines selected.
    linewise: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopySource {
    Paper,
    Citation,
    Chat,
    Note,
    Pdf,
}

struct ClipboardWrite {
    source: CopySource,
    text: String,
}

struct CopyJob {
    source: CopySource,
    worker: std::thread::JoinHandle<bool>,
}

enum SelectionAction {
    Extend(KeyCode, ReadingPosition, bool),
    Copy,
    Highlight(HighlightRequest),
}

#[derive(Clone, Copy)]
enum Request {
    Drag(Point, Point),
    Word(Point),
    Paragraph(Point),
    Keyboard(usize, Region, KeyCode),
    Extend {
        anchor: Cursor,
        page: usize,
        forward: bool,
        page_count: usize,
    },
}

impl Request {
    fn pages(self) -> std::ops::RangeInclusive<usize> {
        let (first, last) = match self {
            Self::Drag(start, end) => (start.page, end.page),
            Self::Word(point) | Self::Paragraph(point) => (point.page, point.page),
            Self::Keyboard(page, _, _) => (page, page),
            Self::Extend { anchor, page, .. } => (anchor.page, page),
        };
        first.min(last)..=first.max(last)
    }
}

impl Selection {
    fn next_click(&self, point: Point, now: Instant) -> Click {
        let Some(last) = &self.last_click else {
            return Click::Single;
        };

        if self.drag.is_some()
            || last.point != point
            || now.duration_since(last.time) > CLICK_INTERVAL
        {
            return Click::Single;
        }

        match last.click {
            Click::Single => Click::Double,
            Click::Double => Click::Triple,
            Click::Triple => Click::Single,
        }
    }

    fn take_reveal(&mut self) -> Option<(usize, Region)> {
        self.reveal.take().filter(|_| self.follow_keyboard)
    }

    pub(super) fn pending(&self) -> bool {
        self.job.is_some()
            || self.copy.is_some()
            || self.reveal.is_some()
            || self.drag.as_ref().is_some_and(|drag| drag.moved)
            || !self.actions.is_empty()
    }

    fn request(&mut self, path: &Path, request: Request) {
        self.message = None;
        self.copied_until = None;
        self.request = Some(request);
        let pages = request.pages();
        self.pages.retain(|page, _| pages.contains(page));

        if self
            .job
            .as_ref()
            .is_some_and(|job| !pages.contains(&job.pages[0]))
        {
            self.job = None;
        }

        self.resolve(path);
    }

    fn resolve(&mut self, path: &Path) {
        let Some(mut request) = self.request else {
            return;
        };

        // Skip cached scans iteratively, including when shrinking a long range.
        while let Request::Extend {
            anchor,
            page,
            forward,
            page_count,
        } = request
        {
            if self.pages.get(&page).is_none_or(|text| text.len() != 0) {
                break;
            }

            let next = if forward { page + 1 } else { page - 1 };
            if !(1..=page_count).contains(&next) {
                self.request = None;
                return;
            }

            request = Request::Extend {
                anchor,
                page: next,
                forward,
                page_count,
            };
            self.request = Some(request);
        }

        if let Some(missing) = request.pages().find(|page| !self.pages.contains_key(page)) {
            if self.job.is_none() {
                self.job = selection::extract(path, missing).ok();
                if self.job.is_none() {
                    self.fail("PDF text failed");
                }
            }
            return;
        }

        self.request = None;
        let range = self.endpoints(request);
        // The first visible slice may contain only the previous page's margin.
        if range.is_none()
            && let Request::Keyboard(_, _, key) = request
            && let Some((page, bounds)) = self.visible_pages.pop_front()
        {
            self.request(path, Request::Keyboard(page, bounds, key));
            return;
        }

        self.range = range;
        if self.moving_caret
            && matches!(request, Request::Extend { .. })
            && let Some((anchor, head)) = &mut self.range
        {
            *anchor = *head;
        }
        self.word_selected = matches!(request, Request::Word(_)) && range.is_some();
        if self.range.is_none() {
            self.fail("No selectable text");
        }
    }

    fn endpoints(&mut self, request: Request) -> Option<(Cursor, Cursor)> {
        let nearest = |point: Point| {
            let index = self.pages[&point.page].nearest(point.cell)?;
            Some(Cursor {
                page: point.page,
                index,
            })
        };

        // Only the moving end can extend into a blank margin.
        let hit = |point: Point| {
            let cursor = nearest(point)?;
            let glyph = self.pages[&point.page].region(cursor.index);
            point.cell.intersects(glyph).then_some(cursor)
        };

        match request {
            Request::Drag(start, end) => {
                let anchor = hit(start)?;
                // Crossing a scanned page still selects all preceding text.
                let head = nearest(end).or_else(|| {
                    if end.page > start.page {
                        self.pages.iter().rev().find_map(|(&page, text)| {
                            Some(Cursor {
                                page,
                                index: text.len().checked_sub(1)?,
                            })
                        })
                    } else {
                        self.pages
                            .iter()
                            .find(|(_, text)| text.len() > 0)
                            .map(|(&page, _)| Cursor { page, index: 0 })
                    }
                })?;
                Some((anchor, head))
            }
            Request::Word(point) | Request::Paragraph(point) => {
                let cursor = hit(point)?;
                let page = &self.pages[&point.page];
                let span = if matches!(request, Request::Paragraph(_)) {
                    page.paragraph(cursor.index)?
                } else {
                    page.word(cursor.index)
                };

                Some((
                    Cursor {
                        index: span.first,
                        ..cursor
                    },
                    Cursor {
                        index: span.last,
                        ..cursor
                    },
                ))
            }
            Request::Keyboard(number, bounds, key) => {
                let page = &self.pages[&number];
                let index = page.visible_start(bounds)?;
                let anchor = Cursor {
                    page: number,
                    index,
                };
                let head = match key {
                    KeyCode::Down | KeyCode::Up => Cursor {
                        index: page.line_end(index),
                        ..anchor
                    },
                    _ => anchor,
                };
                Some((anchor, head))
            }
            Request::Extend {
                anchor,
                page,
                forward,
                ..
            } => {
                let text = &self.pages[&page];
                let last = text.len().checked_sub(1)?;
                let index = if forward { 0 } else { last };
                self.reveal = Some((page, text.region(index)));
                Some((anchor, Cursor { page, index }))
            }
        }
    }

    fn fail(&mut self, message: &'static str) {
        self.message = Some(message);
        self.request = None;
        self.range = None;
        self.actions.clear();
    }

    pub(super) fn poll(&mut self, path: Option<&Path>) -> bool {
        let now = Instant::now();
        let mut changed = false;
        for deadline in [&mut self.copied_until, &mut self.chat_copied_until] {
            if deadline.take_if(|until| now >= *until).is_some() {
                changed = true;
            }
        }

        for feedback in [&mut self.paper_feedback, &mut self.note_feedback] {
            if feedback.take_if(|(_, until)| now >= *until).is_some() {
                changed = true;
            }
        }

        if let Some(job) = self.copy.take_if(|job| job.worker.is_finished()) {
            let copied = job.worker.join().unwrap_or(false);
            self.record_copy_result(job.source, copied);
            self.start_next_copy();
            changed = true;
        }

        let Some(job) = &self.job else {
            return changed;
        };
        let Some(result) = job.poll() else {
            return changed;
        };

        let page = job.pages[0];
        self.job = None;
        if let (Some(text), Some(path)) = (result.ok().and_then(|mut pages| pages.pop()), path) {
            self.pages.insert(page, text);
            self.resolve(path);
        } else if self.request.is_some() {
            self.fail("PDF text failed");
        }
        true
    }

    pub(super) fn span(&self, page: usize) -> Option<Span> {
        let (a, b) = self.range?;
        let (start, end) = (a.min(b), a.max(b));
        if !(start.page..=end.page).contains(&page) {
            return None;
        }

        let last = self.pages.get(&page)?.len().checked_sub(1)?;
        Some(Span {
            first: if page == start.page { start.index } else { 0 },
            last: if page == end.page { end.index } else { last },
        })
    }

    pub(super) fn highlights(&self, key: PageKey) -> Vec<Region> {
        key.selection
            .map(|span| self.pages[&key.page].highlights(span))
            .unwrap_or_default()
    }

    fn has_selected_text(&self) -> bool {
        self.pages.iter().any(|(&page, text)| {
            self.span(page)
                .is_some_and(|span| !text.text(span).trim().is_empty())
        })
    }

    fn passage(&self) -> super::annotations::Passage {
        let mut pages = super::annotations::Passage::new();
        for (&page, text) in &self.pages {
            if let Some(span) = self.span(page) {
                let lines = text.highlights(span);
                if !lines.is_empty() {
                    pages.insert(page, lines);
                }
            }
        }

        pages
    }

    fn selected_text(&self) -> String {
        self.pages
            .iter()
            .filter_map(|(&page, text)| self.span(page).map(|span| text.text(span)))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn copy_text(&mut self) {
        self.copied_until = None;
        let text = self.selected_text();
        if text.trim().is_empty() {
            self.message = Some("No selectable text");
            return;
        }

        // Repeated PDF shortcuts replace the pending reader write. Keep
        // chat, citation and DOI writes in order, even with a slow helper.
        self.queued_copies
            .retain(|write| write.source != CopySource::Pdf);
        self.message = Some(COPYING);
        self.queue_copy(CopySource::Pdf, text);
    }

    fn record_copy_result(&mut self, source: CopySource, copied: bool) {
        // A slow helper can finish after the user selected something else.
        // Only the newest write in each pane owns its confirmation.
        if self
            .queued_copies
            .iter()
            .any(|write| write.source == source)
        {
            return;
        }

        let confirmation = copied.then(|| Instant::now() + COPY_FEEDBACK_DURATION);
        match source {
            CopySource::Paper | CopySource::Note => {
                let message = if copied { "Copied" } else { "Copy failed" };
                let feedback = Some((message, Instant::now() + COPY_FEEDBACK_DURATION));
                if source == CopySource::Note {
                    self.note_feedback = feedback;
                } else {
                    self.paper_feedback = feedback;
                }
            }
            CopySource::Citation => self.citation_result = Some(copied),
            CopySource::Chat => self.chat_copied_until = confirmation,
            CopySource::Pdf if self.message == Some(COPYING) => {
                self.message = (!copied).then_some("Copy failed");
                self.copied_until = confirmation;
            }
            CopySource::Pdf => {}
        }
    }

    fn queue_copy(&mut self, source: CopySource, text: String) {
        self.queued_copies
            .push_back(ClipboardWrite { source, text });
        self.start_next_copy();
    }

    fn start_next_copy(&mut self) {
        while self.copy.is_none() {
            let Some(ClipboardWrite { source, text }) = self.queued_copies.pop_front() else {
                return;
            };

            let worker = std::thread::Builder::new()
                .name("clipboard".into())
                .spawn(move || super::clipboard::write(&text).is_ok());

            match worker {
                Ok(worker) => self.copy = Some(CopyJob { source, worker }),
                Err(_) => self.record_copy_result(source, false),
            }
        }
    }

    // Once the event loop stops polling, finish submitted writes in order.
    pub(super) fn finish_copy(&mut self) {
        if let Some(job) = self.copy.take() {
            let _ = job.worker.join();
        }

        for write in self.queued_copies.drain(..) {
            let _ = super::clipboard::write(&write.text);
        }
    }
}

impl PageGraphics {
    pub(crate) fn open_picker(&mut self, point: Position, chat_available: bool) -> bool {
        let selection = &self.selection;
        let selecting = selection.drag.is_some() || selection.request.is_some();
        if selecting || self.highlight_pending() {
            return false;
        }

        let area = self.painted_area;
        let Some(hit) = self
            .displayed
            .as_ref()
            .and_then(|view| view.hit(area, point))
        else {
            return false;
        };

        // Immediately after release the drag rows may still be covering the
        // base page. Only accept the range actually drawn at this position.
        let target = Point::from(hit);
        let mut painted = hit.key;
        if let Some(page) = self.drag_pages.get(&hit.key) {
            painted.selection = page.painted_span;
        }

        let selected = selection.has_selected_text()
            && painted.selection == selection.span(target.page)
            && selection
                .highlights(painted)
                .iter()
                .any(|line| line.intersects(target.cell));
        let removal = if hit.key.annotations == self.annotations.revision(target.page) {
            self.annotations
                .passage_at(target.page, target.cell)
                .map(|passage| super::HighlightId(passage.clone().into()))
        } else {
            None
        };

        if !selected && removal.is_none() {
            return false;
        }

        self.show_passage_menu(point, selected, removal, chat_available)
    }

    pub(crate) fn open_selection_menu(&mut self, chat_available: bool) -> bool {
        if self.selected_passage().is_none() || self.highlight_pending() {
            return false;
        }

        let area = self.painted_area;
        let center = Position::new(area.x + area.width / 2, area.y + area.height / 2);
        self.show_passage_menu(center, true, None, chat_available)
    }

    fn show_passage_menu(
        &mut self,
        point: Position,
        selected: bool,
        removal: Option<super::HighlightId>,
        chat_available: bool,
    ) -> bool {
        // Freeze the menu at opening time. In a short pane preserve the original
        // actions before giving up the ability to remove an overlapping highlight.
        const SHORT: &str = "Ask AI chat\nHighlight\nCopy\nAdd to notes\nQuote with source";
        const SHORT_WITHOUT_CHAT: &str = "Highlight\nCopy\nAdd to notes\nQuote with source";
        const COMPACT: &str = "Ask AI chat\nHighlight\nCopy\nAdd to notes";
        const COMPACT_WITHOUT_CHAT: &str = "Highlight\nCopy\nAdd to notes";
        let choices: &[&str] = match (selected, removal.is_some(), chat_available) {
            (false, _, _) => &["Remove annotation"],
            (true, false, true) => &[PASSAGE_ACTIONS, SHORT, COMPACT],
            (true, false, false) => &[
                ACTIONS_WITHOUT_CHAT,
                SHORT_WITHOUT_CHAT,
                COMPACT_WITHOUT_CHAT,
            ],
            (true, true, true) => &[
                "Ask AI chat\nHighlight\nUnderline\nCopy\nAdd to notes\nQuote with source\nRemove annotation",
                "Ask AI chat\nHighlight\nCopy\nAdd to notes\nQuote with source\nRemove annotation",
                "Ask AI chat\nHighlight\nCopy\nAdd to notes\nRemove annotation",
                COMPACT,
            ],
            (true, true, false) => &[
                "Highlight\nUnderline\nCopy\nAdd to notes\nQuote with source\nRemove annotation",
                "Highlight\nCopy\nAdd to notes\nQuote with source\nRemove annotation",
                "Highlight\nCopy\nAdd to notes\nRemove annotation",
                COMPACT_WITHOUT_CHAT,
            ],
        };

        let area = self.painted_area;
        let Some((label, picker)) = choices.iter().copied().find_map(|label| {
            let picker = self.picker_bounds(area, point, label, Some(0));
            (!picker.is_empty()).then_some((label, picker))
        }) else {
            return false;
        };

        self.selection.picker_label = label;
        self.selection.removal = removal;
        self.selection.picker = picker;
        self.selection.active_row = Some(0);
        true
    }

    pub(crate) fn dismiss_picker(&mut self) -> bool {
        self.selection.removal = None;
        !std::mem::take(&mut self.selection.picker).is_empty()
    }

    pub(crate) fn request_note(&mut self) {
        // Notes and Highlight both consume the range. Keep the first request while text loads.
        self.selection.pending_note =
            self.selection.drag.is_none() && !self.selection_has_queued_highlight();
    }

    pub(crate) fn take_requested_note(&mut self) -> Option<String> {
        if !self.selection.pending_note || self.selection.request.is_some() {
            return None;
        }

        self.selection.pending_note = false;
        self.selected_passage()
    }

    pub(crate) fn can_quote_from(&self, document: &PdfDocument, position: ReadingPosition) -> bool {
        // Keyboard selection can move the reader ahead of the painted page.
        // Manual navigation stops following it and dismisses the picker.
        self.path.as_deref() == Some(document.path())
            && (self.selection.follow_keyboard || self.presented_request(position))
    }

    pub(crate) fn selected_passage(&self) -> Option<String> {
        let selection = &self.selection;
        if selection.request.is_some() || selection.drag.is_some() {
            return None;
        }

        let passage = selection.selected_text();
        (!passage.trim().is_empty()).then_some(passage)
    }

    pub(super) fn picker_row_at(&self, point: Position) -> Option<usize> {
        let actions = self.selection.picker_label;
        let rows = action_picker::menu_rows(self.selection.picker, actions);
        if !rows.contains(point) {
            return None;
        }

        // Both rows of a native single-action button activate the same action.
        if !actions.contains('\n') {
            return Some(0);
        }

        Some(usize::from(point.y - rows.y))
    }

    pub(crate) fn passage_action_at(&self, point: Position) -> Option<PassageAction> {
        self.passage_action(self.picker_row_at(point)?)
    }

    pub(crate) fn focused_passage_action(&self) -> Option<PassageAction> {
        self.passage_action(self.selection.active_row?)
    }

    fn passage_action(&self, row: usize) -> Option<PassageAction> {
        self.named_passage_action(self.selection.picker_label.lines().nth(row)?)
    }

    fn named_passage_action(&self, action: &str) -> Option<PassageAction> {
        if action == "Remove annotation" {
            return Some(PassageAction::RemoveHighlight);
        }

        let (a, b) = self.selection.range?;
        let passage = self.selected_passage()?;
        match action {
            "Highlight" => return Some(PassageAction::Highlight),
            "Underline" => return Some(PassageAction::Underline),
            "Copy" => return Some(PassageAction::Copy),
            "Add to notes" => return Some(PassageAction::AddToNotes(passage)),
            "Quote with source" => {
                return Some(PassageAction::QuoteWithSource {
                    first: a.page.min(b.page),
                    last: a.page.max(b.page),
                    passage,
                });
            }
            "Ask AI chat" => {}
            _ => return None,
        }

        let source = if a.page == b.page {
            format!("PDF p. {}", a.page)
        } else {
            format!("PDF pp. {}–{}", a.page.min(b.page), a.page.max(b.page))
        };
        Some(PassageAction::Ask { source, passage })
    }

    pub(super) fn preserve_pending_highlight(&mut self) {
        if !self.selection_has_queued_highlight() {
            return;
        }

        // Keep earlier actions such as tmux auto-copy. Highlight consumes this
        // range, so later shortcuts must not carry over to the next selection.
        let mut preceding = VecDeque::new();
        for action in std::mem::take(&mut self.selection.actions) {
            let SelectionAction::Highlight(request) = action else {
                preceding.push_back(action);
                continue;
            };

            let pending = Selection {
                job: self.selection.job.take(),
                request: self.selection.request.take(),
                pages: std::mem::take(&mut self.selection.pages),
                range: self.selection.range.take(),
                visible_pages: std::mem::take(&mut self.selection.visible_pages),
                actions: preceding,
                ..Selection::default()
            };
            self.pending_drags.push_back((pending, request));
            return;
        }
    }

    pub(crate) fn begin_drag(&mut self, point: Position, document: Option<&PdfDocument>) {
        self.preserve_pending_highlight();

        let Some(hit) = self
            .displayed
            .as_ref()
            .and_then(|view| view.hit(self.painted_area, point))
        else {
            self.clear_selection();
            return;
        };

        let start = Point::from(hit);
        let now = Instant::now();
        let click = self.selection.next_click(start, now);

        // A second or third press can arrive while the first is still reading glyphs.
        let pending = self.selection.job.take_if(|job| job.pages[0] == start.page);
        let cached = self.selection.pages.remove(&start.page);
        self.clear_selection();
        if let Some(page) = cached {
            self.selection.pages.insert(start.page, page);
        }

        self.selection.last_click = Some(LastClick {
            point: start,
            time: now,
            click,
        });
        let link = if click == Click::Single {
            document.and_then(|document| start.link(document))
        } else {
            if let Some(path) = &self.path {
                self.selection.job = pending;
                let request = if click == Click::Double {
                    Request::Word(start)
                } else {
                    Request::Paragraph(start)
                };
                self.selection.request(path, request);
            }
            None
        };

        // Start collecting glyphs during the press. A click alone has no
        // selection request, so a failed speculative read stays silent.
        if click == Click::Single
            && link.is_none()
            && !self.selection.pages.contains_key(&start.page)
            && let Some(path) = &self.path
        {
            self.selection.job = selection::extract(path, start.page).ok();
        }

        self.selection.drag = Some(Drag {
            link,
            start,
            pointer: point,
            moved: false,
            next_scroll: Instant::now() + EDGE_INTERVAL,
        });
    }

    pub(crate) fn clicked_link(&self, point: Position) -> Option<Destination> {
        let drag = self.selection.drag.as_ref()?;
        if drag.moved || drag.pointer != point {
            return None;
        }

        let target = drag.link?;
        let hit = self.displayed.as_ref()?.hit(self.painted_area, point)?;
        (Point::from(hit) == drag.start).then_some(target)
    }

    pub(crate) fn dragging_text(&self) -> bool {
        self.selection.drag.as_ref().is_some_and(|drag| drag.moved)
    }

    pub(crate) fn end_drag(&mut self) {
        self.selection.drag = None;
        self.selection.last_click = None;
    }

    pub(crate) fn release_drag(&mut self, point: Position, auto_copy: bool) -> bool {
        let handled = self.drag_to(point);
        self.selection.drag = None;

        if handled && auto_copy {
            self.copy_mouse_selection();
        }

        handled
    }

    fn copy_mouse_selection(&mut self) {
        if self.selection.range.is_some() || self.selection.request.is_some() {
            self.copy_selection();
        }
    }

    pub(crate) fn drag_to(&mut self, point: Position) -> bool {
        let (Some(drag), Some(view), Some(path)) =
            (&mut self.selection.drag, &self.displayed, &self.path)
        else {
            return false;
        };

        if !drag.moved && drag.pointer == point {
            return true;
        }

        drag.moved = true;
        drag.pointer = point;

        // Clamp to the nearest painted slice, including in the one-row page gutter.
        let Some(hit) = view
            .slices
            .iter()
            .filter_map(|slice| {
                let area = slice.area(self.painted_area);
                if area.is_empty() {
                    return None;
                }
                let x = point.x.clamp(area.x, area.right() - 1);
                let y = point.y.clamp(area.y, area.bottom() - 1);
                Some(Position::new(x, y))
            })
            .min_by_key(|p| (p.y.abs_diff(point.y), p.x.abs_diff(point.x)))
            .and_then(|p| view.hit(self.painted_area, p))
        else {
            return false;
        };

        let start = drag.start;
        let end = Point::from(hit);
        self.selection.last_click = None;
        self.selection.request(path, Request::Drag(start, end));
        true
    }

    pub(crate) fn selection_scroll(
        &mut self,
        position: ReadingPosition,
    ) -> Option<ReadingPosition> {
        self.apply_selection_actions();

        if let Some((page, region)) = self.selection.take_reveal() {
            // A previous step may have moved the reader while its raster is still pending.
            let layout = self.layout.as_mut()?;
            let requested = layout.viewport(position);
            let visible = requested.slices.iter().any(|slice| {
                slice.key.page == page
                    && slice
                        .visible_region(requested.size.width)
                        .intersects(region)
            });

            return (!visible).then(|| layout.reveal(page, region));
        }

        let drag = self.selection.drag.as_mut()?;
        let point = drag.pointer;
        let area = self.painted_area;
        if !drag.moved
            || self.selection.range.is_none()
            || area.is_empty()
            || self.selection.job.is_some()
            || self.displayed.as_ref()?.requested_position != position
        {
            return None;
        }

        let direction = if point.y <= area.top() {
            -1
        } else if point.y >= area.bottom() - 1 {
            1
        } else {
            return None;
        };

        if Instant::now() < drag.next_scroll {
            return None;
        }

        drag.next_scroll = Instant::now() + EDGE_INTERVAL;
        self.drag_to(point);
        let next = self.scroll(position, direction);
        (next != position).then_some(next)
    }

    pub(crate) fn show_copy_confirmation(&self) -> bool {
        self.selection.copied_until.is_some()
    }

    pub(crate) fn selection_status(&self) -> Option<(&'static str, bool)> {
        let selection = &self.selection;
        if selection.request.is_some() {
            return Some(("Selecting…", true));
        }
        if selection.range.is_some() {
            return Some((selection.message.unwrap_or("Selected"), true));
        }
        selection.message.map(|message| (message, false))
    }

    pub(crate) fn clear_selection(&mut self) {
        self.dismiss_picker();
        self.selection = Selection {
            copy: self.selection.copy.take(),
            queued_copies: std::mem::take(&mut self.selection.queued_copies),
            ..Selection::default()
        };
    }

    pub(crate) fn copy_note_text(&mut self, text: String) {
        self.selection.note_feedback = None;
        self.selection.queue_copy(CopySource::Note, text);
    }

    pub(crate) fn note_feedback(&self) -> Option<&'static str> {
        self.selection.note_feedback.map(|(message, _)| message)
    }

    pub(crate) fn copy_paper_text(&mut self, text: String) {
        self.selection.paper_feedback = None;
        self.selection.queue_copy(CopySource::Paper, text);
    }

    pub(crate) fn paper_feedback(&self) -> Option<&'static str> {
        self.selection.paper_feedback.map(|(message, _)| message)
    }

    pub(crate) fn copy_citation(&mut self, text: String) {
        self.selection.queue_copy(CopySource::Citation, text);
    }

    pub(crate) fn take_citation_result(&mut self) -> Option<bool> {
        self.selection.citation_result.take()
    }

    pub(crate) fn copy_chat_text(&mut self, text: String) {
        self.selection.chat_copied_until = None;
        self.selection.queue_copy(CopySource::Chat, text);
    }

    pub(crate) fn show_chat_copy_confirmation(&self) -> bool {
        self.selection.chat_copied_until.is_some()
    }

    pub(crate) fn highlights_unreadable(&self) -> bool {
        self.annotations.unreadable
    }

    pub(crate) fn highlight_pending(&self) -> bool {
        !self.pending_drags.is_empty() || self.selection_has_queued_highlight()
    }

    fn selection_has_queued_highlight(&self) -> bool {
        self.selection
            .actions
            .iter()
            .any(|action| matches!(action, SelectionAction::Highlight(_)))
    }

    pub(crate) fn highlight_needs_attention(&self) -> bool {
        self.has_unsaved_highlights() || self.selection.message.is_some()
    }

    pub(crate) fn has_unsaved_highlights(&self) -> bool {
        !self.selection.unsaved_drags.is_empty()
    }

    pub(crate) fn highlight_count(&self) -> usize {
        self.annotations.count()
    }

    pub(crate) fn clear_highlights(&mut self) {
        let result = self.annotations.clear();
        self.finish_highlight_edit(result);
    }

    pub(crate) fn remove_clicked_highlight(&mut self) {
        let Some(target) = self.selection.removal.take() else {
            return;
        };

        self.remove_highlight(target);
    }

    pub(crate) fn remove_highlight(&mut self, target: super::HighlightId) {
        // A stale menu must never remove a different, overlapping passage.
        if !self.annotations.contains(&target.0) {
            return;
        }
        let result = self.annotations.update((*target.0).clone(), None);
        self.finish_highlight_edit(result);
    }

    pub(crate) fn change_highlight(&mut self, color: Option<super::Ink>) {
        self.request_mark(color, false);
    }

    pub(crate) fn underline_selection(&mut self) {
        self.request_mark(Some(self.ink), true);
    }

    fn request_mark(&mut self, color: Option<super::Ink>, underline: bool) {
        if self.selection.pending_note {
            return;
        }

        let request = self.annotations.request(color, underline);
        self.selection
            .actions
            .push_back(SelectionAction::Highlight(request));
        self.apply_selection_actions();
    }

    pub(super) fn poll_pending_drags(&mut self) -> bool {
        let mut changed = false;
        while let Some((selection, request)) = self.pending_drags.front_mut() {
            selection.poll(self.path.as_deref());

            // Finish earlier keystrokes in order, even if extending the range
            // starts another extraction on the following page.
            while selection.request.is_none() {
                match selection.actions.pop_front() {
                    Some(SelectionAction::Extend(key, position, caret)) => {
                        selection.moving_caret = caret;
                        selection.move_selection(
                            key,
                            position,
                            self.path.as_deref(),
                            self.layout.as_ref(),
                        );
                    }
                    Some(SelectionAction::Copy) if selection.has_selected_text() => {
                        self.selection
                            .queue_copy(CopySource::Pdf, selection.selected_text());
                    }
                    _ => break,
                }
            }

            if selection.request.is_some() {
                break;
            }

            if !selection.has_selected_text() {
                self.selection.message = selection.message;
            } else {
                let edit = request.prepare(selection.passage());
                self.selection.unsaved_drags.push_back(edit);
                self.flush_released_drags();
            }

            self.pending_drags.pop_front();
            changed = true;
        }
        changed
    }

    // Keep failed writes with the current selection so retrying it saves
    // earlier releases in order. Cancelling the selection discards retries.
    fn flush_released_drags(&mut self) -> bool {
        let mut conflict = false;
        while let Some(edit) = self.selection.unsaved_drags.front() {
            match self.annotations.apply(edit) {
                Err(error) => {
                    self.report_highlight_error(error.kind());
                    return false;
                }
                Ok(false) if matches!(edit, HighlightEdit::Paint { .. }) => conflict = true,
                Ok(_) => {}
            }
            self.selection.unsaved_drags.pop_front();
        }

        if conflict {
            self.report_highlight_error(std::io::ErrorKind::AlreadyExists);
        }
        !conflict
    }

    fn report_highlight_error(&mut self, kind: std::io::ErrorKind) {
        self.selection.message = Some(if kind == std::io::ErrorKind::WouldBlock {
            "Library busy"
        } else {
            "Annotation failed"
        });
    }

    fn save_highlight(&mut self, request: HighlightRequest) {
        let edit = self.selection.has_selected_text().then(|| {
            let passage = self.selection.passage();
            match self.selection.failed_edit.take() {
                Some(edit) if edit.matches(&passage, request.pen) => edit,
                _ => request.prepare(passage),
            }
        });

        // A click may have cleared the visible range before a queued write failed.
        let retrying = self.has_unsaved_highlights();
        if !self.flush_released_drags() {
            self.selection.failed_edit = edit;
            return;
        }

        let Some(edit) = edit else {
            if retrying {
                self.selection.message = None;
            }
            return;
        };
        let result = self.annotations.apply(&edit);
        if result.is_err() {
            self.selection.failed_edit = Some(edit);
        } else if matches!(result, Ok(false)) && request.pen.is_some() {
            self.report_highlight_error(std::io::ErrorKind::AlreadyExists);
            return;
        }

        // Edits to selected text consume it. Menu removal can target unrelated text.
        if matches!(result, Ok(true)) {
            self.clear_selection();
        }
        self.finish_highlight_edit(result);
    }

    fn finish_highlight_edit(&mut self, result: std::io::Result<bool>) {
        match result {
            Ok(true) => self.selection.message = None,
            Ok(false) => self.selection.message = Some("No annotation"),
            Err(error) => self.report_highlight_error(error.kind()),
        }
    }

    pub(crate) fn copy_selection(&mut self) {
        self.selection.actions.push_back(SelectionAction::Copy);
        self.apply_selection_actions();
    }

    // A late extraction may still complete the range and a queued copy,
    // but it must not move the reader after the user navigates elsewhere.
    pub(crate) fn stop_following_selection(&mut self) {
        self.annotations.focus(None);
        self.dismiss_picker();
        self.selection.pending_note = false;
        self.selection.follow_keyboard = false;
    }

    /// Show a caret at the current Find match, or at the top of the visible page.
    pub(crate) fn place_caret(
        &mut self,
        position: ReadingPosition,
        found: Option<(usize, Region)>,
    ) {
        if self.selection_status().is_some() {
            return;
        }

        self.selection.caret = true;
        if let (Some((page, bounds)), Some(path)) = (found, self.path.clone()) {
            self.selection.follow_keyboard = true;
            self.selection
                .request(&path, Request::Keyboard(page, bounds, KeyCode::Right));
        } else {
            self.extend_selection(KeyCode::Right, position);
        }
    }

    /// Place a caret, or anchor the selection at the caret already there.
    pub(crate) fn toggle_caret(
        &mut self,
        position: ReadingPosition,
        found: Option<(usize, Region)>,
    ) {
        if self.selection_status().is_some() {
            self.selection.linewise = false;
            self.selection.caret = !self.selection.caret;
        } else {
            self.place_caret(position, found);
        }
    }

    /// Select the whole line at the caret, or at the place a caret would start.
    pub(crate) fn select_line(
        &mut self,
        position: ReadingPosition,
        found: Option<(usize, Region)>,
    ) {
        self.place_caret(position, found);
        self.selection.caret = true;
        self.extend_selection(KeyCode::Home, position);
        self.selection.caret = false;
        self.selection.linewise = true;
        self.extend_selection(KeyCode::End, position);
    }

    pub(crate) fn ask_about_selection(&self) -> Option<PassageAction> {
        self.named_passage_action("Ask AI chat")
    }

    pub(crate) fn extend_selection(&mut self, key: KeyCode, position: ReadingPosition) {
        self.annotations.focus(None);
        // After Highlight, Shift+Arrow starts a fresh range even on a cold page.
        self.preserve_pending_highlight();
        self.selection.pending_note = false;
        self.selection.follow_keyboard = true;
        self.selection.actions.push_back(SelectionAction::Extend(
            key,
            position,
            self.selection.caret,
        ));
        if self.selection.linewise && matches!(key, KeyCode::Up | KeyCode::Down) {
            self.selection.actions.push_back(SelectionAction::Extend(
                KeyCode::End,
                position,
                false,
            ));
        }
        self.apply_selection_actions();
    }

    // Copy must see the range at the time it was requested, even if more
    // keystrokes arrive while MuPDF is still extracting the page.
    fn apply_selection_actions(&mut self) {
        while self.selection.request.is_none() {
            // Start selecting immediately, but keep copies and writes in input order.
            if !self.pending_drags.is_empty()
                && !matches!(
                    self.selection.actions.front(),
                    Some(SelectionAction::Extend(..))
                )
            {
                break;
            }

            let Some(action) = self.selection.actions.pop_front() else {
                break;
            };

            match action {
                SelectionAction::Highlight(request) => self.save_highlight(request),
                SelectionAction::Copy => self.selection.copy_text(),
                SelectionAction::Extend(key, position, caret) => {
                    self.selection.moving_caret = caret;
                    self.selection.move_selection(
                        key,
                        position,
                        self.path.as_deref(),
                        self.layout.as_ref(),
                    );
                }
            }
        }
    }
}

impl Selection {
    fn move_selection(
        &mut self,
        key: KeyCode,
        position: ReadingPosition,
        path: Option<&Path>,
        layout: Option<&super::DocumentLayout>,
    ) {
        let (Some(path), Some(layout)) = (path, layout) else {
            return;
        };

        self.last_click = None;
        self.word_selected = false;

        let Some((anchor, head)) = self.range else {
            // A page turn can precede its first painted frame. Follow the keyboard destination.
            let view = layout.viewport(position);
            self.visible_pages = view
                .slices
                .iter()
                .map(|slice| (slice.key.page, slice.visible_region(view.size.width)))
                .collect();

            if let Some((page, bounds)) = self.visible_pages.pop_front() {
                self.request(path, Request::Keyboard(page, bounds, key));
            }
            return;
        };

        let page = &self.pages[&head.page];
        self.message = None;
        self.copied_until = None;
        if let Some(index) = page.step(head.index, key) {
            let head = Cursor { index, ..head };
            let anchor = if self.moving_caret { head } else { anchor };
            self.range = Some((anchor, head));
            self.reveal = Some((head.page, page.region(index)));
        } else {
            let forward = matches!(
                key,
                KeyCode::Right | KeyCode::Down | KeyCode::Char('w' | 'e')
            );
            let target = if forward {
                head.page + 1
            } else {
                head.page - 1
            };
            if layout.key(target).is_some() {
                self.request(
                    path,
                    Request::Extend {
                        anchor,
                        page: target,
                        forward,
                        page_count: layout.page_count(),
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl PageGraphics {
        // Keep writes queued for inspection. Do not poll or shut down while held.
        pub(crate) fn hold_clipboard_writes(&mut self) {
            self.selection.copy = Some(CopyJob {
                source: CopySource::Pdf,
                worker: std::thread::spawn(|| true),
            });
        }

        pub(crate) fn take_clipboard_writes(&mut self) -> Vec<String> {
            self.selection
                .queued_copies
                .drain(..)
                .map(|write| write.text)
                .collect()
        }
    }

    fn page(value: &str) -> Page {
        let xml = format!(
            r#"<page width="100" height="100">
                <block><line>
                    <char quad="0 0 100 0 0 100 100 100" c="{value}"/>
                </line></block>
            </page>"#
        );
        Page::parse(&xml).unwrap()
    }

    #[test]
    fn adjacent_line_cannot_mask_the_only_letter_in_a_cell() {
        let text = Page::parse(
            r#"<page width="100" height="100">
                <block>
                    <line><char quad="40 56 49 56 40 64 49 64" c="A"/></line>
                    <line><char quad="50.5 45 58 45 50.5 53 58 53" c="B"/></line>
                </block>
            </page>"#,
        )
        .unwrap();
        let start = Point {
            page: 1,
            cell: Region {
                left: 0.4,
                top: 0.4,
                right: 0.5,
                bottom: 0.6,
            },
        };
        let end = Point {
            page: 1,
            cell: text.region(1),
        };

        let mut selection = Selection::default();
        selection.pages.insert(1, text);
        selection.request(Path::new("unused"), Request::Word(start));
        assert_eq!(selection.selected_text(), "A");

        selection.request(Path::new("unused"), Request::Drag(start, end));
        assert_eq!(selection.selected_text(), "A\nB");
    }

    #[test]
    fn blank_margins_cannot_start_selection_or_trigger_a_queued_copy() {
        let text = Page::parse(
            r#"<page width="100" height="100">
            <block><line><char quad="0 0 10 0 0 10 10 10" c="A"/></line></block>
        </page>"#,
        )
        .unwrap();
        let letter = Point {
            page: 1,
            cell: text.region(0),
        };
        let blank = Point {
            page: 1,
            cell: Region {
                left: 0.9,
                top: 0.9,
                right: 1.0,
                bottom: 1.0,
            },
        };
        let mut selection = Selection::default();
        selection.pages.insert(1, text);

        for request in [
            Request::Word(blank),
            Request::Paragraph(blank),
            Request::Drag(blank, letter),
        ] {
            selection.actions.push_back(SelectionAction::Copy);
            selection.request(Path::new("unused"), request);

            assert!(selection.range.is_none());
            assert!(selection.actions.is_empty());
            assert_eq!(selection.message, Some("No selectable text"));
        }

        selection.request(Path::new("unused"), Request::Drag(letter, blank));
        assert_eq!(selection.selected_text(), "A");
    }

    #[test]
    fn mouse_copy_ignores_plain_clicks_and_waits_for_word_extraction() {
        let mut graphics = PageGraphics::default();
        graphics.copy_mouse_selection();
        assert_eq!(graphics.selection_status(), None);

        graphics.selection.request = Some(Request::Word(Point {
            page: 1,
            cell: Region {
                left: 0.4,
                top: 0.4,
                right: 0.6,
                bottom: 0.6,
            },
        }));
        graphics.copy_mouse_selection();
        assert!(matches!(
            graphics.selection.actions.front(),
            Some(SelectionAction::Copy)
        ));

        graphics.clear_selection();
        assert!(graphics.selection.actions.is_empty());
    }

    #[test]
    fn copy_confirmation_expires_once_without_clearing_the_selection() {
        let cursor = Cursor { page: 1, index: 0 };
        let mut graphics = PageGraphics::default();
        graphics.selection.range = Some((cursor, cursor));
        graphics.selection.copied_until = Some(Instant::now());

        graphics.poll_rasters();
        assert!(graphics.show_copy_confirmation());
        assert!(graphics.poll());

        assert!(!graphics.show_copy_confirmation());
        assert_eq!(graphics.selection_status(), Some(("Selected", true)));
        assert!(!graphics.poll());
    }

    #[test]
    fn chat_confirmation_waits_for_the_latest_write_and_expires_once() {
        let mut graphics = PageGraphics::default();
        let selection = &mut graphics.selection;
        selection.queued_copies.push_back(ClipboardWrite {
            source: CopySource::Chat,
            text: "new selection".into(),
        });
        selection.record_copy_result(CopySource::Chat, true);
        assert!(!graphics.show_chat_copy_confirmation());

        graphics.selection.queued_copies.clear();
        graphics
            .selection
            .record_copy_result(CopySource::Chat, true);
        assert!(graphics.show_chat_copy_confirmation());
        assert!(!graphics.show_copy_confirmation());

        graphics.selection.chat_copied_until = Some(Instant::now());
        assert!(graphics.poll());
        assert!(!graphics.show_chat_copy_confirmation());
        assert!(!graphics.poll());
    }

    #[test]
    fn rapid_pdf_copies_keep_only_the_latest_request_after_chat_writes() {
        let position = ReadingPosition::default();
        let mut reader = keyboard_reader(2, position);
        reader.selection.pages.insert(1, page("α"));
        reader.extend_selection(KeyCode::Right, position);

        let (release, blocked) = std::sync::mpsc::channel();
        reader.selection.copy = Some(CopyJob {
            source: CopySource::Pdf,
            worker: std::thread::spawn(move || blocked.recv().is_ok()),
        });
        for _ in 0..10 {
            reader.copy_selection();
        }
        assert_eq!(reader.selection.queued_copies.len(), 1);

        reader.copy_chat_text("first".into());
        reader.copy_paper_text("https://doi.org/10.1234/Study".into());
        reader.copy_citation("citation".into());
        reader.copy_chat_text("second".into());
        reader.selection.pages.insert(2, page("β"));
        reader.extend_selection(KeyCode::Right, position);
        reader.copy_selection();

        let pending: Vec<_> = reader
            .selection
            .queued_copies
            .iter()
            .map(|write| write.text.as_str())
            .collect();
        assert_eq!(
            pending,
            [
                "first",
                "https://doi.org/10.1234/Study",
                "citation",
                "second",
                "α\nβ"
            ]
        );

        release.send(()).unwrap();
        assert!(reader.selection.copy.take().unwrap().worker.join().unwrap());
    }

    #[test]
    fn changing_documents_preserves_the_clipboard_write_order() {
        let mut graphics = PageGraphics::default();
        graphics.selection.copy = Some(CopyJob {
            source: CopySource::Chat,
            worker: std::thread::spawn(|| true),
        });
        graphics.copy_chat_text("second selection".to_string());

        graphics.clear();

        assert_eq!(
            graphics
                .selection
                .queued_copies
                .front()
                .map(|write| write.text.as_str()),
            Some("second selection")
        );
        assert!(graphics.selection.copy.unwrap().worker.join().unwrap());
    }

    #[test]
    fn bottom_padding_does_not_shift_mouse_or_keyboard_selection() {
        use super::super::layout::{DocumentLayout, Zoom};
        use crate::pdf::PageDimensions;
        use ratatui::layout::Rect;
        use ratatui_image::FontSize;

        // The image fills 20.1 rows. Line A ends before row 19, which contains only B.
        let area = Rect::new(0, 0, 41, 2);
        let dimensions = PageDimensions {
            height_over_width: 402.0 / 410.0,
        };
        let position = ReadingPosition {
            pdf_scroll_row: 19,
            ..ReadingPosition::default()
        };

        for mouse in [true, false] {
            let layout = DocumentLayout::new(
                area.as_size(),
                FontSize::new(10, 20),
                &[dimensions],
                Zoom::default(),
                false,
            );
            let text = Page::parse(
                r#"<page width="410" height="402">
                    <block>
                        <line><char quad="0 370 10 370 0 376 10 376" c="A"/></line>
                        <line><char quad="0 386 10 386 0 394 10 394" c="B"/></line>
                    </block>
                </page>"#,
            )
            .unwrap();

            let mut graphics = PageGraphics {
                path: Some("unused".into()),
                painted_area: area,
                displayed: Some(layout.viewport(position)),
                layout: Some(layout),
                ..PageGraphics::default()
            };
            graphics.selection.pages.insert(1, text);

            if mouse {
                graphics.begin_drag(Position::new(0, 0), None);
                graphics.release_drag(Position::new(0, 0), false);
                graphics.begin_drag(Position::new(0, 0), None);
            } else {
                graphics.extend_selection(KeyCode::Right, position);
            }

            assert_eq!(graphics.selection.selected_text(), "B");
            assert_eq!(graphics.selection.span(1), Some(Span { first: 1, last: 1 }));
        }
    }

    fn keyboard_reader(page_count: usize, displayed: ReadingPosition) -> PageGraphics {
        reader_with_height(page_count, displayed, 5)
    }

    fn click(graphics: &mut PageGraphics, point: Position) {
        graphics.begin_drag(point, None);
        assert!(graphics.release_drag(point, false));
    }

    #[test]
    fn repeated_presses_select_word_then_paragraph_and_restart() {
        let mut graphics = keyboard_reader(1, ReadingPosition::default());
        graphics.selection.pages.insert(1, page("First sentence."));
        let point = Position::new(2, 1);
        click(&mut graphics, point);

        graphics.begin_drag(point, None);
        assert_eq!(graphics.selection.selected_text(), "First");
        assert!(graphics.release_drag(point, false));

        graphics.begin_drag(point, None);
        assert_eq!(graphics.selection.selected_text(), "First sentence.");
        assert!(graphics.release_drag(point, false));
        assert_eq!(
            graphics.selected_passage().as_deref(),
            Some("First sentence.")
        );

        click(&mut graphics, point);
        assert_eq!(graphics.selected_passage(), None);
    }

    #[test]
    fn interrupted_clicks_do_not_promote_the_next_press() {
        let point = Position::new(2, 1);
        let other = Position::new(3, 1);
        let mut graphics = keyboard_reader(2, ReadingPosition::default());
        graphics.selection.pages.insert(1, page("First sentence."));

        click(&mut graphics, point);
        click(&mut graphics, point);
        graphics.selection.last_click.as_mut().unwrap().time -=
            CLICK_INTERVAL + Duration::from_millis(1);
        click(&mut graphics, point);
        assert_eq!(graphics.selected_passage(), None);

        click(&mut graphics, point);
        click(&mut graphics, other);
        assert_eq!(graphics.selected_passage(), None);

        graphics.begin_drag(other, None);
        graphics.end_drag();
        click(&mut graphics, other);
        assert_eq!(graphics.selected_passage(), None);

        click(&mut graphics, other);
        graphics.begin_drag(other, None);
        assert!(graphics.release_drag(point, false));
        assert_eq!(graphics.selected_passage().as_deref(), Some("F"));
        click(&mut graphics, other);
        assert_eq!(graphics.selected_passage(), None);

        graphics.selection.last_click.as_mut().unwrap().point.page = 2;
        click(&mut graphics, other);
        assert_eq!(graphics.selected_passage(), None);
    }

    fn picker_reader(page_count: usize) -> PageGraphics {
        // Five actions and two frame rows.
        reader_with_height(page_count, ReadingPosition::default(), 7)
    }

    fn reader_with_height(
        page_count: usize,
        displayed: ReadingPosition,
        rows: u16,
    ) -> PageGraphics {
        reader_with_size(page_count, displayed, 20, rows)
    }

    fn reader_with_size(
        page_count: usize,
        displayed: ReadingPosition,
        columns: u16,
        rows: u16,
    ) -> PageGraphics {
        use super::super::layout::{DocumentLayout, Zoom};
        use crate::pdf::PageDimensions;
        use ratatui_image::FontSize;

        let area = Rect::new(0, 0, columns, rows);
        let page = PageDimensions {
            height_over_width: 1.0,
        };
        let layout = DocumentLayout::new(
            area.as_size(),
            FontSize::new(10, 20),
            &vec![page; page_count],
            Zoom::default(),
            false,
        );
        PageGraphics {
            path: Some("unused".into()),
            painted_area: area,
            displayed: Some(layout.viewport(displayed)),
            layout: Some(layout),
            ..PageGraphics::default()
        }
    }

    #[test]
    fn new_drag_preserves_keyboard_extensions_before_a_pending_highlight() {
        use crate::paper::PaperId;
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let position = ReadingPosition::default();
        let mut graphics = keyboard_reader(1, position);
        graphics.path = Some("app/tests/fixtures/pixel-smoke.pdf".into());
        graphics.open_highlights(Some(directory.path()), &id);

        graphics.extend_selection(KeyCode::Right, position);
        graphics.extend_selection(KeyCode::Right, position);
        graphics.change_highlight(Some(graphics.ink));
        graphics.begin_drag(Position::new(2, 1), None);

        const TIMEOUT: Duration = Duration::from_secs(10);
        let deadline = Instant::now() + TIMEOUT;
        while graphics.is_pending() {
            assert!(Instant::now() < deadline);
            graphics.poll();
            graphics.selection_scroll(position);
            std::thread::yield_now();
        }

        graphics.clear_selection();
        graphics.extend_selection(KeyCode::Right, position);
        while graphics.selection.request.is_some() {
            assert!(Instant::now() < deadline);
            graphics.poll();
            std::thread::yield_now();
        }
        graphics.extend_selection(KeyCode::Right, position);
        assert_eq!(graphics.selection.selected_text(), "FI");

        let saved = graphics.annotations.lines(1);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].0, graphics.selection.passage()[&1][0]);

        graphics.clear_selection();
        graphics.extend_selection(KeyCode::Right, position);
        graphics.extend_selection(KeyCode::Right, position);
        graphics.change_highlight(None);
        assert!(graphics.highlight_pending());

        graphics.begin_drag(Position::new(2, 1), None);
        while graphics.highlight_pending() {
            assert!(Instant::now() < deadline);
            graphics.poll();
            std::thread::yield_now();
        }

        graphics.open_highlights(Some(directory.path()), &id);
        assert!(graphics.annotations.lines(1).is_empty());
    }

    #[test]
    fn retrying_a_deletion_refreshes_the_recolored_passage() {
        check_deletion_retry(DeletionRetry::Immediate);
    }

    #[test]
    fn deleting_another_mark_does_not_retarget_a_failed_deletion() {
        check_deletion_retry(DeletionRetry::AfterOtherRemoval);
    }

    #[test]
    fn retrying_a_selected_deletion_keeps_the_original_target() {
        check_deletion_retry(DeletionRetry::Selected);
    }

    #[derive(PartialEq)]
    enum DeletionRetry {
        Immediate,
        AfterOtherRemoval,
        Selected,
    }

    fn check_deletion_retry(retry: DeletionRetry) {
        use super::super::{Ink, annotations::Annotations};
        use crate::{library::Library, paper::PaperId};
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let mut graphics = picker_reader(2);
        graphics.open_highlights(Some(directory.path()), &id);

        let cursor = Cursor { page: 1, index: 0 };
        let mut selection = Selection::default();
        selection.pages.insert(1, page("A"));
        selection.range = Some((cursor, cursor));
        let target = selection.passage();
        let line = target[&1][0];
        let other = BTreeMap::from([(2, vec![line])]);

        graphics
            .annotations
            .update(target.clone(), Some(Ink::Green))
            .unwrap();
        graphics
            .annotations
            .update(other.clone(), Some(Ink::Purple))
            .unwrap();

        let library = Library::new(directory.path().to_owned());
        let lock = library.try_lock_writes().unwrap();
        if retry == DeletionRetry::Selected {
            graphics.selection = selection;
            graphics.change_highlight(None);
        } else {
            let request = graphics.annotations.request(None, false);
            graphics.pending_drags.push_back((selection, request));
            assert!(graphics.poll_pending_drags());
            assert!(graphics.has_unsaved_highlights());
        }
        let selected = retry == DeletionRetry::Selected;
        assert_eq!(
            graphics.selection_status(),
            Some(("Library busy", selected))
        );
        drop(lock);

        let mut writer = Annotations::open(directory.path(), &id);
        writer.update(target, Some(Ink::Pink)).unwrap();
        let remove_other = retry != DeletionRetry::Immediate;
        if remove_other {
            assert!(graphics.annotations.update(other, None).unwrap());
            assert_eq!(graphics.annotations.lines(1), [(line, Ink::Pink)]);
        }

        if retry == DeletionRetry::Selected {
            graphics.change_highlight(None);
        } else {
            graphics.change_highlight(Some(Ink::Yellow));
        }

        assert!(!graphics.has_unsaved_highlights());
        let reopened = Annotations::open(directory.path(), &id);
        assert_eq!(reopened.lines(1), [(line, Ink::Pink)]);
        assert_eq!(graphics.annotations.lines(1), reopened.lines(1));
        assert_eq!(reopened.lines(2).is_empty(), remove_other);
    }

    #[test]
    fn draining_an_older_drag_cannot_retarget_a_queued_highlight_edit() {
        use super::super::{Ink, annotations::Annotations};
        use crate::{library::Library, paper::PaperId};
        use std::num::NonZeroU32;

        let selected_line = |number| {
            let cursor = Cursor {
                page: number,
                index: 0,
            };
            let mut selection = Selection::default();
            selection.pages.insert(number, page("A"));
            selection.range = Some((cursor, cursor));
            selection
        };
        for color in [Some(Ink::Green), None] {
            for held in [true, false] {
                let directory = tempfile::tempdir().unwrap();
                let id = PaperId::new("2501.01234", NonZeroU32::MIN);
                let mut graphics = picker_reader(2);
                graphics.open_highlights(Some(directory.path()), &id);
                let target = selected_line(2).passage();
                let line = target[&2][0];
                graphics
                    .annotations
                    .update(target.clone(), Some(Ink::Yellow))
                    .unwrap();

                let library = Library::new(directory.path().to_owned());
                let lock = held.then(|| library.try_lock_writes().unwrap());
                let request = graphics.annotations.request(Some(Ink::Purple), false);
                graphics
                    .pending_drags
                    .push_back((selected_line(1), request));
                graphics.selection = selected_line(2);
                graphics.change_highlight(color);
                if held {
                    assert!(graphics.poll_pending_drags());
                    graphics.apply_selection_actions();
                    assert!(graphics.has_unsaved_highlights());
                } else {
                    graphics.preserve_pending_highlight();
                }
                drop(lock);

                let mut peer = Annotations::open(directory.path(), &id);
                peer.update(target.clone(), Some(Ink::Pink)).unwrap();
                if held {
                    graphics.change_highlight(color);
                } else {
                    assert!(graphics.poll_pending_drags());
                }

                let reopened = Annotations::open(directory.path(), &id);
                assert_eq!(reopened.lines(1), [(line, Ink::Purple)]);
                assert_eq!(reopened.lines(2), [(line, Ink::Pink)]);
                assert!(
                    graphics
                        .annotations
                        .update(target, Some(Ink::Green))
                        .unwrap()
                );
            }
        }
    }

    #[test]
    fn retrying_a_recolor_does_not_overwrite_a_peer_after_the_reader_refreshes() {
        use super::super::{Ink, annotations::Annotations};
        use crate::{library::Library, paper::PaperId};
        use std::num::NonZeroU32;

        for selected in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let id = PaperId::new("2501.01234", NonZeroU32::MIN);
            let mut graphics = picker_reader(2);
            graphics.open_highlights(Some(directory.path()), &id);

            let cursor = Cursor { page: 1, index: 0 };
            let mut selection = Selection::default();
            selection.pages.insert(1, page("A"));
            selection.range = Some((cursor, cursor));
            let target = selection.passage();
            let line = target[&1][0];
            graphics
                .annotations
                .update(target.clone(), Some(Ink::Yellow))
                .unwrap();

            let library = Library::new(directory.path().to_owned());
            let lock = library.try_lock_writes().unwrap();
            if selected {
                graphics.selection = selection;
                graphics.change_highlight(Some(Ink::Green));
            } else {
                let request = graphics.annotations.request(Some(Ink::Green), false);
                graphics.pending_drags.push_back((selection, request));
                assert!(graphics.poll_pending_drags());
            }
            assert_eq!(
                graphics.selection_status(),
                Some(("Library busy", selected))
            );
            drop(lock);

            let mut peer = Annotations::open(directory.path(), &id);
            peer.update(target, Some(Ink::Pink)).unwrap();
            let other = BTreeMap::from([(2, vec![line])]);
            graphics
                .annotations
                .update(other, Some(Ink::Purple))
                .unwrap();
            graphics.change_highlight(Some(Ink::Green));

            let reopened = Annotations::open(directory.path(), &id);
            assert_eq!(reopened.lines(1), [(line, Ink::Pink)]);
            assert_eq!(reopened.lines(2), [(line, Ink::Purple)]);
            assert!(!graphics.has_unsaved_highlights());
            assert_eq!(
                graphics.selection_status(),
                Some(("Annotation failed", selected))
            );
        }
    }

    #[test]
    fn retry_after_a_click_saves_the_original_highlight_without_a_selection() {
        use crate::{page_graphics::Ink, paper::PaperId};
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let position = ReadingPosition::default();
        let mut graphics = keyboard_reader(1, position);
        graphics.path = Some("app/tests/fixtures/pixel-smoke.pdf".into());
        graphics.open_highlights(Some(directory.path()), &id);

        let library = crate::library::Library::new(directory.path().to_owned());
        let lock = library.try_lock_writes().unwrap();
        graphics.extend_selection(KeyCode::Right, position);
        graphics.extend_selection(KeyCode::Right, position);
        graphics.change_highlight(Some(Ink::Green));

        let point = Position::new(2, 1);
        graphics.begin_drag(point, None);
        assert!(graphics.release_drag(point, false));

        let deadline = Instant::now() + Duration::from_secs(10);
        while graphics.highlight_pending() {
            assert!(Instant::now() < deadline);
            graphics.poll();
            std::thread::yield_now();
        }

        assert_eq!(graphics.selection_status(), Some(("Library busy", false)));
        assert!(graphics.has_unsaved_highlights());
        let HighlightEdit::Paint { pages, .. } = &graphics.selection.unsaved_drags[0] else {
            panic!("expected a queued highlight");
        };
        let original = pages[&1][0];

        drop(lock);
        graphics.change_highlight(Some(Ink::Yellow));
        assert_eq!(graphics.selection_status(), None);
        assert!(!graphics.has_unsaved_highlights());

        graphics.open_highlights(Some(directory.path()), &id);
        assert_eq!(graphics.annotations.lines(1), [(original, Ink::Green)]);
    }

    #[test]
    fn successive_highlight_drags_save_in_release_order_before_the_first_poll() {
        check_highlight_drags(false);
    }

    #[test]
    fn retrying_after_library_contention_saves_both_highlight_drags() {
        check_highlight_drags(true);
    }

    fn check_highlight_drags(hold_lock: bool) {
        use crate::{page_graphics::Ink, paper::PaperId};
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let mut graphics = keyboard_reader(1, ReadingPosition::default());
        graphics.path = Some("app/tests/fixtures/pixel-smoke.pdf".into());
        graphics.open_highlights(Some(directory.path()), &id);

        let library = crate::library::Library::new(directory.path().to_owned());
        let lock = hold_lock.then(|| library.try_lock_writes().unwrap());

        // Drag across the title and caption without polling either extraction.
        graphics.begin_drag(Position::new(2, 0), None);
        assert!(graphics.release_drag(Position::new(9, 0), false));

        // Simulate tmux auto-copy while the title is still being extracted.
        graphics.copy_selection();
        graphics.change_highlight(Some(graphics.ink));
        assert!(graphics.selection.request.is_some());

        graphics.ink = Ink::Green;
        graphics.begin_drag(Position::new(2, 1), None);
        assert!(graphics.drag_to(Position::new(9, 1)));
        graphics.end_drag();
        graphics.change_highlight(Some(graphics.ink));

        const TIMEOUT: Duration = Duration::from_secs(10);
        let deadline = Instant::now() + TIMEOUT;

        // Block clipboard dispatch and inspect the first write in memory.
        graphics.selection.copy = Some(CopyJob {
            source: CopySource::Pdf,
            worker: std::thread::spawn(|| true),
        });

        while !graphics.pending_drags.is_empty() {
            assert!(Instant::now() < deadline);
            graphics.poll_pending_drags();
            std::thread::yield_now();
        }

        let title = graphics.selection.queued_copies.pop_front().unwrap();
        assert!(!title.text.is_empty());

        while graphics.is_pending() {
            assert!(Instant::now() < deadline);
            graphics.poll();
            graphics.selection_scroll(ReadingPosition::default());
            std::thread::yield_now();
        }

        if let Some(lock) = lock {
            assert_eq!(graphics.selection_status(), Some(("Library busy", true)));
            assert!(graphics.annotations.lines(1).is_empty());

            drop(lock);
            graphics.change_highlight(Some(graphics.ink));
        }

        graphics.open_highlights(Some(directory.path()), &id);
        let saved = graphics.annotations.lines(1);
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].1, Ink::Yellow);
        assert_eq!(saved[1].1, Ink::Green);

        // MuPDF versions differ in how much line spacing the font boxes include.
        // Check that the title is above the caption even if their margins overlap.
        let (title, caption) = (saved[0].0, saved[1].0);
        assert!(title.top < caption.top, "{saved:?}");
        assert!(title.bottom < caption.bottom, "{saved:?}");
    }

    #[test]
    fn a_queued_highlight_keeps_the_picker_from_consuming_its_range() {
        let mut graphics = picker_reader(1);
        graphics.selection.pages.insert(1, page("A"));
        let cursor = Cursor { page: 1, index: 0 };
        graphics.selection.range = Some((cursor, cursor));
        graphics.displayed.as_mut().unwrap().slices[0].key.selection = graphics.selection.span(1);

        let point = Position::new(4, 2);
        assert!(graphics.open_picker(point, true));
        graphics.dismiss_picker();

        let ink = Some(graphics.ink);
        let request = graphics.annotations.request(ink, false);
        graphics
            .pending_drags
            .push_back((Selection::default(), request));
        graphics.change_highlight(ink);
        assert!(graphics.selection_has_queued_highlight());
        assert!(!graphics.open_picker(point, true));
    }

    #[test]
    fn saved_highlight_picker_keeps_selection_actions_in_short_readers() {
        use super::super::Ink;
        use crate::paper::PaperId;
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let point = Position::new(4, 2);

        // The short menu drops its borders before dropping the removal action.
        for height in [4, 5, 6, 7] {
            let mut graphics = reader_with_height(1, ReadingPosition::default(), height);
            graphics.open_highlights(Some(directory.path()), &id);
            graphics.selection.pages.insert(1, page("A"));
            let cursor = Cursor { page: 1, index: 0 };
            graphics.selection.range = Some((cursor, cursor));

            let passage = graphics.selection.passage();
            graphics
                .annotations
                .update(passage, Some(Ink::Yellow))
                .unwrap();

            let key = &mut graphics.displayed.as_mut().unwrap().slices[0].key;
            key.selection = graphics.selection.span(1);
            key.annotations = graphics.annotations.revision(1);

            assert!(graphics.open_picker(point, false));
            graphics.move_picker(false);
            assert_eq!(
                graphics.focused_passage_action(),
                Some(PassageAction::RemoveHighlight)
            );
            if height >= 5 {
                graphics.move_picker(false);
                assert_eq!(
                    graphics.focused_passage_action(),
                    Some(PassageAction::QuoteWithSource {
                        first: 1,
                        last: 1,
                        passage: "A".into(),
                    })
                );
            }
            graphics.dismiss_picker();

            assert!(graphics.open_picker(point, true));
            let actions = graphics
                .selection
                .picker
                .positions()
                .filter_map(|position| graphics.passage_action_at(position))
                .collect::<Vec<_>>();
            assert!(actions.contains(&PassageAction::Copy));
            assert_eq!(
                actions.contains(&PassageAction::RemoveHighlight),
                height >= 5
            );

            if height >= 5 {
                graphics.move_picker(false);
                assert_eq!(
                    graphics.focused_passage_action(),
                    Some(PassageAction::RemoveHighlight)
                );
                graphics.remove_clicked_highlight();
                assert_eq!(graphics.selected_passage().as_deref(), Some("A"));
                assert_eq!(graphics.highlight_count(), 0);
            }
        }
    }

    #[test]
    fn reopened_highlights_keep_their_colors_and_removal_is_scoped_to_one_edition() {
        use crate::{page_graphics::Ink, paper::PaperId};
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let first = PaperId::new("2501.01234", NonZeroU32::MIN);
        let second = PaperId::new(first.work_id(), NonZeroU32::new(2).unwrap());
        let open = |id: &PaperId| {
            let mut reader = keyboard_reader(2, ReadingPosition::default());
            reader.open_highlights(Some(directory.path()), id);
            reader
        };

        let edit = |reader: &mut PageGraphics, number, ink| {
            let position = ReadingPosition {
                page: number,
                ..ReadingPosition::default()
            };
            reader.selection.pages.insert(number, page("A"));
            reader.extend_selection(KeyCode::Right, position);
            assert_eq!(reader.selected_passage().as_deref(), Some("A"));
            reader.change_highlight(ink);
        };

        let mut reader = open(&first);
        edit(&mut reader, 1, Some(Ink::Green));
        edit(&mut reader, 2, Some(Ink::Pink));
        drop(reader);

        // The same passage in another edition has its own color.
        let mut neighbor = open(&second);
        assert_eq!(neighbor.highlight_count(), 0);
        edit(&mut neighbor, 1, Some(Ink::Purple));
        drop(neighbor);

        let line = page("A").region(0);
        let mut reopened = open(&first);
        assert_eq!(reopened.annotations.lines(1), [(line, Ink::Green)]);
        assert_eq!(reopened.annotations.lines(2), [(line, Ink::Pink)]);
        edit(&mut reopened, 1, None);
        drop(reopened);

        let remaining = open(&first);
        assert!(remaining.annotations.lines(1).is_empty());
        assert_eq!(remaining.annotations.lines(2), [(line, Ink::Pink)]);

        let neighbor = open(&second);
        assert_eq!(neighbor.annotations.lines(1), [(line, Ink::Purple)]);
        assert!(neighbor.annotations.lines(2).is_empty());
    }

    #[test]
    fn saved_highlight_picker_removes_only_the_newest_visible_overlap() {
        use super::super::Ink;
        use crate::paper::PaperId;
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let mut graphics = picker_reader(1);
        graphics.open_highlights(Some(directory.path()), &id);

        let first = Region {
            left: 0.1,
            top: 0.1,
            right: 0.6,
            bottom: 0.4,
        };
        let second = Region {
            right: 0.5,
            ..first
        };
        for (region, ink) in [(first, Ink::Yellow), (second, Ink::Green)] {
            let pages = BTreeMap::from([(1, vec![region])]);
            graphics.annotations.update(pages, Some(ink)).unwrap();
        }

        let point = Position::new(4, 2);
        assert!(!graphics.open_picker(point, true));
        graphics.displayed.as_mut().unwrap().slices[0]
            .key
            .annotations = graphics.annotations.revision(1);
        assert!(graphics.open_picker(point, true));

        graphics.selection.pages.insert(2, page("B"));
        let cursor = Cursor { page: 2, index: 0 };
        graphics.selection.range = Some((cursor, cursor));

        graphics.remove_clicked_highlight();
        assert_eq!(graphics.annotations.lines(1), vec![(first, Ink::Yellow)]);
        assert_eq!(graphics.selected_passage().as_deref(), Some("B"));

        graphics.clear_highlights();
        assert_eq!(graphics.highlight_count(), 0);
        assert_eq!(graphics.selected_passage().as_deref(), Some("B"));
    }

    #[test]
    fn multiline_highlight_picker_opens_at_the_clicked_cell() {
        // Leave room for the full menu at either click before testing edge clamping.
        let mut graphics = reader_with_size(1, ReadingPosition::default(), 25, 9);
        let text = Page::parse(
            r#"<page width="100" height="100">
                <block>
                    <line><char quad="0 0 100 0 0 8 100 8" c="A"/></line>
                    <line><char quad="0 10 100 10 0 18 100 18" c="B"/></line>
                    <line><char quad="0 40 100 40 0 48 100 48" c="C"/></line>
                </block>
            </page>"#,
        )
        .unwrap();
        graphics.selection.pages.insert(1, text);
        let start = Cursor { page: 1, index: 0 };
        let end = Cursor { page: 1, index: 2 };
        graphics.selection.range = Some((start, end));
        graphics.displayed.as_mut().unwrap().slices[0].key.selection = graphics.selection.span(1);

        for point in [Position::new(4, 0), Position::new(3, 1)] {
            assert!(graphics.open_picker(point, true));
            assert_eq!(graphics.selection.picker.as_position(), point);
            graphics.dismiss_picker();
        }

        let edge = Position::new(24, 5);
        assert!(graphics.open_picker(edge, true));
        let picker = graphics.selection.picker;
        assert_eq!(picker.right(), graphics.painted_area.right());
        assert_eq!(picker.bottom(), graphics.painted_area.bottom());
    }

    #[test]
    fn pdf_quote_only_opens_on_a_context_click_inside_the_highlight() {
        let mut graphics = picker_reader(1);
        let text = Page::parse(
            r#"<page width="100" height="100">
                <block><line>
                    <char quad="0 0 60 0 0 40 60 40" c="A"/>
                </line></block>
            </page>"#,
        )
        .unwrap();
        graphics.selection.pages.insert(1, text);

        let point = Position::new(4, 2);
        graphics.begin_drag(Position::new(1, 2), None);
        assert!(graphics.drag_to(point));
        assert!(!graphics.open_picker(point, true));

        // Keep manual copy queued so the test never writes the system clipboard.
        graphics.hold_clipboard_writes();

        assert!(graphics.release_drag(point, false));
        assert!(graphics.selection.queued_copies.is_empty());
        graphics.copy_selection();
        assert_eq!(
            graphics.selection.queued_copies.pop_front().unwrap().text,
            "A"
        );
        assert!(graphics.selection.picker.is_empty());

        let span = graphics.selection.span(1);
        graphics.displayed.as_mut().unwrap().slices[0].key.selection = span;
        assert!(!graphics.open_picker(Position::new(17, 2), true));
        assert!(graphics.open_picker(point, true));
        assert!(graphics.dismiss_picker());
        assert!(graphics.selection.picker.is_empty());
        assert_eq!(graphics.selection.selected_text(), "A");
        assert!(graphics.open_picker(point, true));
    }

    #[test]
    fn pdf_quote_ignores_a_selected_space() {
        let mut graphics = picker_reader(1);
        let space = Cursor { page: 1, index: 1 };
        graphics.selection.pages.insert(1, page("A B"));
        graphics.selection.range = Some((space, space));

        assert!(!graphics.open_picker(Position::new(10, 2), true));
        assert_eq!(graphics.selection.selected_text(), " ");
        assert!(graphics.selection.picker.is_empty());
    }

    #[test]
    fn keyboard_menu_keeps_the_selection_when_no_actions_fit() {
        let mut graphics = picker_reader(1);
        assert!(!graphics.open_selection_menu(false));

        let cursor = Cursor { page: 1, index: 0 };
        graphics.selection.pages.insert(1, page("A"));
        graphics.selection.range = Some((cursor, cursor));
        graphics.painted_area = Rect::ZERO;

        assert!(!graphics.open_selection_menu(false));
        assert!(!graphics.picker_open());
        assert_eq!(graphics.selected_passage().as_deref(), Some("A"));
    }

    #[test]
    fn pdf_quote_requires_a_completed_visible_selection() {
        for rows in [4, 5, 7] {
            check_passage_actions(rows);
        }
    }

    fn check_passage_actions(rows: u16) {
        let mut graphics = reader_with_height(2, ReadingPosition::default(), rows);
        let point = Position::new(10, 2);
        let first = Cursor { page: 1, index: 0 };
        let last = Cursor { page: 2, index: 0 };
        graphics.selection.pages.insert(1, page("A"));
        graphics.selection.pages.insert(2, page("B"));
        graphics.selection.range = Some((last, first));

        assert!(!graphics.open_picker(point, true));
        let span = graphics.selection.span(1);
        graphics.displayed.as_mut().unwrap().slices[0].key.selection = span;
        assert!(graphics.open_picker(point, true));
        let picker = graphics.selection.picker;
        let hit = action_picker::menu_rows(picker, graphics.selection.picker_label).as_position();
        assert!(graphics.passage_action_at(picker.as_position()).is_none());
        assert!(graphics.passage_action_at(Position::ORIGIN).is_none());
        assert_eq!(
            graphics.passage_action_at(hit),
            Some(PassageAction::Ask {
                source: "PDF pp. 1–2".into(),
                passage: "A\nB".into(),
            })
        );

        let highlight = Position::new(hit.x, hit.y + 1);
        assert_passage_actions(&graphics, highlight);

        if rows >= 5 {
            let quote = graphics.selection.picker_label.lines().count() as u16 - 1;
            assert_eq!(
                graphics.passage_action_at(Position::new(hit.x, hit.y + quote)),
                Some(PassageAction::QuoteWithSource {
                    first: 1,
                    last: 2,
                    passage: "A\nB".into(),
                })
            );
        }

        let last = Position::new(hit.x, hit.y + 3);
        assert!(graphics.hover_picker(Some(last)));
        assert_eq!(graphics.selection.active_row, Some(3));

        graphics.dismiss_picker();
        assert!(graphics.open_picker(point, false));
        assert_eq!(graphics.selection.active_row, Some(0));
        let rows =
            action_picker::menu_rows(graphics.selection.picker, graphics.selection.picker_label);
        let hit = rows.as_position();
        assert_passage_actions(&graphics, hit);

        graphics.stop_following_selection();
        assert!(graphics.passage_action_at(hit).is_none());
        assert_eq!(graphics.selection.selected_text(), "A\nB");
    }

    fn assert_passage_actions(graphics: &PageGraphics, first: Position) {
        // Short readers leave out Underline to keep the other actions.
        let mut copy = Position::new(first.x, first.y + 1);
        if graphics.selection.picker_label.contains("Underline") {
            assert_eq!(
                graphics.passage_action_at(copy),
                Some(PassageAction::Underline)
            );
            copy.y += 1;
        }
        let append = Position::new(first.x, copy.y + 1);

        assert_eq!(
            graphics.passage_action_at(first),
            Some(PassageAction::Highlight)
        );
        assert_eq!(graphics.passage_action_at(copy), Some(PassageAction::Copy));
        assert_eq!(
            graphics.passage_action_at(append),
            Some(PassageAction::AddToNotes("A\nB".into()))
        );
    }

    #[test]
    fn keyboard_selection_crosses_a_page_and_reverses() {
        let position = ReadingPosition::default();
        let mut graphics = keyboard_reader(2, position);
        graphics.selection.pages.insert(1, page("A"));
        graphics.extend_selection(KeyCode::Down, position);
        assert_eq!(graphics.selection.selected_text(), "A");

        graphics.selection.pages.insert(2, page("B"));
        graphics.extend_selection(KeyCode::Right, position);
        assert_eq!(graphics.selection.selected_text(), "A\nB");

        graphics.extend_selection(KeyCode::Left, position);
        assert_eq!(graphics.selection.selected_text(), "A");
    }

    #[test]
    fn edge_scroll_waits_for_the_painted_page_and_stops_on_release() {
        let position = ReadingPosition::default();
        let mut graphics = keyboard_reader(2, position);
        graphics.selection.pages.insert(1, page("A"));
        graphics.begin_drag(Position::new(1, 1), None);

        let middle = Position::new(2, 2);
        assert!(graphics.drag_to(middle));
        assert!(graphics.selection_scroll(position).is_none());

        let bottom = Position::new(2, graphics.painted_area.bottom());
        assert!(graphics.drag_to(bottom));
        graphics.selection.drag.as_mut().unwrap().next_scroll = Instant::now();
        let next = graphics.selection_scroll(position).unwrap();
        assert!(next.pdf_scroll_row > position.pdf_scroll_row);
        assert!(graphics.selection_scroll(next).is_none());

        graphics.displayed = Some(graphics.layout.as_ref().unwrap().viewport(next));
        assert!(graphics.drag_to(Position::new(2, 0)));
        graphics.selection.drag.as_mut().unwrap().next_scroll = Instant::now();
        let previous = graphics.selection_scroll(next).unwrap();
        assert_eq!(previous.page, position.page);
        assert_eq!(previous.pdf_scroll_row, position.pdf_scroll_row);

        graphics.end_drag();
        assert!(graphics.selection_scroll(position).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_reports_failure_recovers_and_finishes_on_quit() {
        use std::{env, fs, process::Command};

        // Only the child sees our private clipboard commands, even under parallel tests.
        let Some(directory) = env::var_os("DIDAKT_TEST_CLIPBOARD_DIR") else {
            let directory = tempfile::tempdir().unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .arg("clipboard_reports_failure_recovers_and_finishes_on_quit")
                .env("DIDAKT_TEST_CLIPBOARD_DIR", directory.path())
                .env("PATH", directory.path())
                .env("WAYLAND_DISPLAY", "test")
                .env("DISPLAY", "test")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        };

        let directory = Path::new(&directory);
        assert_eq!(env::var_os("PATH").unwrap(), directory);
        let paste = directory.join("paste");
        let mut graphics = keyboard_reader(2, ReadingPosition::default());
        graphics.copy_selection();
        assert_eq!(graphics.selection.message, Some("No selectable text"));

        graphics.selection.pages.insert(1, page("α"));
        graphics.extend_selection(KeyCode::Right, ReadingPosition::default());
        graphics.copy_selection();
        wait_for_clipboard(&mut graphics);
        assert_eq!(graphics.selection.message, Some("Copy failed"));
        assert!(!graphics.show_copy_confirmation());

        let helper = directory.join(if cfg!(target_os = "macos") {
            "pbcopy"
        } else {
            "wl-copy"
        });
        fs::write(
            &helper,
            "#!/bin/sh\n/bin/cat > \"$DIDAKT_TEST_CLIPBOARD_DIR/paste\"\n",
        )
        .unwrap();

        let executable = fs::metadata("/bin/sh").unwrap().permissions();
        fs::set_permissions(&helper, executable).unwrap();

        graphics.copy_selection();
        graphics.selection.pages.insert(2, page("β"));
        graphics.extend_selection(KeyCode::Right, ReadingPosition::default());
        graphics.copy_selection();
        wait_for_clipboard(&mut graphics);
        assert_eq!(fs::read_to_string(&paste).unwrap(), "α\nβ");
        assert!(graphics.show_copy_confirmation());

        graphics.copy_selection();
        graphics.extend_selection(KeyCode::Left, ReadingPosition::default());
        graphics.copy_selection();
        graphics.shutdown(&mut std::io::sink()).unwrap();
        assert_eq!(fs::read_to_string(&paste).unwrap(), "α");

        // Only the PDF result belongs in the reader, even when a chat
        // write succeeds after a failed PDF copy or vice versa.
        for (accepted, pdf_success) in [("chat", false), ("α", true)] {
            let script = format!("#!/bin/sh\n[ \"$(/bin/cat)\" = \"{accepted}\" ]\n");
            fs::write(&helper, script).unwrap();

            let mut reader = keyboard_reader(2, ReadingPosition::default());
            reader.selection.pages.insert(1, page("α"));
            reader.extend_selection(KeyCode::Right, ReadingPosition::default());
            reader.copy_selection();
            reader.copy_chat_text("chat".into());
            reader.copy_citation("citation".into());
            wait_for_clipboard(&mut reader);

            assert_eq!(reader.take_citation_result(), Some(false));
            assert_eq!(reader.show_copy_confirmation(), pdf_success);
            assert_eq!(reader.show_chat_copy_confirmation(), !pdf_success);
            assert_eq!(
                reader.selection.message,
                (!pdf_success).then_some("Copy failed")
            );
        }

        // Record every write, including those queued before the worker polls.
        fs::write(
            &helper,
            "#!/bin/sh\n/bin/cat >> \"$DIDAKT_TEST_CLIPBOARD_DIR/paste\"\n",
        )
        .unwrap();
        let mut chat = PageGraphics::default();
        for selection in ["one", "two", "three"] {
            chat.copy_chat_text(selection.to_owned());
        }
        chat.copy_citation("cite".into());
        chat.copy_chat_text("last".into());
        chat.shutdown(&mut std::io::sink()).unwrap();
        assert_eq!(fs::read_to_string(paste).unwrap(), "αonetwothreecitelast");
    }

    #[cfg(unix)]
    fn wait_for_clipboard(graphics: &mut PageGraphics) {
        const TIMEOUT: Duration = Duration::from_secs(10);
        const POLL_INTERVAL: Duration = Duration::from_millis(5);

        let deadline = Instant::now() + TIMEOUT;
        while graphics.selection.copy.is_some() {
            assert!(Instant::now() < deadline, "clipboard worker stalled");
            graphics.selection.poll(None);
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    #[test]
    fn keyboard_selection_starts_on_the_requested_page_even_before_redraw() {
        let destination = ReadingPosition {
            page: 2,
            ..ReadingPosition::default()
        };

        for displayed in [ReadingPosition::default(), destination] {
            let mut graphics = keyboard_reader(2, displayed);
            graphics.selection.pages.insert(1, page("A"));
            graphics.selection.pages.insert(2, page("B"));

            graphics.extend_selection(KeyCode::Right, destination);

            assert_eq!(graphics.selection.selected_text(), "B");
            assert!(graphics.selection.span(1).is_none());
            assert!(graphics.selection.span(2).is_some());
        }
    }

    #[test]
    fn reversing_queued_steps_keeps_the_visible_selection_in_view() {
        let text = Page::parse(
            r#"<page width="100" height="100">
                <block>
                    <line><char quad="0 0 10 0 0 10 10 10" c="A"/></line>
                    <line><char quad="0 90 10 90 0 100 10 100" c="B"/></line>
                </block>
            </page>"#,
        )
        .unwrap();

        let position = ReadingPosition::default();
        let mut graphics = keyboard_reader(1, position);
        graphics.selection.pages.insert(1, text);

        graphics.extend_selection(KeyCode::Right, position);
        graphics.extend_selection(KeyCode::Down, position);
        assert_eq!(graphics.selection.selected_text(), "A\nB");
        assert!(graphics.selection.reveal.is_some());

        graphics.extend_selection(KeyCode::Up, position);
        assert_eq!(graphics.selection.selected_text(), "A");
        assert!(graphics.selection_scroll(position).is_none());

        // The reader can also poll between keys while the old frame is still visible.
        graphics.extend_selection(KeyCode::Down, position);
        let lower = graphics.selection_scroll(position).unwrap();
        assert!(lower.pdf_scroll_row > 0);

        graphics.extend_selection(KeyCode::Up, lower);
        let upper = graphics.selection_scroll(lower).unwrap();
        assert_eq!(upper.pdf_scroll_row, 0);
        assert_eq!(graphics.selection.selected_text(), "A");
    }

    #[test]
    fn manual_navigation_overrides_a_delayed_keyboard_reveal() {
        let mut graphics = PageGraphics::default();
        let anchor = Cursor { page: 2, index: 0 };
        graphics.selection.pages.insert(1, page("A"));
        graphics.selection.pages.insert(2, page("B"));
        graphics.selection.range = Some((anchor, anchor));
        graphics.selection.follow_keyboard = true;
        graphics.selection.request = Some(Request::Extend {
            anchor,
            page: 1,
            forward: false,
            page_count: 3,
        });

        graphics.scroll(ReadingPosition::default(), 1);
        graphics.selection.resolve(Path::new("unused"));
        assert_eq!(graphics.selection.selected_text(), "A\nB");
        assert!(graphics.selection.take_reveal().is_none());

        graphics.extend_selection(KeyCode::Right, ReadingPosition::default());
        assert!(graphics.selection.follow_keyboard);
    }

    #[test]
    fn keyboard_skips_scans_and_keeps_the_range_at_the_document_edge() {
        for (start, forward) in [(1, true), (3, false)] {
            let mut selection = Selection::default();
            selection.pages.insert(1, page("A"));
            selection.pages.insert(2, Page::default());
            selection.pages.insert(3, page("B"));
            selection.pages.insert(4, Page::default());

            let anchor = Cursor {
                page: start,
                index: 0,
            };
            selection.range = Some((anchor, anchor));
            selection.request = Some(Request::Extend {
                anchor,
                page: 2,
                forward,
                page_count: 4,
            });
            selection.resolve(Path::new("unused"));
            assert_eq!(selection.selected_text(), "A\nB");

            if forward {
                selection.request = Some(Request::Extend {
                    anchor,
                    page: 4,
                    forward,
                    page_count: 4,
                });
                selection.resolve(Path::new("unused"));
                assert_eq!(selection.selected_text(), "A\nB");
                assert!(selection.request.is_none());
            }
        }
    }

    #[test]
    fn selection_crosses_scanned_pages_in_both_directions_in_reading_order() {
        let mut selection = Selection::default();
        selection.pages.insert(1, page("A"));
        selection.pages.insert(2, Page::default());
        selection.pages.insert(3, page("B"));

        let first = Point {
            page: 1,
            cell: Region {
                left: 0.4,
                top: 0.4,
                right: 0.6,
                bottom: 0.6,
            },
        };
        let last = Point { page: 3, ..first };
        for drag in [Request::Drag(first, last), Request::Drag(last, first)] {
            selection.request(Path::new("unused"), drag);
            assert_eq!(selection.selected_text(), "A\nB");
            assert!(selection.span(2).is_none());
        }

        let scan = Point { page: 2, ..first };
        selection.request(Path::new("unused"), Request::Drag(first, scan));
        assert_eq!(selection.selected_text(), "A");

        selection.request(Path::new("unused"), Request::Word(scan));
        assert_eq!(selection.message, Some("No selectable text"));
        assert!(selection.selected_text().is_empty());
    }
}
