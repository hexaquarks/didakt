mod session;

pub(super) use session::Session;

use std::{cell::Cell, collections::HashMap};

use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Position, Rect},
    style::Style,
    text::Span,
    widgets::{Clear, Paragraph},
};

use crate::action_picker;
use crate::library::ReadingPosition;
use crate::page_graphics::PdfViewport;
use crate::paper::PaperId;
use crate::pdf::PdfDocument;
use crate::theme;

use super::navigation::{PaneOrigin, TabReturn};
use super::notes::SuspendedDraft;
use super::{Destination, Focus, LoadMode, Notes, ReaderOrigin, Workspace, reader::Reader};

#[derive(Default)]
pub(super) struct Tabs {
    order: Vec<Tab>,
    pub(super) return_to: Option<Box<TabReturn>>,
    parked: HashMap<PaperId, Parked>,
    // The active reader may be editing a draft suspended in another tab.
    draft_owner: Option<SuspendedDraft>,
    menu: Option<Menu>,
    former_menu_bounds: Cell<Option<Rect>>,
    press: Cell<Option<TabPress>>,
    hovered: Cell<Option<usize>>,
}

#[derive(Clone, Copy)]
struct TabPress {
    index: usize,
    start: Position,
    screen: Rect,
    drag: Option<Position>,
}

struct Tab {
    save_id: Option<uuid::Uuid>,
    id: PaperId,
    title: String,
    pinned: bool,
}

// Only the visible reader owns the renderer and its raster cache.
pub(super) struct Parked {
    reader: Reader,
    viewport: Option<PdfViewport>,
    saved_position: ReadingPosition,
    resume: ReadingPosition,
    pub(super) notes: Notes,
    // The citing tab can close while this reader is parked.
    draft_owner: Option<SuspendedDraft>,
    citations: super::reader_citations::Panel,
    reset_input_mode: bool,
    origin: Option<ReaderOrigin>,
    return_to: Option<Box<TabReturn>>,
    destination: Destination,
    focus: Focus,
    zoom: Option<Focus>,
}

impl Parked {
    fn suspended_draft(&self, id: &PaperId) -> Option<&SuspendedDraft> {
        self.draft_owner
            .as_ref()
            .filter(|draft| draft.matches(id))
            .or_else(|| self.return_to.as_ref()?.note.as_ref()?.draft_for(id))
            .or_else(|| self.origin.as_ref()?.suspended_draft(id))
    }
}

impl ReaderOrigin {
    // A second visit to this edition can hide a different note deeper in the stack.
    fn suspended_draft(&self, id: &PaperId) -> Option<&SuspendedDraft> {
        let original = match self {
            ReaderOrigin::Note(origin) => {
                if let Some(note) = &origin.detached
                    && let Some(draft) = note.draft_for(id)
                {
                    return Some(draft);
                }
                &origin.original
            }
            ReaderOrigin::ProjectNotebook(origin) => &origin.original,
            _ => return None,
        };

        original.as_ref()?.suspended_draft(id)
    }
}

impl Tabs {
    pub(super) fn open_readers(&self) -> impl Iterator<Item = &Reader> {
        self.order.iter().filter_map(|tab| {
            let reader = &self.parked.get(&tab.id)?.reader;
            reader.document()?;
            Some(reader)
        })
    }

    pub(super) fn borrow_suspended_note(
        &self,
        id: &PaperId,
        notes: &mut Notes,
        incoming: Option<SuspendedDraft>,
    ) -> Option<SuspendedDraft> {
        let draft = incoming.or_else(|| {
            self.parked
                .values()
                .find_map(|tab| tab.suspended_draft(id))
                .cloned()
        })?;

        draft.swap(notes);
        Some(draft)
    }

    pub(super) fn return_note(&mut self, notes: &mut Notes) -> Option<SuspendedDraft> {
        let draft = self.draft_owner.take()?;
        draft.swap(notes);
        Some(draft)
    }

    pub(super) fn cancel_press(&self) -> bool {
        self.press.take().is_some()
    }

