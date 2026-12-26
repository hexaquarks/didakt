use std::cell::Cell;

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};
use ratatui_textarea::{CursorMove, TextArea};

use crate::workspace::{terminal_icons, view};
use crate::{
    library::{ReadingPosition, SavedPapers},
    paper::{Paper, PaperId},
    projects::{ProjectCommand, ProjectId, Projects},
    theme,
};

use super::{ProjectSourceSave, ProjectWrite, list::Cursor};

const DIALOG_WIDTH: u16 = 80;
const LIST_HEIGHT: u16 = 20;
const FORM_HEIGHT: u16 = 10;
const BUTTON_PADDING: u16 = 2;
const CANCEL_LABEL: &str = "Cancel";

pub(super) enum Dialog {
    Name(Box<NameForm>),
    Destinations(Box<Destinations>),
    Add(Box<AddPicker>),
    Confirm(Confirm),
}

pub(super) enum DialogAction {
    Stay,
    Close,
    NameProject,
    Submit(ProjectWrite),
}

pub(super) struct Destinations {
    source: Source,
    cursor: Cursor<Destination>,
}

pub(super) struct NameForm {
    name: TextArea<'static>,
    target: NameTarget,
    focused: NameFocus,
}

enum NameTarget {
    Create,
    Rename(ProjectId),
    CreateAndAdd(Box<Destinations>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum NameFocus {
    #[default]
    Field,
    Submit,
    Cancel,
}

pub(super) struct AddPicker {
    project: ProjectId,
    search: TextArea<'static>,
    search_focused: bool,
    cursor: Cursor<PaperId>,
    selected: Vec<PaperId>,
}

pub(super) struct Confirm {
    title: &'static str,
    label: &'static str,
    lines: Vec<String>,
    command: Confirmation,
    submit_focused: Cell<bool>,
}

enum Confirmation {
    Archive(ProjectId),
    Remove(ProjectId, PaperId),
}

#[derive(Clone, PartialEq, Eq)]
enum Destination {
    Project(ProjectId),
    New,
}

struct Source {
    paper: Paper,
    already_saved: bool,
    position: ReadingPosition,
}

impl Dialog {
    pub(super) fn create() -> Self {
        Self::name(NameTarget::Create, "")
    }

    pub(super) fn rename(id: ProjectId, current: &str) -> Self {
        Self::name(NameTarget::Rename(id), current)
    }

    pub(super) fn create_for_paper(picker: Box<Destinations>) -> Self {
        Self::name(NameTarget::CreateAndAdd(picker), "")
    }

    fn name(target: NameTarget, current: &str) -> Self {
        Self::Name(Box::new(NameForm {
            name: field(current),
            target,
            focused: NameFocus::Field,
        }))
    }

    pub(super) fn add_papers(project: ProjectId) -> Self {
        Self::Add(Box::new(AddPicker {
            project,
            search: field(""),
            search_focused: false,
            cursor: Cursor::default(),
            selected: Vec::new(),
        }))
    }

    pub(super) fn destinations(
        paper: Paper,
        already_saved: bool,
        position: ReadingPosition,
        projects: &Projects,
    ) -> Self {
        let mut picker = Box::new(Destinations {
            source: Source {
                paper,
                already_saved,
                position,
            },
            cursor: Cursor::default(),
        });
        let rows = picker.rows(projects);
        picker.cursor.remember(&rows);

        Self::Destinations(picker)
    }

    pub(super) fn mark_source_saved(&mut self) {
        match self {
            Self::Destinations(picker) => picker.source.already_saved = true,
            Self::Name(form) => {
                if let NameTarget::CreateAndAdd(picker) = &mut form.target {
                    picker.source.already_saved = true;
                }
            }
            _ => {}
        }
    }

    pub(super) fn archive(id: ProjectId, name: &str) -> Self {
        Self::Confirm(Confirm {
            title: "Archive project?",
            label: "Archive",
            lines: vec![name.to_owned(), "Papers and project work are kept.".into()],
            command: Confirmation::Archive(id),
            submit_focused: Cell::default(),
        })
    }

    pub(super) fn remove_paper(id: ProjectId, project: &str, paper: &Paper) -> Self {
        Self::Confirm(Confirm {
            title: "Remove from project?",
            label: "Remove",
            lines: vec![
                paper.id.to_string(),
                project.to_owned(),
                paper.title.clone(),
                "The saved paper is kept.".into(),
            ],
            command: Confirmation::Remove(id, paper.id.clone()),
            submit_focused: Cell::default(),
        })
    }

    pub(super) fn back(self) -> Option<Self> {
        if let Self::Name(form) = self
            && let NameTarget::CreateAndAdd(picker) = form.target
        {
            return Some(Self::Destinations(picker));
        }

        None
    }

    pub(super) fn key(
        &mut self,
        key: KeyEvent,
        saved: &SavedPapers,
        projects: &Projects,
    ) -> DialogAction {
        if key.code == KeyCode::Esc {
            return DialogAction::Close;
        }

        match self {
            Self::Name(form) => form.key(key),
            Self::Destinations(picker) => picker.key(key.code, projects),
            Self::Add(picker) => picker.key(key, saved, projects),
            Self::Confirm(confirm) => confirm.key(key.code),
        }
    }

    pub(super) fn key_hidden(&self, screen: Rect, has_status: bool, key: KeyCode) -> bool {
        let layout = self.layout(screen, has_status);
        match self {
            Self::Name(form) => match form.focused {
                NameFocus::Cancel => layout.cancel.is_empty(),
                NameFocus::Submit => layout.submit.is_empty(),
                NameFocus::Field if key == KeyCode::Enter => {
                    layout.submit.is_empty() || layout.field.is_empty()
                }
                NameFocus::Field => layout.field.is_empty(),
            },
            Self::Add(picker) if picker.search_focused => layout.field.is_empty(),
            Self::Confirm(_) if key != KeyCode::Enter => layout.submit.is_empty(),
            Self::Confirm(confirm) if !confirm.submit_focused.get() => layout.cancel.is_empty(),
            _ => self.action_hidden(&layout),
        }
    }

    fn action_hidden(&self, layout: &Layout) -> bool {
        match self {
            Self::Name(_) => layout.field.is_empty(),
            Self::Add(picker) => {
                layout.submit.is_empty()
                    || !picker
                        .cursor
                        .labels_fit(layout.body, terminal_icons::CHECKBOX_WIDTH)
            }
            Self::Destinations(picker) => !picker.cursor.labels_fit(layout.body, 0),
            Self::Confirm(_) => layout.submit.is_empty(),
        }
    }

    pub(super) fn mouse(
        &mut self,
        mouse: MouseEvent,
        saved: &SavedPapers,
        projects: &Projects,
        screen: Rect,
        has_status: bool,
    ) -> DialogAction {
        let layout = self.layout(screen, has_status);
        let click = (mouse.kind == MouseEventKind::Down(MouseButton::Left))
            .then_some(Position::new(mouse.column, mouse.row));
        if click.is_some_and(|point| layout.cancel.contains(point)) {
            return DialogAction::Close;
        }

        let click_search =
            matches!(self, Self::Add(_)) && click.is_some_and(|point| layout.field.contains(point));
        if !click_search && self.action_hidden(&layout) {
            return DialogAction::Stay;
        }

        match self {
            Self::Name(form) => {
                if click.is_some_and(|point| layout.submit.contains(point)) {
                    return form.submit();
                }
                if click.is_some_and(|point| layout.field.contains(point)) {
                    form.focused = NameFocus::Field;
                    if let Some(point) = click {
                        place_caret(&mut form.name, layout.field, point);
                    }
                }
            }
            Self::Destinations(picker) => {
                let rows = picker.rows(projects);
                if let Some(destination) = picker.cursor.dialog_mouse(mouse, &rows) {
                    return picker.select(destination);
                }
                if click.is_some_and(|point| layout.submit.contains(point))
                    && let Some(destination) = picker.cursor.selected(&rows)
                {
                    return picker.select(destination.clone());
                }
            }
            Self::Add(picker) => return picker.mouse(mouse, click, layout, saved, projects),
            Self::Confirm(confirm) => {
                if click.is_some_and(|point| layout.submit.contains(point)) {
                    return confirm.submit();
                }
            }
        }
        DialogAction::Stay
    }

    pub(super) fn paste(&mut self, text: &str) -> bool {
        let field = match self {
            Self::Name(form) if form.focused == NameFocus::Field => &mut form.name,
            Self::Add(picker) if picker.search_focused => &mut picker.search,
            _ => return false,
        };

        let text = text.lines().collect::<Vec<_>>().join(" ");
        field.insert_str(text)
    }

    pub(super) fn hover_actions(
        &self,
        frame: &mut Frame,
        hover: &theme::Hover,
        projects: &Projects,
        has_status: bool,
    ) {
        let layout = self.layout(frame.area(), has_status);
        hover.paint(frame, layout.cancel);
        if self.action_hidden(&layout) {
            return;
        }

        let can_submit = match self {
            Self::Add(picker) => !picker.selected.is_empty(),
            Self::Destinations(picker) => {
                let rows = picker.rows(projects);
                picker.cursor.selected(&rows).is_some()
            }
            Self::Name(_) | Self::Confirm(_) => true,
        };

        if can_submit {
            hover.paint(frame, layout.submit);
        }

        match self {
            Self::Destinations(picker) => picker.cursor.hover_rows(frame, hover),
            Self::Add(picker) => {
                picker.cursor.hover_rows(frame, hover);
                if let Some((area, _)) = picker.toggle_control(&layout, projects) {
                    hover.paint(frame, area);
                }
            }
            Self::Name(_) | Self::Confirm(_) => {}
        }
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        saved: &SavedPapers,
        projects: &Projects,
        status: Option<(&str, Style)>,
        pending: bool,
    ) {
        let mut layout = self.layout(frame.area(), status.is_some());
        if pending {
            layout.cancel = Rect::default();
            layout.submit = Rect::default();
            layout.keys = Rect::default();
            layout.rule = Rect::default();
        }
        theme::draw_dialog(frame, layout.panel, &self.title(projects));
        view::draw_footer_rule(frame, layout.rule);
        let (action, movement) = match self {
            Self::Name(form) if form.focused == NameFocus::Cancel => ("Cancel", "Tab"),
            Self::Name(form) => (form.submit_label(), "Tab"),
            Self::Destinations(_) => ("Select", "↑/↓"),
            Self::Add(picker) if picker.search_focused => ("List", "Tab"),
            Self::Add(picker) if picker.selected.is_empty() || layout.submit.is_empty() => {
                ("", "Tab")
            }
            Self::Add(_) => ("Add", "Tab"),
            Self::Confirm(_) if layout.submit.is_empty() => ("Cancel", ""),
            Self::Confirm(confirm) if confirm.submit_focused.get() => (confirm.label, "←/→"),
            Self::Confirm(_) => ("Cancel", "←/→"),
        };
        let mut bindings = vec![("Enter", action), ("Esc", "Cancel")];
        if let Self::Add(picker) = self
            && !picker.search_focused
        {
            if let Some(paper) = picker.cursor.selected(&picker.rows(saved, projects)) {
                if picker.can_toggle(paper, projects) {
                    bindings.push(("Space", "Toggle"));
                }
                bindings.push(("↑/↓", "Move"));
            }
            bindings.push(("/", "Search"));
        }
        if !movement.is_empty() {
            bindings.push((movement, "Move"));
        }
        let primary = !matches!(self, Self::Confirm(_)) && action != "Cancel" && !action.is_empty();
        theme::draw_keys(
            frame,
            layout.keys,
            &bindings[usize::from(action.is_empty())..],
            primary,
        );

        match self {
            Self::Name(form) => form.draw(frame, layout),
            Self::Destinations(picker) => picker.draw(frame, layout, projects),
            Self::Add(picker) => picker.draw(frame, layout, saved, projects),
            Self::Confirm(confirm) => confirm.draw(frame, layout),
        }
        if let Some((text, style)) = status {
            frame.render_widget(Line::styled(text, style), layout.status);
        }
    }

    fn title(&self, projects: &Projects) -> String {
        match self {
            Self::Name(form) => form.title().into(),
            Self::Destinations(picker) => picker.source.label().into(),
            Self::Add(picker) => projects.get(picker.project).map_or_else(
                || "Add papers".into(),
                |project| format!("Add papers to {}", project.name()),
            ),
            Self::Confirm(confirm) => confirm.title.into(),
        }
    }

    fn layout(&self, screen: Rect, status: bool) -> Layout {
        let (height, field, submit_label) = match self {
            Self::Name(form) => (FORM_HEIGHT, true, form.submit_label().into()),
            Self::Destinations(_) => (LIST_HEIGHT, false, "Select".into()),
            Self::Add(picker) => (LIST_HEIGHT, true, picker.submit_label()),
            Self::Confirm(confirm) => (FORM_HEIGHT, false, confirm.label.into()),
        };
        let min_rows = match self {
            Self::Confirm(confirm) => confirm.lines.len() as u16 + 1,
            _ if field => 4,
            _ => 3,
        };
        let mut layout = Layout::new(
            screen,
            height,
            field,
            status,
            button_width(&submit_label),
            min_rows,
        );
        if layout.cancel.width < CANCEL_LABEL.len() as u16 {
            layout.cancel = Rect::default();
        }
        let minimum = match self {
            Self::Add(picker) => picker.compact_label().len(),
            _ => submit_label.len(),
        };
        if usize::from(layout.submit.width) < minimum {
            layout.submit = Rect::default();
        }

        if let Self::Confirm(confirm) = self
            && (layout.submit.width < button_width(confirm.label)
                || usize::from(layout.body.height) < confirm.lines.len()
                || confirm
                    .lines
                    .last()
                    .is_some_and(|message| message.len() > usize::from(layout.body.width)))
        {
            layout.submit = Rect::default();
            confirm.submit_focused.set(false);
        }
        layout
    }
}

impl NameForm {
    fn title(&self) -> &'static str {
        match &self.target {
            NameTarget::Create => "New project",
            NameTarget::Rename(_) => "Rename project",
            NameTarget::CreateAndAdd(_) => "New project for this paper",
        }
    }

    fn key(&mut self, key: KeyEvent) -> DialogAction {
        match key.code {
            KeyCode::Enter if self.focused == NameFocus::Cancel => return DialogAction::Close,
            KeyCode::Enter => return self.submit(),
            KeyCode::Tab => self.focused = self.focused.next(),
            KeyCode::BackTab => self.focused = self.focused.next().next(),
            _ if self.focused == NameFocus::Field => {
                edit_field(&mut self.name, key);
            }
            _ => {}
        }

        DialogAction::Stay
    }

    fn submit(&self) -> DialogAction {
        let name = value(&self.name).to_owned();
        let (command, ensure_saved) = match &self.target {
            NameTarget::Create => (
                ProjectCommand::Create {
                    name,
                    papers: Vec::new(),
                },
                None,
            ),
            NameTarget::Rename(id) => (ProjectCommand::Rename { id: *id, name }, None),
            NameTarget::CreateAndAdd(picker) => {
                let papers = vec![picker.source.paper.id.clone()];
                (
                    ProjectCommand::Create { name, papers },
                    picker.source.ensure_saved(),
                )
            }
        };

        DialogAction::Submit(ProjectWrite {
            command,
            ensure_saved,
        })
    }

    fn submit_label(&self) -> &'static str {
        match self.target {
            NameTarget::Create => "Create",
            NameTarget::Rename(_) => "Save",
            NameTarget::CreateAndAdd(_) => "Create & add",
        }
    }

