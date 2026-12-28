use std::cell::RefCell;

use crossterm::event::{Event, KeyCode, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::Line,
    widgets::Clear,
};

use super::{SettingsDialog, SettingsLayout, ThemeName};
use crate::{
    scrollbar::{ListRows, ListScroll, clamp_selection},
    theme,
};

pub(super) struct ThemePicker {
    highlight: usize,
    scroll: RefCell<ListScroll>,
}

impl SettingsDialog {
    pub(in crate::workspace) fn preview_theme(&self) -> ThemeName {
        self.picker
            .as_ref()
            .map_or(self.draft.theme, |picker| ThemeName::ALL[picker.highlight])
    }

    pub(super) fn theme_menu_area(&self, layout: &SettingsLayout) -> Rect {
        if !layout.usable() {
            return Rect::ZERO;
        }
        let Some(anchor) = self.theme_anchor(layout.content) else {
            return Rect::ZERO;
        };

        // Keep the section tabs intact unless the content is only one row high.
        let top = if layout.content.height > 1 {
            layout.content.y
        } else {
            layout.dialog.y + 1
        };
        let above = anchor.y.saturating_sub(top);
        let below = layout.cancel.y.saturating_sub(anchor.bottom());
        let height = above.max(below).min(ThemeName::ALL.len() as u16);
        if height == 0 {
            return layout.content;
        }

        let y = if below >= above {
            anchor.bottom()
        } else {
            anchor.y - height
        };
        // Even the narrowest usable layout can show the longest label and scroll track.
        if anchor.x < layout.content.x + 16 {
            // A narrow value column would cut through preference labels underneath.
            Rect::new(layout.content.x, y, layout.content.width, height)
        } else {
            Rect::new(anchor.x, y, anchor.width, height)
        }
    }

    pub(super) fn handle_theme_picker(&mut self, event: Event, screen: Rect) {
        let area = self.theme_menu_area(&SettingsLayout::new(screen));
        let Some(picker) = self.picker.as_mut() else {
            return;
        };

        match event {
            Event::Key(key) if key.code == KeyCode::BackTab => {
                self.picker = None;
            }
            Event::Key(key) if key.modifiers.is_empty() => match key.code {
                KeyCode::Esc | KeyCode::Tab => self.picker = None,
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let index = picker.highlight;
                    self.stage_theme(index);
                }
                code => picker.navigate(code),
            },
            Event::Mouse(mouse) if !area.is_empty() => {
                let scroll = picker.scroll.get_mut();
                if scroll.scroll_list(mouse, &mut picker.highlight) {
                    let window = scroll.start()..scroll.visible_end(ThemeName::ALL.len());
                    picker.highlight = clamp_selection(picker.highlight, &window);
                    scroll.reveal_selection();
                } else if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    let point = Position::new(mouse.column, mouse.row);
                    if area.contains(point) {
                        let rows = ListRows::single_lines(ThemeName::ALL.len(), area.height);
                        let mut window = scroll.visible(&rows, Some(picker.highlight));
                        if let Some(index) = window.nth(usize::from(point.y - area.y)) {
                            self.stage_theme(index);
                        }
                    } else {
                        self.picker = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn stage_theme(&mut self, index: usize) {
        self.draft.theme = ThemeName::ALL[index];
        self.picker = None;
        self.error = None;
    }
}

impl ThemePicker {
    pub(super) fn new(theme: ThemeName) -> Self {
        let highlight = ThemeName::ALL
            .iter()
            .position(|&name| name == theme)
            .unwrap();
        Self {
            highlight,
            scroll: RefCell::default(),
        }
    }

    fn navigate(&mut self, key: KeyCode) {
        let last = ThemeName::ALL.len() - 1;
        self.highlight = match key {
            KeyCode::Up | KeyCode::Char('k') => self.highlight.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => (self.highlight + 1).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            _ => return,
        };
        self.scroll.get_mut().reveal_selection();
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect, staged: ThemeName) {
        let rows = ListRows::single_lines(ThemeName::ALL.len(), area.height);
        let body = rows.body(area);
        let mut scroll = self.scroll.borrow_mut();
        let visible = scroll.visible(&rows, Some(self.highlight));

        frame.render_widget(Clear, area);
        frame
            .buffer_mut()
            .set_style(area, theme::dialog().bg(theme::MENU));
        scroll.draw(frame, area, rows, visible.start, true);
        for (row, index) in body.rows().zip(visible) {
            let name = ThemeName::ALL[index];
            let marker = if name == staged { "›" } else { " " };
            if self.highlight == index {
                let style = theme::title(true).fg(theme::CANVAS).bg(theme::ACCENT);
                frame.buffer_mut().set_style(row, style);
            }
            frame.render_widget(Line::raw(format!(" {marker} {}", name.label())), row);
        }
    }

    pub(super) fn hover(&self, frame: &mut Frame, hover: &theme::Hover, area: Rect) {
        let start = self.scroll.borrow().start();
        let rows = ListRows::single_lines(ThemeName::ALL.len(), area.height);
        for (offset, row) in rows.body(area).rows().enumerate() {
            if start + offset != self.highlight {
                hover.paint_row(frame, row);
            }
        }
    }
}