    fn toggle_pin(&mut self, index: usize) {
        let mut tab = self.order.remove(index);
        tab.pinned = !tab.pinned;

        // Append a new pin or put a released tab first among ordinary tabs.
        let boundary = self.order.partition_point(|tab| tab.pinned);
        self.order.insert(boundary, tab);
        self.hovered.set(None);
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || to >= self.order.len() {
            return;
        }
        if self.order[from].pinned != self.order[to].pinned {
            return;
        }

        // Only the strip is positional. Reader and editor state stay keyed by edition.
        let tab = self.order.remove(from);
        self.order.insert(to, tab);
        self.hovered.set(None);
    }

    pub(super) fn menu_open(&self) -> bool {
        self.menu.as_ref().is_some_and(|menu| !menu.invalidated())
    }

    pub(super) fn former_menu_click(&self, mouse: MouseEvent, screen: Rect) -> bool {
        let point = Position::new(mouse.column, mouse.row);
        mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && screen.contains(point)
            && self
                .former_menu_bounds
                .get()
                .is_some_and(|bounds| bounds.contains(point))
    }

    pub(super) fn consume_former_menu_click(&self, mouse: MouseEvent, screen: Rect) -> bool {
        let consume = self.former_menu_click(mouse, screen);
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            self.former_menu_bounds.set(None);
        }

        consume
    }

    pub(super) fn restore_original(&mut self, original: Parked) {
        self.parked
            .insert(original.reader.paper.id.clone(), original);
    }

    pub(super) fn contains_parked(&self, id: &PaperId) -> bool {
        self.parked.contains_key(id)
    }

    pub(super) fn parked_origin(&self, id: &PaperId) -> Option<&ReaderOrigin> {
        self.parked.get(id)?.origin.as_ref()
    }

    pub(super) fn input_mode_changed(&mut self) {
        // Finishing a counted Vim insert can change the note. Defer that edit
        // until the active reader can autosave it or report a conflict.
        for tab in self.parked.values_mut() {
            tab.reset_input_mode = true;
        }
    }

    pub(super) fn invalidate_note(&mut self, id: &PaperId) {
        if let Some(tab) = self.parked.get_mut(id) {
            tab.notes.detach();
        }
    }
}

impl Workspace {
    pub(super) fn reset_reader_sidebars(&mut self, visible: bool) {
        for tab in self.tabs.parked.values_mut() {
            tab.reader.sidebar_override = None;
        }

        if let Some(reader) = &mut self.reader {
            reader.sidebar_override = None;
            if !visible {
                self.leave_reader_sidebar();
            }
        }
    }

    // Call only after the normal note flush gate. Browse and notebook return addresses
    // refer to an edition, so closing it cannot resurrect a second copy of its editor.
    pub(super) fn park_reader(&mut self) -> Option<PaperId> {
        self.park_reader_with_panes(self.pane_origin())
    }

    // Browse temporarily owns focus, so it passes the panes it covered.
    pub(super) fn park_reader_with_panes(&mut self, panes: PaneOrigin) -> Option<PaperId> {
        self.dismiss_tab_menu();
        let mut reader = self.reader.take()?;
        self.cancel_reader_citations();
        reader.leave_pages();
        reader.sidebar_slide = None;
        let id = reader.paper.id.clone();

        // Switching or closing a tab can bypass the normal citation return.
        let draft_owner = self.tabs.return_note(&mut self.notes);
        let notes = self.notes.suspend();
        self.notes.visible = notes.visible;

        if reader.document().is_some() {
            reader.original_page = self.graphics.get_mut().prefers_original();
        }

        let resume = self
            .graphics
            .get_mut()
            .displayed_resume_position()
            .unwrap_or(reader.position);

        if reader.document().is_some()
            && let Some(visit) = &mut reader.activity_visit
        {
            self.activity.recorder.checkpoint(*visit, resume);
            visit.position = resume;
        }

        let tab = Parked {
            resume,
            reader,
            viewport: self.graphics.get_mut().take_viewport(),
            saved_position: self.dashboard.position(&id),
            notes,
            draft_owner,
            citations: std::mem::take(&mut self.citations),
            reset_input_mode: false,
            origin: self.reader_origin.take(),
            return_to: self.tabs.return_to.take(),
            destination: panes.destination,
            focus: match panes.focus {
                Focus::Navigation => panes.last_work_pane,
                focus => focus,
            },
            zoom: panes.zoom,
        };

        self.tabs.parked.insert(id.clone(), tab);
        self.zoom = None;
        self.page_visit = None;
        self.graphics.get_mut().clear();
        self.assistant.activate_tab(None);
        Some(id)
    }

