use std::{cell::RefCell, fs, path::PathBuf};

use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::Line,
};

use crate::{
    scrollbar::{ListRows, ListScroll},
    theme,
    workspace::text::project_label,
};

pub(super) const MAX_ROWS: u16 = 4;

pub(super) fn resolve(folder: &str) -> Option<PathBuf> {
    if folder == "~" || folder.starts_with("~/") {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        if !home.is_absolute() {
            return None;
        }
        return Some(home.join(folder[1..].trim_start_matches('/')));
    }

    std::path::absolute(if folder.is_empty() { "." } else { folder }).ok()
}

fn split(typed: &str) -> (&str, &str) {
    let start = typed.rfind('/').map_or(0, |slash| slash + 1);
    typed.split_at(start)
}

struct Listing {
    directory: PathBuf,
    names: Vec<String>,
}

impl Listing {
    fn read(directory: PathBuf) -> Option<Self> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&directory).ok()?.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let directory = kind.is_dir() || (kind.is_symlink() && entry.path().is_dir());
            if directory && !name.chars().any(char::is_control) {
                names.push(format!("{name}/"));
            }
        }
        names.sort();
        Some(Self { directory, names })
    }
}

#[derive(Default)]
pub(super) struct Completion {
    listing: Option<Listing>,
    choices: Vec<String>,
    selected: Option<usize>,
    scroll: RefCell<ListScroll>,
    tab: Tab,
}

#[derive(Default, PartialEq)]
enum Tab {
    #[default]
    NextField,
    Complete,
    Browse,
}

pub(super) enum Action {
    Pass,
    Handled,
    Choose(String),
}

impl Completion {
    pub(super) fn refresh(&mut self, typed: &str) {
        self.selected = None;
        self.scroll = RefCell::default();
        self.choices.clear();
        self.tab = Tab::NextField;

        let (parent, prefix) = split(typed);
        // A complete directory needs a trailing slash to browse its children.
        if !prefix.is_empty() && prefix != "." && resolve(typed).is_some_and(|path| path.is_dir()) {
            return;
        }

        let Some(directory) = resolve(parent) else {
            return;
        };
        if prefix.is_empty()
            || self
                .listing
                .as_ref()
                .is_none_or(|cache| cache.directory != directory)
        {
            self.listing = Listing::read(directory);
        }
        let Some(listing) = &self.listing else {
            return;
        };

        let folded = prefix.to_lowercase();
        let mut other_case = Vec::new();
        for name in &listing.names {
            if name.starts_with('.') && !prefix.starts_with('.') {
                continue;
            }
            if name.starts_with(prefix) {
                self.choices.push(name.clone());
            } else if name.to_lowercase().starts_with(&folded) {
                other_case.push(name.clone());
            }
        }
        self.choices.extend(other_case);
        self.tab = match self.choices.len() {
            0 => Tab::NextField,
            1 => Tab::Complete,
            _ => Tab::Browse,
        };
    }

    pub(super) fn selected(&self) -> bool {
        self.selected.is_some()
    }

    pub(super) fn binding(&self) -> (&'static str, &'static str) {
        if self.selected() {
            return ("Enter", "Choose");
        }
        match self.tab {
            Tab::NextField => ("Tab", "Next field"),
            Tab::Complete => ("Tab", "Complete"),
            Tab::Browse => ("Tab", "Browse"),
        }
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
    }

    pub(super) fn rows(&self) -> u16 {
        self.choices.len().min(usize::from(MAX_ROWS)) as u16
    }

    fn choose(&mut self, typed: &str, index: usize) -> Action {
        let (parent, _) = split(typed);
        let name = &self.choices[index];
        let completed = if parent.is_empty() && name == "~/" {
            "./~/".to_owned()
        } else {
            format!("{parent}{name}")
        };

        self.refresh(&completed);
        if !self.choices.is_empty() {
            self.tab = Tab::Browse;
        }
        Action::Choose(completed)
    }

    pub(super) fn parent(&mut self, typed: &str) -> Action {
        let path = typed.trim_end_matches('/');
        if path.is_empty() {
            return Action::Handled;
        }

        // Keep ordinary aliases intact, but resolve trailing dots first.
        // Removing a literal ".." would descend instead of moving up.
        let (parent, child) = split(path);
        let directory = match child {
            "." | ".." => resolve(path).and_then(|dir| dir.canonicalize().ok()),
            _ if parent.is_empty() => resolve(path),
            _ => Some(PathBuf::from(path)),
        };
        let Some(directory) = directory.as_deref().and_then(|dir| dir.to_str()) else {
            return Action::Handled;
        };
        let (parent, child) = split(directory.trim_end_matches('/'));
        if parent.is_empty() {
            return Action::Handled;
        }

        self.refresh(parent);
        self.tab = Tab::Browse;
        self.selected = self
            .choices
            .iter()
            .position(|name| name.strip_suffix('/') == Some(child));
        Action::Choose(parent.to_owned())
    }

    pub(super) fn key(&mut self, typed: &str, code: KeyCode, visible: bool) -> Action {
        if !visible || self.choices.is_empty() {
            self.selected = None;
            return Action::Pass;
        }

        let count = self.choices.len();
        match code {
            KeyCode::Esc => *self = Self::default(),
            KeyCode::Tab if self.tab == Tab::NextField => return Action::Pass,
            KeyCode::Tab if self.tab == Tab::Complete => {
                let action = self.choose(typed, 0);
                // Only a single-match Tab completion hands the next Tab to Filename.
                self.tab = Tab::NextField;
                return action;
            }
            KeyCode::Tab | KeyCode::Down | KeyCode::Up => {
                let next = if code == KeyCode::Up {
                    self.selected
                        .and_then(|i| i.checked_sub(1))
                        .unwrap_or(count - 1)
                } else {
                    self.selected.map_or(0, |i| (i + 1) % count)
                };
                self.selected = Some(next);
                self.scroll.get_mut().reveal_selection();
                self.tab = Tab::Browse;
            }
            KeyCode::Enter | KeyCode::Right if let Some(index) = self.selected => {
                return self.choose(typed, index);
            }
            _ => return Action::Pass,
        }
        Action::Handled
    }

    pub(super) fn mouse(&mut self, typed: &str, mouse: MouseEvent, area: Rect) -> Action {
        let scroll = self.scroll.get_mut();
        let mut index = self.selected.unwrap_or_default();
        if scroll.scroll_list(mouse, &mut index) {
            self.selected = None;
            return Action::Handled;
        }

        let point = Position::new(mouse.column, mouse.row);
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) || !area.contains(point) {
            return Action::Pass;
        }

        let index = scroll.start() + usize::from(point.y - area.y);
        if index < self.choices.len() {
            return self.choose(typed, index);
        }
        Action::Handled
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect) {
        let mut scroll = self.scroll.borrow_mut();
        if area.is_empty() {
            scroll.clear_geometry();
            return;
        }

        let rows = ListRows::single_lines(self.choices.len(), area.height);
        let window = scroll.visible(&rows, self.selected);
        let body = rows.body(area);
        for (row, index) in body.rows().zip(window.clone()) {
            let width = usize::from(row.width.saturating_sub(2));
            let label = project_label(&self.choices[index], width);
            let line = theme::choice_line(Line::raw(label), self.selected == Some(index), true);
            frame.buffer_mut().set_style(row, line.style);
            frame.render_widget(line, row);
        }
        scroll.draw(frame, area, rows, window.start, true);
    }
}
