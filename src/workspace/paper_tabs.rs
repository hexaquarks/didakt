use std::{cell::Cell, collections::HashMap};

use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Style, Stylize},
    text::Span,
    widgets::{Block, Clear, Paragraph},
};

use crate::library::ReadingPosition;
use crate::page_graphics::PdfViewport;
use crate::paper::PaperId;
use crate::theme;

use super::{Destination, Focus, LoadMode, Notes, ReaderOrigin, Workspace, reader::Reader};

#[derive(Default)]
pub(super) struct Tabs {
    order: Vec<Tab>,
    parked: HashMap<PaperId, Parked>,
    menu: Option<Menu>,
    hovered: Cell<Option<usize>>,
}

struct Tab {
    id: PaperId,
    title: String,
}

// Only the visible reader owns the renderer and its raster cache.
pub(super) struct Parked {
    reader: Reader,
    viewport: Option<PdfViewport>,
    saved_position: ReadingPosition,
    notes: Notes,
    origin: Option<ReaderOrigin>,
    destination: Destination,
    focus: Focus,
    zoom: Option<Focus>,
}

impl Tabs {
    pub(super) fn restore_original(&mut self, original: Parked) {
        self.parked
            .insert(original.reader.paper.id.clone(), original);
    }

    pub(super) fn contains_parked(&self, id: &PaperId) -> bool {
        self.parked.contains_key(id)
    }

    pub(super) fn invalidate_note(&mut self, id: &PaperId) {
        if let Some(tab) = self.parked.get_mut(id) {
            tab.notes.detach();
        }
    }
}

impl Workspace {
    // Call only after the normal note flush gate. Browse and notebook return addresses
    // refer to an edition, so closing it cannot resurrect a second copy of its editor.
    pub(super) fn park_reader(&mut self) -> Option<PaperId> {
        let reader = self.reader.take()?;
        let id = reader.paper.id.clone();
        let notes = self.notes.suspend();
        self.notes.visible = notes.visible;

        let tab = Parked {
            reader,
            viewport: self.graphics.get_mut().take_viewport(),
            saved_position: self.dashboard.position(&id),
            notes,
            origin: self.reader_origin.take(),
            destination: self.destination,
            focus: match self.focus.get() {
                Focus::Navigation => self.last_work_pane,
                focus => focus,
            },
            zoom: self.zoom,
        };

        self.tabs.parked.insert(id.clone(), tab);
        self.page_visit = None;
        self.graphics.get_mut().clear();
        self.assistant.activate_tab(None);
        Some(id)
    }

