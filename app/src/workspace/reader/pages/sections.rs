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
    appendix: Option<usize>,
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

struct TitleLayout<'a> {
    label: &'a str,
    title: &'a str,
    indent: usize,
    width: usize,
}

impl Tree {
    fn new(mut entries: Vec<Section>) -> Self {
        let count = entries.len();
        let mut last_child = vec![None; count];
        for (index, entry) in entries.iter().enumerate() {
            if let Some(parent) = entry.parent {
                last_child[parent] = Some(index);
            }
        }

        let appendix = entries.iter().enumerate().position(|(index, entry)| {
            if entry.parent.is_some() {
                return false;
            }
            let (label, _) = split_title(&entry.title);
            matches!(entry.title.as_str(), "Appendix" | "Appendices")
                || entry.title.starts_with("Appendix ")
                || (label == "A"
                    && entries[index + 1..]
                        .iter()
                        .find(|next| next.parent.is_none())
                        .is_some_and(|next| split_title(&next.title).0 == "B"))
        });
        // Generated labels must not change which branches open by default.
        let numbered_appendix =
            appendix.is_some_and(|index| !section_identifier(&entries[index].title).is_empty());
        let numbered = numbered_appendix
            || entries.iter().any(|entry| {
                let (label, _) = split_title(&entry.title);
                label.starts_with(|ch: char| ch.is_ascii_digit())
            });
        number_sections(&mut entries, appendix);

        let mut tree = Self {
            appendix,
            entries,
            expanded: last_child
                .iter()
                .map(|child| !numbered && child.is_some())
                .collect(),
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
        if query.is_empty() {
            self.expand_current();
        }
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
        self.reveal_current();
    }

    pub(super) fn reveal_current(&mut self) {
        if !self.filter.is_empty() {
            if let Some(index) = self.visible_current() {
                self.selected = index;
                self.scroll.reveal_selection();
            }
            return;
        }
        self.selected = self.current.unwrap_or_default();
        self.expand_current();
        self.update_visible();
    }

    fn expand_current(&mut self) {
        let mut parent = self.current.and_then(|index| self.entries[index].parent);
        while let Some(index) = parent {
            self.expanded[index] = true;
            parent = self.entries[index].parent;
        }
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

    fn hover_rows(&self) -> impl Iterator<Item = (Rect, usize)> {
        self.hits
            .chunk_by(|left, right| left.1 == right.1)
            .map(|lines| {
                let (first, index, _) = lines[0];
                let last = lines[lines.len() - 1].0;
                (first.union(last), index)
            })
    }

    pub(super) fn paint_hover(&self, frame: &mut Frame, hover: &theme::Hover, clip: Rect) {
        let current = self.visible_current();
        for (row, index) in self.hover_rows() {
            let row = row.intersection(clip);
            if current == Some(index) {
                // The current title uses the accent color, even when it also has keyboard focus.
                hover.paint(frame, row);
            } else {
                hover.paint_row(frame, row);
            }
        }
    }

    fn indent(&self, index: usize, available: usize) -> usize {
        let mut space = 0;
        let mut parent = self.entries[index].parent;
        while let Some(i) = parent {
            if space + 2 + 7 > available {
                break;
            }
            space += 2;
            parent = self.entries[i].parent;
        }
        space
    }

    fn group_rows(&self, index: usize, height: u16) -> usize {
        if height >= 3 && self.appendix == Some(index) && self.filter.is_empty() {
            2
        } else {
            0
        }
    }

    fn page_label(&self, index: usize) -> String {
        self.entries[index]
            .destination
            .map_or_else(|| "–".to_owned(), |target| target.page.to_string())
    }

    fn title_layout<'a>(&self, index: usize, text: &'a str, width: u16) -> TitleLayout<'a> {
        let (label, title) = split_title(text);
        let available =
            usize::from(width).saturating_sub(4 + self.page_label(index).chars().count());

        // Wrap the identifier with its title when a hanging indent would hide the text.
        if available < label_width(label) + 5 {
            return TitleLayout {
                label: "",
                title: text,
                indent: 0,
                width: available.max(1),
            };
        }

        let space = available - label_width(label);
        let indent = self.indent(index, space);
        TitleLayout {
            label,
            title,
            indent,
            width: space - indent,
        }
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
                    let TitleLayout { title, width, .. } =
                        self.title_layout(index, &entry.title, area.width);
                    textwrap::wrap(title, width)
                        .into_iter()
                        .map(|line| line.into_owned())
                        .collect()
                })
                .collect();
        }
        let heights = self
            .visible
            .iter()
            .map(|&index| self.titles[index].len() + self.group_rows(index, area.height));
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
            if self.group_rows(index, body.height) > 0 {
                let rule = format!(" {}", "─".repeat(body.width.saturating_sub(1).into()));
                let group = [
                    Line::styled(rule, theme::DIVIDER),
                    Line::styled(" APPENDICES", theme::muted()),
                ];
                for line in group.into_iter().skip(skip) {
                    let Some(row) = lines.next() else { return };
                    frame.render_widget(line, row);
                }
                skip = skip.saturating_sub(2);
            }
            let selected = focused && self.selected == index;
            let mut style = if selected || (!focused && current == Some(index)) {
                theme::selected_control(theme::TEXT)
            } else {
                Style::new().fg(theme::TEXT)
            };
            if current == Some(index) {
                style = style.fg(theme::ACCENT).bold();
            }

            let TitleLayout { label, indent, .. } =
                self.title_layout(index, &self.entries[index].title, body.width);
            for (offset, title) in self.titles[index].iter().enumerate().skip(skip) {
                let Some(area) = lines.next() else { return };
                let first = offset == 0;
                let x = area.x + 1 + indent as u16;
                let disclosure = Rect::new(x, area.y, 2, 1);
                let arrow = if !first || !self.filter.is_empty() || self.last_child[index].is_none()
                {
                    " "
                } else if self.expanded[index] {
                    "▾"
                } else {
                    "▸"
                };

                let number = if first { label } else { "" };
                let line = Line::from(vec![
                    Span::raw(" ".repeat(indent + 1)),
                    Span::styled(format!("{arrow} "), theme::muted()),
                    Span::styled(
                        format!("{number:<width$}", width = label_width(label)),
                        theme::ACCENT,
                    ),
                    Span::raw(title.as_str()),
                ]);
                frame.buffer_mut().set_style(area, style);
                frame.render_widget(line, area);
                if first {
                    let color = if current == Some(index) {
                        theme::ACCENT
                    } else {
                        theme::MUTED
                    };
                    frame.render_widget(
                        Line::from(Span::styled(self.page_label(index), color)).right_aligned(),
                        area,
                    );
                }
                let hit = if first { disclosure } else { Rect::default() };
                self.hits.push((area, index, hit));
            }
            skip = 0;
        }
    }
}