    fn draw(&self, frame: &mut Frame, layout: Layout) {
        frame.render_widget(Line::styled("Project name", theme::muted()), layout.label);
        if let NameTarget::CreateAndAdd(picker) = &self.target {
            let source = format!("{}  {}", picker.source.paper.id, picker.source.paper.title);
            frame.render_widget(Line::styled(source, theme::muted()), layout.body);
        }
        draw_field(
            frame,
            layout.field,
            &self.name,
            self.focused == NameFocus::Field,
        );
        draw_button(
            frame,
            layout.cancel,
            CANCEL_LABEL,
            ActionStyle::Secondary,
            self.focused == NameFocus::Cancel,
        );
        draw_button(
            frame,
            layout.submit,
            self.submit_label(),
            ActionStyle::Primary,
            self.focused == NameFocus::Submit,
        );
    }
}

impl NameFocus {
    fn next(self) -> Self {
        match self {
            Self::Field => Self::Submit,
            Self::Submit => Self::Cancel,
            Self::Cancel => Self::Field,
        }
    }
}

impl Source {
    fn ensure_saved(&self) -> Option<Box<ProjectSourceSave>> {
        (!self.already_saved).then(|| {
            Box::new(ProjectSourceSave {
                paper: self.paper.clone(),
                position: self.position,
            })
        })
    }

