use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
};
use ratatui_textarea::{CursorMove, TextArea};

use super::Reader;
use crate::{page_graphics::PageGraphics, pdf::search::Search, theme};

impl Reader {
    pub(in crate::workspace) fn search_key(
        &mut self,
        key: KeyEvent,
        graphics: &PageGraphics,
    ) -> bool {
        if let Some(field) = &mut self.search_field {
            match key.code {
                KeyCode::Esc => self.search_field = None,
                KeyCode::Enter => {
                    let query = field.lines()[0].trim().to_owned();
                    self.search_field = None;
                    let start = graphics.displayed_position().unwrap_or(self.position);
                    self.position = start;
                    let search = self
                        .document()
                        .filter(|_| !query.is_empty())
                        .map(|document| Search::new(document, query, start));
                    self.search.replace(search);
                }
                KeyCode::Tab | KeyCode::BackTab => return false,
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
                        && !c.is_control() =>
                {
                    field.insert_char(c);
                }
                KeyCode::Left
                | KeyCode::Right
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Backspace
                | KeyCode::Delete => {
                    field.input(key);
                }
                _ => {}
            }
            return true;
        }

        let search = self.search.get_mut();
        match (key.code, key.modifiers) {
            (KeyCode::Char('/'), KeyModifiers::NONE) => {
                let query = search
                    .as_ref()
                    .map(|search| search.query.clone())
                    .unwrap_or_default();
                let mut field = TextArea::new(vec![query]);
                field.set_style(theme::text());
                field.set_cursor_line_style(Style::default());
                field.set_cursor_style(Style::new().fg(theme::CANVAS).bg(theme::FOCUS));
                field.move_cursor(CursorMove::End);
                self.search_field = Some(field);
            }
            (KeyCode::Esc, KeyModifiers::NONE) if search.is_some() => *search = None,
            (KeyCode::Char(c @ ('n' | 'N')), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                let Some(search) = search else {
                    return false;
                };
                search.navigate(c == 'n' && key.modifiers.is_empty());
            }
            _ => return false,
        }
        true
    }

    pub(in crate::workspace) fn manual_move(&mut self) {
        if let Some(search) = self.search.get_mut() {
            search.manual_move();
        }
    }

    pub(super) fn draw_search(&self, frame: &mut Frame, area: Rect, page: &str) -> bool {
        if let Some(field) = &self.search_field {
            let label = Span::styled("Find ", Style::new().fg(theme::FOCUS));
            let [prompt, input] = Layout::horizontal([
                Constraint::Length(label.width() as u16),
                Constraint::Fill(1),
            ])
            .areas(area);
            frame.render_widget(label, prompt);
            frame.render_widget(field, input);
            return true;
        }

        let search = self.search.borrow();
        let Some(search) = search.as_ref() else {
            return false;
        };
        let details = Line::from(vec![
            Span::styled(search.status(), Style::new().fg(theme::FOCUS)),
            Span::styled(format!("  {page}  "), Style::new().fg(theme::METADATA)),
            Span::styled(&search.query, theme::text()),
        ]);
        frame.render_widget(details, area);
        true
    }
}