    pub(super) fn resume_tab(&mut self, id: &PaperId) -> bool {
        let Some(tab) = self.tabs.parked.remove(id) else {
            return false;
        };

        let incoming = tab.suspended_draft(id).cloned();

        if tab.reader.is_loading()
            && let Some(loads) = &mut self.pdf_loads
        {
            let mode = if tab.reader.restoring || tab.reader.activity_visit.is_some() {
                LoadMode::Restore
            } else {
                LoadMode::Open
            };
            loads.request(&tab.reader.paper, mode);
        }

        if let Some(viewport) = tab.viewport {
            self.graphics.get_mut().restore_viewport(viewport);
        } else if tab.reader.original_page
            && let Some(document) = tab.reader.document()
        {
            // An expanded side pane can hide the document before its first layout.
            self.graphics.get_mut().resume_original(document);
        }

        self.graphics
            .get_mut()
            .open_highlights(self.library_directory.as_deref(), id);
        self.reader = Some(tab.reader);
        self.reader_origin = tab.origin;
        self.tabs.return_to = tab.return_to;
        self.notes = tab.notes;
        self.citations = tab.citations;
        self.tabs.draft_owner = self
            .tabs
            .borrow_suspended_note(id, &mut self.notes, incoming);
        if tab.reset_input_mode {
            self.notes.reset_input_mode();
        }

        self.attach_notes();
        self.page_visit = None;
        self.assistant
            .activate_tab(self.active_document().map(|_| id));
        true
    }

    pub(super) fn reopen_tab(&mut self, reader: &Reader, mut origin: ReaderOrigin) -> bool {
        let id = &reader.paper.id;
        if !self.tabs.order.iter().any(|tab| &tab.id == id) {
            self.tabs.order.push(Tab {
                save_id: self
                    .dashboard
                    .saved()
                    .record(id)
                    .map(|record| record.save_id),
                id: id.clone(),
                pinned: false,
                title: crate::math::render_prose(&reader.paper.title).into_owned(),
            });
        }

        // A citation has an explicit destination. A refresh in Saved can also
        // bring in a newer position written by another session.
        let reuse = self.tabs.parked.get(id).is_some_and(|tab| {
            reader.tracks_reading_position()
                && tab.reader.tracks_reading_position()
                && !tab.reader.failed()
                && !matches!(origin, ReaderOrigin::AllNotes | ReaderOrigin::Note(_))
                && tab.saved_position == self.dashboard.position(id)
                && !tab.reader.document().is_some_and(PdfDocument::was_replaced)
        });

        if reuse {
            self.resume_tab(id);
            self.tabs.return_to = None;
            self.load_reader_chat(true);
            self.focus_pane(Focus::Content);
        } else {
            self.prepare_citation_visit(id, &mut origin);
        }

        self.reader_origin = Some(origin);
        reuse
    }

    fn prepare_citation_visit(&mut self, id: &PaperId, origin: &mut ReaderOrigin) {
        // Look up the draft before removing the previous visit. Its origin
        // can be the only place holding the editor for this very edition.
        let incoming = origin.suspended_draft(id).cloned();
        self.tabs.draft_owner = self
            .tabs
            .borrow_suspended_note(id, &mut self.notes, incoming);

        let mut previous = self.tabs.parked.remove(id);
        let original = match origin {
            ReaderOrigin::ProjectNotebook(source) => &mut source.original,
            ReaderOrigin::Note(source) => {
                if source.detached.is_none()
                    && self.tabs.draft_owner.is_none()
                    && let Some(tab) = &mut previous
                {
                    tab.notes.swap_draft(&mut self.notes);
                }
                &mut source.original
            }
            _ => return,
        };

        // The visit owns the only live editor for this edition.
        if let Some(tab) = &mut previous {
            tab.notes.detach();
        }
        *original = previous;
    }

    fn active_tab(&self) -> Option<usize> {
        if self.browse.is_some() {
            return None;
        }

        self.loaded_tab()
    }

    fn loaded_tab(&self) -> Option<usize> {
        let reader = self.reader.as_ref()?;
        self.tabs
            .order
            .iter()
            .position(|tab| tab.id == reader.paper.id)
    }