    fn label(&self) -> &'static str {
        if self.already_saved {
            "Add to project"
        } else {
            "Bookmark & add to project"
        }
    }
}

impl Destinations {
    fn rows(&self, projects: &Projects) -> Vec<(Destination, Line<'static>)> {
        let mut active: Vec<_> = projects
            .records()
            .iter()
            .filter(|project| !project.is_archived())
            .collect();
        active.sort_by(|left, right| left.name().cmp(right.name()));

        let mut rows: Vec<_> = active
            .into_iter()
            .map(|project| {
                let name = project.name();
                let label = if project.papers().contains(&self.source.paper.id) {
                    Line::from(vec![
                        Span::styled("[Already added] ", theme::GREEN),
                        Span::raw(name.to_owned()),
                    ])
                } else {
                    Line::raw(name.to_owned())
                };
                (Destination::Project(project.id()), label)
            })
            .collect();
        rows.push((Destination::New, "New project…".into()));

        rows
    }

    fn key(&mut self, key: KeyCode, projects: &Projects) -> DialogAction {
        let rows = self.rows(projects);
        if key == KeyCode::Enter
            && let Some(destination) = self.cursor.selected(&rows)
        {
            return self.select(destination.clone());
        }

        self.cursor.select_key(key, &rows);
        DialogAction::Stay
    }

