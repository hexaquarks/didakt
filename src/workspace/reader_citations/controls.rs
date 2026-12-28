use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::layout::Position;

use super::{Panel, State, Workspace, readable, view::Target};
use crate::{
    paper::Paper,
    workspace::{Focus, input::move_list_selection, paper_information},
};

impl Panel {
    pub(in crate::workspace) fn cancel_drag(&mut self) {
        self.current_mut().scroll.get_mut().cancel_drag();
    }

    pub(in crate::workspace) fn scroll(&mut self, mouse: MouseEvent) -> bool {
        let results = self.current_mut();
        results
            .scroll
            .get_mut()
            .scroll_list(mouse, &mut results.selected)
    }

    fn selection_visible(&self) -> bool {
        self.row_visible(self.current().selected)
    }

    fn row_visible(&self, row: usize) -> bool {
        self.hits.borrow().iter().any(|hit| {
            matches!(hit.target, Target::Row(index) if index == row) && !hit.area.is_empty()
        })
    }

    pub(in crate::workspace) fn visible_paper(&self) -> Option<&Paper> {
        if !self.selection_visible() {
            return None;
        }
        self.selected()
    }

    fn toggle_filter(&mut self, initial: bool) {
        let only = !self.readable_only.unwrap_or(initial);
        self.readable_only = Some(only);
        self.references.filter(only);
        self.cited_by.filter(only);
        self.hits.get_mut().clear();
    }
}

impl Workspace {
    pub(in crate::workspace) fn click_reader_citation(&mut self, point: Position) {
        let target = self
            .citations
            .hits
            .borrow()
            .iter()
            .find(|hit| hit.area.contains(point))
            .map(|hit| hit.target);
        match target {
            Some(Target::Key(key)) => {
                self.reader_citation_key(key.into());
            }
            Some(Target::Row(index)) => {
                let results = self.citations.current_mut();
                let activate = index == results.selected || index == results.filtered.len();
                results.selected = index;
                if activate {
                    self.activate_citation_result();
                }
            }
            None => {}
        }
    }

    pub(in crate::workspace) fn reader_citation_key(&mut self, key: KeyEvent) -> bool {
        if !key.modifiers.is_empty() && key.modifiers != KeyModifiers::SHIFT {
            return false;
        }

        self.citations.notice = None;
        match key.code {
            KeyCode::Esc => self.focus_pane(Focus::Content),
            KeyCode::Left | KeyCode::Char('h') => self.select_direction(false),
            KeyCode::Right | KeyCode::Char('l') => self.select_direction(true),
            KeyCode::Char(' ') => self
                .citations
                .toggle_filter(!self.editor_settings.include_without_pdf),
            KeyCode::Char('+') => {
                let results = self.citations.current();
                let tail = results.filtered.len();
                if matches!(results.state, State::Loaded)
                    && results.next.is_some()
                    && self.citations.row_visible(tail)
                {
                    let results = self.citations.current_mut();
                    results.selected = tail;
                    results.scroll.get_mut().reveal_selection();
                    self.activate_citation_result();
                }
            }
            KeyCode::Enter => self.activate_citation_result(),
            KeyCode::Char('a') => self.open_actions(),
            KeyCode::Char('e' | crate::workspace::cite::KEY | 'n') => {
                let Some(paper) = self.citations.visible_paper().cloned() else {
                    return true;
                };
                match key.code {
                    KeyCode::Char(crate::workspace::cite::KEY) => self.open_citation(&paper),
                    KeyCode::Char('n') => self.edit_citation_note(paper),
                    _ => self.external_citation(&paper),
                }
            }
            code => {
                let results = self.citations.current_mut();
                let scroll = results.scroll.get_mut();
                let page = scroll
                    .visible_end(results.filtered.len())
                    .saturating_sub(scroll.start());
                let next = move_list_selection(code, results.selected, results.count(), page);
                if next == results.selected {
                    return false;
                }
                results.selected = next;
                results.scroll.get_mut().reveal_selection();
            }
        }
        true
    }

    fn select_direction(&mut self, incoming: bool) {
        if self.citations.incoming != incoming {
            self.cancel_reader_citations();
            self.citations.incoming = incoming;
        }
    }

    fn activate_citation_result(&mut self) {
        if !self.citations.selection_visible() {
            return;
        }

        let results = self.citations.current();
        let Some(row) = results.selected_row() else {
            if results.tail_action().is_some() {
                self.request_citations();
            }
            return;
        };

        let paper = row.paper.clone();
        if !readable(row) {
            self.citation_details(&paper);
        } else if !self.activate_edition(&paper.id) {
            self.open(paper);
        }
    }

    pub(in crate::workspace) fn edit_citation_note(&mut self, paper: Paper) {
        if self.flush_notes_before_leaving() {
            let reader = self.park_reader();
            self.edit_note_from(paper, reader);
        }
    }

    pub(in crate::workspace) fn citation_details(&mut self, paper: &Paper) {
        let unchecked = self.citations.current().rows.iter().any(|row| {
            row.paper.id == paper.id && row.availability == super::CitationAvailability::Unchecked
        });
        let status = if unchecked {
            "PDF unchecked"
        } else {
            "No readable PDF"
        };
        self.paper_information = Some(paper_information::Dialog::with_availability(paper, status));
    }

    pub(in crate::workspace) fn external_citation(&mut self, paper: &Paper) {
        if crate::paper_files::file_stem(&paper.id).is_err()
            || paper.id.source_url().is_empty()
            || open::that_detached(paper.id.source_url()).is_err()
        {
            self.citations.notice = Some("Could not open external link");
        }
    }
}
