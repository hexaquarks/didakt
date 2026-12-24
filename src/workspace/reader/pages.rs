use std::{num::NonZeroUsize, ops::Range};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Style,
    text::Line,
};

mod sections;
use sections::Sections;

use super::{Reader, history::Jump};
use crate::{
    page_graphics::PdfRevision,
    pdf::outline::Destination,
    scrollbar::{ListRows, ListScroll, is_wheel},
    theme,
    workspace::{Focus, Workspace},
};

const STRIP_WIDTH: u16 = 15;
const MIN_READER_WIDTH: u16 = 12;
const HEADER_ROWS: u16 = 2;
const CLOSE_BUTTON_WIDTH: u16 = 3;
const CARD_ROWS: u16 = 9;
const MIN_CARD_ROWS: u16 = 3;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum View {
    #[default]
    Grid,
    List,
}

#[derive(Default)]
pub(in crate::workspace) struct Pages {
    pub(in crate::workspace) focused: bool,
    view: View,
    pub(super) button: Option<View>,
    sections: Sections,
    area: Rect,
    toggle: Option<Position>,
    scroll: ListScroll,
    hits: Vec<(Rect, usize)>,
    last_page: Option<usize>,
}

impl Pages {
    pub(in crate::workspace) fn cancel_drag(&mut self) {
        self.scroll.cancel_drag();
        if let Sections::Ready(tree) = &mut self.sections {
            tree.scroll.cancel_drag();
        }
    }

    pub(in crate::workspace) fn contains(&self, point: Position) -> bool {
        self.area.contains(point) || self.toggle == Some(point)
    }

    pub(in crate::workspace) fn pending(&self) -> bool {
        matches!(self.sections, Sections::Loading(_))
    }

    pub(in crate::workspace) fn poll(&mut self) -> bool {
        self.sections.poll()
    }

    fn scroll_mouse(&mut self, mouse: MouseEvent, point: Position) -> bool {
        if self.area.is_empty() {
            return false;
        }
        let scroll = match (&mut self.sections, self.view) {
            (_, View::Grid) => &mut self.scroll,
            (Sections::Ready(tree), View::List) => &mut tree.scroll,
            _ => return is_wheel(mouse) && self.area.contains(point),
        };

        if scroll.mouse(mouse).is_some() {
            scroll.keep_viewport();
            return true;
        }
        if !is_wheel(mouse) || !self.area.contains(point) {
            return false;
        }

        // The heading and divider belong to the same wheel target as the rows.
        scroll.wheel(MouseEvent {
            column: self.area.x,
            row: self.area.bottom() - 1,
            ..mouse
        });
        true
    }

    fn width(&self, inner: Rect) -> u16 {
        const MAX_LIST_WIDTH: u16 = 42;
        match self.view {
            View::Grid => STRIP_WIDTH,
            View::List => (inner.width.saturating_mul(2) / 5).clamp(STRIP_WIDTH, MAX_LIST_WIDTH),
        }
    }

    fn fits(inner: Rect) -> bool {
        inner.x > 0
            && inner.width >= MIN_READER_WIDTH + STRIP_WIDTH
            && inner.height >= HEADER_ROWS + MIN_CARD_ROWS
    }

    // The toolbar needs the divider's availability before the PDF is drawn.
    pub(in crate::workspace) fn layout(&mut self, inner: Rect, expanded: bool) {
        self.hits.clear();
        self.area = Rect::default();
        self.toggle = None;
        if !Self::fits(inner) {
            self.button = None;
            self.focused = false;
            return;
        }

        if expanded {
            self.area = Rect {
                width: self.width(inner),
                ..inner
            };
        } else {
            self.button = None;
            self.focused = false;
            self.scroll = ListScroll::default();
        }

        let toggle = Position::new(inner.x + self.area.width - 1, inner.y + inner.height / 2);
        self.toggle = Some(toggle);
    }

    pub(super) fn can_toggle(&self) -> bool {
        self.toggle.is_some()
    }

    fn close_button(&self) -> Option<Rect> {
        if self.area.is_empty() {
            return None;
        }

        // The rightmost column belongs to the divider.
        let right = self.area.right() - 1;
        Some(Rect::new(
            right - CLOSE_BUTTON_WIDTH,
            self.area.y,
            CLOSE_BUTTON_WIDTH,
            1,
        ))
    }