    fn select(&self, destination: Destination) -> DialogAction {
        match destination {
            Destination::New => DialogAction::NameProject,
            Destination::Project(id) => DialogAction::Submit(ProjectWrite {
                command: ProjectCommand::Add {
                    id,
                    papers: vec![self.source.paper.id.clone()],
                },
                ensure_saved: self.source.ensure_saved(),
            }),
        }
    }

    fn draw(&self, frame: &mut Frame, layout: Layout, projects: &Projects) {
        let [title, list] = separated_heading(layout.body);
        let source = format!("{}  {}", self.source.paper.id, self.source.paper.title);
        let rows = self.rows(projects);
        frame.render_widget(Line::styled(source, theme::muted()), title);
        self.cursor.draw(frame, list, &rows, true);
        draw_button(
            frame,
            layout.cancel,
            CANCEL_LABEL,
            ActionStyle::Secondary,
            false,
        );
        if self.cursor.selected(&rows).is_some() {
            draw_button(frame, layout.submit, "Select", ActionStyle::Primary, false);
        }
    }
}

impl AddPicker {
    pub(super) fn retain_saved(&mut self, saved: &SavedPapers) {
        self.selected.retain(|id| saved.position(id).is_some());
    }

    fn rows(&self, saved: &SavedPapers, projects: &Projects) -> Vec<(PaperId, Line<'static>)> {
        let query = value(&self.search).to_lowercase();
        let membership = projects
            .get(self.project)
            .map(|project| project.papers())
            .unwrap_or_default();

        saved
            .entries()
            .iter()
            .filter_map(|record| {
                let paper = &record.paper;
                let version = paper.id.to_string();
                let title = paper.title.to_lowercase();
                let matches = query.split_whitespace().all(|term| {
                    version.contains(term)
                        || title.contains(term)
                        || paper
                            .authors
                            .iter()
                            .any(|author| author.to_lowercase().contains(term))
                });
                if !matches {
                    return None;
                }

                let marker = if membership.contains(&paper.id) {
                    Span::styled("[Added] ", theme::GREEN)
                } else {
                    terminal_icons::checkbox(self.selected.contains(&paper.id))
                };
                let label = Line::from(vec![
                    marker,
                    Span::styled(format!("{version}  "), theme::muted()),
                    Span::raw(paper.title.clone()),
                ]);

                Some((paper.id.clone(), label))
            })
            .collect()
    }

