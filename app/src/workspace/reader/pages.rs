use std::{num::NonZeroUsize, ops::Range};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Style,
    text::Line,
};

mod annotations;
mod drawer;
mod sections;
use drawer::Drawer;
use sections::Sections;

use super::{Reader, history::Jump};
use crate::{
    page_graphics::{HighlightId, PdfRevision},
    pdf::outline::Destination,
    scrollbar::{ListRows, ListScroll, is_wheel},
    theme,
    workspace::{Focus, Workspace, confirmation::Confirmation},
};

const STRIP_WIDTH: u16 = 15;
const MIN_READER_WIDTH: u16 = 12;
const HEADER_ROWS: u16 = 2;
const CLOSE_BUTTON_WIDTH: u16 = 3;
const MAX_CARD_ROWS: u16 = 9;
const TARGET_CARDS: u16 = 4;
// Five image rows plus a gap and page number.
const MIN_ROWS_PER_CARD_FOR_FOUR: u16 = 7;
const MIN_CARD_ROWS: u16 = 3;
const MIN_STRIP_ROWS: u16 = HEADER_ROWS + MIN_CARD_ROWS;

#[derive(Default)]
pub(in crate::workspace) struct Pages {
    pub(in crate::workspace) focused: bool,
    pub(super) drawer: Drawer,
    area: Rect,
    toggle: Option<Position>,
    scroll: ListScroll,
    hits: Vec<(Rect, usize)>,
    last_page: Option<usize>,
}

impl Pages {
    pub(in crate::workspace) fn sections_focused(&self) -> bool {
        self.focused && self.drawer.open
    }

    pub(super) fn outline_open(&self) -> bool {
        self.focused || self.drawer.open
    }

    pub(super) fn can_focus(&self) -> bool {
        self.drawer.open || !self.area.is_empty()
    }

    pub(in crate::workspace) fn set_tree_focus(&mut self, focused: bool) {
        self.drawer.set_tree_focus(focused);
    }

    pub(in crate::workspace) fn cancel_drag(&mut self) {
        self.scroll.cancel_drag();
        self.drawer.annotations.cancel_drag();
        if let Sections::Ready(tree) = &mut self.drawer.sections {
            tree.scroll.cancel_drag();
        }
    }

    pub(in crate::workspace) fn contains(&self, point: Position) -> bool {
        self.drawer.contains(point) || self.area.contains(point) || self.toggle == Some(point)
    }

    pub(in crate::workspace) fn pending(&self) -> bool {
        self.drawer.pending()
    }

    pub(in crate::workspace) fn poll(&mut self) -> bool {
        self.drawer.poll()
    }

