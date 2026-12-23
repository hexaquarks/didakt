use std::{
    io,
    sync::mpsc::{Receiver, TryRecvError},
};

use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
};

use crate::{
    library::ReadingPosition,
    pdf::{
        PdfDocument,
        outline::{self, Destination, Section},
    },
    scrollbar::{ListRows, ListScroll},
    theme,
    workspace::{
        sidebar::{guide_style, tree_branch},
        text::truncate,
    },
};

#[derive(Default)]
pub(super) enum Sections {
    #[default]
    Idle,
    Loading(Receiver<io::Result<Vec<Section>>>),
    Ready(Tree),
    Failed,
}

impl Sections {
    pub(super) fn poll(&mut self) -> bool {
        let Self::Loading(receiver) = self else {
            return false;
        };
        *self = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(Ok(entries)) => Self::Ready(Tree::new(entries)),
            _ => Self::Failed,
        };
        true
    }

    pub(super) fn handles(code: KeyCode) -> bool {
        matches!(
            code,
            KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Char('h' | 'j' | 'k' | 'l')
                | KeyCode::Enter
        )
    }

    pub(super) fn key(&mut self, code: KeyCode) -> Option<Destination> {
        if let Self::Ready(tree) = self {
            return tree.key(code);
        }
        if matches!(self, Self::Failed) && code == KeyCode::Enter {
            *self = Self::Idle;
        }
        None
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        list: Rect,
        document: &PdfDocument,
        position: ReadingPosition,
        focused: bool,
    ) {
        if matches!(self, Self::Idle) {
            *self = match outline::load(document) {
                Ok(receiver) => Self::Loading(receiver),
                Err(_) => Self::Failed,
            };
        }

        let message = match self {
            Self::Ready(tree) if !tree.entries.is_empty() => {
                tree.draw(frame, list, position, focused);
                return;
            }
            Self::Ready(_) => "No sections",
            Self::Failed => "Load failed",
            _ => "Loading…",
        };
        frame.render_widget(Line::styled(message, theme::muted()).centered(), list);
    }
}

pub(super) struct Tree {
    entries: Vec<Section>,
    last_child: Vec<Option<usize>>,
    expanded: Vec<bool>,
    visible: Vec<usize>,
    selected: usize,
    current: Option<usize>,
    last_position: Option<ReadingPosition>,
    pub(super) scroll: ListScroll,
    hits: Vec<(Rect, usize, u16)>,
}

impl Tree {
    fn new(entries: Vec<Section>) -> Self {
        let count = entries.len();
        let mut last_child = vec![None; count];
        for (index, entry) in entries.iter().enumerate() {
            if let Some(parent) = entry.parent {
                last_child[parent] = Some(index);
            }
        }

        let mut tree = Self {
            entries,
            last_child,
            expanded: vec![false; count],
            visible: Vec::new(),
            selected: 0,
            current: None,
            last_position: None,
            scroll: ListScroll::default(),
            hits: Vec::new(),
        };
        tree.update_visible();
        tree
    }

    fn update_visible(&mut self) {
        self.visible.clear();
        let mut shown = vec![false; self.entries.len()];
        for (index, entry) in self.entries.iter().enumerate() {
            if entry
                .parent
                .is_none_or(|parent| shown[parent] && self.expanded[parent])
            {
                shown[index] = true;
                self.visible.push(index);
            }
        }
        self.scroll.reveal_selection();
    }