    fn draw(&mut self, frame: &mut Frame, workspace: &Workspace, reader: &Reader, page_top: u16) {
        let Some(toggle) = self.toggle else {
            return;
        };

        let expanded = !self.area.is_empty();
        let focused =
            self.focused && workspace.focus.get() == Focus::Content && !workspace.overlay_open();
        if expanded {
            for y in self.area.rows() {
                frame.buffer_mut()[(toggle.x, y.y)]
                    .set_symbol("│")
                    .set_fg(theme::DIVIDER);
            }
        }

        frame.buffer_mut()[toggle]
            .set_symbol(if expanded { "«" } else { "»" })
            .set_fg(theme::ACCENT);
        if !expanded {
            return;
        }

        // Leave one row above the image for its selection backdrop.
        let top = page_top.saturating_sub(1).clamp(
            self.area.y + HEADER_ROWS,
            self.area.bottom() - MIN_CARD_ROWS,
        );
        let list = Rect::new(
            self.area.x,
            top,
            self.area.width - 1,
            self.area.bottom() - top,
        );
        self.draw_header(frame, workspace, focused);
        let body_focused = focused && self.button.is_none();
        if self.view == View::List {
            let anchor = workspace.graphics.borrow().displayed_anchor();
            let position = anchor.map_or(reader.position, |view| view.position);
            let left = anchor.map_or(0.0, |view| view.left_fraction);
            self.sections.draw(
                frame,
                list,
                reader.document().expect("open PDF"),
                position,
                left,
                body_focused,
            );
        } else {
            self.draw_list(frame, list, workspace, reader, body_focused);
        }

        if let Some(close) = self.close_button() {
            let mut style = Style::new().fg(theme::ACCENT);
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
        }
    }

    fn buttons(&self) -> [(View, Rect, &'static str); 2] {
        const WIDTH: u16 = 7;
        let x = self.area.x + self.area.width.saturating_sub(WIDTH * 2 + 1) / 2;
        let y = self.area.y + 1;
        [
            (View::Grid, Rect::new(x, y, WIDTH, 1), "▦ Grid"),
            (View::List, Rect::new(x + WIDTH, y, WIDTH, 1), "☷ List"),
        ]
    }

    fn draw_header(&self, frame: &mut Frame, workspace: &Workspace, focused: bool) {
        let heading = Rect::new(self.area.x, self.area.y, self.area.width - 2, 1);
        let title = if self.view == View::Grid {
            "Pages"
        } else {
            "Sections"
        };
        frame.render_widget(Line::styled(title, theme::title(true)).centered(), heading);

        for (view, area, label) in self.buttons() {
            let mut style = theme::active_tab(view == self.view);
            if view != self.view
                && !workspace.overlay_open()
                && workspace
                    .hover
                    .borrow()
                    .register(area, frame.area())
                    .is_some()
            {
                style = style.bg(theme::HOVER_BUTTON);
            }
            if focused && self.button == Some(view) {
                style = style.fg(theme::ACCENT).underlined();
            }
            frame.buffer_mut().set_style(area, style);
            frame.render_widget(Line::styled(label, style).centered(), area);
        }
    }

    fn visible_pages(&self, page: usize, count: usize, capacity: usize) -> Range<usize> {
        let position = self.scroll.position();
        let preferred_start = if position.detached {
            position.record
        } else {
            // Use the upper middle slot for even capacities so the next page stays clickable.
            let pages_above = (capacity - 1) / 2;
            (page - 1).saturating_sub(pages_above)
        };

        let start = preferred_start.min(count.saturating_sub(capacity));
        start..(start + capacity).min(count)
    }

    fn draw_list(
        &mut self,
        frame: &mut Frame,
        list: Rect,
        workspace: &Workspace,
        reader: &Reader,
        focused: bool,
    ) {
        let document = reader.document().expect("open PDF");
        let page = workspace
            .graphics
            .borrow()
            .displayed_position()
            .unwrap_or(reader.position)
            .page;

        // A cold jump can leave the old page on screen. Keep manual browsing
        // in place until the new page is actually displayed.
        if self.last_page.replace(page) != Some(page) {
            self.scroll.reveal_selection();
        }

        let card_height = (list.height / 2).clamp(MIN_CARD_ROWS, CARD_ROWS);
        let capacity = usize::from(list.height / card_height);
        let visible = self.visible_pages(page, document.page_count(), capacity);

        let heights = std::iter::repeat_n(usize::from(card_height), document.page_count());
        let rows = ListRows::new(heights, list.height);

        // Keep the same center when the scrollbar appears or disappears.
        let body = Rect {
            width: list.width - 1,
            ..list
        };
        self.scroll.draw(frame, list, rows, visible.start, focused);

        let revision = PdfRevision::read(document.path()).ok();
        let mut thumbnails = workspace.dashboard.thumbnails.borrow_mut();
        let mut y = body.y;
        for index in visible {
            let number = index + 1;
            let card = Rect::new(body.x, y, body.width, card_height);
            let style = if number == page {
                let mut selection = theme::selected_control(theme::ACCENT);
                if !focused {
                    selection = selection.bg(theme::SELECTION);
                }
                frame.buffer_mut().set_style(card, selection);
                selection
            } else {
                theme::muted()
            };

            let bounds = card.inner(Margin::new(1, 1));
            if let Some(revision) = revision {
                thumbnails.draw_page(
                    frame,
                    bounds,
                    &reader.paper,
                    document,
                    revision,
                    NonZeroUsize::new(number).expect("one-based page"),
                );
            }

            let label = Line::styled(number.to_string(), style).centered();
            frame.render_widget(label, Rect::new(body.x, bounds.bottom(), body.width, 1));
            self.hits.push((card, number));
            y += card_height;
        }
    }
}

impl Workspace {
    // The reader and its shortcut bar share the same horizontal bounds.
    pub(in crate::workspace) fn pdf_content(&self, mut inner: Rect) -> Rect {
        if self.pane_sizes.pages_visible
            && Pages::fits(inner)
            && let Some(reader) = &self.reader
            && reader.document().is_some()
        {
            let width = reader.pages.borrow().width(inner);
            inner.x += width;
            inner.width -= width;
        }
        inner
    }