    fn key(&mut self, key: KeyEvent, saved: &SavedPapers, projects: &Projects) -> DialogAction {
        match key.code {
            KeyCode::Enter if key.kind == KeyEventKind::Repeat => return DialogAction::Stay,
            KeyCode::Enter if !self.search_focused => return self.submit(),
            KeyCode::Tab | KeyCode::BackTab => {
                self.search_focused = !self.search_focused;
                if !self.search_focused {
                    self.cursor.remember(&self.rows(saved, projects));
                }
            }
            KeyCode::Enter | KeyCode::Up | KeyCode::Down if self.search_focused => {
                self.search_focused = false;
                self.cursor.remember(&self.rows(saved, projects));
            }
            _ if self.search_focused => {
                edit_field(&mut self.search, key);
            }
            KeyCode::Char('/') => self.search_focused = true,
            KeyCode::Char(' ') => {
                let rows = self.rows(saved, projects);
                if let Some(id) = self.cursor.selected(&rows) {
                    self.toggle(id.clone(), projects);
                }
            }
            other => self.cursor.select_key(other, &self.rows(saved, projects)),
        }

        DialogAction::Stay
    }

    fn mouse(
        &mut self,
        mouse: MouseEvent,
        click: Option<Position>,
        layout: Layout,
        saved: &SavedPapers,
        projects: &Projects,
    ) -> DialogAction {
        if let Some(point) = click {
            if let Some((area, _)) = self.toggle_control(&layout, projects)
                && area.contains(point)
            {
                return self.key(KeyCode::Char(' ').into(), saved, projects);
            }

            if layout.field.contains(point) || layout.label.contains(point) {
                self.search_focused = true;
                if layout.field.contains(point) {
                    place_caret(&mut self.search, layout.field, point);
                }
                return DialogAction::Stay;
            }
            if layout.submit.contains(point) {
                return self.submit();
            }
        }
        let rows = self.rows(saved, projects);
        if let Some(id) = self.cursor.dialog_mouse(mouse, &rows) {
            self.search_focused = false;
            self.toggle(id, projects);
        }

        DialogAction::Stay
    }

    fn can_toggle(&self, paper: &PaperId, projects: &Projects) -> bool {
        projects
            .get(self.project)
            .is_some_and(|project| !project.papers().contains(paper))
    }

