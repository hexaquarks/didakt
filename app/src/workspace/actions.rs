use std::{
    cell::{Cell, RefCell},
    num::NonZeroUsize,
};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};
use time::OffsetDateTime;

use super::{notebook::ReaderAction, notebook_sources::SourceLink};
use crate::{
    paper::{Paper, PaperId},
    scrollbar::{ListRows, ListScroll, Scroll, clamp_selection},
    theme,
};

use super::{
    Focus, Workspace, projects::ProjectOption, queue_worker::QueueJob, research::MoveDirection,
    sidebar::Destination, text::truncate,
};

const MENU_WIDTH: u16 = 68;

const HEADER_ROWS: u16 = 3;
// The focus marker and its following space precede every action.
const MARKER_WIDTH: u16 = 2;

#[derive(Clone, Copy)]
pub(super) enum Source {
    Saved,
    ReadingQueue(OffsetDateTime),
    ProjectPapers,
    Browse,
    Inbox,
    ReaderPdf,
    ReaderNotes,
    ReaderChat,
    ReaderCitation { readable: bool },
}

pub(super) struct Target {
    pub(super) paper: Paper,
    pub(super) source: Source,
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    NewTab,
    CyclePane,
    ZoomPane,
    ResetPanes,
    Quit,
    FitPage,
    FitWidth,
    RecoverDraft,
    ExplainPage,
    ChatCommands,
    CompleteSlashInput,
    ChangeLevel,
    ClearDraft,
    Cite,
    SaveToLibrary,
    PaperDetails,
    ExternalCitation,
    CitationNote,
    OpenSavedCopy,
    RetryLibraryMembership,
    SaveAndQueue,
    AddToQueue,
    OpenQueue,
    RetryQueue,
    RetryOpened,
    MoveEarlier(bool),
    MoveLater(bool),
    FinishReading(Option<OffsetDateTime>),
    RemoveFromQueue,
    AddToProject { saved: bool },
    Project(ProjectOption),
    CaptureNotebook(ReaderAction),
    InsertSource,
    Sources,
    ExportNote,
    InsertPageLink(NonZeroUsize),
    FollowPageLink(NonZeroUsize),
}

impl Command {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NewTab => "Open Browse in a new tab",
            Self::CyclePane => "Cycle pane",
            Self::ZoomPane => "Zoom or restore pane",
            Self::ResetPanes => "Reset pane sizes",
            Self::Quit => "Quit",
            Self::FitPage => "Fit whole PDF page",
            Self::FitWidth => "Fit PDF width",
            Self::RecoverDraft => "Keep a copy",
            Self::ExplainPage => "Explain current PDF page",
            Self::ChatCommands => "Chat commands",
            Self::CompleteSlashInput => "Complete command",
            Self::ChangeLevel => "Change explanation level",
            Self::ClearDraft => "Clear draft",
            Self::Cite => "Cite…",
            Self::InsertSource => "Insert source",
            Self::Sources => "Sources",
            Self::ExportNote => "Export note as Markdown…",
            Self::InsertPageLink(_) => "Insert link to PDF page",
            Self::FollowPageLink(_) => "Go to PDF page",
            Self::CaptureNotebook(action) => action.label(),
            Self::SaveToLibrary => "Bookmark",
            Self::CitationNote => "Paper notes",
            Self::ExternalCitation => "Open externally",
            Self::PaperDetails => "Paper details",
            Self::OpenSavedCopy => "Open saved PDF",
            Self::RetryLibraryMembership => "Retry adding paper to library",
            Self::SaveAndQueue => "Bookmark & queue",
            Self::AddToQueue => "Add to queue",
            Self::OpenQueue => "Open queue",
            Self::RetryQueue => "Retry adding to queue",
            Self::RetryOpened => "Retry recording open",
            Self::MoveEarlier(_) => "Move earlier",
            Self::MoveLater(_) => "Move later",
            Self::FinishReading(_) => "Finish",
            Self::RemoveFromQueue => "Remove from queue",
            Self::AddToProject { saved: true } => "Add to project…",
            Self::AddToProject { saved: false } => "Bookmark & add to project…",
            Self::Project(ProjectOption::Rename(_)) => "Rename…",
            Self::Project(ProjectOption::Archive(_)) => "Archive…",
            Self::Project(ProjectOption::Export(_)) => "Export bibliography…",
            Self::Project(ProjectOption::Restore(_)) => "Restore",
        }
    }

    fn menu_label(self) -> String {
        match self {
            Self::InsertPageLink(page) | Self::FollowPageLink(page) => {
                format!("{} {page}", self.label())
            }
            _ => self.label().to_owned(),
        }
    }

    fn enabled(self) -> bool {
        match self {
            Self::MoveEarlier(enabled) | Self::MoveLater(enabled) => enabled,
            _ => true,
        }
    }
}