// Number the complete drawer copy once, before filtering or folding changes the visible rows.
fn number_sections(entries: &mut [Section], appendix: Option<usize>) {
    let root = entries.len();
    let mut counters = vec![0_usize; root + 1];
    for index in 0..root {
        let (previous, remaining) = entries.split_at_mut(index);
        let entry = &mut remaining[0];
        let ordinal = &mut counters[entry.parent.unwrap_or(root)];
        if appendix == Some(index) {
            *ordinal = 0;
        }
        *ordinal += 1;

        let appendix_root = entry.parent.is_none() && appendix.is_some_and(|start| index >= start);
        let label = section_identifier(&entry.title);
        // An initial article in "A survey" is not an appendix identifier.
        if !label.is_empty() && (appendix_root || label != "A") {
            if let Some(number) = label.rsplit('.').next().and_then(|part| part.parse().ok()) {
                *ordinal = number;
            } else if appendix_root {
                *ordinal = usize::from(label.as_bytes()[0] - b'A') + 1;
            }
            continue;
        }

        let number = if let Some(parent) = entry.parent {
            let prefix = section_identifier(&previous[parent].title);
            if prefix.is_empty() {
                continue;
            }
            format!("{prefix}.{ordinal}")
        } else if appendix_root && *ordinal <= 26 {
            char::from(b'A' + (*ordinal - 1) as u8).to_string()
        } else {
            ordinal.to_string()
        };

        // Bound paths in deeply nested outlines to the renderer's identifier budget.
        if number.len() <= MAX_LABEL_LEN {
            entry.title = format!("{number} {}", entry.title);
        }
    }
}

const MAX_LABEL_LEN: usize = 10;

fn section_identifier(title: &str) -> &str {
    if let Some(letter) = title.strip_prefix("Appendix ")
        && letter.len() == 1
        && letter.as_bytes()[0].is_ascii_uppercase()
    {
        return letter;
    }
    split_title(title).0
}

// Preserve bookmark text unless it has a recognizable section identifier.
fn split_title(title: &str) -> (&str, &str) {
    let text = title.strip_prefix("Appendix ").unwrap_or(title);
    let Some((prefix, rest)) = text.split_once(char::is_whitespace) else {
        return ("", title);
    };
    let label = prefix.trim_end_matches(['.', ':']);
    let mut parts = label.split('.');
    let first = parts.next().unwrap_or_default();
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit());
    let letter = first.len() == 1 && first.as_bytes()[0].is_ascii_uppercase();
    if label.len() <= MAX_LABEL_LEN
        && (letter || numeric(first))
        && parts.all(numeric)
        && !rest.trim().is_empty()
    {
        return (label, rest.trim_start());
    }
    ("", title)
}