    fn toggle(&mut self, paper: PaperId, projects: &Projects) {
        if !self.can_toggle(&paper, projects) {
            return;
        }
        if let Some(index) = self.selected.iter().position(|id| id == &paper) {
            self.selected.remove(index);
        } else {
            self.selected.push(paper);
        }
    }

    fn submit(&self) -> DialogAction {
        if self.selected.is_empty() {
            return DialogAction::Stay;
        }

        DialogAction::Submit(ProjectWrite {
            command: ProjectCommand::Add {
                id: self.project,
                papers: self.selected.clone(),
            },
            ensure_saved: None,
        })
    }

    fn toggle_control(
        &self,
        layout: &Layout,
        projects: &Projects,
    ) -> Option<(Rect, Line<'static>)> {
        let paper = self.cursor.visible_selection()?;
        if self.search_focused || !self.can_toggle(&paper, projects) {
            return None;
        }

        let gap = layout.submit.x.saturating_sub(layout.cancel.right());
        let mut control = theme::shortcuts(&[("Space", "Toggle")]);
        if control.width() > usize::from(gap) {
            control = Line::from(theme::keycap("Space"));
        }

        let width = control.width() as u16;
        if gap < width {
            return None;
        }

        let x = layout.cancel.right() + (gap - width) / 2;
        let area = Rect::new(x, layout.cancel.y, width, layout.cancel.height);
        Some((area, control))
    }

    fn submit_label(&self) -> String {
        format!("Add selected ({})", self.selected.len())
    }

    fn compact_label(&self) -> String {
        format!("Add ({})", self.selected.len())
    }

    fn draw(&self, frame: &mut Frame, layout: Layout, saved: &SavedPapers, projects: &Projects) {
        frame.render_widget(
            Line::from(vec![
                Span::styled("Search saved papers  ", theme::muted()),
                theme::keycap("Tab"),
            ]),
            layout.label,
        );
        draw_field(frame, layout.field, &self.search, self.search_focused);

        let rows = self.rows(saved, projects);
        self.cursor
            .draw(frame, layout.body, &rows, !self.search_focused);
        if rows.is_empty() {
            let empty = if saved.entries().is_empty() {
                "No saved papers"
            } else {
                "No matches"
            };
            frame.render_widget(Line::styled(empty, theme::muted()), layout.body);
        }

        if let Some((area, control)) = self.toggle_control(&layout, projects) {
            frame.render_widget(control, area);
        }

        let submit_style = if self.selected.is_empty() {
            ActionStyle::Disabled
        } else {
            ActionStyle::Primary
        };
        draw_button(
            frame,
            layout.cancel,
            CANCEL_LABEL,
            ActionStyle::Secondary,
            false,
        );
        let mut label = self.submit_label();
        if usize::from(layout.submit.width) < label.len() {
            label = self.compact_label();
        }
        draw_button(frame, layout.submit, &label, submit_style, false);
    }
}

impl Confirm {
    fn key(&mut self, key: KeyCode) -> DialogAction {
        match key {
            KeyCode::Left => self.submit_focused.set(false),
            KeyCode::Right => self.submit_focused.set(true),
            KeyCode::Tab | KeyCode::BackTab => self.submit_focused.set(!self.submit_focused.get()),
            KeyCode::Enter if self.submit_focused.get() => return self.submit(),
            KeyCode::Enter => return DialogAction::Close,
            _ => {}
        }

        DialogAction::Stay
    }

    fn submit(&self) -> DialogAction {
        let command = match &self.command {
            Confirmation::Archive(id) => ProjectCommand::Archive(*id),
            Confirmation::Remove(id, paper) => ProjectCommand::Remove {
                id: *id,
                paper: paper.clone(),
            },
        };

        DialogAction::Submit(ProjectWrite {
            command,
            ensure_saved: None,
        })
    }

    fn draw(&self, frame: &mut Frame, layout: Layout) {
        frame.render_widget(
            Paragraph::new(
                self.lines
                    .iter()
                    .map(|line| {
                        Line::raw(crate::workspace::text::truncate(
                            line,
                            usize::from(layout.body.width),
                        ))
                    })
                    .collect::<Vec<_>>(),
            ),
            layout.body,
        );
        draw_button(
            frame,
            layout.cancel,
            CANCEL_LABEL,
            ActionStyle::Secondary,
            !self.submit_focused.get(),
        );
        draw_button(
            frame,
            layout.submit,
            self.label,
            ActionStyle::Destructive,
            self.submit_focused.get(),
        );
    }
}

