use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::Span,
};
use ratatui_textarea::{CursorMove, TextArea};

use super::{Reader, history::Jump};
use crate::{library::ReadingPosition, page_graphics::PageGraphics, pdf::search::Search, theme};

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
        editor.set_style(theme::text().bg(theme::HOVER_ROW));
        editor.set_cursor_line_style(Style::default());
        editor.set_selection_style(theme::field_selection());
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

    fn submit_search(&mut self, graphics: &mut PageGraphics) {
        self.history.finish();
        self.search_field = None;
        let start = graphics.displayed_position().unwrap_or(self.position);
        self.position = start;

        let search = self.search.get_mut();
        if let Some(preview) = search {
            if preview.query.is_empty() {
                *search = None;
            } else {
                self.history.begin(Jump::Find, graphics);
                graphics.stop_following_selection();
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
                    crate::workspace::text::edit_text(&mut field.editor, key);
                    self.update_preview();
                }
                _ => {}
            }
            return true;
        }

        let search = self.search.get_mut();
        let forward = match (key.code, key.modifiers) {
            (KeyCode::Char('/'), KeyModifiers::NONE) => {
                return self.open_search_field(graphics);
            }
            (KeyCode::Esc, KeyModifiers::NONE) if search.is_some() => {
                self.history.clear_find();
                *search = None;
                self.toolbar_focus.set(None);
                return true;
            }
            (KeyCode::Char(c @ ('n' | 'N')), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                c == 'n' && key.modifiers.is_empty()
            }
            (KeyCode::Char(c @ ('n' | 'p')), KeyModifiers::CONTROL) => c == 'n',
            _ => return false,
        };

        let Some(search) = search else {
            return false;
        };
        search.navigate(forward);
        let pending = search.has_request();

        // Modified keys bypass Pages, so return focus as plain n and N do.
        if key.modifiers == KeyModifiers::CONTROL {
            self.leave_pages();
        }
        if pending {
            graphics.stop_following_selection();
            self.history.begin(Jump::Find, graphics);
        }
        true
    }

    pub(in crate::workspace) fn manual_move(&mut self, position: ReadingPosition) {
        // Adjusting the requested page still allows a pending link or retry to land.
        if position.page == self.position.page {
            self.history.clear_find();
        } else {
            self.history.finish();
        }

        self.release_search();
        self.position = position;
    }

    pub(super) fn release_search(&mut self) {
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

    pub(super) fn draw_search(&self, frame: &mut Frame, area: Rect) {
        if let Some(field) = &self.search_field {
            let label = Span::styled(" / ", Style::new().fg(theme::FOCUS));
            let [prompt, input] = Layout::horizontal([
                Constraint::Length(label.width() as u16),
                Constraint::Fill(1),
            ])
            .areas(area);
            frame.render_widget(label, prompt);
            crate::workspace::text::draw_single_line(frame, input, &field.editor);
        }
    }
}