    fn scroll_mouse(&mut self, mouse: MouseEvent, point: Position) -> bool {
        if self.area.is_empty() {
            return false;
        }
        let scroll = &mut self.scroll;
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

    fn fits(inner: Rect) -> bool {
        inner.x > 0
            && inner.width >= MIN_READER_WIDTH + STRIP_WIDTH
            && inner.height >= 1 + super::TOOLBAR_ROWS + MIN_STRIP_ROWS
    }

    // The footer reserves the thumbnail column before the reader draws. Leave
    // enough space below the toolbar for the Pages heading and one thumbnail.
    pub(super) fn header_budget(pane: Rect, available: u16) -> u16 {
        let inner = crate::workspace::view::pane_content(pane);
        if !Self::fits(inner) {
            return available;
        }

        available.min(inner.height - super::TOOLBAR_ROWS - MIN_STRIP_ROWS)
    }

    pub(super) fn layout(&mut self, pane: Rect, top: u16, page_top: u16, expanded: bool) -> u16 {
        self.hits.clear();
        self.area = Rect::ZERO;
        self.toggle = None;
        let inner = crate::workspace::view::pane_content(pane);
        let strip = Rect::new(
            inner.x,
            page_top,
            STRIP_WIDTH,
            inner.bottom().saturating_sub(page_top),
        );
        let fits = Self::fits(inner) && strip.height >= MIN_STRIP_ROWS;
        if fits && expanded {
            self.area = strip;
        } else if !self.drawer.open {
            self.focused = false;
        }
        if fits {
            let x = inner.x + self.area.width - 1;
            self.toggle = Some(Position::new(x, strip.y + strip.height / 2));
        }
        self.drawer
            .layout(pane, top, page_top, inner.x + self.area.width);
        self.area.width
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

    fn draw(&mut self, frame: &mut Frame, workspace: &Workspace, reader: &Reader) {
        let Some(toggle) = self.toggle else {
            return;
        };
        if self.drawer.right() > toggle.x {
            return;
        }

        let expanded = !self.area.is_empty();
        let focused = self.focused
            && !self.drawer.open
            && workspace.focus.get() == Focus::Content
            && !workspace.overlay_open();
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

        let top = self.area.y + HEADER_ROWS;
        let list = Rect::new(
            self.area.x,
            top,
            self.area.width - 1,
            self.area.bottom() - top,
        );
        let heading = Rect::new(self.area.x, self.area.y, self.area.width - 2, 1);
        frame.render_widget(
            Line::styled("Pages", theme::title(true)).centered(),
            heading,
        );
        self.draw_list(frame, list, workspace, reader, focused);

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

    fn card_height(list_height: u16, page_count: usize) -> u16 {
        let rows_per_card = list_height / TARGET_CARDS;
        if page_count >= usize::from(TARGET_CARDS) && rows_per_card >= MIN_ROWS_PER_CARD_FOR_FOUR {
            return rows_per_card.min(MAX_CARD_ROWS);
        }

        // Keep two previews where possible in short terminals.
        (list_height / 2).clamp(MIN_CARD_ROWS, MAX_CARD_ROWS)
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

        let card_height = Self::card_height(list.height, document.page_count());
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
                    (revision, NonZeroUsize::new(number).expect("one-based page")),
                    self.drawer.right(),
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
            let width = STRIP_WIDTH;
            inner.x += width;
            inner.width -= width;
        }
        inner
    }

    pub(in crate::workspace) fn sidebar_opener(
        &self,
        layout: &crate::workspace::view::WorkspaceLayout,
    ) -> Option<Position> {
        if self.browse.is_some() || !layout.chat.is_empty() || layout.paper.is_empty() {
            return None;
        }

        let reader = self.reader.as_ref()?;
        reader.document()?;
        let row = reader.pages.borrow().toggle?.y;
        Some(Position::new(layout.paper.right() - 1, row))
    }

    pub(in crate::workspace) fn draw_pages(&self, frame: &mut Frame, reader: &Reader) {
        if reader.document().is_some() {
            reader.pages.borrow_mut().draw(frame, self, reader);
        }
    }

    pub(in crate::workspace) fn toggle_pages(&mut self) {
        if self
            .reader
            .as_ref()
            .is_some_and(|reader| reader.pages.borrow().drawer.open)
        {
            self.close_drawer();
        }

        let reader = self.reader.as_mut().expect("reader control");
        if !reader.pages.get_mut().can_toggle() {
            return;
        }

        reader.pages.get_mut().drawer.keep_pages_visible();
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

    fn confirm_highlight_removal(&mut self, id: HighlightId) {
        let Some(reader) = &self.reader else {
            return;
        };
        let graphics = self.graphics.get_mut();
        if graphics.highlight_pending() {
            return;
        }

        graphics.set_occluded(true);
        self.confirmation = Some(Confirmation::remove_highlight(reader.paper.id.clone(), id));
    }

    fn jump_annotation(&mut self, id: &HighlightId) {
        let reader = self.reader.as_mut().expect("open reader");
        let graphics = self.graphics.get_mut();
        let Some(position) = graphics.reveal_highlight(id) else {
            return;
        };

        reader.history.begin(Jump::Link, graphics);
        reader.release_search();
        reader.position = position;
        reader.toolbar_focus.set(None);
        reader.uncover_highlight();
    }

    fn jump_section(&mut self, target: Destination) {
        let reader = self.reader.as_mut().expect("open reader");
        let graphics = self.graphics.get_mut();
        reader.history.begin(Jump::Link, graphics);
        reader.release_search();
        reader.position = target.position();
        graphics.show_section(target);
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

        let pages = reader.pages.get_mut();
        if pages.sections_focused() && pages.drawer.filter_key(key) {
            return true;
        }

        if matches!(
            (key.code, key.modifiers),
            (KeyCode::Char('A'), KeyModifiers::NONE)
                | (KeyCode::Char('A' | 'a'), KeyModifiers::SHIFT)
        ) {
            self.graphics.get_mut().palette = None;
            self.toggle_drawer(true);
            return true;
        }
        if pages.sections_focused()
            && pages.drawer.showing_annotations
            && key.code == KeyCode::Char('T')
            && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        {
            if let Some(id) = pages.drawer.annotations.selected_id() {
                self.confirm_highlight_removal(id);
            }
            return true;
        }

        if !key.modifiers.is_empty() {
            return false;
        }
        if key.code == KeyCode::Char('t') {
            self.toggle_sections();
            return true;
        }
        if pages.drawer.open && key.code == KeyCode::Esc {
            self.close_drawer();
            return true;
        }
        if key.code == KeyCode::Char('p') {
            self.toggle_pages();
            return true;
        }

        if !pages.focused {
            if key.code == KeyCode::Tab && reader.toolbar_focus.get().is_none() && pages.can_focus()
            {
                pages.focused = true;
                return true;
            }
            return false;
        }

        if pages.drawer.open {
            if pages.drawer.showing_annotations
                && matches!(
                    key.code,
                    KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::Char('j' | 'k')
                        | KeyCode::Home
                        | KeyCode::End
                        | KeyCode::Enter
                )
            {
                if let Some(id) = pages.drawer.annotations.key(key.code) {
                    self.jump_annotation(&id);
                }
                return true;
            }
            if pages.drawer.showing_annotations || !Sections::handles(key.code) {
                reader.leave_pages();
                return key.code == KeyCode::Esc;
            }
            if let Some(target) = pages.drawer.sections.key(key.code) {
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
        if pages.drawer.visible() {
            return self.drawer_mouse(mouse, point);
        }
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
        } else {
            pages.drawer.keep_pages_visible();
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
    fn pages_fit_four_cards_without_shrinking_short_documents_or_tall_views() {
        assert_eq!(Pages::card_height(34, 51), 8);
        assert_eq!(Pages::card_height(34, 3), 9);
        assert_eq!(Pages::card_height(45, 51), 9);

        assert_eq!(Pages::card_height(28, 51), 7);
        assert_eq!(Pages::card_height(27, 51), 9);
        assert_eq!(Pages::card_height(10, 51), 5);
        assert_eq!(Pages::card_height(3, 51), 3);
    }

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