enum MenuTarget {
    Workspace,
    Paper(Target),
    Note(Paper),
    Project(String),
}

pub(super) struct Menu {
    target: MenuTarget,
    commands: Vec<Command>,
    selected: usize,
    scroll: RefCell<ListScroll>,
    buttons: Cell<[Rect; 2]>,
}

enum Outcome {
    Cancel,
    Run(Command),
}

impl Menu {
    fn layout(&self, screen: Rect) -> (Rect, Rect) {
        let width = screen.width.min(MENU_WIDTH);
        let height = screen
            .height
            .min(5 + HEADER_ROWS + self.commands.len() as u16);
        let area = Rect::new(
            screen.x + (screen.width - width) / 2,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        );
        let [body, _, _] = Self::rows(area);
        (area, body)
    }

    fn rows(area: Rect) -> [Rect; 3] {
        let inner = super::view::dialog_content(area);
        let footer = u16::from(inner.height >= 3);
        super::view::shortcut_rows(inner, footer, 1)
    }

    fn list_area(&self, inner: Rect) -> Rect {
        let commands = if inner.height > 2 { 2 } else { 1 };
        let header = HEADER_ROWS.min(inner.height.saturating_sub(commands));
        Rect {
            y: inner.y + header,
            height: inner.height - header,
            ..inner
        }
    }

    fn focus_visible_command(&mut self) {
        let scroll = self.scroll.get_mut();
        let window = scroll.start()..scroll.visible_end(self.commands.len());
        let nearest = clamp_selection(self.selected, &window);

        // A compact viewport can contain only disabled rows. Keep an anchor for Up/Down.
        self.selected = window
            .filter(|&index| self.commands[index].enabled())
            .min_by_key(|index| index.abs_diff(nearest))
            .unwrap_or(nearest);
        scroll.reveal_selection();
    }