    pub(super) fn activate_edition(&mut self, id: &PaperId) -> bool {
        let Some(index) = self.tabs.order.iter().position(|tab| &tab.id == id) else {
            return false;
        };
        if self.reader.is_none() {
            // Returning from a citation note must keep the reader's own Back route.
            self.resume_parked_reader(id);
        } else {
            self.switch_tab(index);
        }
        true
    }

    fn switch_tab(&mut self, index: usize) {
        let Some(id) = self.tabs.order.get(index).map(|tab| tab.id.clone()) else {
            return;
        };
        let covered = self.browse.is_some() && self.loaded_tab() == Some(index);
        if !covered && !self.tabs.contains_parked(&id) {
            return;
        }

        let note = if self.notes_screen() && self.all_notes.editing() {
            let Some(note) = self.all_notes.suspend_note() else {
                return;
            };
            Some(note)
        } else {
            None
        };
        if !self.flush_notes_before_leaving() {
            if let Some(note) = note {
                self.all_notes.resume_note(note);
            }
            return;
        }

        let return_to = if self.reader.is_none() || self.browse.is_some() {
            Some(self.capture_tab_return(note))
        } else {
            let origin = self.tabs.return_to.take();
            self.park_reader();
            origin
        };

        if let Some(tab) = self.tabs.parked.get_mut(&id) {
            tab.return_to = return_to;
        }
        self.resume_parked_reader(&id);
    }

    fn resume_parked_reader(&mut self, id: &PaperId) {
        let Some(tab) = self.tabs.parked.get(id) else {
            return;
        };

        self.destination = tab.destination;
        self.zoom = tab.zoom;
        let focus = tab.focus;

        self.resume_tab(id);
        self.focus.set(focus);
        self.last_work_pane = focus;
        self.reconcile_reader_sidebar();
        self.load_reader_chat(false);
    }