fn label_width(label: &str) -> usize {
    if label.is_empty() {
        0
    } else {
        label.len().max(2) + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_numbers_follow_the_original_hierarchy_and_survive_filtering() {
        let entries = [
            ("Introduction", None),
            ("Our contributions", Some(0)),
            ("Related work", Some(0)),
            ("A survey", None),
            ("4 Results", None),
            ("4.2 Tests", Some(4)),
            ("Controls", Some(4)),
            ("Details", Some(6)),
            ("Conclusion", None),
            ("Appendix Proofs", None),
            ("Estimates", Some(9)),
            ("Tables", None),
            ("Appendix D", None),
            ("Examples", Some(12)),
        ]
        .into_iter()
        .map(|(title, parent)| Section {
            title: title.to_owned(),
            parent,
            destination: None,
        })
        .collect();

        let mut tree = Tree::new(entries);
        let titles: Vec<_> = tree
            .entries
            .iter()
            .map(|entry| entry.title.as_str())
            .collect();
        assert_eq!(
            titles,
            [
                "1 Introduction",
                "1.1 Our contributions",
                "1.2 Related work",
                "2 A survey",
                "4 Results",
                "4.2 Tests",
                "4.3 Controls",
                "4.3.1 Details",
                "5 Conclusion",
                "A Appendix Proofs",
                "A.1 Estimates",
                "B Tables",
                "Appendix D",
                "D.1 Examples",
            ]
        );

        tree.filter("4.3");
        assert_eq!(tree.visible, [6, 7]);
        tree.filter("estimates");
        assert_eq!(tree.visible, [10]);
        assert_eq!(tree.entries[10].title, "A.1 Estimates");
    }

    #[test]
    fn numbered_outline_follows_nested_appendices_and_keeps_headings_out_of_hits() {
        let entries = [
            ("1 Introduction", None),
            ("A Methods", None),
            ("A.1 Measurements in shallow water", Some(1)),
            ("B Results", None),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (title, parent))| Section {
            title: title.to_owned(),
            parent,
            destination: Some(Destination {
                page: index + 1,
                left: 0.0,
                top: 0.0,
            }),
        })
        .collect();
        let mut tree = Tree::new(entries);
        assert_eq!(tree.visible, [0, 1, 3]);
        tree.filter("Methods");
        tree.follow(
            ReadingPosition {
                page: 3,
                ..Default::default()
            },
            0.0,
        );
        tree.filter("");
        assert_eq!(tree.visible_current(), Some(2));
        assert_eq!(tree.selected, 2);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(28, 10)).unwrap();
        terminal
            .draw(|frame| tree.draw(frame, frame.area(), true))
            .unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains("APPENDICES"), "{screen}");
        assert!(screen.contains("A.1 Measurements"), "{screen}");
        assert!(tree.click(Position::new(3, 2)).is_none());
        assert_eq!(tree.selected, 2);
        assert_eq!(tree.click(Position::new(10, 5)).unwrap().page, 3);
    }

    #[test]
    fn narrow_outline_wraps_the_identifier_without_losing_the_title() {
        let mut tree = Tree::new(vec![Section {
            title: "1.2.3.4 Methods".to_owned(),
            parent: None,
            destination: Some(Destination {
                page: 3,
                left: 0.0,
                top: 0.0,
            }),
        }]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(10, 8)).unwrap();
        terminal
            .draw(|frame| tree.draw(frame, frame.area(), true))
            .unwrap();

        let screen = terminal.backend().to_string();
        assert!(screen.contains("Metho"), "{screen}");
        assert!(screen.contains("ds"), "{screen}");
        let last = tree.hits.last().unwrap().0;
        assert_eq!(tree.click(Position::new(3, last.y)).unwrap().page, 3);
    }

    #[test]
    fn tiny_outline_prioritizes_the_selected_appendix_over_the_heading() {
        for height in [1, 2] {
            let entries = ["1 Introduction", "A Methods", "B Results"]
                .into_iter()
                .enumerate()
                .map(|(index, title)| Section {
                    title: title.to_owned(),
                    parent: None,
                    destination: Some(Destination {
                        page: index + 1,
                        left: 0.0,
                        top: 0.0,
                    }),
                })
                .collect();
            let mut tree = Tree::new(entries);
            tree.key(KeyCode::Down);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(28, height)).unwrap();
            terminal
                .draw(|frame| tree.draw(frame, frame.area(), true))
                .unwrap();

            let screen = terminal.backend().to_string();
            assert!(screen.contains("Methods"), "{screen}");
            let row = tree.hits.iter().find(|hit| hit.1 == 1).unwrap().0;
            let point = Position::new(7, row.y);
            assert_eq!(
                terminal.backend().buffer()[point].bg,
                theme::selected_control(theme::TEXT).bg.unwrap()
            );
            assert_eq!(tree.click(point).unwrap().page, 2);
        }
    }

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

        let hover_rows: Vec<_> = tree.hover_rows().map(|(area, _)| area).collect();
        assert_eq!(hover_rows.len(), 3);
        let northern = hover_rows[1];
        assert!(northern.height > 1);
        assert_eq!(northern.bottom(), hover_rows[2].top());

        let last_line = Position::new(5, northern.bottom() - 1);
        assert_eq!(tree.click(last_line).unwrap().page, 4);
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
        assert_eq!(tree.entries[1023].title, "1023");
        assert!(tree.indent(1023, 10) <= 3);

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