    fn handle(&mut self, event: Event, screen: Rect) -> Option<Outcome> {
        let (_, inner) = self.layout(screen);
        let area = self.list_area(inner);
        let body = ListRows::single_lines(self.commands.len(), area.height).body(area);
        let label_visible = body.width > MARKER_WIDTH && body.height > 0;

        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Esc => return Some(Outcome::Cancel),
                KeyCode::Enter if label_visible && key.kind == KeyEventKind::Press => {
                    let command = self.commands[self.selected];
                    return command.enabled().then_some(Outcome::Run(command));
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.scroll.get_mut().reveal_selection();
                    if let Some(previous) = self.commands[..self.selected]
                        .iter()
                        .rposition(|command| command.enabled())
                    {
                        self.selected = previous;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.scroll.get_mut().reveal_selection();
                    let next = self.selected + 1;
                    if let Some(offset) = self.commands[next..]
                        .iter()
                        .position(|command| command.enabled())
                    {
                        self.selected = next + offset;
                    }
                }
                _ => {}
            },
            Event::Mouse(mouse) => {
                let scroll = self.scroll.get_mut();
                if scroll.wheel(mouse) {
                    self.focus_visible_command();
                    return None;
                }
                if let Some(update) = scroll.mouse(mouse) {
                    if let Scroll::To(_) = update {
                        self.focus_visible_command();
                    }
                    return None;
                }
                if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
                    return None;
                }

                let point = Position::new(mouse.column, mouse.row);
                let [select, cancel] = self.buttons.get();
                if cancel.contains(point) {
                    return Some(Outcome::Cancel);
                }
                if !label_visible {
                    return None;
                }

                let index = if select.contains(point) {
                    self.selected
                } else if body.contains(point) {
                    scroll.start() + usize::from(mouse.row - body.y)
                } else {
                    return None;
                };
                let command = *self.commands.get(index)?;
                return command.enabled().then_some(Outcome::Run(command));
            }
            _ => {}
        }

        None
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let (_, inner) = self.layout(frame.area());
        let list = self.list_area(inner);
        let geometry = ListRows::single_lines(self.commands.len(), list.height);
        let visible = self.scroll.borrow().visible(&geometry, Some(self.selected));
        let rows = geometry.body(list).rows();
        let enabled_rows = rows
            .zip(&self.commands[visible])
            .filter_map(|(area, command)| command.enabled().then_some(area));

        hover.paint_rows(frame, enabled_rows);
        hover.paint_all(frame, self.buttons.get());
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let (area, inner) = self.layout(frame.area());
        let list = self.list_area(inner);
        let geometry = ListRows::single_lines(self.commands.len(), list.height);
        let rows = geometry.body(list);
        let mut scroll = self.scroll.borrow_mut();
        let visible = scroll.visible(&geometry, Some(self.selected));
        theme::draw_dialog(frame, area, "Actions");
        let [_, rule, keys] = Self::rows(area);
        super::view::draw_footer_rule(frame, rule);
        let enabled = rows.width > MARKER_WIDTH
            && self.commands[self.selected].enabled()
            && visible.contains(&self.selected);
        let cancel = ("Esc", "Cancel");
        let buttons = if enabled {
            let primary = !matches!(
                self.commands[self.selected],
                Command::Quit
                    | Command::ClearDraft
                    | Command::RemoveFromQueue
                    | Command::Project(ProjectOption::Archive(_))
            );
            let bindings = [("Enter", "Select"), cancel];
            super::view::draw_dialog_actions(frame, keys, bindings, primary)
        } else {
            let [cancel] = super::view::draw_dialog_actions(frame, keys, [cancel], false);
            [Rect::default(), cancel]
        };
        self.buttons.set(buttons);

        let header_height = rows.y - inner.y;
        if header_height > 0 {
            let (title, edition): (&str, _) = match &self.target {
                MenuTarget::Workspace => ("Workspace", None),
                MenuTarget::Paper(target) => (&target.paper.title, target.paper.id.public_id()),
                MenuTarget::Note(paper) => (&paper.title, paper.id.public_id()),
                MenuTarget::Project(name) => (name, None),
            };
            let mut lines = vec![Line::styled(
                truncate(title, usize::from(inner.width)),
                theme::title(false),
            )];
            if let Some(edition) = edition {
                lines.push(Line::styled(edition, theme::muted()));
            }
            frame.render_widget(
                Paragraph::new(lines),
                Rect {
                    height: header_height,
                    ..inner
                },
            );
        }

        for row in visible.clone() {
            let command = self.commands[row];
            let selected = row == self.selected && command.enabled();
            let style = if command.enabled() {
                theme::title(false)
            } else {
                theme::muted()
            };
            let (marker, background) = if selected {
                (theme::LIST_POINTER, theme::SELECTION)
            } else {
                (" ", theme::DIALOG_BACKGROUND)
            };
            let line = Line::from(vec![
                Span::styled(format!("{marker} "), theme::focus_rail(selected)),
                Span::styled(command.menu_label(), style),
            ]);

            frame.render_widget(
                Paragraph::new(line).style(theme::dialog().bg(background)),
                Rect {
                    y: rows.y + (row - visible.start) as u16,
                    height: 1,
                    ..rows
                },
            );
        }
        scroll.draw(frame, list, geometry, visible.start, true);
    }
}

impl Workspace {
    pub(super) fn action_target(&self) -> Option<(&Paper, Source)> {
        self.action_target_for(self.focus.get())
    }

    pub(super) fn action_target_for(&self, focus: Focus) -> Option<(&Paper, Source)> {
        if self.browse.is_some() {
            if focus != Focus::Content || !self.discovery.actions_available() {
                return None;
            }
            return self
                .discovery
                .selected_paper()
                .map(|paper| (paper, Source::Browse));
        }

        if focus == Focus::Navigation {
            return None;
        }
        if let Some(reader) = &self.reader {
            reader.document()?;
            if focus == Focus::Assistant && self.showing_citations() {
                let paper = self.citations.visible_paper()?;
                let readable = self.citations.can_read();
                return Some((paper, Source::ReaderCitation { readable }));
            }
            let source = match focus {
                Focus::Content => Source::ReaderPdf,
                _ if self.notes.visible => Source::ReaderNotes,
                _ => Source::ReaderChat,
            };
            return Some((&reader.paper, source));
        }

        if self.inbox_screen() {
            return self
                .selected_inbox_paper()
                .map(|paper| (paper, Source::Inbox));
        }
        if self.notebook_screen() || self.notes_screen() || self.activity_screen() {
            return None;
        }
        if self.on_reading_queue() {
            let id = self.dashboard.queue.selected_id()?;
            let since = self.dashboard.queue.active_since(id)?;
            return self
                .dashboard
                .saved()
                .entries()
                .iter()
                .find(|entry| entry.paper.id == *id)
                .map(|entry| (&entry.paper, Source::ReadingQueue(since)));
        }
        if self.project_screen() {
            return self
                .selected_project_paper()
                .map(|paper| (paper, Source::ProjectPapers));
        }

        if self.dashboard.editing_filter() {
            return None;
        }
        self.dashboard
            .openable_paper()
            .map(|paper| (paper, Source::Saved))
    }

