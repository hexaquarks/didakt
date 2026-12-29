use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Frame, layout::Rect, text::Line};

use super::{FilterControl, Geometry, QueueView};
use crate::{
    paper::{Paper, PaperId},
    theme,
    workspace::{library::search::Search, text::truncate, view::below_header},
};

pub(super) struct Origin {
    query: String,
    selected: Option<PaperId>,
}

pub(super) fn matches(paper: &Paper, terms: &[&str]) -> bool {
    if terms.is_empty() {
        return true;
    }

    let title = paper.title.to_lowercase();
    let mut authors = None;

    terms.iter().all(|term| {
        title.contains(term)
            || authors
                .get_or_insert_with(|| paper.authors.join(" ").to_lowercase())
                .contains(term)
    })
}

impl QueueView {
    pub(in crate::workspace) fn searching(&self) -> bool {
        self.search.is_some()
    }

    pub(super) fn can_search(&self) -> bool {
        !self.query.is_empty() || !self.paper_ids.is_empty()
    }

    pub(super) fn start_search(&mut self) {
        let previous = Origin {
            query: self.query.clone(),
            selected: self
                .selected_id()
                .cloned()
                .or_else(|| self.hidden_selection.clone()),
        };
        self.search = Some(Search::new(self.query.clone(), previous));
    }

    pub(in crate::workspace) fn search_key(&mut self, key: KeyEvent) -> bool {
        let Some(search) = &mut self.search else {
            return false;
        };

        match key.code {
            KeyCode::Enter => {
                self.search = None;
                false
            }
            KeyCode::Esc => {
                let previous = self.search.take().unwrap().previous;
                self.restore_selection = previous.selected;
                self.query = previous.query;
                true
            }
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                if key.modifiers == KeyModifiers::NONE =>
            {
                self.key(key.code);
                false
            }
            _ if search.edit(key) => {
                self.query = search.query();
                true
            }
            _ => false,
        }
    }

    pub(in crate::workspace) fn paste_search(&mut self, text: &str) {
        if let Some(search) = &mut self.search {
            search.paste(text);
            self.query = search.query();
        }
    }

    pub(super) fn draw_filter(
        &self,
        frame: &mut Frame,
        area: Rect,
        title_width: u16,
        focused: bool,
        geometry: &mut Geometry,
    ) -> Rect {
        geometry.controls.clear();
        let active = !self.query.is_empty();
        let gap = 2;
        let mut right = area.right();

        if !self.searching() && (self.can_search() || self.can_browse()) {
            let controls = [
                (FilterControl::Clear, "Ctrl+C", "Clear"),
                (FilterControl::Search, "/", "Search"),
            ];
            for (control, binding, label) in controls {
                if matches!(control, FilterControl::Clear) && !active {
                    continue;
                }

                let line = theme::shortcuts(&[(binding, label)]);
                let width = line.width() as u16;
                if right < area.x + title_width + gap + width {
                    continue;
                }

                let bounds = Rect::new(right - width, area.y, width, 1);
                if self.can_search() {
                    frame.render_widget(line, bounds);
                    geometry.controls.push((bounds, control));
                } else {
                    frame.render_widget(theme::disabled_control(line), bounds);
                }
                right = bounds.x.saturating_sub(gap);
            }
        }

        if !self.searching() && !active || area.height < 2 {
            let rows = if area.height > super::HEADING_ROWS {
                super::HEADING_ROWS
            } else {
                1
            };
            return below_header(area, rows);
        }

        let mut field = Rect::new(area.x, area.y + 1, area.width, 1);
        let label = "Search ";
        let width = label.len() as u16;
        if field.width > width + 8 {
            frame.render_widget(Line::styled(label, theme::muted()), field);
            field.x += width;
            field.width -= width;
        }

        if let Some(search) = &self.search {
            search.draw(frame, field, focused);
        } else {
            let query = truncate(&self.query, usize::from(field.width));
            frame.render_widget(Line::styled(query, theme::text()), field);
        }
        let rows = if area.height > 3 { 3 } else { 2 };
        below_header(area, rows)
    }
}
