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
    assistant::{Assistant, ExplanationLevel},
    discovery::{Feed, PublicationWindow},
    paper::PaperId,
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
const PAPER_PICKER_WIDTH: u16 = 96;

#[derive(Clone, Eq, PartialEq)]
pub(super) enum Choice {
    OpenPaper(PaperId),
    RecentPaper(uuid::Uuid),
    ExplanationLevel(Option<ExplanationLevel>),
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
    current: Option<Choice>,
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
            current: Some(current.clone()),
            options: options.into_iter().collect(),
            cursor: Cursor::with_selection(current),
            controls: Cell::default(),
        }
    }

    pub(super) fn papers(
        title: &'static str,
        options: impl Iterator<Item = (Choice, String)>,
    ) -> Option<Self> {
        let options: Vec<_> = options.collect();
        if options.is_empty() {
            return None;
        }

        Some(Self {
            title,
            current: None,
            options,
            cursor: Cursor::default(),
            controls: Cell::default(),
        })
    }

    pub(super) fn explanation_level(assistant: &Assistant) -> Self {
        let default = format!("Use Settings    {}", assistant.default_level.label());
        let inherit = (Choice::ExplanationLevel(None), default);
        let levels = ExplanationLevel::ALL.map(|level| {
            let description = match level {
                ExplanationLevel::Beginner => "Everyday language",
                ExplanationLevel::Novice => "Definitions and examples",
                ExplanationLevel::Intermediate => "Methods and assumptions",
                ExplanationLevel::Advanced => "Design choices and limitations",
                ExplanationLevel::Expert => "Technical details and uncertainty",
            };
            let label = format!("{:<16}{description}", level.label());
            (Choice::ExplanationLevel(Some(level)), label)
        });

        Self::new(
            "Explanation level for this chat",
            Choice::ExplanationLevel(assistant.level_override()),
            std::iter::once(inherit).chain(levels),
        )
    }

    fn selected(&self) -> Option<Action> {
        self.cursor
            .selected(&self.options)
            .cloned()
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
                    (KeyCode::Char(direction @ ('n' | 'p')), KeyModifiers::CONTROL)
                        if matches!(self.current, Some(Choice::ExplanationLevel(_))) =>
                    {
                        let arrow = if direction == 'n' {
                            KeyCode::Down
                        } else {
                            KeyCode::Up
                        };
                        self.cursor.select_key(arrow, &self.options);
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
        let (width, marker_width) = match self.current {
            Some(_) => (view::CHECKLIST_WIDTH, MARKER_WIDTH),
            None => (PAPER_PICKER_WIDTH, 0),
        };
        let roomy = frame.area().height >= count * 2 + DIALOG_ROWS;
        let gap = u16::from(self.current.is_none() && roomy);
        let height = (count * (1 + gap) + DIALOG_ROWS).max(MIN_DIALOG_HEIGHT);

        let area = frame
            .area()
            .centered(Constraint::Length(width), Constraint::Length(height));
        theme::draw_dialog(frame, area, self.title);

        let content = view::dialog_content(area);
        let [list, rule, footer] = view::shortcut_rows(content, u16::from(content.height > 1), 1);
        self.cursor.draw_rows(
            frame,
            list,
            &self.options,
            RowLayout { height: 1, gap },
            true,
            |frame, row, (choice, name), focused| {
                let marker = match &self.current {
                    Some(current) if current == choice => "● ",
                    Some(_) => "○ ",
                    None => "",
                };
                let available = row.width.saturating_sub(POINTER_WIDTH + marker_width);
                let label = match choice {
                    Choice::ExplanationLevel(Some(level))
                        if name.len() > usize::from(available) =>
                    {
                        level.label().to_owned()
                    }
                    _ => project_label(name, usize::from(available)),
                };
                let line = Line::from(vec![Span::raw(marker), Span::raw(label)]);
                let line = theme::choice_line(line, focused, true);

                frame.buffer_mut().set_style(row, line.style);
                frame.render_widget(line, row);
            },
        );

        view::draw_footer_rule(frame, rule);
        let labels_visible = self.cursor.labels_fit(list, marker_width);
        let cancel = ("Esc", "Cancel");
        let [select, cancel] = if labels_visible {
            view::draw_dialog_actions(frame, footer, [("Enter", "Select"), cancel], true)
        } else {
            let [cancel] = view::draw_dialog_actions(frame, footer, [cancel], false);
            [Rect::default(), cancel]
        };
        self.controls.set(Controls {
            screen: frame.area(),
            dialog: area,
            labels_visible,
            select,
            cancel,
        });
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let controls = self.controls.get();
        if controls.labels_visible {
            self.cursor.hover_rows(frame, hover);
        }
        hover.paint_all(frame, [controls.select, controls.cancel]);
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
                Choice::OpenPaper(id) => self.choose_open_paper(id),
                Choice::RecentPaper(id) => self.find_recent_paper(id),
                Choice::ExplanationLevel(level) => self.assistant.select_level(level),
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