    pub(super) fn tab_command(&mut self, command: char) {
        let count = self.tabs.order.len();
        if count == 0 {
            return;
        }

        let active = self.active_tab();
        match command {
            '{' | '}' => {
                let Some(index) = active else {
                    return;
                };

                let target = if command == '{' {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                self.tabs.move_tab(index, target);
            }
            'P' => {
                if let Some(index) = active {
                    self.tabs.toggle_pin(index);
                }
            }
            'w' => {
                if let Some(index) = active {
                    self.close_tab(index);
                }
            }
            ']' => self.switch_tab(active.map_or(0, |index| (index + 1) % count)),
            '[' => self.switch_tab(active.unwrap_or(0).checked_sub(1).unwrap_or(count - 1)),
            _ => {}
        }
    }

    fn close_tab_group(&mut self, keep_pinned: bool) {
        let active = self.active_tab();
        let keep = if keep_pinned {
            self.tabs.order.partition_point(|tab| tab.pinned)
        } else {
            0
        };

        if active.is_none() {
            if self.loaded_tab().is_some_and(|index| index >= keep) && !self.close_covered_reader()
            {
                return;
            }
        } else if keep == 0 {
            if !self.flush_notes_before_leaving() {
                return;
            }

            // Browse can restore a parked reader on return. None should survive here.
            self.tabs.parked.clear();
            self.leave_reader(false);
        } else if active.is_some_and(|index| index >= keep) {
            // The nearest surviving pin owns the next reader. Switching can fail to save.
            self.switch_tab(keep - 1);
            if self.active_tab() != Some(keep - 1) {
                return;
            }
        }

        self.tabs.hovered.set(None);
        for tab in self.tabs.order.drain(keep..) {
            self.tabs.parked.remove(&tab.id);
            self.assistant.cancel_tab(&tab.id);
        }
    }

    fn close_tab(&mut self, index: usize) {
        if self.tabs.order[index].pinned {
            return;
        }

        let id = self.tabs.order[index].id.clone();
        if self.browse.is_some() && self.loaded_tab() == Some(index) {
            if !self.close_covered_reader() {
                return;
            }
        } else if self.active_tab() == Some(index) {
            if self.tabs.order.len() == 1 {
                if !self.flush_notes_before_leaving() {
                    return;
                }
                self.leave_reader(false);
            } else {
                let next = if index + 1 < self.tabs.order.len() {
                    index + 1
                } else {
                    index - 1
                };
                self.switch_tab(next);
                if self.active_tab() == Some(index) {
                    return;
                }
            }
        }

        self.tabs.hovered.set(None);
        self.tabs.order.remove(index);
        self.tabs.parked.remove(&id);
        self.assistant.cancel_tab(&id);
    }
}

struct Menu {
    id: PaperId,
    pinned: bool,
    selected: usize,
    placement: Cell<MenuPlacement>,
    anchor: Position,
}

#[derive(Clone, Copy)]
enum MenuPlacement {
    Unpainted,
    Painted(Rect),
    Invalidated,
}

const MIN_TAB_WIDTH: u16 = 12;
const MAX_TAB_WIDTH: u16 = 24;
const NEW_TAB_WIDTH: u16 = 3;
const OPEN_PAPER: &str = " + Browse papers ";
const NEW_TAB_GAP: u16 = 1;
const PIN: &str = "📌";
const CLOSE_OFFSET: u16 = 2;
const TAB_PADDING: u16 = 4; // One leading cell and space for the close button.

// One title cell, its close control and the new-paper button.
const MIN_STRIP_WIDTH: u16 = TAB_PADDING + 1 + NEW_TAB_GAP + NEW_TAB_WIDTH;

fn tab_label(order: &[Tab], index: usize, overflow: bool) -> String {
    let title = &order[index].title;
    let duplicate = order
        .iter()
        .enumerate()
        .any(|(other, tab)| index != other && &tab.title == title);

    if overflow || duplicate {
        format!("{}  {title}", index + 1)
    } else {
        title.clone()
    }
}

struct TabStrip {
    tabs: Vec<(usize, Rect, String)>,
    new_tab: Rect,
}

fn tab_strip(area: Rect, order: &[Tab], active: usize) -> TabStrip {
    if order.is_empty() {
        return TabStrip {
            tabs: Vec::new(),
            new_tab: Rect {
                width: area.width.min(OPEN_PAPER.len() as u16),
                ..area
            },
        };
    }

    // Keep room for at least one title cell beside the button.
    let show_button = area.width >= MIN_STRIP_WIDTH;
    let available = if show_button {
        area.width - NEW_TAB_GAP - NEW_TAB_WIDTH
    } else {
        area.width
    };

    let capacity = usize::from((area.width / MIN_TAB_WIDTH).max(1));
    let count = capacity.min(order.len());
    let first = active.saturating_sub(count / 2).min(order.len() - count);
    let gap = u16::from(count > 1);

    // Preserve the active title and the overflow window. Narrow neighboring tabs first.
    let active_limit = (area.width / count.max(1) as u16 - gap)
        .min(MAX_TAB_WIDTH)
        .min(available);
    let neighbors = count.saturating_sub(1) as u16;
    let neighbor_limit = (available - active_limit) / neighbors.max(1) - gap;

    let mut x = area.x;

    let mut tabs = Vec::with_capacity(count);
    for index in first..first + count {
        let limit = if index == active {
            active_limit
        } else {
            neighbor_limit.min(MAX_TAB_WIDTH)
        };

        let label = tab_label(order, index, count < order.len());
        let title_width = Span::raw(label.as_str()).width().min(usize::from(limit));
        let width = (title_width as u16 + TAB_PADDING)
            .max(MIN_TAB_WIDTH)
            .min(limit);
        let rect = Rect::new(x, area.y, width, area.height);
        x = rect.right().saturating_add(gap);

        tabs.push((index, rect, label));
    }

    let new_tab = if show_button && let Some((_, last, _)) = tabs.last() {
        Rect::new(
            last.right() + NEW_TAB_GAP,
            area.y,
            NEW_TAB_WIDTH,
            area.height,
        )
    } else {
        Rect::default()
    };

    TabStrip { tabs, new_tab }
}

// Resolve the gap against the same visible rectangles used for drawing.
// The gap index is measured before removing the dragged tab.
fn insertion_gap(
    area: Rect,
    order: &[Tab],
    strip: &TabStrip,
    point: Position,
    from: usize,
) -> Option<(usize, u16)> {
    if !area.contains(point) {
        return None;
    }

    // Only show drop positions within the dragged tab's group.
    let mut trailing = None;
    for &(index, rect, _) in &strip.tabs {
        if order[index].pinned != order[from].pinned {
            continue;
        }

        if point.x < rect.x + rect.width / 2 {
            return Some((index, rect.x.saturating_sub(1).max(area.x)));
        }
        trailing = Some((index + 1, rect.right().min(area.right() - 1)));
    }

    trailing
}

impl Workspace {
    // Reserve the toggle before deciding which titles fit. Drawing, dragging,
    // menu anchors and clicks must all use the same overflow window.
    fn tab_areas(&self, mut area: Rect) -> (Rect, Rect) {
        if self.browse.is_some() || self.active_document().is_none() {
            return (area, Rect::default());
        }

        let reserved = MIN_TAB_WIDTH + NEW_TAB_GAP + NEW_TAB_WIDTH + NEW_TAB_GAP;
        let width = if area.width >= reserved + super::paper_side::TOGGLE_WIDTH {
            super::paper_side::TOGGLE_WIDTH
        } else if area.width
            >= MIN_STRIP_WIDTH + NEW_TAB_GAP + super::paper_side::SHORT_TOGGLE_WIDTH
        {
            super::paper_side::SHORT_TOGGLE_WIDTH
        } else {
            return (area, Rect::default());
        };

        let toggle = Rect::new(area.right() - width, area.y, width, 1);
        area.width -= width + NEW_TAB_GAP;
        (area, toggle)
    }