#[derive(Clone, Copy)]
struct Layout {
    panel: Rect,
    rule: Rect,
    keys: Rect,
    label: Rect,
    field: Rect,
    body: Rect,
    status: Rect,
    cancel: Rect,
    submit: Rect,
}

impl Layout {
    fn new(
        screen: Rect,
        preferred_height: u16,
        field: bool,
        status: bool,
        submit_width: u16,
        min_rows: u16,
    ) -> Self {
        let width = screen.width.min(DIALOG_WIDTH);
        let height = screen.height.min(preferred_height + 3);
        let panel = Rect::new(
            screen.x + (screen.width - width) / 2,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        );
        let inner = view::dialog_content(panel);
        let min_rows = min_rows + u16::from(status);
        let [inner, rule, keys] =
            view::shortcut_rows(inner, u16::from(inner.height > min_rows), min_rows);
        let footer_rows = u16::from(inner.height > 1);
        let status_rows = u16::from(status && inner.height > 2);
        let content_rows = inner.height.saturating_sub(footer_rows + status_rows);
        let label_rows = u16::from(field && content_rows > 2);
        let field_rows = u16::from(field && content_rows > 0);
        let gap = u16::from(field && content_rows > 4);
        let body_offset = label_rows + field_rows + gap;

        let footer_y = inner
            .y
            .saturating_add(inner.height.saturating_sub(footer_rows));
        let cancel_width = button_width(CANCEL_LABEL).min(inner.width / 2);
        let submit_width = submit_width.min(inner.width - cancel_width);
        let submit_x = inner.right() - submit_width;
        Self {
            panel,
            rule,
            keys,
            label: Rect::new(inner.x, inner.y, inner.width, label_rows),
            field: Rect::new(inner.x, inner.y + label_rows, inner.width, field_rows),
            body: Rect::new(
                inner.x,
                inner.y + body_offset,
                inner.width,
                content_rows - body_offset,
            ),
            status: Rect::new(inner.x, footer_y - status_rows, inner.width, status_rows),
            cancel: Rect::new(inner.x, footer_y, cancel_width, footer_rows),
            submit: Rect::new(submit_x, footer_y, submit_width, footer_rows),
        }
    }
}

fn separated_heading(area: Rect) -> [Rect; 2] {
    if area.height <= 1 {
        return [Rect::default(), area];
    }
    let heading_and_gap = if area.height >= 4 { 2 } else { 1 };
    [
        Rect { height: 1, ..area },
        Rect::new(
            area.x,
            area.y + heading_and_gap,
            area.width,
            area.height - heading_and_gap,
        ),
    ]
}

pub(super) fn field(text: &str) -> TextArea<'static> {
    let mut editor = TextArea::new(vec![text.to_owned()]);
    editor.set_style(theme::text());
    editor.set_cursor_line_style(Style::default());
    editor.set_cursor_style(Style::new().fg(theme::CANVAS).bg(theme::FOCUS));
    editor.move_cursor(ratatui_textarea::CursorMove::End);
    editor
}

pub(super) fn edit_field(field: &mut TextArea<'_>, key: KeyEvent) {
    if let KeyCode::Char(character) = key.code
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
        && !character.is_control()
    {
        field.insert_char(character);
        return;
    }

    if matches!(
        key.code,
        KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Backspace
            | KeyCode::Delete
    ) {
        field.input(key);
    }
}

pub(super) fn place_caret(field: &mut TextArea<'_>, area: Rect, point: Position) {
    let (row_offset, column_offset) = field.scroll_offset();
    let row = usize::from(row_offset + point.y.saturating_sub(area.y));
    let column = usize::from(column_offset + point.x.saturating_sub(area.x));
    let cursor = field.screen_to_data(row, column);
    field.move_cursor(CursorMove::Jump(cursor.0 as u16, cursor.1 as u16));
}

pub(super) fn value<'a>(field: &'a TextArea<'_>) -> &'a str {
    field
        .lines()
        .first()
        .map(String::as_str)
        .unwrap_or_default()
}

fn draw_field(frame: &mut Frame, area: Rect, field: &TextArea<'_>, focused: bool) {
    if focused {
        frame.render_widget(field, area);
    } else {
        frame.render_widget(Line::styled(value(field), theme::text()), area);
    }
}

enum ActionStyle {
    Primary,
    Secondary,
    Destructive,
    Disabled,
}

fn button_width(label: &str) -> u16 {
    Line::raw(label).width() as u16 + BUTTON_PADDING
}

