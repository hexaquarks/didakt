use std::collections::HashSet;

use crossterm::event::{KeyCode, MouseEvent};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
};

use crate::{
    paper::{Paper, PaperId},
    theme,
    workspace::{sidebar::paper_count, terminal_icons},
};

use super::Cursor;

#[derive(Default)]
pub(super) struct Selection {
    cursor: Cursor<PaperId>,
    checked: HashSet<PaperId>,
}

impl Selection {
    pub(super) fn includes(&self, paper: &Paper) -> bool {
        self.checked.is_empty() || self.checked.contains(&paper.id)
    }

    pub(super) fn summary(&self, total: usize) -> String {
        if self.checked.is_empty() {
            format!("Entire project   {}", paper_count(total))
        } else {
            format!(
                "Selection   {} of {}",
                self.checked.len(),
                paper_count(total)
            )
        }
    }

    fn rows<'a>(&self, papers: &'a [Paper]) -> Vec<(PaperId, Line<'a>)> {
        let repeated = Paper::repeated_titles(papers.iter());
        papers
            .iter()
            .map(|paper| {
                let line = Line::from(vec![
                    terminal_icons::checkbox(self.checked.contains(&paper.id)),
                    Span::styled(
                        paper.identifier_prefix(repeated.contains(&paper.title)),
                        theme::muted(),
                    ),
                    Span::raw(&paper.title),
                ]);
                (paper.id.clone(), line)
            })
            .collect()
    }

    fn toggle(&mut self, id: PaperId) {
        if !self.checked.remove(&id) {
            self.checked.insert(id);
        }
    }

    pub(super) fn key(&mut self, key: KeyCode, papers: &[Paper]) {
        let rows = self.rows(papers);
        if key == KeyCode::Char(' ') {
            if let Some(id) = self.cursor.selected(&rows) {
                self.toggle(id.clone());
            }
        } else {
            self.cursor.select_key(key, &rows);
        }
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent, papers: &[Paper]) {
        if let Some(id) = self.cursor.dialog_mouse(mouse, &self.rows(papers)) {
            self.toggle(id);
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect, papers: &[Paper]) {
        self.cursor.draw(frame, area, &self.rows(papers), true);
    }

    pub(super) fn labels_fit(&self, area: Rect) -> bool {
        self.cursor.labels_fit(area, terminal_icons::CHECKBOX_WIDTH)
    }

    pub(super) fn hover(&self, frame: &mut Frame, hover: &theme::Hover) {
        self.cursor.hover_rows(frame, hover);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::projects::tests::paper;
    use std::num::NonZeroU32;

    #[test]
    fn checked_editions_survive_reordering_and_clearing_restores_the_whole_project() {
        let mut papers = [
            paper("Study", NonZeroU32::MIN),
            paper("Study", NonZeroU32::new(2).unwrap()),
        ];
        let mut selection = Selection::default();
        selection.key(KeyCode::Down, &papers);
        selection.key(KeyCode::Char(' '), &papers);
        papers.reverse();

        assert!(selection.includes(&papers[0]));
        assert!(!selection.includes(&papers[1]));
        selection.key(KeyCode::Char(' '), &papers);
        assert!(papers.iter().all(|paper| selection.includes(paper)));
        assert_eq!(selection.summary(2), "Entire project   2 papers");
    }
}