    pub(super) fn draw_tabs(&self, frame: &mut Frame, layout: &super::view::WorkspaceLayout) {
        let (area, toggle) = self.tab_areas(layout.tabs);
        self.tabs.hovered.set(None);
        let selected = self.active_tab();
        let active = selected.unwrap_or_default();
        if area.is_empty() {
            return;
        }

        let order = &self.tabs.order;
        let drag = self.tabs.press.get().filter(|press| press.drag.is_some());

        let strip = tab_strip(area, order, active);
        self.draw_sidebar_toggle(frame, toggle, !layout.chat.is_empty());

        for &(index, rect, ref label) in &strip.tabs {
            let (fill, title) = if Some(index) == selected {
                (theme::ACCENT, Style::new().fg(theme::CANVAS).bold())
            } else {
                (theme::SELECTION, Style::new().fg(theme::TEXT))
            };

            let title = if drag.is_some_and(|press| press.index == index) {
                title.underlined()
            } else {
                title
            };

            let available = rect.width.saturating_sub(TAB_PADDING);
            let text = super::text::truncate(label, usize::from(available));
            frame.render_widget(Clear, rect);
            frame.render_widget(
                Paragraph::new(format!(" {text}")).style(title.bg(fill)),
                rect,
            );

            if order[index].pinned {
                // The two-cell pin occupies the close button and its trailing space.
                if rect.width >= TAB_PADDING {
                    frame.buffer_mut().set_string(
                        rect.right() - CLOSE_OFFSET,
                        rect.y,
                        PIN,
                        Style::new().fg(theme::ERROR).bg(fill),
                    );
                }
            } else if drag.is_none()
                && rect.width >= TAB_PADDING
                && !self.overlay_open()
                && self.hover.borrow().register(rect, frame.area()).is_some()
            {
                self.tabs.hovered.set(Some(index));
                frame.buffer_mut()[(rect.right() - CLOSE_OFFSET, rect.y)].set_symbol("×");
            }
        }

        if !strip.new_tab.is_empty() {
            let style = Style::new()
                .fg(theme::ACCENT)
                .bg(theme::RAISED_BUTTON)
                .bold();
            let label = if order.is_empty() { OPEN_PAPER } else { " + " };
            frame.render_widget(Paragraph::new(label).style(style), strip.new_tab);
            if drag.is_none() && !self.overlay_open() {
                self.hover.borrow().paint(frame, strip.new_tab);
            }
        }

        // The pane border crosses the center of the first cell, even with no tabs.
        let edge = &mut frame.buffer_mut()[(area.x, area.y)];
        let fill = edge.bg;
        edge.set_symbol("▐").set_fg(fill).set_bg(theme::CANVAS);

        if let Some(press) = drag
            && let Some(point) = press.drag
            && let Some((_, x)) = insertion_gap(layout.tabs, order, &strip, point, press.index)
        {
            frame.buffer_mut()[(x, area.y)]
                .set_symbol("┃")
                .set_fg(theme::ACCENT)
                .set_bg(theme::CANVAS);
        }
    }

