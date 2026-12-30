use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::Line,
    widgets::Clear,
};
use ratatui_textarea::TextArea;

use super::annotations::Annotations;
use super::{Focus, Reader, Sections, Workspace, theme};
use crate::workspace::view::{draw_pane_border, pane_content};

const SLIDE: Duration = Duration::from_millis(160);

#[derive(Default)]
pub(in crate::workspace::reader) struct Drawer {
    pub(in crate::workspace::reader) open: bool,
    pub(in crate::workspace::reader) editing: bool,
    pub(super) sections: Sections,
    pub(super) annotations: Annotations,
    pub(super) showing_annotations: bool,
    overlays_document: bool,
    sections_tab: Rect,
    annotations_tab: Rect,
    parked: bool,
    query: TextArea<'static>,
    slide: Option<Instant>,
    area: Rect,
    extension: Rect,
    filter: Rect,
    clip: Rect,
}

impl Drawer {
    pub(super) fn pending(&self) -> bool {
        self.slide.is_some()
            || self.annotations.pending()
            || matches!(self.sections, Sections::Loading(_))
    }

    pub(super) fn poll(&mut self) -> bool {
        let changed = self.sections.poll() | self.annotations.poll();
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
            self.annotations.hide();
            self.slide = None;
        } else if !focused && self.parked {
            self.open = true;
            self.parked = false;
        }
    }

    pub(super) fn keep_pages_visible(&mut self) {
        self.parked = false;
    }

    fn select_annotations(&mut self, active: bool) {
        self.editing = false;
        self.showing_annotations = active;
        if !active {
            self.annotations.hide();
        }
        if let Sections::Ready(tree) = &mut self.sections {
            tree.scroll.cancel_drag();
        }
    }

    fn toggle(&mut self) {
        self.parked = false;
        self.open = !self.open;
        if !self.open {
            self.annotations.hide();
        }
        self.editing = false;
        let now = Instant::now();
        let elapsed = self.slide.map_or(SLIDE, |start| now.duration_since(start));
        self.slide = Some(now - SLIDE.saturating_sub(elapsed));
        if self.open && !self.showing_annotations {
            match &mut self.sections {
                Sections::Ready(tree) => tree.reveal_current(),
                Sections::Failed => self.sections = Sections::Idle,
                _ => {}
            }
        }
    }

    pub(super) fn layout(&mut self, pane: Rect, top: u16, page_top: u16, document_x: u16) {
        let progress = self.slide.map_or(1.0, |start| {
            (start.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).min(1.0)
        });
        let t = if self.open { progress } else { 1.0 - progress };
        self.layout_at(pane, top, page_top, document_x, t);
    }

    fn layout_at(&mut self, pane: Rect, top: u16, page_top: u16, document_x: u16, t: f32) {
        let eased = t * t * (3.0 - 2.0 * t);
        let reveal = |width: u16| (eased * f32::from(width)).round() as u16;
        let offset = reveal(pane.x);
        let left = pane.x - offset;
        self.extension = Rect::new(left, pane.y, offset, pane.height);

        // Only overlay the document when navigation is hidden or too narrow.
        // The underlying PDF always uses its original viewport.
        let inner = pane_content(pane);
        let right = if pane.x >= 12 {
            document_x
        } else {
            document_x.max(30).min(inner.right())
        };
        self.overlays_document = right > document_x;

        let mut start = page_top;
        self.filter = if pane.x >= 12 {
            Rect::new(1, top.saturating_sub(1), pane.x, 1)
        } else {
            start = start.max(top.saturating_add(1));
            Rect::new(1, top, right.saturating_sub(1), 1)
        };
        self.area = Rect::new(
            1,
            start,
            right.saturating_sub(1),
            inner.bottom().saturating_sub(start),
        );
        let x = left + 1;
        let width = if pane.x == 0 {
            reveal(self.area.width)
        } else {
            right.saturating_sub(x)
        };
        self.clip = Rect::new(x, start, width, self.area.height);
        if t == 0.0 {
            self.clip = Rect::ZERO;
        }
    }

    pub(in crate::workspace::reader) fn extend_header(
        &self,
        frame: &mut Frame,
        heading: &mut Rect,
        focused: bool,
    ) {
        if self.extension.is_empty() {
            return;
        }
        let mut expanded = self.extension;
        expanded.width = heading.right() + 1 - expanded.x;
        let cleared = Rect {
            width: self.extension.width + 1,
            ..self.extension
        };
        frame.render_widget(Clear, cleared);
        frame.buffer_mut().set_style(cleared, theme::text());
        draw_pane_border(frame, expanded, focused);
        heading.x -= self.extension.width;
        heading.width += self.extension.width;
    }

    pub(in crate::workspace::reader) fn right(&self) -> u16 {
        if self.clip.is_empty() {
            0
        } else {
            self.clip.right()
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.open || !self.clip.is_empty()
    }

    pub(super) fn contains(&self, point: Position) -> bool {
        self.extension.contains(point)
            || self.clip.contains(point)
            || (!self.clip.is_empty()
                && self.filter.contains(point)
                && (self.clip.x..self.clip.right()).contains(&point.x))
    }

    fn close_button(&self) -> Rect {
        let width = self.filter.width.min(3);
        Rect::new(self.filter.right() - width, self.filter.y, width, 1)
    }

    pub(super) fn filter_key(&mut self, key: KeyEvent) -> bool {
        if self.showing_annotations {
            return false;
        }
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
                crate::workspace::text::edit_text(&mut self.query, key);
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
        if self.clip.is_empty() || self.area.intersection(frame.area()) != self.area {
            return;
        }

        // Lay out at the final width. Uncover columns without rewrapping rows.
        let area = self.area;
        let hidden = if self.clip.x > area.x {
            Rect {
                width: self.clip.x - area.x,
                ..area
            }
        } else {
            Rect {
                x: self.clip.right(),
                width: area.right() - self.clip.right(),
                ..area
            }
        };
        let picker = workspace.graphics.borrow().overlay_bounds();
        let saved: Vec<_> = hidden
            .positions()
            .chain(self.filter.positions().filter(|p| {
                !(self.clip.x..self.clip.right()).contains(&p.x) || picker.contains(*p)
            }))
            .chain(picker.intersection(self.clip).positions())
            .map(|p| (p, frame.buffer_mut()[p].clone()))
            .collect();
        frame.render_widget(Clear, area);
        frame
            .buffer_mut()
            .set_style(area, Style::new().bg(theme::CANVAS));
        self.draw_contents(frame, workspace, reader, focused);
        if self.open && !workspace.overlay_open() {
            self.paint_hover(frame, &workspace.hover.borrow(), picker);
        }
        for (point, cell) in saved {
            frame.buffer_mut()[point] = cell;
        }
    }

    fn paint_hover(&self, frame: &mut Frame, hover: &theme::Hover, picker: Rect) {
        // Keep covered cells and the unrevealed part of the slide out of the hover targets.
        hover.register(picker, frame.area());
        let filter_clip = Rect {
            y: self.filter.y,
            height: 1,
            ..self.clip
        };
        hover.paint(frame, self.close_button().intersection(filter_clip));

        let tabs = [self.sections_tab, self.annotations_tab];
        hover.paint_rows(frame, tabs.map(|tab| tab.intersection(self.clip)));

        if self.showing_annotations {
            let rows = self.annotations.hover_rows();
            hover.paint_rows(frame, rows.map(|row| row.intersection(self.clip)));
        } else if let Sections::Ready(tree) = &self.sections {
            tree.paint_hover(frame, hover, self.clip);
        }
    }

    fn draw_filter(&mut self, frame: &mut Frame, row: Rect, focused: bool) {
        let background = Style::new().bg(theme::INSET);
        frame.buffer_mut().set_style(row, background);
        frame.render_widget(Line::styled(" / ", Style::new().fg(theme::ACCENT)), row);
        let field = Rect::new(row.x + 3, row.y, row.width.saturating_sub(6), 1);
        if self.editing && focused {
            self.query.set_style(background.fg(theme::TEXT));
            self.query.set_cursor_line_style(background);
            self.query
                .set_cursor_style(Style::new().fg(theme::CANVAS).bg(theme::FOCUS));
            crate::workspace::text::draw_single_line(frame, field, &self.query);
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

    fn draw_tabs(&mut self, frame: &mut Frame, body: &mut Rect) {
        if body.height < 2 {
            return;
        }

        let (sections, annotations) = match body.width {
            23.. => (" Sections ", " Annotations "),
            16.. => (" Sec ", "Annotations"),
            _ => ("Sec ", "Marks"),
        };
        let width = body.width.min(sections.len() as u16);
        self.sections_tab = Rect::new(body.x, body.y, width, 1);
        self.annotations_tab = Rect::new(
            body.x + width,
            body.y,
            (body.width - width).min(annotations.len() as u16),
            1,
        );
        frame.render_widget(
            Line::styled(sections, theme::active_tab(!self.showing_annotations)),
            self.sections_tab,
        );
        frame.render_widget(
            Line::styled(annotations, theme::active_tab(self.showing_annotations)),
            self.annotations_tab,
        );
        body.y += 1;
        body.height -= 1;
    }

    fn draw_footer(&self, frame: &mut Frame, body: &mut Rect) {
        body.height -= 2;
        let rule = Rect::new(body.x + 1, body.bottom(), body.width.saturating_sub(1), 1);
        frame.render_widget(
            Line::styled("─".repeat(rule.width.into()), theme::DIVIDER),
            rule,
        );
        let footer = Rect {
            y: rule.y + 1,
            ..rule
        };
        let actions = [("←→", "Fold"), ("Enter", "Jump"), ("Esc", "Close")];
        let can_fold = !self.showing_annotations && self.query.lines()[0].is_empty();
        let first = if can_fold { 0 } else { 1 };
        for start in first..actions.len() {
            let line = theme::shortcuts(&actions[start..]);
            if line.width() <= usize::from(footer.width) || start == actions.len() - 1 {
                frame.render_widget(line, footer);
                break;
            }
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
        frame.render_widget(Clear, self.filter);
        if self.showing_annotations {
            let label = Rect {
                width: self.filter.width - close.width,
                ..self.filter
            };
            frame.render_widget(Line::styled(" Marked passages", theme::muted()), label);
        } else {
            self.draw_filter(frame, self.filter, focused);
        }
        let style = Style::new().fg(theme::ACCENT).bg(theme::BUTTON);
        frame.render_widget(Line::styled(" × ", style), close);

        let mut body = area;
        body.width = body.width.saturating_sub(2);
        self.sections_tab = Rect::ZERO;
        self.annotations_tab = Rect::ZERO;
        if body.is_empty() {
            return;
        }
        if body.height >= 7 {
            self.draw_footer(frame, &mut body);
        }
        for row in body.rows() {
            frame.buffer_mut()[(area.right() - 1, row.y)]
                .set_symbol("│")
                .set_fg(theme::DIVIDER);
        }
        self.draw_tabs(frame, &mut body);
        if body.height >= 3 {
            let heading = Rect { height: 1, ..body };
            let label = if self.showing_annotations {
                " EXCERPT"
            } else {
                " PAPER"
            };
            if body.width >= label.len() as u16 + 5 {
                frame.render_widget(Line::styled(label, theme::muted()), heading);
            }
            frame.render_widget(
                Line::styled("Page", theme::muted()).right_aligned(),
                heading,
            );
            body.y += 1;
            body.height -= 1;
        }

        if self.showing_annotations {
            self.annotations.draw(
                frame,
                body,
                &workspace.graphics.borrow(),
                reader.document().expect("open PDF"),
                focused,
                self.open,
            );
            return;
        }

        let anchor = workspace.graphics.borrow().displayed_anchor();
        let position = anchor
            .as_ref()
            .map_or(reader.position, |view| view.position);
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

impl Reader {
    pub(in crate::workspace::reader) fn uncover_highlight(&mut self) {
        let pages = self.pages.get_mut();
        if pages.drawer.open && pages.drawer.overlays_document {
            pages.cancel_drag();
            pages.drawer.toggle();
            pages.focused = false;
        }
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
        self.toggle_drawer(false);
    }

    pub(super) fn close_drawer(&mut self) {
        let reader = self.reader.as_ref().expect("open reader");
        let annotations = reader.pages.borrow().drawer.showing_annotations;
        self.toggle_drawer(annotations);
    }

    pub(super) fn toggle_drawer(&mut self, annotations: bool) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        reader.toolbar_focus.set(None);
        reader.cancel_search_field();
        reader.leave_pages();
        let pages = reader.pages.get_mut();
        pages.cancel_drag();
        let switch = pages.drawer.open && pages.drawer.showing_annotations != annotations;
        pages.drawer.select_annotations(annotations);
        if !switch {
            pages.drawer.toggle();
        }
        pages.focused = pages.drawer.open;
    }

    pub(super) fn drawer_mouse(&mut self, mouse: MouseEvent, point: Position) -> bool {
        let reader = self.reader.as_mut().expect("open PDF");
        let pages = reader.pages.get_mut();
        let drawer = &mut pages.drawer;
        if !drawer.contains(point)
            && !matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_))
        {
            return false;
        }
        if drawer.showing_annotations && drawer.annotations.scroll(mouse) {
            return true;
        }
        if !drawer.showing_annotations
            && let Sections::Ready(tree) = &mut drawer.sections
            && tree.scroll.mouse(mouse).is_some()
        {
            tree.scroll.keep_viewport();
            return true;
        }
        // Drags started outside the drawer belong to the originating pane.
        if matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            return false;
        }
        if super::is_wheel(mouse) {
            if !drawer.showing_annotations
                && let Sections::Ready(tree) = &mut drawer.sections
            {
                tree.scroll.wheel(mouse);
            }
            return true;
        }
        if drawer.open
            && drawer.showing_annotations
            && mouse.kind == MouseEventKind::Down(MouseButton::Right)
            && mouse.modifiers.is_empty()
        {
            if let Some(id) = drawer.annotations.click(point) {
                pages.focused = true;
                reader.toolbar_focus.set(None);
                self.focus_pane(Focus::Content);
                self.confirm_highlight_removal(id);
            }
            return true;
        }

        if mouse.kind != MouseEventKind::Down(MouseButton::Left) || !drawer.open {
            return true;
        }
        if drawer.close_button().contains(point) {
            self.close_drawer();
            return true;
        }
        pages.focused = true;
        reader.toolbar_focus.set(None);
        if drawer.annotations_tab.contains(point) || drawer.sections_tab.contains(point) {
            drawer.select_annotations(drawer.annotations_tab.contains(point));
            reader.cancel_search_field();
            self.focus_pane(Focus::Content);
            return true;
        }
        if drawer.showing_annotations {
            let target = drawer.annotations.click(point);
            reader.cancel_search_field();
            self.focus_pane(Focus::Content);
            if let Some(id) = target {
                self.jump_annotation(&id);
            }
            return true;
        }
        drawer.editing = drawer.filter.contains(point);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_eases_over_navigation_without_crossing_the_document() {
        let pane = Rect::new(32, 1, 80, 30);
        let mut drawer = Drawer::default();
        for (fraction, edge) in [
            (0.0, 32),
            (0.25, 27),
            (0.5, 16),
            (0.75, 5),
            (1.0, 0),
            (0.5, 16),
            (0.0, 32),
        ] {
            drawer.layout_at(pane, 5, 6, 48, fraction);
            assert_eq!(drawer.extension.x, edge);
            assert_eq!(drawer.filter.right(), 33);
            assert_eq!(drawer.right(), if fraction == 0.0 { 0 } else { 48 });
            assert!(!drawer.contains(Position::new(33, 4)));
            assert!(!drawer.contains(Position::new(48, 6)));
        }
    }
}