    pub(super) fn available_actions(&self, paper: &Paper, source: Source) -> Vec<Command> {
        let mut commands = self.library_and_queue_actions(paper, source);
        if matches!(source, Source::ReaderCitation { .. }) {
            commands.extend([Command::ExternalCitation, Command::CitationNote]);
        }
        if matches!(source, Source::Inbox) {
            return commands;
        }
        if self.project_ui.can_add_to_project() {
            let saved = self.dashboard.saved().position(&paper.id).is_some();
            commands.push(Command::AddToProject { saved });
        }
        if matches!(source, Source::Saved) && paper.id.has_pdf() {
            let queue = &self.dashboard.queue;
            if !queue.is_finished(&paper.id) {
                commands.push(Command::FinishReading(queue.active_since(&paper.id)));
            }
        }

        if self.has_notebook_target() {
            let capture = match source {
                Source::ReaderPdf => Some(ReaderAction::Page),
                Source::ReaderNotes => Some(ReaderAction::Note),
                Source::ReaderChat if !self.assistant.finalized_turns(&paper.id).is_empty() => {
                    Some(ReaderAction::Chat)
                }
                _ => None,
            };
            commands.extend(capture.map(Command::CaptureNotebook));
        }

        commands
    }

    fn library_and_queue_actions(&self, paper: &Paper, source: Source) -> Vec<Command> {
        let queue = &self.dashboard.queue;
        if let Source::ReadingQueue(since) = source {
            let mut commands = Vec::new();
            if queue.is_up_next(&paper.id) {
                commands.push(Command::MoveEarlier(
                    queue.move_available(&paper.id, MoveDirection::Earlier),
                ));
                commands.push(Command::MoveLater(
                    queue.move_available(&paper.id, MoveDirection::Later),
                ));
            }
            commands.extend([
                Command::FinishReading(Some(since)),
                Command::RemoveFromQueue,
            ]);
            return commands;
        }

        let saved = self.dashboard.save_status(&paper.id).is_some();
        let mut commands = Vec::new();
        if self.dashboard.note_membership_failed(&paper.id) {
            commands.push(Command::RetryLibraryMembership);
        } else if !saved && !matches!(source, Source::Saved) {
            commands.push(Command::SaveToLibrary);
        }
        if matches!(source, Source::ReaderCitation { readable: false }) {
            commands.push(Command::PaperDetails);
            return commands;
        }
        if !paper.id.has_pdf() {
            if self.dashboard.saved().readable_copy(&paper.id).is_some() {
                commands.push(Command::OpenSavedCopy);
            }
            commands.push(Command::PaperDetails);
            return commands;
        }

        if queue.retry_opened(&paper.id).is_some() {
            commands.push(Command::RetryOpened);
        }
        let queue_command = if queue.retry_add(&paper.id).is_some() {
            Command::RetryQueue
        } else if queue.contains(&paper.id) {
            Command::OpenQueue
        } else if !saved
            && matches!(
                source,
                Source::Browse | Source::Inbox | Source::ReaderCitation { .. }
            )
        {
            Command::SaveAndQueue
        } else {
            Command::AddToQueue
        };
        commands.push(queue_command);
        commands
    }

    // Parse the draft only when opening Actions, never during footer layout.
    fn add_page_link_actions(&self, commands: &mut Vec<Command>) {
        let Some(current) = self.current_paper_source() else {
            return;
        };
        let id = &current.paper().id;
        if SourceLink::new(id.clone(), Some(current.page())).is_none() {
            return;
        }

        commands.push(Command::InsertPageLink(current.page()));

        if let Some(link) = self.notes.link_at_cursor()
            && link.paper_id() == id
            && let Some(page) = link.page()
            && let Some((_, document, _)) = self.active_document()
            && page.get() <= document.page_count()
        {
            commands.push(Command::FollowPageLink(page));
        }
    }