    fn follow(&mut self, position: ReadingPosition) {
        if self.last_position.replace(position) == Some(position) {
            return;
        }

        let current = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let target = entry.destination?;
                let source = target.position();
                let row = if position.pdf_scroll_page_rows == 0 {
                    source.pdf_scroll_row
                } else {
                    let scaled =
                        u64::from(source.pdf_scroll_row) * u64::from(position.pdf_scroll_page_rows);
                    (scaled / u64::from(source.pdf_scroll_page_rows)) as u32
                };
                let reached = (target.page, row) <= (position.page, position.pdf_scroll_row);
                reached.then_some((target.page, source.pdf_scroll_row, index))
            })
            .max()
            .map(|(_, _, index)| index);

        if self.current == current {
            return;
        }
        self.current = current;
        self.selected = current.unwrap_or_default();
        let mut parent = self.entries[self.selected].parent;
        while let Some(index) = parent {
            self.expanded[index] = true;
            parent = self.entries[index].parent;
        }
        self.update_visible();
    }

    fn visible_current(&self) -> Option<usize> {
        let mut index = self.current?;
        while self.visible.binary_search(&index).is_err() {
            index = self.entries[index].parent?;
        }
        Some(index)
    }

    fn toggle(&mut self) {
        if self.last_child[self.selected].is_some() {
            self.expanded[self.selected] = !self.expanded[self.selected];
            self.update_visible();
        }
    }

    pub(super) fn key(&mut self, code: KeyCode) -> Option<Destination> {
        let row = self.visible.binary_search(&self.selected).ok()?;
        let entry = &self.entries[self.selected];
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.selected = *self.visible.get(row + 1)?,
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.visible[row.saturating_sub(1)],
            KeyCode::Right | KeyCode::Char('l') => {
                if self.expanded[self.selected] {
                    self.selected += 1;
                } else {
                    self.toggle();
                }
            }
            KeyCode::Left | KeyCode::Char('h') => {
                if self.expanded[self.selected] {
                    self.toggle();
                } else if let Some(parent) = entry.parent {
                    self.selected = parent;
                }
            }
            KeyCode::Enter if entry.destination.is_some() => return entry.destination,
            KeyCode::Enter => self.toggle(),
            _ => return None,
        }
        self.scroll.reveal_selection();
        None
    }

    pub(super) fn click(&mut self, point: Position) -> Option<Destination> {
        let &(_, index, arrow) = self.hits.iter().find(|(area, _, _)| area.contains(point))?;
        self.selected = index;
        if point.x == arrow && self.last_child[index].is_some() {
            self.toggle();
            return None;
        }
        self.key(KeyCode::Enter)
    }

    fn guides(&self, index: usize, width: usize) -> String {
        const STEP: usize = 2;
        const MIN_TITLE: usize = 7;
        let mut guides = Vec::new();
        let mut child = index;
        while let Some(parent) = self.entries[child].parent {
            if (guides.len() + 1) * STEP + MIN_TITLE > width {
                break;
            }
            let last = self.last_child[parent] == Some(child);
            let branch = tree_branch(child == index, last);
            guides.push(format!("{branch:<STEP$}"));
            child = parent;
        }
        guides.reverse();
        guides.concat()
    }

    fn draw(&mut self, frame: &mut Frame, list: Rect, position: ReadingPosition, focused: bool) {
        self.follow(position);
        self.hits.clear();
        let rows = ListRows::single_lines(self.visible.len(), list.height);
        let body = rows.body(list);
        let selected = self.visible.binary_search(&self.selected).ok();
        let range = self.scroll.visible(&rows, selected);
        self.scroll.draw(frame, list, rows, range.start, focused);

        let current = self.visible_current();
        for (area, &index) in body.rows().zip(&self.visible[range]) {
            let entry = &self.entries[index];
            let current = current == Some(index);
            let selected = focused && self.selected == index;
            let mut style = Style::new().fg(theme::TEXT);
            if selected {
                style = theme::selected_control(theme::TEXT);
            }
            if current {
                style = style.fg(theme::ACCENT).bold();
            }
            frame.buffer_mut().set_style(area, style);

            let page = entry
                .destination
                .map_or_else(|| "–".to_string(), |target| target.page.to_string());
            let available = usize::from(area.width).saturating_sub(page.len() + 4);
            let guides = self.guides(index, available);
            let indent = Line::raw(&guides[..]).width();
            let title = truncate(&entry.title, available.saturating_sub(indent));
            let arrow = if self.last_child[index].is_none() {
                " "
            } else if self.expanded[index] {
                "▾"
            } else {
                "▸"
            };

            let marker = if current { "›" } else { " " };
            let line = Line::from(vec![
                marker.into(),
                Span::styled(guides, guide_style()),
                format!("{arrow} {title}").into(),
            ]);
            frame.render_widget(line, area);
            frame.render_widget(Line::raw(page).right_aligned(), area);
            self.hits.push((area, index, area.x + 1 + indent as u16));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deeply_nested_groups_follow_and_collapse_without_recursive_traversal() {
        let mut entries: Vec<_> = (0_usize..1024)
            .map(|index| Section {
                title: index.to_string(),
                parent: index.checked_sub(1),
                destination: None,
            })
            .collect();
        entries.last_mut().unwrap().destination = Some(Destination {
            page: 1,
            top: 0.0,
            left: 0.0,
        });
        let mut tree = Tree::new(entries);
        tree.follow(ReadingPosition::default());
        assert_eq!(tree.selected, 1023);
        assert!(Line::raw(tree.guides(1023, 10)).width() <= 3);

        tree.key(KeyCode::Left);
        tree.key(KeyCode::Enter);
        assert_eq!(tree.visible.len(), 1023);
        assert_eq!(tree.visible_current(), Some(1022));
        tree.key(KeyCode::Right);
        tree.key(KeyCode::Right);
        assert_eq!(tree.key(KeyCode::Enter).unwrap().page, 1);
    }

    #[test]
    fn failed_and_obsolete_receivers_cannot_replace_a_new_outline() {
        let (old, receiver) = std::sync::mpsc::channel();
        let mut sections = Sections::Loading(receiver);
        assert!(!sections.poll());

        let (new, receiver) = std::sync::mpsc::channel();
        sections = Sections::Loading(receiver);
        assert!(old.send(Ok(Vec::new())).is_err());
        drop(new);
        assert!(sections.poll());
        assert!(matches!(sections, Sections::Failed));
    }
}
