use std::{num::NonZeroUsize, ops::Range};

use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Style,
    text::Line,
};

use super::{Reader, history::Jump};
use crate::{
    page_graphics::PdfRevision,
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

#[derive(Default)]
pub(in crate::workspace) struct Pages {
    pub(in crate::workspace) focused: bool,
    area: Rect,
    toggle: Option<Position>,
    scroll: ListScroll,
    hits: Vec<(Rect, usize)>,
    last_page: Option<usize>,
}

impl Pages {
    pub(in crate::workspace) fn cancel_drag(&mut self) {
        self.scroll.cancel_drag();
    }

    pub(in crate::workspace) fn contains(&self, point: Position) -> bool {
        self.area.contains(point) || self.toggle == Some(point)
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
            self.focused = false;
            return;
        }

        if expanded {
            self.area = Rect {
                width: STRIP_WIDTH,
                ..inner
            };
        } else {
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

        let heading = Rect::new(body.x, self.area.y, body.width, 1);
        frame.render_widget(
            Line::styled("Pages", theme::title(true)).centered(),
            heading,
        );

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
            && self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.document().is_some())
        {
            inner.x += STRIP_WIDTH;
            inner.width -= STRIP_WIDTH;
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

    pub(in crate::workspace) fn pages_key(&mut self, key: KeyEvent) -> bool {
        let Some(reader) = &mut self.reader else {
            return false;
        };
        let Some(page_count) = reader.document().map(|document| document.page_count()) else {
            return false;
        };

        if !key.modifiers.is_empty() || reader.search_field.is_some() {
            return false;
        }
        if key.code == KeyCode::Char('p') {
            self.toggle_pages();
            return true;
        }

        let pages = reader.pages.get_mut();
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
        if !pages.area.is_empty() && pages.scroll.mouse(mouse).is_some() {
            pages.scroll.keep_viewport();
            return true;
        }

        if !pages.contains(point) {
            return false;
        }
        if is_wheel(mouse) && !pages.area.is_empty() {
            // The heading and divider belong to the same wheel target as the cards.
            pages.scroll.wheel(MouseEvent {
                column: pages.area.x,
                row: pages.hits.first().map_or(pages.area.y, |(card, _)| card.y),
                ..mouse
            });
            return true;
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