    pub(in crate::workspace) fn draw_pages(
        &self,
        frame: &mut Frame,
        reader: &Reader,
        page_top: u16,
    ) {
        if reader.document().is_some() {
            reader
                .pages
                .borrow_mut()
                .draw(frame, self, reader, page_top);
        }
    }

    pub(in crate::workspace) fn toggle_pages(&mut self) {
        let reader = self.reader.as_mut().expect("reader control");
        if !reader.pages.get_mut().can_toggle() {
            return;
        }

        reader.toolbar_focus.set(None);
        reader.cancel_search_field();
        if let Some(anchor) = self
            .graphics
            .get_mut()
            .displayed_resume_position_for(reader.position)
        {
            reader.position = anchor;
        }

        reader.leave_pages();
        self.pane_sizes.pages_visible = !self.pane_sizes.pages_visible;
        self.dashboard.remember_pane_sizes(self.pane_sizes);
        reader.pages.get_mut().focused = self.pane_sizes.pages_visible;
    }

    fn select_view(&mut self, view: View) {
        let reader = self.reader.as_mut().expect("reader control");
        let graphics = self.graphics.get_mut();
        if let Some(anchor) = graphics.displayed_resume_position_for(reader.position) {
            reader.position = anchor;
        }

        reader.leave_pages();
        reader.toolbar_focus.set(None);
        reader.cancel_search_field();
        let pages = reader.pages.get_mut();
        pages.cancel_drag();
        pages.focused = true;
        pages.view = view;
        if matches!(pages.sections, Sections::Failed) {
            pages.sections = Sections::Idle;
        }
    }

    fn jump_section(&mut self, target: Destination) {
        let reader = self.reader.as_mut().expect("open reader");
        let graphics = self.graphics.get_mut();
        reader.history.begin(Jump::Link, graphics);
        reader.release_search();
        reader.position = target.position();
        graphics.show_section(target);
    }

    fn view_button_key(&mut self, button: View, code: KeyCode) -> bool {
        let reader = self.reader.as_mut().expect("reader control");
        let pages = reader.pages.get_mut();
        match code {
            KeyCode::Left => pages.button = Some(View::Grid),
            KeyCode::Right => pages.button = Some(View::List),
            KeyCode::Enter => self.select_view(button),
            KeyCode::Down | KeyCode::Tab => pages.button = None,
            _ => {
                reader.leave_pages();
                return code == KeyCode::Esc;
            }
        }
        true
    }