    pub(super) fn follow_page_link(&mut self, paper: &PaperId, page: NonZeroUsize) {
        if self.notes.can_link_page(paper) {
            self.follow_reader_page(paper, page);
        }
    }

    pub(super) fn follow_chat_citation(&mut self, page: NonZeroUsize) {
        if let Some(paper) = self.assistant.citation_paper().cloned() {
            self.follow_reader_page(&paper, page);
        }
    }

    fn follow_reader_page(&mut self, paper: &PaperId, page: NonZeroUsize) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        if &reader.paper.id != paper
            || reader
                .document()
                .is_none_or(|pdf| page.get() > pdf.page_count())
        {
            return;
        }

        reader.jump_to_page(page.get(), self.graphics.get_mut());

        // Single-pane layouts need to reveal the PDF. Keep typing focus in split layouts.
        if self.workspace_layout(self.screen.get()).paper.is_empty() {
            self.focus_pane(Focus::Content);
        }
    }

    pub(super) fn execute_action(&mut self, command: Command, target: Target) {
        match (command, target.source) {
            (Command::FitPage, Source::ReaderPdf) => self.handle_content_key(KeyCode::Char('0')),
            (Command::FitWidth, Source::ReaderPdf) => self.handle_content_key(KeyCode::Char('w')),
            (Command::RecoverDraft, Source::ReaderNotes) => self.notes.recover_failed_draft(),
            (Command::ExplainPage, Source::ReaderChat) => self.side_command('e'),
            (Command::ChatCommands, Source::ReaderChat) if !self.assistant.has_draft() => {
                self.handle_assistant_key(KeyCode::Char('/').into());
            }
            (Command::CompleteSlashInput, Source::ReaderChat)
                if self.assistant.command_suggestions_open() =>
            {
                self.assistant.clear_chat_selection();
                self.assistant.clear_citation_focus();
                self.handle_assistant_key(KeyCode::Tab.into());
            }
            (Command::ChangeLevel, Source::ReaderChat) if !self.assistant.is_pending() => {
                self.assistant.clear_chat_selection();
                self.assistant.clear_citation_focus();
                self.choice_picker = Some(super::choice_picker::Picker::explanation_level(
                    &self.assistant,
                ));
            }
            (Command::ClearDraft, Source::ReaderChat) if !self.assistant.is_pending() => {
                self.handle_assistant_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
            }
            (Command::Cite, _) => self.open_citation(&target.paper),
            (Command::InsertSource, Source::ReaderNotes) => self.begin_insert_source(),
            (Command::Sources, Source::ReaderNotes) => self.open_note_sources(),
            (Command::InsertPageLink(page), Source::ReaderNotes) => {
                if let Some(link) = SourceLink::new(target.paper.id, Some(page)) {
                    self.notes.insert_page_link(&link, self.editor_input_mode());
                }
            }
            (Command::FollowPageLink(page), Source::ReaderNotes) => {
                self.follow_page_link(&target.paper.id, page);
            }
            (Command::CaptureNotebook(action), _) => {
                self.begin_notebook_capture(action, &target.paper.id);
            }
            (Command::AddToProject { saved }, _) => {
                let reader_position = self.reader.as_ref().and_then(|reader| {
                    if reader.paper.id != target.paper.id || reader.document().is_none() {
                        return None;
                    }

                    self.graphics.borrow().displayed_resume_position()
                });
                let position = self
                    .dashboard
                    .note_retry_position(&target.paper.id)
                    .or(reader_position)
                    .unwrap_or_default();
                self.project_ui
                    .show_destinations(target.paper, saved, position);
            }
            (Command::CitationNote, _) => self.edit_citation_note(target.paper),
            (Command::ExternalCitation, _) => self.external_citation(&target.paper),
            (Command::PaperDetails, Source::ReaderCitation { .. }) => {
                self.citation_details(&target.paper);
            }
            (Command::PaperDetails, _) => {
                self.show_record(&target.paper);
            }
            (Command::OpenSavedCopy, source) => {
                let Some(copy) = self
                    .dashboard
                    .saved()
                    .readable_copy(&target.paper.id)
                    .cloned()
                else {
                    return;
                };

                match (source, self.destination) {
                    (Source::Browse, _) => self.open_discovery_result(copy),
                    (Source::Inbox, _) => self.open_inbox_paper(copy),
                    (Source::ProjectPapers, Destination::ProjectPapers(id)) => {
                        self.start_reader(copy, super::ReaderOrigin::ProjectPapers(id));
                    }
                    _ => self.open(copy),
                }
            }
            (Command::SaveToLibrary, Source::Saved) => {}
            (Command::SaveToLibrary | Command::RetryLibraryMembership, _) => {
                let from_note = matches!(command, Command::RetryLibraryMembership)
                    || self.dashboard.note_membership_failed(&target.paper.id);
                self.ensure_paper_membership(target.paper, from_note);
            }
            (Command::SaveAndQueue | Command::AddToQueue, _) => {
                self.save_and_queue(target.paper, None);
            }
            (Command::OpenQueue, _) => self.open_queue_entry(target.paper.id),
            (Command::RetryOpened, _) => {
                if let Some(job) = self.dashboard.queue.retry_opened(&target.paper.id) {
                    self.dashboard.queue_job(job);
                }
            }
            (Command::RetryQueue, _) => self.retry_queue_add(&target.paper.id),
            (Command::MoveEarlier(true), Source::ReadingQueue(since)) => {
                self.dashboard.queue_job(QueueJob::Move(
                    target.paper.id,
                    since,
                    MoveDirection::Earlier,
                ));
            }
            (Command::MoveLater(true), Source::ReadingQueue(since)) => {
                self.dashboard.queue_job(QueueJob::Move(
                    target.paper.id,
                    since,
                    MoveDirection::Later,
                ));
            }
            (Command::FinishReading(since), Source::ReadingQueue(_) | Source::Saved) => {
                self.dashboard
                    .queue_job(QueueJob::Finish(target.paper.id, since));
            }
            (Command::RemoveFromQueue, Source::ReadingQueue(since)) => {
                self.dashboard
                    .queue_job(QueueJob::Remove(target.paper.id, since));
            }
            _ => {}
        }
    }

    pub(super) fn retry_browse_note_membership(&mut self) {
        if let Some(paper) = self.discovery.selected_paper()
            && self.dashboard.note_membership_failed(&paper.id)
        {
            let target = Target {
                paper: paper.clone(),
                source: Source::Browse,
            };
            self.execute_action(Command::RetryLibraryMembership, target);
        }
    }

    pub(super) fn open_workspace_actions(&mut self) {
        let mut commands = vec![Command::NewTab, Command::CyclePane];
        if self.focus.get() != Focus::Navigation
            && self.browse.is_none()
            && self.active_document().is_some()
        {
            commands.push(Command::ZoomPane);
        }
        commands.extend([Command::ResetPanes, Command::Quit]);

        self.cancel_pending_input();
        self.actions = Some(Menu {
            target: MenuTarget::Workspace,
            commands,
            selected: 0,
            scroll: RefCell::default(),
            buttons: Cell::default(),
        });
        self.graphics.get_mut().set_occluded(true);
    }

    pub(super) fn open_actions(&mut self) {
        if self.project_screen()
            && self.destination == Destination::ManageProjects
            && self.focus.get() == Focus::Content
        {
            self.open_project_actions();
            return;
        }

        let Some((paper, source)) = self.action_target() else {
            return;
        };
        let mut commands = self.available_actions(paper, source);
        if matches!(source, Source::ReaderPdf) && !self.graphics.borrow().reading_text() {
            commands.extend([Command::FitWidth, Command::FitPage]);
        }

        if matches!(source, Source::ReaderChat) && !self.assistant.is_pending() {
            commands.push(Command::ExplainPage);
            if self.assistant.has_draft() {
                if self.assistant.command_suggestions_open() {
                    commands.push(Command::CompleteSlashInput);
                }
                commands.push(Command::ChangeLevel);
                commands.push(Command::ClearDraft);
            } else {
                commands.push(Command::ChatCommands);
            }
        }

        if matches!(source, Source::ReaderNotes) && self.notes.can_link_page(&paper.id) {
            if self.notes.can_recover() {
                commands.insert(0, Command::RecoverDraft);
            }
            self.add_page_link_actions(&mut commands);
            commands.extend([Command::InsertSource, Command::Sources, Command::ExportNote]);
        }

        if matches!(
            source,
            Source::Browse
                | Source::Saved
                | Source::ReadingQueue(_)
                | Source::Inbox
                | Source::ProjectPapers
                | Source::ReaderCitation { .. }
        ) {
            commands.push(Command::Cite);
        }

        let Some(selected) = commands.iter().position(|command| command.enabled()) else {
            return;
        };

        let target = Target {
            paper: paper.clone(),
            source,
        };
        self.actions = Some(Menu {
            target: MenuTarget::Paper(target),
            commands,
            selected,
            scroll: RefCell::default(),
            buttons: Cell::default(),
        });
        self.graphics.get_mut().set_occluded(true);
    }

    pub(super) fn open_page_actions(
        &mut self,
        paper: Paper,
        links: impl IntoIterator<Item = SourceLink>,
    ) {
        let mut commands: Vec<_> = links
            .into_iter()
            .filter(|link| link.paper_id() == &paper.id)
            .filter_map(|link| link.page())
            .map(Command::FollowPageLink)
            .collect();
        if self.all_notes.editing() {
            if self.all_notes.editor.can_recover() {
                commands.insert(0, Command::RecoverDraft);
            }
            commands.extend([Command::InsertSource, Command::Sources, Command::ExportNote]);
        }
        if commands.is_empty() {
            return;
        }

        self.actions = Some(Menu {
            target: MenuTarget::Note(paper),
            commands,
            selected: 0,
            scroll: RefCell::default(),
            buttons: Cell::default(),
        });
    }

    fn open_project_actions(&mut self) {
        let options = self.project_ui.options();
        let Some(first) = options.first() else {
            return;
        };
        let id = match first {
            ProjectOption::Export(id)
            | ProjectOption::Rename(id)
            | ProjectOption::Archive(id)
            | ProjectOption::Restore(id) => *id,
        };
        let Some(project) = self.project_ui.projects().get(id) else {
            return;
        };

        self.actions = Some(Menu {
            target: MenuTarget::Project(project.name().to_owned()),
            commands: options.into_iter().map(Command::Project).collect(),
            selected: 0,
            scroll: RefCell::default(),
            buttons: Cell::default(),
        });
    }

    pub(super) fn handle_actions(&mut self, event: Event, screen: Rect) -> bool {
        let Some(menu) = &mut self.actions else {
            return false;
        };

        if let Some(outcome) = menu.handle(event, screen) {
            let menu = self.actions.take().expect("Actions owns this event");
            if let Outcome::Run(command) = outcome {
                match (command, menu.target) {
                    (Command::NewTab, MenuTarget::Workspace) => self.show_discovery(),
                    (Command::CyclePane, MenuTarget::Workspace) => self.cycle_pane(false),
                    (Command::ZoomPane, MenuTarget::Workspace) => self.toggle_workspace_expansion(),
                    (Command::ResetPanes, MenuTarget::Workspace) => self.reset_pane_sizes(),
                    (Command::Quit, MenuTarget::Workspace) => {
                        let _ = self.request_quit();
                    }
                    (Command::Project(option), MenuTarget::Project(_)) => {
                        let action = self.project_ui.choose_option(option);
                        self.apply_project_action(action);
                    }
                    (Command::RecoverDraft, MenuTarget::Note(_)) => {
                        self.all_notes.editor.recover_failed_draft();
                    }
                    (Command::ExportNote, _) => self.export_note(),
                    (Command::InsertSource, MenuTarget::Note(_)) => self.begin_insert_source(),
                    (Command::Sources, MenuTarget::Note(_)) => self.open_note_sources(),
                    (Command::FollowPageLink(page), MenuTarget::Note(paper)) => {
                        if let Some(link) = SourceLink::new(paper.id, Some(page)) {
                            self.follow_note_link(link);
                        }
                    }
                    (command, MenuTarget::Paper(target)) => self.execute_action(command, target),
                    _ => {}
                }
            }
        }

        true
    }
}

#[test]
fn dialog_frame_and_keys() {
    use crate::workspace::dialog_tests::assert_dialog;
    let menu = Menu {
        target: MenuTarget::Note(crate::workspace::dialog_tests::paper()),
        commands: vec![Command::Cite, Command::Sources, Command::ExportNote],
        selected: 0,
        scroll: RefCell::default(),
        buttons: Cell::default(),
    };
    assert_dialog("Actions", "Enter", |frame| menu.draw(frame));
}