fn draw_button(frame: &mut Frame, area: Rect, label: &str, action: ActionStyle, focused: bool) {
    let style = match action {
        ActionStyle::Primary if focused => theme::selected_control(theme::PRIMARY_ACTION),
        ActionStyle::Primary => theme::primary_action(),
        ActionStyle::Secondary if focused => theme::selected_control(theme::TEXT),
        ActionStyle::Secondary => theme::title(false).bg(theme::KEYCAP),
        ActionStyle::Destructive if focused => {
            Style::new().fg(theme::CANVAS).bg(theme::ERROR).bold()
        }
        ActionStyle::Destructive => Style::new().fg(theme::ERROR).bg(theme::KEYCAP),
        ActionStyle::Disabled => theme::muted(),
    };

    frame.buffer_mut().set_style(area, style);
    frame.render_widget(Line::styled(label, style).centered(), area);
}

#[test]
fn dialog_frame_and_keys() {
    use crate::workspace::dialog_tests::assert_dialog;
    let saved = SavedPapers::default();
    let mut projects = Projects::default();
    let id = projects.create("Language study").unwrap();
    let paper = crate::workspace::dialog_tests::paper();
    let destinations =
        || Dialog::destinations(paper.clone(), true, ReadingPosition::default(), &projects);
    let Dialog::Destinations(picker) = destinations() else {
        unreachable!()
    };
    for dialog in [
        destinations(),
        Dialog::remove_paper(id, "Language study", &paper),
        Dialog::create_for_paper(picker),
        Dialog::create(),
        Dialog::rename(id, "Language study"),
        Dialog::archive(id, "Language study"),
        Dialog::add_papers(id),
    ] {
        assert_dialog(&dialog.title(&projects), "Esc", |frame| {
            dialog.draw(frame, &saved, &projects, None, false)
        });
        crate::workspace::dialog_tests::assert_busy(&dialog.title(&projects), |frame| {
            let status = Some(("Saving…", theme::muted()));
            dialog.draw(frame, &saved, &projects, status, true)
        });
    }
}

#[test]
fn dialog_search_accepts_spaces_without_visible_rows() {
    let mut projects = Projects::default();
    let id = projects.create("Study").unwrap();
    let saved = SavedPapers::default();
    let mut ui = super::ProjectUi::default();
    ui.replace(projects);
    ui.show_add(id);
    ui.screen.set(Rect::new(0, 0, 54, 4));

    for character in "/a b".chars() {
        ui.key(KeyCode::Char(character).into(), &saved);
    }

    let Some(Dialog::Add(picker)) = ui.dialog else {
        panic!("search should stay open");
    };
    assert_eq!(value(&picker.search), "a b");
}

#[test]
fn dialog_removal_needs_visible_consequences() {
    let mut projects = Projects::default();
    let id = projects.create("Study").unwrap();
    let paper = crate::workspace::dialog_tests::paper();
    let dialog = Dialog::remove_paper(id, "Study", &paper);

    for height in [9, 10] {
        let layout = dialog.layout(Rect::new(0, 0, 80, height), false);
        assert!(!layout.cancel.is_empty());
        assert!(!layout.submit.is_empty());
    }
    assert!(
        dialog
            .layout(Rect::new(0, 0, 26, 5), false)
            .submit
            .is_empty()
    );
}

#[test]
fn dialog_does_not_activate_hidden_name_buttons() {
    let saved = SavedPapers::default();
    for key in [KeyCode::Tab, KeyCode::BackTab] {
        let mut ui = super::ProjectUi::default();
        ui.show_dialog(Dialog::create());
        ui.screen.set(Rect::new(0, 0, 54, 3));
        for character in "Study notes".chars() {
            ui.key(KeyCode::Char(character).into(), &saved);
        }
        ui.key(key.into(), &saved);
        assert!(ui.key(KeyCode::Enter.into(), &saved).is_none());
        let Some(Dialog::Name(form)) = &ui.dialog else {
            panic!("lost draft")
        };
        assert_eq!(value(&form.name), "Study notes");

        ui.key(KeyCode::Esc.into(), &saved);
        assert!(ui.dialog.is_none());
    }
}

#[test]
fn dialog_shrinking_project_confirmation_disarms_submit() {
    let mut projects = Projects::default();
    let id = projects.create("Study").unwrap();
    let saved = SavedPapers::default();
    let mut ui = super::ProjectUi::default();
    ui.replace(projects);
    ui.show_dialog(Dialog::archive(id, "Study"));

    let wide = Rect::new(0, 0, 120, 32);
    ui.screen.set(wide);
    ui.key(KeyCode::Right.into(), &saved);
    ui.screen.set(Rect::new(0, 0, 26, 5));
    ui.key(KeyCode::Tab.into(), &saved);
    ui.screen.set(wide);
    assert!(ui.key(KeyCode::Enter.into(), &saved).is_none());
    assert!(ui.dialog.is_none());
}
