use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::Clear,
};
use ratatui_textarea::TextArea;

use super::{Focus, Reader, Sections, Workspace, theme};
use crate::workspace::text::truncate;

const SLIDE: Duration = Duration::from_millis(160);

#[derive(Default)]
pub(in crate::workspace::reader) struct Drawer {
    pub(in crate::workspace::reader) open: bool,
    pub(in crate::workspace::reader) editing: bool,
    pub(super) sections: Sections,
    parked: bool,
    query: TextArea<'static>,
    slide: Option<Instant>,
    area: Rect,
    width: u16,
}

impl Drawer {
    pub(super) fn pending(&self) -> bool {
        self.slide.is_some() || matches!(self.sections, Sections::Loading(_))
    }

    pub(super) fn poll(&mut self) -> bool {
        let changed = self.sections.poll();
        if self.slide.is_some_and(|start| start.elapsed() >= SLIDE) {
            self.slide = None;
            return true;
        }
        changed || self.slide.is_some()
    }

    // Reveal the sidebar while its keyboard selection is active. Retain the
    // filter and expanded rows so returning to the reader restores the drawer.
    pub(super) fn set_tree_focus(&mut self, focused: bool) {
        if focused && self.open {
            self.open = false;
            self.parked = true;
            self.slide = None;
        } else if !focused && self.parked {
            self.open = true;
            self.parked = false;
        }
    }

    pub(super) fn keep_pages_visible(&mut self) {
        self.parked = false;
    }

    fn toggle(&mut self) {
        self.parked = false;
        self.open = !self.open;
        self.editing = false;
        let now = Instant::now();
        let elapsed = self.slide.map_or(SLIDE, |start| now.duration_since(start));
        self.slide = Some(now - SLIDE.saturating_sub(elapsed));
        if self.open && matches!(self.sections, Sections::Failed) {
            self.sections = Sections::Idle;
        }
    }

    pub(super) fn layout(&mut self, pane: Rect, top: u16, document_x: u16) {
        let available = pane.right();
        let preferred = (available.saturating_mul(2) / 5).clamp(32, 52);
        let width = preferred.max(document_x).min(available);
        self.area = Rect::new(0, top, width, pane.bottom().saturating_sub(top));
        let progress = self.slide.map_or(1.0, |start| {
            (start.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).min(1.0)
        });
        let fraction = if self.open { progress } else { 1.0 - progress };
        self.width = (fraction * f32::from(width)).round() as u16;
    }

    pub(in crate::workspace::reader) fn right(&self) -> u16 {
        self.width
    }

    pub(super) fn visible(&self) -> bool {
        self.open || self.width > 0
    }

    pub(super) fn contains(&self, point: Position) -> bool {
        point.x < self.width && self.area.contains(point)
    }

    fn close_button(&self) -> Rect {
        let width = self.area.width.min(3);
        Rect::new(self.area.right() - width, self.area.y, width, 1)
    }

    pub(super) fn filter_key(&mut self, key: KeyEvent) -> bool {
        if !self.editing {
            if key == KeyEvent::from(KeyCode::Char('/')) {
                self.editing = true;
                return true;
            }
            return false;
        }

        match key.code {
            KeyCode::Esc => {
                self.query = TextArea::default();
                self.editing = false;
            }
            KeyCode::Char(ch)
                if !ch.is_control() && (key.modifiers - KeyModifiers::SHIFT).is_empty() =>
            {
                self.query.insert_char(ch);
            }
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Backspace
            | KeyCode::Delete => {
                self.query.input(key);
            }
            KeyCode::Up | KeyCode::Down | KeyCode::Enter | KeyCode::Tab | KeyCode::BackTab => {
                self.editing = false;
                if let Sections::Ready(tree) = &mut self.sections {
                    tree.filter(&self.query.lines()[0]);
                }
                return false;
            }
            _ => return key.modifiers.is_empty(),
        }
        true
    }

    fn draw(&mut self, frame: &mut Frame, workspace: &Workspace, reader: &Reader, focused: bool) {
        if self.width == 0
            || self.area.is_empty()
            || self.area.intersection(frame.area()) != self.area
        {
            return;
        }

        // Lay out at the final width throughout the slide so wrapped titles
        // move together. Restore the exposed cells of the underlying pane.
        let area = self.area;
        let shift = area.width - self.width;
        let exposed = Rect::new(self.width, area.y, shift, area.height);
        // PDF pickers remain interactive above the drawer on compact screens.
        let covered = Rect {
            width: self.width,
            ..area
        };
        let picker = workspace
            .graphics
            .borrow()
            .overlay_bounds()
            .intersection(covered);
        let saved: Vec<_> = exposed
            .positions()
            .chain(picker.positions())
            .map(|p| (p, frame.buffer_mut()[p].clone()))
            .collect();
        frame.render_widget(Clear, area);
        frame
            .buffer_mut()
            .set_style(area, Style::new().bg(theme::ELEVATED));
        self.draw_contents(frame, workspace, reader, focused);
        if shift > 0 {
            let buffer = frame.buffer_mut();
            for row in area.rows() {
                for x in 0..self.width {
                    buffer[(x, row.y)] = buffer[(x + shift, row.y)].clone();
                }
            }
        }
        for (point, cell) in saved {
            frame.buffer_mut()[point] = cell;
        }
    }

