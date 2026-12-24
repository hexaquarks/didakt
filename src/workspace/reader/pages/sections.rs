use std::{
    io,
    sync::mpsc::{Receiver, TryRecvError},
};

use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Position, Rect, Size},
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
    workspace::sidebar::{guide_style, tree_branch},
};

#[derive(Default)]
pub(super) enum Sections {
    #[default]
    Idle,
    Loading(Receiver<io::Result<Vec<Section>>>),
    Ready(Box<Tree>),
    Failed,
}

impl Sections {
    pub(super) fn poll(&mut self) -> bool {
        let Self::Loading(receiver) = self else {
            return false;
        };
        *self = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(Ok(entries)) => Self::Ready(Box::new(Tree::new(entries))),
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
        anchor: (ReadingPosition, f64),
        focused: bool,
        query: &str,
    ) {
        if matches!(self, Self::Idle) {
            *self = match outline::load(document) {
                Ok(receiver) => Self::Loading(receiver),
                Err(_) => Self::Failed,
            };
        }

        let message = match self {
            Self::Ready(tree) if !tree.entries.is_empty() => {
                tree.follow(anchor.0, anchor.1);
                tree.filter(query);
                if !tree.visible.is_empty() {
                    tree.draw(frame, list, focused);
                    return;
                }
                "No matching sections"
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
    filter: String,
    selected: usize,
    current: Option<usize>,
    last_position: Option<(ReadingPosition, f64)>,
    wrapped_width: u16,
    list_size: Option<Size>,
    titles: Vec<Vec<String>>,
    pub(super) scroll: ListScroll,
    hits: Vec<(Rect, usize, Rect)>,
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
            expanded: last_child.iter().map(Option::is_some).collect(),
            last_child,
            filter: String::new(),
            visible: Vec::new(),
            selected: 0,
            current: None,
            last_position: None,
            wrapped_width: 0,
            list_size: None,
            titles: Vec::new(),
            scroll: ListScroll::default(),
            hits: Vec::new(),
        };
        tree.update_visible();
        tree
    }

    pub(super) fn filter(&mut self, query: &str) {
        if self.filter == query {
            return;
        }
        query.clone_into(&mut self.filter);
        self.hits.clear();
        self.scroll = ListScroll::default();
        self.update_visible();
        self.selected = self
            .visible_current()
            .or_else(|| self.visible.first().copied())
            .unwrap_or_default();
    }

    fn update_visible(&mut self) {
        self.visible.clear();
        self.list_size = None;
        if !self.filter.is_empty() {
            let needle = self.filter.to_lowercase();
            for (index, entry) in self.entries.iter().enumerate() {
                if entry.title.to_lowercase().contains(&needle) {
                    self.visible.push(index);
                }
            }
            return;
        }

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

    fn follow(&mut self, position: ReadingPosition, left: f64) {
        let viewport = (position, left);
        if self.last_position.replace(viewport) == Some(viewport) {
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
                let distance = (target.left - left).abs();
                let location = (target.page, source.pdf_scroll_row);
                reached.then_some((location, distance, index))
            })
            // Same-row destinations in separate columns share a reading position.
            .max_by(|(a, dx_a, _), (b, dx_b, _)| a.cmp(b).then_with(|| dx_b.total_cmp(dx_a)))
            .map(|(_, _, index)| index);

        if self.current == current {
            return;
        }
        self.current = current;
        if !self.filter.is_empty() {
            if let Some(index) = self.visible_current() {
                self.selected = index;
                self.scroll.reveal_selection();
            }
            return;
        }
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
        if self.filter.is_empty() && self.last_child[self.selected].is_some() {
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
            KeyCode::Right | KeyCode::Char('l') if self.filter.is_empty() => {
                if self.expanded[self.selected] {
                    self.selected += 1;
                } else {
                    self.toggle();
                }
            }
            KeyCode::Left | KeyCode::Char('h') if self.filter.is_empty() => {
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
        if self.filter.is_empty() && arrow.contains(point) && self.last_child[index].is_some() {
            self.toggle();
            return None;
        }
        self.key(KeyCode::Enter)
    }

    fn guides(&self, index: usize, width: usize, first: bool) -> String {
        const STEP: usize = 2;
        const MIN_TITLE: usize = 7;
        let mut guides = Vec::new();
        let mut child = index;
        while let Some(parent) = self.entries[child].parent {
            if (guides.len() + 1) * STEP + MIN_TITLE > width {
                break;
            }
            let last = self.last_child[parent] == Some(child);
            let branch = tree_branch(first && child == index, last);
            guides.push(format!("{branch:<STEP$}"));
            child = parent;
        }
        guides.reverse();
        guides.concat()
    }

    fn page_label(&self, index: usize) -> String {
        self.entries[index]
            .destination
            .map_or_else(|| "–".to_owned(), |target| target.page.to_string())
    }

    fn title_space(&self, index: usize, width: u16) -> usize {
        // Leave room for the marker, disclosure, gap and right-aligned page.
        usize::from(width).saturating_sub(4 + self.page_label(index).chars().count())
    }

    fn rows(&mut self, area: Rect) -> ListRows {
        // Reuse line breaks during scrolling, navigation and asynchronous repaints.
        if self.titles.is_empty() || self.wrapped_width != area.width {
            self.wrapped_width = area.width;
            self.titles = self
                .entries
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    let available = self.title_space(index, area.width);
                    let guides = self.guides(index, available, true);
                    let width = available.saturating_sub(Line::raw(guides).width()).max(1);
                    textwrap::wrap(&entry.title, width)
                        .into_iter()
                        .map(|line| line.into_owned())
                        .collect()
                })
                .collect();
        }
        let heights = self.visible.iter().map(|&index| self.titles[index].len());
        ListRows::new(heights, area.height).with_clipped_records()
    }

    fn draw(&mut self, frame: &mut Frame, list: Rect, focused: bool) {
        self.hits.clear();
        let mut area = list;
        if self.list_size == Some(list.as_size()) {
            area.width = self.wrapped_width;
        }
        self.list_size = Some(list.as_size());

        let mut rows = self.rows(area);
        let body = rows.body(list);
        if body.width != area.width {
            rows = self.rows(body);
        }

        let selected = self.visible.binary_search(&self.selected).ok();
        let range = self.scroll.visible_with_partial_tail(&rows, selected);
        self.scroll.draw(frame, list, rows, range.start, focused);

        let current = self.visible_current();
        let mut skip = self.scroll.position().skipped_lines;
        let mut lines = body.rows();
        for &index in &self.visible[range] {
            let selected = focused && self.selected == index;
            let mut style = if selected {
                theme::selected_control(theme::TEXT)
            } else {
                Style::new().fg(theme::TEXT)
            };
            if current == Some(index) {
                style = style.fg(theme::ACCENT).bold();
            }

            let available = self.title_space(index, body.width);
            for (offset, title) in self.titles[index].iter().enumerate().skip(skip) {
                let Some(area) = lines.next() else { return };
                let first = offset == 0;
                let guides = self.guides(index, available, first);
                let x = area.x + 1 + Line::raw(guides.as_str()).width() as u16;
                let disclosure = Rect::new(x, area.y, 2, 1);
                let arrow = if !first || !self.filter.is_empty() || self.last_child[index].is_none()
                {
                    " "
                } else if self.expanded[index] {
                    "▾"
                } else {
                    "▸"
                };

                let marker = if first && current == Some(index) {
                    "›"
                } else {
                    " "
                };
                let line = Line::from(vec![
                    marker.into(),
                    Span::styled(guides, guide_style()),
                    format!("{arrow} {title}").into(),
                ]);
                frame.buffer_mut().set_style(area, style);
                frame.render_widget(line, area);
                if first {
                    frame.render_widget(Line::raw(self.page_label(index)).right_aligned(), area);
                }
                let hit = if first { disclosure } else { Rect::default() };
                self.hits.push((area, index, hit));
            }
            skip = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_children_retain_distinct_titles_and_click_targets() {
        let entries = [
            "Survey",
            "Seasonal coverage at the northern coast",
            "Seasonal coverage at the southern coast",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, title)| Section {
            title: title.to_owned(),
            parent: (index != 0).then_some(0),
            destination: Some(Destination {
                page: 4,
                top: 0.0,
                left: 0.0,
            }),
        })
        .collect();
        let mut tree = Tree::new(entries);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(21, 12)).unwrap();
        let draw = |frame: &mut Frame, tree: &mut Tree| tree.draw(frame, frame.area(), true);
        terminal.draw(|frame| draw(frame, &mut tree)).unwrap();

        let screen = terminal.backend().to_string();
        assert!(
            screen.contains("northern") && screen.contains("southern"),
            "{screen}"
        );
        assert_eq!(tree.click(Position::new(5, 2)).unwrap().page, 4);
        assert_eq!(tree.selected, 1);
    }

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
        tree.follow(ReadingPosition::default(), 0.0);
        assert_eq!(tree.selected, 1023);
        assert!(Line::raw(tree.guides(1023, 10, true)).width() <= 3);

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
