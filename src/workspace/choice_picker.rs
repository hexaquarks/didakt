use std::cell::Cell;

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::{Line, Span},
};

use super::{
    Workspace,
    all_notes::{Kind, Sort},
    library::browser::ProjectSort,
    list::{Cursor, RowLayout},
    text::project_label,
    view,
};
use crate::{
    discovery::{Feed, PublicationWindow},
    projects::ProjectId,
    theme,
};

// Leave a gap below the title even for a two-option list.
const MIN_DIALOG_HEIGHT: u16 = 8;
const MAX_VISIBLE_OPTIONS: usize = 15;
// Two borders, the gap below the title, a rule and the footer.
const DIALOG_ROWS: u16 = 5;
const MARKER_WIDTH: u16 = 2;
const POINTER_WIDTH: u16 = 2;
const BUTTON_GAP: u16 = 2;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Choice {
    NoteType(Kind),
    Project(Option<ProjectId>),
    NoteOrder(Sort),
    PaperOrder(ProjectSort),
    Feed(Feed),
    Date(PublicationWindow),
    Trending(Option<Feed>),
}

pub(super) struct Picker {
    title: &'static str,
    current: Choice,
    options: Vec<(Choice, String)>,
    cursor: Cursor<Choice>,
    controls: Cell<Controls>,
}

#[derive(Default, Clone, Copy)]
struct Controls {
    screen: Rect,
    dialog: Rect,
    select: Rect,
    cancel: Rect,
    labels_visible: bool,
}

enum Action {
    Cancel,
    Select(Choice),
}

impl Picker {
    pub(super) fn new(
        title: &'static str,
        current: Choice,
        options: impl IntoIterator<Item = (Choice, String)>,
    ) -> Self {
        Self {
            title,
            current,
            options: options.into_iter().collect(),
            cursor: Cursor::with_selection(current),
            controls: Cell::default(),
        }
    }

    fn selected(&self) -> Option<Action> {
        self.cursor
            .selected(&self.options)
            .copied()
            .map(Action::Select)
    }

    fn handle(&mut self, event: Event, screen: Rect) -> Option<Action> {
        let controls = self.controls.get();
        let visible = screen == controls.screen && controls.labels_visible;
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                match (key.code, key.modifiers) {
                    (KeyCode::Esc, _) => return Some(Action::Cancel),
                    (KeyCode::Enter, KeyModifiers::NONE)
                        if visible && key.kind == KeyEventKind::Press =>
                    {
                        return self.selected();
                    }
                    (KeyCode::Tab, KeyModifiers::NONE) => {
                        self.cursor.select_key(KeyCode::Down, &self.options)
                    }
                    (KeyCode::BackTab, _) | (KeyCode::Tab, KeyModifiers::SHIFT) => {
                        self.cursor.select_key(KeyCode::Up, &self.options);
                    }
                    (code, KeyModifiers::NONE) => self.cursor.select_key(code, &self.options),
                    _ => {}
                }
            }
            Event::Mouse(mouse) if screen == controls.screen => {
                let point = Position::new(mouse.column, mouse.row);
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    if controls.cancel.contains(point) || !controls.dialog.contains(point) {
                        return Some(Action::Cancel);
                    }
                    if visible && controls.select.contains(point) {
                        return self.selected();
                    }
                }

                if visible {
                    return self
                        .cursor
                        .dialog_mouse(mouse, &self.options)
                        .map(Action::Select);
                }
            }
            _ => {}
        }
        None
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let count = self.options.len().min(MAX_VISIBLE_OPTIONS) as u16;
        let height = (count + DIALOG_ROWS).max(MIN_DIALOG_HEIGHT);
        let area = frame.area().centered(
            Constraint::Length(view::CHECKLIST_WIDTH),
            Constraint::Length(height),
        );
        theme::draw_dialog(frame, area, self.title);

        let content = view::dialog_content(area);
        let [list, rule, footer] = view::shortcut_rows(content, u16::from(content.height > 1), 1);
        self.cursor.draw_rows(
            frame,
            list,
            &self.options,
            RowLayout { height: 1, gap: 0 },
            true,
            |frame, row, (choice, name), focused| {
                let marker = if self.current == *choice {
                    "● "
                } else {
                    "○ "
                };
                let available = row.width.saturating_sub(POINTER_WIDTH + MARKER_WIDTH);
                let label = project_label(name, usize::from(available));
                let line = Line::from(vec![Span::raw(marker), Span::raw(label)]);
                let line = theme::choice_line(line, focused, true);

                frame.buffer_mut().set_style(row, line.style);
                frame.render_widget(line, row);
            },
        );

        view::draw_footer_rule(frame, rule);
        let mut controls = Controls {
            screen: frame.area(),
            dialog: area,
            labels_visible: self.cursor.labels_fit(list, MARKER_WIDTH),
            ..Controls::default()
        };
        controls.draw_actions(frame, footer);
        self.controls.set(controls);
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let controls = self.controls.get();
        if controls.labels_visible {
            self.cursor.hover_rows(frame, hover);
        }
        hover.paint_all(frame, [controls.select, controls.cancel]);
    }
}

impl Controls {
    fn draw_actions(&mut self, frame: &mut Frame, area: Rect) {
        let mut x = area.x;
        let actions = [
            (&mut self.select, "Enter", "Select", true),
            (&mut self.cancel, "Esc", "Cancel", false),
        ];
        for (target, key, label, primary) in actions {
            if primary && !self.labels_visible {
                continue;
            }
            let line = theme::dialog_keys(&[(key, label)], primary);
            let width = line.width() as u16;
            if area.is_empty() || width > area.right().saturating_sub(x) {
                break;
            }

            *target = Rect::new(x, area.y, width, 1);
            frame.render_widget(line, *target);
            x += width + BUTTON_GAP;
        }
    }
}

impl Workspace {
    pub(super) fn handle_choice_picker(&mut self, event: Event, screen: Rect) -> bool {
        let Some(picker) = &mut self.choice_picker else {
            return false;
        };

        let Some(action) = picker.handle(event, screen) else {
            return true;
        };

        self.choice_picker = None;
        if let Action::Select(choice) = action {
            match choice {
                Choice::NoteType(kind) => self.all_notes.apply_kind(kind),
                Choice::Project(project) => self.all_notes.apply_project(project),
                Choice::NoteOrder(sort) => self.all_notes.apply_sort(sort),
                Choice::PaperOrder(sort) => self.apply_project_sort(sort),
                Choice::Feed(feed) => self.discovery.apply_sort(feed),
                Choice::Date(window) => self.discovery.apply_window(window),
                Choice::Trending(feed) => self.discovery.apply_trending(feed),
            }
        }
        true
    }
}