    fn draw_filter(&mut self, frame: &mut Frame, row: Rect, focused: bool) {
        let background = Style::new().bg(theme::HOVER_ROW);
        frame.buffer_mut().set_style(row, background);
        frame.render_widget(Line::styled(" / ", theme::text().fg(theme::ACCENT)), row);
        frame.render_widget(Line::styled("Page ", theme::muted()).right_aligned(), row);
        let field = Rect::new(3, row.y, row.width.saturating_sub(9), 1);
        if self.editing && focused {
            self.query.set_style(background.fg(theme::TEXT));
            self.query.set_cursor_line_style(background);
            self.query
                .set_cursor_style(Style::new().fg(theme::CANVAS).bg(theme::FOCUS));
            frame.render_widget(&self.query, field);
        } else {
            let query = &self.query.lines()[0];
            let label = if query.is_empty() {
                "Filter sections"
            } else {
                query
            };
            frame.render_widget(Line::styled(label, theme::muted()), field);
        }
    }

    fn draw_contents(
        &mut self,
        frame: &mut Frame,
        workspace: &Workspace,
        reader: &Reader,
        focused: bool,
    ) {
        let area = self.area;
        let close = self.close_button();
        let title = truncate(&reader.paper.title, usize::from(close.x.saturating_sub(12)));
        let heading = Line::from(vec![
            Span::raw(" Sections  ").fg(theme::ACCENT).bold(),
            Span::raw(title).fg(theme::METADATA),
        ]);
        frame.render_widget(heading, Rect::new(0, area.y, close.x, 1));
        let mut style = theme::text().fg(theme::ACCENT);
        if !workspace.overlay_open()
            && workspace
                .hover
                .borrow()
                .register(close, frame.area())
                .is_some()
        {
            style = style.bg(theme::HOVER_BUTTON);
        }
        frame.render_widget(Line::styled(" × ", style), close);

        let mut body = area;
        body.y += 1;
        body.height -= 1;
        if body.height >= 3 {
            self.draw_filter(frame, Rect { height: 1, ..body }, focused);
            body.y += 2;
            body.height -= 2;
        }
        if body.height >= 7 {
            body.height -= 1;
            let footer = Rect::new(0, body.bottom(), area.width, 1);
            frame
                .buffer_mut()
                .set_style(footer, Style::new().bg(theme::HOVER_ROW));
            let actions = Line::from(vec![
                " ↑↓ ".fg(theme::ACCENT),
                "Move  ".fg(theme::METADATA),
                "Enter ".fg(theme::ACCENT),
                "Jump  ".fg(theme::METADATA),
                "Esc ".fg(theme::ACCENT),
                "Close".fg(theme::METADATA),
            ]);
            frame.render_widget(actions.centered(), footer);
        }
        if body.is_empty() || body.width < 2 {
            return;
        }
        body.width = body.width.saturating_sub(1);
        let anchor = workspace.graphics.borrow().displayed_anchor();
        let position = anchor.map_or(reader.position, |view| view.position);
        let left = anchor.map_or(0.0, |view| view.left_fraction);
        self.sections.draw(
            frame,
            body,
            reader.document().expect("open PDF"),
            (position, left),
            focused,
            &self.query.lines()[0],
        );
    }
}

impl Workspace {
    pub(in crate::workspace) fn editing_sections(&self) -> bool {
        self.focus.get() == Focus::Content
            && self.browse.is_none()
            && !self.overlay_open()
            && self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.pages.borrow().drawer.editing)
    }

    pub(in crate::workspace) fn paste_sections(&mut self, text: &str) {
        let drawer = &mut self.reader.as_mut().unwrap().pages.get_mut().drawer;
        let line: String = text.chars().filter(|ch| !ch.is_control()).collect();
        drawer.query.insert_str(line);
    }

    pub(in crate::workspace) fn draw_sections(&self, frame: &mut Frame) {
        if let Some(reader) = &self.reader
            && reader.document().is_some()
        {
            let mut pages = reader.pages.borrow_mut();
            let focused =
                pages.focused && self.focus.get() == Focus::Content && !self.overlay_open();
            pages.drawer.draw(frame, self, reader, focused);
        }
    }

    pub(in crate::workspace) fn toggle_sections(&mut self) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        reader.toolbar_focus.set(None);
        reader.cancel_search_field();
        reader.leave_pages();
        let pages = reader.pages.get_mut();
        pages.cancel_drag();
        pages.drawer.toggle();
        pages.focused = pages.drawer.open;
    }

    pub(super) fn drawer_mouse(&mut self, mouse: MouseEvent, point: Position) -> bool {
        let reader = self.reader.as_mut().expect("open PDF");
        let pages = reader.pages.get_mut();
        let drawer = &mut pages.drawer;
        // The list is laid out at full width, including during the slide.
        let shift = drawer.area.width - drawer.width;
        if shift != 0 && !drawer.contains(point) {
            return false;
        }
        let point = Position::new(point.x + shift, point.y);
        let mouse = MouseEvent {
            column: point.x,
            ..mouse
        };
        if let Sections::Ready(tree) = &mut drawer.sections
            && tree.scroll.mouse(mouse).is_some()
        {
            tree.scroll.keep_viewport();
            return true;
        }
        // Drags started outside the drawer belong to the originating pane.
        if matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            return false;
        }
        if !drawer.area.contains(point) {
            return false;
        }
        if super::is_wheel(mouse) {
            if let Sections::Ready(tree) = &mut drawer.sections {
                tree.scroll.wheel(mouse);
            }
            return true;
        }
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) || !drawer.open {
            return true;
        }
        if drawer.close_button().contains(point) {
            self.toggle_sections();
            return true;
        }
        pages.focused = true;
        reader.toolbar_focus.set(None);
        drawer.editing = point.y == drawer.area.y + 1 && drawer.area.height >= 4;
        let target = match &mut drawer.sections {
            Sections::Ready(tree) => tree.click(point),
            _ => None,
        };
        reader.cancel_search_field();
        self.focus_pane(Focus::Content);
        if let Some(target) = target {
            self.jump_section(target);
        }
        true
    }
}