    pub(super) fn resume_tab(&mut self, id: &PaperId) -> bool {
        let Some(tab) = self.tabs.parked.remove(id) else {
            return false;
        };

        if tab.reader.is_loading()
            && let Some(loads) = &mut self.pdf_loads
        {
            loads.request(&tab.reader.paper, LoadMode::Open);
        }

        if let Some(viewport) = tab.viewport {
            self.graphics.get_mut().restore_viewport(viewport);
        }

        self.reader = Some(tab.reader);
        self.reader_origin = tab.origin;
        self.notes = tab.notes;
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
                id: id.clone(),
                title: crate::math::render_prose(&reader.paper.title).into_owned(),
            });
        }

        // A citation has an explicit destination. A refresh in Saved can also
        // bring in a newer position written by another session.
        let reuse = self.tabs.parked.get(id).is_some_and(|tab| {
            reader.tracks_reading_position()
                && tab.reader.tracks_reading_position()
                && !tab.reader.can_retry()
                && !matches!(origin, ReaderOrigin::AllNotes)
                && tab.saved_position == self.dashboard.position(id)
        });

        if reuse {
            self.resume_tab(id);
            self.load_reader_chat(true);
            self.focus_pane(Focus::Content);
        } else {
            let previous = self.tabs.parked.remove(id);
            // Following a notebook citation temporarily visits an exact page,
            // even when that edition is already open at a different position.
            if let ReaderOrigin::ProjectNotebook(source) = &mut origin {
                source.original = previous.filter(|tab| tab.reader.tracks_reading_position());
            }
        }

        self.reader_origin = Some(origin);
        reuse
    }

    fn active_tab(&self) -> Option<usize> {
        let reader = self.reader.as_ref()?;
        self.tabs
            .order
            .iter()
            .position(|tab| tab.id == reader.paper.id)
    }

    fn switch_tab(&mut self, index: usize) {
        let Some(id) = self.tabs.order.get(index).map(|tab| tab.id.clone()) else {
            return;
        };
        if !self.tabs.contains_parked(&id) || !self.flush_notes_before_leaving() {
            return;
        }

        self.park_reader();
        let tab = &self.tabs.parked[&id];
        self.destination = tab.destination;
        self.zoom = tab.zoom;
        let focus = tab.focus;

        self.resume_tab(&id);
        self.focus.set(focus);
        self.last_work_pane = focus;
        self.load_reader_chat(false);
    }

    pub(super) fn tab_command(&mut self, command: char) {
        let count = self.tabs.order.len();
        if count == 0 || self.browse.is_some() || self.notebook_screen() {
            return;
        }

        let active = self.active_tab();
        match command {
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

    fn close_tab(&mut self, index: usize) {
        let id = self.tabs.order[index].id.clone();
        if self.active_tab() == Some(index) {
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
    index: usize,
    anchor: Position,
}

const MIN_TAB_WIDTH: u16 = 12;
const MAX_TAB_WIDTH: u16 = 24;
const CLOSE_OFFSET: u16 = 2;
const TAB_PADDING: u16 = 4; // One leading cell and space for the close button.

fn tab_label(order: &[Tab], index: usize) -> String {
    let title = &order[index].title;
    let duplicate = order
        .iter()
        .enumerate()
        .any(|(other, tab)| index != other && &tab.title == title);

    if duplicate {
        format!("{}  {title}", index + 1)
    } else {
        title.clone()
    }
}

fn visible_tabs(
    area: Rect,
    order: &[Tab],
    active: usize,
) -> impl Iterator<Item = (usize, Rect, String)> + '_ {
    let capacity = usize::from((area.width / MIN_TAB_WIDTH).max(1));
    let count = capacity.min(order.len());
    let first = active.saturating_sub(count / 2).min(order.len() - count);
    let gap = u16::from(count > 1);
    let limit = (area.width / count.max(1) as u16 - gap).min(MAX_TAB_WIDTH);
    let mut x = area.x;

    (first..first + count).map(move |index| {
        let label = tab_label(order, index);
        let title_width = Span::raw(label.as_str()).width().min(usize::from(limit));
        let width = (title_width as u16 + TAB_PADDING)
            .max(MIN_TAB_WIDTH)
            .min(limit);
        let rect = Rect::new(x, area.y, width, area.height);
        x = rect.right().saturating_add(gap);

        (index, rect, label)
    })
}

impl Workspace {
    pub(super) fn draw_tabs(&self, frame: &mut Frame, area: Rect) {
        self.tabs.hovered.set(None);
        let Some(active) = self.active_tab() else {
            return;
        };
        if area.is_empty() {
            return;
        }

        let order = &self.tabs.order;
        for (index, rect, label) in visible_tabs(area, order, active) {
            let style = if index == active {
                Style::new().bg(theme::ACCENT).fg(theme::CANVAS).bold()
            } else {
                Style::new().bg(theme::SELECTION).fg(theme::TEXT)
            };

            let available = rect.width.saturating_sub(TAB_PADDING);
            let text = super::text::truncate(&label, usize::from(available));
            frame.render_widget(Paragraph::new(format!(" {text}")).style(style), rect);

            if rect.width >= TAB_PADDING
                && !self.overlay_open()
                && self.hover.borrow().register(rect, frame.area()).is_some()
            {
                self.tabs.hovered.set(Some(index));
                frame.buffer_mut()[(rect.right() - CLOSE_OFFSET, rect.y)].set_symbol("×");
            }
        }
    }

    pub(super) fn tab_mouse(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        let point = Position::new(mouse.column, mouse.row);
        if let Some(menu) = &self.tabs.menu {
            if let MouseEventKind::Down(button) = mouse.kind {
                let close = button == MouseButton::Left && menu.action(screen).contains(point);
                self.tab_menu_key(if close { KeyCode::Enter } else { KeyCode::Esc });
            }
            return true;
        }

        // Release a drag in the pane that started it, even above the border.
        if matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            return false;
        }

        if mouse.row != screen.y || self.browse.is_some() || self.overlay_open() {
            return false;
        }
        let Some(active) = self.active_tab() else {
            return false;
        };
        let area = self.workspace_layout(screen).tabs;
        if !area.contains(point) {
            return false;
        }

        match mouse.kind {
            MouseEventKind::ScrollLeft | MouseEventKind::ScrollUp => self.tab_command('['),
            MouseEventKind::ScrollRight | MouseEventKind::ScrollDown => self.tab_command(']'),
            MouseEventKind::Down(button) => {
                let hit = visible_tabs(area, &self.tabs.order, active)
                    .find(|(_, rect, _)| rect.contains(point));
                let Some((index, rect, _)) = hit else {
                    return true;
                };

                if button == MouseButton::Right {
                    self.tabs.menu = Some(Menu {
                        index,
                        anchor: point,
                    });
                } else if button == MouseButton::Left {
                    if self.tabs.hovered.get() == Some(index)
                        && point.x + CLOSE_OFFSET == rect.right()
                    {
                        self.close_tab(index);
                    } else {
                        self.switch_tab(index);
                    }
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn tab_menu_open(&self) -> bool {
        self.tabs.menu.is_some()
    }

    pub(super) fn tab_menu_key(&mut self, key: KeyCode) {
        if matches!(key, KeyCode::Enter | KeyCode::Esc)
            && let Some(menu) = self.tabs.menu.take()
            && key == KeyCode::Enter
        {
            self.close_tab(menu.index);
        }
    }

    pub(super) fn draw_tab_menu(&self, frame: &mut Frame) {
        let Some(menu) = &self.tabs.menu else {
            return;
        };
        let screen = frame.area();
        let bounds = menu.bounds(screen);
        frame.render_widget(Clear, bounds);
        frame.render_widget(
            Block::bordered()
                .bg(theme::DIALOG_BACKGROUND)
                .fg(theme::DIVIDER),
            bounds,
        );
        frame.render_widget(
            Paragraph::new("  Close")
                .bg(theme::ACCENT)
                .fg(theme::CANVAS),
            menu.action(screen),
        );
    }
}

impl Menu {
    fn bounds(&self, screen: Rect) -> Rect {
        let width = 11.min(screen.width);
        let height = 3.min(screen.height);
        let x = self.anchor.x.min(screen.right() - width);
        let y = (self.anchor.y + 1).min(screen.bottom() - height);
        Rect::new(x, y, width, height)
    }

    fn action(&self, screen: Rect) -> Rect {
        Block::bordered().inner(self.bounds(screen))
    }
}