    fn continue_tab_press(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        let Some(mut press) = self.tabs.press.take() else {
            return false;
        };

        if screen != press.screen || self.overlay_open() {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.tabs.order.len() > 1 && (point != press.start || press.drag.is_some()) {
                    press.drag = Some(point);
                }
                self.tabs.press.set(Some(press));
            }
            MouseEventKind::Up(MouseButton::Left) => self.release_tab(press, point),
            _ => return false,
        }

        true
    }

    fn release_tab(&mut self, press: TabPress, point: Position) {
        // Delay selection until release so dragging an inactive tab never opens it.
        if press.drag.is_none() {
            if point == press.start {
                self.switch_tab(press.index);
            }
            return;
        }

        let active = self.active_tab().unwrap_or_default();
        let row = self.workspace_layout(press.screen).tabs;
        let (area, _) = self.tab_areas(row);
        let strip = tab_strip(area, &self.tabs.order, active);
        let Some((gap, _)) = insertion_gap(row, &self.tabs.order, &strip, point, press.index)
        else {
            return;
        };

        let target = if gap > press.index { gap - 1 } else { gap };
        self.tabs.move_tab(press.index, target);
    }

    pub(super) fn tab_mouse(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        if self.continue_tab_press(mouse, screen) {
            return true;
        }

        let point = Position::new(mouse.column, mouse.row);
        if !matches!(mouse.kind, MouseEventKind::Moved | MouseEventKind::Up(_)) {
            let menu = self.tabs.menu.take();
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(menu) = menu
            {
                if let Some(row) = menu.row_at(point) {
                    self.apply_tab_action(&menu, row);
                    return true;
                }
                if menu.bounds().is_some_and(|bounds| bounds.contains(point)) {
                    return true;
                }
            }
        }

        // Release a drag in the pane that started it, even above the border.
        if matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            return false;
        }