    pub(in crate::workspace) fn pages_key(&mut self, key: KeyEvent) -> bool {
        let Some(reader) = &mut self.reader else {
            return false;
        };
        let Some(page_count) = reader.document().map(|document| document.page_count()) else {
            return false;
        };

        if reader.search_field.is_some() {
            return false;
        }

        // Tab still goes from the thumbnails or outline to the editor.
        // Shift-Tab moves up to the controls above the list.
        let pages = reader.pages.get_mut();
        let reverse_tab = matches!(
            (key.code, key.modifiers),
            (KeyCode::BackTab, KeyModifiers::NONE | KeyModifiers::SHIFT)
                | (KeyCode::Tab, KeyModifiers::SHIFT)
        );
        if pages.focused && pages.button.is_none() && reverse_tab {
            pages.button = Some(pages.view);
            return true;
        }

        if !key.modifiers.is_empty() {
            return false;
        }
        if key.code == KeyCode::Char('p') {
            self.toggle_pages();
            return true;
        }

        if !pages.focused {
            if key.code == KeyCode::Tab
                && reader.toolbar_focus.get().is_none()
                && !pages.area.is_empty()
            {
                pages.focused = true;
                return true;
            }
            return false;
        }

        if let Some(button) = pages.button {
            return self.view_button_key(button, key.code);
        }

        if pages.view == View::List {
            if !Sections::handles(key.code) {
                reader.leave_pages();
                return key.code == KeyCode::Esc;
            }
            if let Some(target) = pages.sections.key(key.code) {
                self.jump_section(target);
            }
            return true;
        }

        match key.code {
            KeyCode::Up | KeyCode::Down | KeyCode::Char('j' | 'k') => {
                let page = reader.position.page;
                let target = if matches!(key.code, KeyCode::Up | KeyCode::Char('k')) {
                    page - 1
                } else {
                    page + 1
                };

                if (1..=page_count).contains(&target) {
                    let graphics = self.graphics.get_mut();
                    reader.history.begin(Jump::Pages, graphics);
                    reader.set_page(target, graphics);
                }
            }
            KeyCode::Enter | KeyCode::Esc => reader.leave_pages(),
            _ => {
                reader.leave_pages();
                return false;
            }
        }
        true
    }

    pub(in crate::workspace) fn pages_mouse(&mut self, mouse: MouseEvent) -> bool {
        let Some(reader) = &mut self.reader else {
            return false;
        };
        let pages = reader.pages.get_mut();
        let point = Position::new(mouse.column, mouse.row);
        if pages.scroll_mouse(mouse, point) {
            return true;
        }
        if !pages.contains(point) {
            return false;
        }
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }

        let close_clicked = pages
            .close_button()
            .is_some_and(|close| close.contains(point));
        if pages.toggle == Some(point) || close_clicked {
            self.toggle_pages();
        } else if let Some((view, _, _)) = pages
            .buttons()
            .into_iter()
            .find(|(_, rect, _)| rect.contains(point))
        {
            self.select_view(view);
        } else if pages.view == View::List {
            pages.focused = true;
            pages.button = None;
            reader.toolbar_focus.set(None);
            let target = match &mut pages.sections {
                Sections::Ready(tree) => tree.click(point),
                _ => None,
            };
            reader.cancel_search_field();
            if let Some(target) = target {
                self.jump_section(target);
            }
        } else {
            pages.button = None;
            pages.focused = true;
            reader.toolbar_focus.set(None);
            let target = pages
                .hits
                .iter()
                .find(|(rect, _)| rect.contains(point))
                .map(|(_, page)| *page);

            if target.is_some() && target == pages.last_page {
                pages.scroll.reveal_selection();
            }

            reader.cancel_search_field();
            if let Some(page) = target {
                reader.jump_to_page(page, self.graphics.get_mut());
            }
        }
        self.focus_pane(Focus::Content);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Pages;

    #[test]
    fn pages_center_whole_cards_and_clamp_at_both_ends() {
        let pages = Pages::default();

        assert_eq!(pages.visible_pages(1, 12, 3), 0..3);
        assert_eq!(pages.visible_pages(6, 12, 3), 4..7);
        assert_eq!(pages.visible_pages(12, 12, 3), 9..12);

        assert_eq!(pages.visible_pages(6, 12, 4), 4..8);
        assert_eq!(pages.visible_pages(6, 12, 2), 5..7);
        assert_eq!(pages.visible_pages(6, 12, 1), 5..6);
        assert_eq!(pages.visible_pages(2, 2, 4), 0..2);
    }
}
