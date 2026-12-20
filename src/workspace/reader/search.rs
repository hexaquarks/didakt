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

pub(in crate::workspace) struct SearchField {
    editor: TextArea<'static>,
    previous: Option<Search>,
}

impl Reader {
    fn open_search_field(&mut self, graphics: &PageGraphics) -> bool {
        let query = self
            .search
            .borrow()
            .as_ref()
            .map(|search| search.query.clone())
            .unwrap_or_default();
        let start = graphics.displayed_position().unwrap_or(self.position);
        let Some(document) = self.document() else {
            return false;
        };
        let preview = Search::preview(document, query.clone(), start);

        let mut editor = TextArea::new(vec![query]);
        editor.set_style(theme::text());
        editor.set_cursor_line_style(Style::default());
        editor.set_cursor_style(Style::new().fg(theme::CANVAS).bg(theme::FOCUS));
        editor.move_cursor(CursorMove::End);
        self.search_field = Some(SearchField {
            editor,
            previous: self.search.replace(Some(preview)),
        });
        true
    }

    pub(in crate::workspace) fn cancel_search_field(&mut self) {
        if let Some(field) = self.search_field.take() {
            self.search.replace(field.previous);
        }
    }

    pub(in crate::workspace) fn paste_search(&mut self, text: &str) -> bool {
        let Some(field) = &mut self.search_field else {
            return false;
        };

        let changed = field
            .editor
            .insert_str(text.lines().collect::<Vec<_>>().join(" "));
        self.update_preview();
        changed
    }

    fn update_preview(&mut self) {
        if let Some(field) = &self.search_field
            && let Some(search) = self.search.get_mut()
        {
            search.edit(&field.editor.lines()[0]);
        }
    }

    fn submit_search(&mut self, graphics: &PageGraphics) {
        self.search_field = None;
        let start = graphics.displayed_position().unwrap_or(self.position);
        self.position = start;

        let search = self.search.get_mut();
        if let Some(preview) = search {
            if preview.query.is_empty() {
                *search = None;
            } else {
                preview.submit(start);
            }
        }
    }

    pub(in crate::workspace) fn search_key(
        &mut self,
        key: KeyEvent,
        graphics: &mut PageGraphics,
    ) -> bool {
        if let Some(field) = &mut self.search_field {
            match key.code {
                KeyCode::Esc => self.cancel_search_field(),
                KeyCode::Enter => self.submit_search(graphics),
                KeyCode::Tab | KeyCode::BackTab => return false,
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
                        && !c.is_control() =>
                {
                    field.editor.insert_char(c);
                    self.update_preview();
                }
                KeyCode::Left
                | KeyCode::Right
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Backspace
                | KeyCode::Delete => {
                    field.editor.input(key);
                    self.update_preview();
                }
                _ => {}
            }
            return true;
        }

        let search = self.search.get_mut();
        match (key.code, key.modifiers) {
            (KeyCode::Char('/'), KeyModifiers::NONE) => {
                return self.open_search_field(graphics);
            }
            (KeyCode::Esc, KeyModifiers::NONE) if search.is_some() => *search = None,
            (KeyCode::Char(c @ ('n' | 'N')), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                let Some(search) = search else {
                    return false;
                };
                graphics.stop_following_selection();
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

        // A wheel scroll while editing must also release the saved reveal on Escape.
        if let Some(field) = &mut self.search_field
            && let Some(previous) = &mut field.previous
        {
            previous.manual_move();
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
            frame.render_widget(&field.editor, input);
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