        // Keep reader wheel events off the full layout path.
        if mouse.row != super::view::workspace_area(screen).y || self.overlay_open() {
            return false;
        }
        let active = self.active_tab().unwrap_or_default();
        let (area, toggle) = self.tab_areas(self.workspace_layout(screen).tabs);
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) && toggle.contains(point) {
            self.toggle_reader_sidebar();
            return true;
        }
        if !area.contains(point) {
            return false;
        }

        match mouse.kind {
            MouseEventKind::ScrollUp => self.tab_command('['),
            MouseEventKind::ScrollDown => self.tab_command(']'),
            MouseEventKind::Down(button) => {
                let strip = tab_strip(area, &self.tabs.order, active);
                if button == MouseButton::Left && strip.new_tab.contains(point) {
                    self.show_discovery();
                    return true;
                }

                let hit = strip
                    .tabs
                    .into_iter()
                    .find(|(_, rect, _)| rect.contains(point));
                let Some((index, rect, _)) = hit else {
                    return true;
                };

                if button == MouseButton::Right {
                    self.open_tab_menu(index, point);
                } else if button == MouseButton::Left {
                    if self.tabs.hovered.get() == Some(index)
                        && point.x + CLOSE_OFFSET == rect.right()
                    {
                        self.close_tab(index);
                    } else {
                        self.tabs.press.set(Some(TabPress {
                            index,
                            start: point,
                            screen,
                            drag: None,
                        }));
                    }
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn open_active_tab_menu(&mut self, screen: Rect) {
        let Some(active) = self.active_tab() else {
            return;
        };

        let (area, _) = self.tab_areas(self.workspace_layout(screen).tabs);
        if area.is_empty() {
            return;
        }

        let target = tab_strip(area, &self.tabs.order, active)
            .tabs
            .into_iter()
            .find(|(index, _, _)| *index == active);
        if let Some((_, rect, _)) = target {
            self.open_tab_menu(active, rect.as_position());
        }
    }

    fn open_tab_menu(&mut self, index: usize, anchor: Position) {
        let tab = &self.tabs.order[index];
        self.tabs.former_menu_bounds.set(None);
        self.tabs.menu = Some(Menu {
            id: tab.id.clone(),
            pinned: tab.pinned,
            selected: 0,
            placement: Cell::new(MenuPlacement::Unpainted),
            anchor,
        });
    }

    pub(super) fn dismiss_tab_menu(&mut self) {
        self.tabs.cancel_press();
        self.tabs.former_menu_bounds.set(None);
        self.tabs.menu = None;
    }

    fn apply_tab_action(&mut self, menu: &Menu, row: usize) {
        let Some(index) = self.tabs.order.iter().position(|tab| tab.id == menu.id) else {
            return;
        };

        match menu.label().lines().nth(row) {
            Some("Pin" | "Unpin") => self.tabs.toggle_pin(index),
            Some("Close") => self.close_tab(index),
            Some("Close all") => self.close_tab_group(false),
            Some("Close all but pinned") => self.close_tab_group(true),
            _ => {}
        }
    }

    pub(super) fn hover_tab_menu(&mut self, point: Position) -> bool {
        let Some(menu) = &mut self.tabs.menu else {
            return false;
        };

        let Some(row) = menu.row_at(point) else {
            return false;
        };

        let changed = menu.selected != row;
        menu.selected = row;
        changed
    }

    pub(super) fn tab_key(&mut self, key: KeyCode) -> bool {
        if self.tabs.cancel_press() && key == KeyCode::Esc {
            return true;
        }

        let Some(mut menu) = self.tabs.menu.take() else {
            return key == KeyCode::Esc && self.tabs.former_menu_bounds.take().is_some();
        };

        if menu.invalidated() {
            match key {
                KeyCode::Up | KeyCode::Down => self.tabs.menu = Some(menu),
                KeyCode::Enter => {}
                KeyCode::Esc => self.tabs.former_menu_bounds.set(None),
                _ => return false,
            }

            return true;
        }

        match key {
            KeyCode::Enter => {
                if menu.bounds().is_none_or(|bounds| !bounds.is_empty()) {
                    self.apply_tab_action(&menu, menu.selected);
                }
            }
            KeyCode::Up | KeyCode::Down => {
                let count = menu.label().lines().count();
                menu.selected = if key == KeyCode::Up {
                    (menu.selected + count - 1) % count
                } else {
                    (menu.selected + 1) % count
                };
                self.tabs.menu = Some(menu);
            }
            KeyCode::Esc => {}
            _ => return false,
        }
        true
    }

    pub(super) fn draw_tab_menu(&self, frame: &mut Frame, tabs: Rect) {
        if let Some(menu) = self.tabs.menu.as_ref().filter(|menu| !menu.invalidated()) {
            let mut graphics = self.graphics.borrow_mut();
            let active = Some(menu.selected);
            let screen = frame.area();
            let below_tabs =
                super::view::below_header(screen, tabs.bottom().saturating_sub(screen.y));
            let mut bounds = graphics.picker_bounds(below_tabs, menu.anchor, menu.label(), active);
            if bounds.is_empty() {
                bounds = graphics.picker_bounds(screen, menu.anchor, menu.label(), active);
            }

            // A menu can start on the trailing cell of a wide glyph underneath it.
            if bounds.x > screen.left() {
                let previous = &frame.buffer_mut()[(bounds.x - 1, bounds.y)];
                if previous.symbol().cell_width() > 1 {
                    bounds.x -= 1;
                }
            }

            if let Some(previous) = menu.bounds()
                && !previous.is_empty()
                && previous != bounds
            {
                // Keep the old footprint to intercept a click meant for the vanished picker.
                self.tabs.former_menu_bounds.set(Some(previous));
                menu.placement.set(MenuPlacement::Invalidated);
                self.tabs.cancel_press();
                return;
            }

            menu.placement.set(MenuPlacement::Painted(bounds));
            graphics.draw_picker(frame, bounds, menu.label(), active);
        }
    }
}

impl Menu {
    fn bounds(&self) -> Option<Rect> {
        match self.placement.get() {
            MenuPlacement::Painted(bounds) => Some(bounds),
            MenuPlacement::Unpainted | MenuPlacement::Invalidated => None,
        }
    }

    fn invalidated(&self) -> bool {
        matches!(self.placement.get(), MenuPlacement::Invalidated)
    }

    fn label(&self) -> &'static str {
        if self.pinned {
            "Unpin\nClose all\nClose all but pinned"
        } else {
            "Pin\nClose\nClose all\nClose all but pinned"
        }
    }

    fn row_at(&self, point: Position) -> Option<usize> {
        let rows = action_picker::menu_rows(self.bounds()?, self.label());
        if !rows.contains(point) {
            return None;
        }

        Some(usize::from(point.y - rows.y))
    }
}
