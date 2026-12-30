use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};

use crate::theme;

use super::{WorkspaceLayout, pane_content};
use crate::workspace::{
    Focus, Workspace,
    actions::{Command, Source},
    cite,
    keybindings::{
        ABSTRACT_HINT, ABSTRACT_KEY, ACTIONS_HINT, ADD_PAPERS_HINT, ADD_PAPERS_KEY,
        EDITOR_ACTIONS_HINT, EXPORT_HINT, EXPORT_KEY, KEYBINDINGS_KEY, OPEN_NOTEBOOK_HINT,
        OPEN_QUEUE_HINT, PrefixKey, REMOVE_PAPER_HINT, REMOVE_PAPER_KEY, SETTINGS_KEY,
    },
    reader::Recovery,
    sidebar::Destination,
    text::{trailing_excerpt, wrapped_excerpt},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaperList {
    Browse,
    Library,
}

const OPEN_PAPER: Option<StatusCommand> = Some(StatusCommand::Key(KeyCode::Enter));
const CONTROL_GAP: usize = 2;
const FINDINGS_CONTROL: (StatusCommand, &str, &str) =
    (StatusCommand::Key(KeyCode::Char('i')), "i", "Findings");
const COMPACT_FOOTER_COLUMNS: usize = 36;
const MIN_PANE_ROWS: u16 = 2;
// Keep the mode tabs, input and model or Vim status above the keys.
const MIN_SIDE_ROWS: u16 = 3;
const SAVED_SCOPE_ROWS: u16 = 3;
const PAPER_LIST_FOOTER_ROWS: usize = 2;
const READER_FEEDBACK_ROWS: usize = 2;

pub(super) fn footer_content(area: Rect) -> Rect {
    let padded =
        usize::from(area.width) >= COMPACT_FOOTER_COLUMNS + 2 * usize::from(theme::PANEL_PADDING);
    let inset = if padded { theme::PANEL_PADDING } else { 0 };

    area.inner(Margin::new(inset, 0))
}

pub(in crate::workspace) const CHECKLIST_WIDTH: u16 = 65;

/// Click targets must match the exact key and label that fit on this frame.
pub(in crate::workspace) fn draw_dialog_actions<const N: usize>(
    frame: &mut Frame,
    area: Rect,
    bindings: [(&str, &str); N],
    primary: bool,
) -> [Rect; N] {
    let mut hits = [Rect::default(); N];
    let mut x = area.x;
    for (index, binding) in bindings.into_iter().enumerate() {
        let line = theme::dialog_keys(&[binding], primary && index == 0);
        let width = line.width() as u16;
        if area.is_empty() || width > area.right().saturating_sub(x) {
            break;
        }

        hits[index] = Rect::new(x, area.y, width, 1);
        frame.render_widget(line, hits[index]);
        x += width + CONTROL_GAP as u16;
    }
    hits
}

pub(in crate::workspace) fn draw_checklist_actions(
    frame: &mut Frame,
    area: Rect,
    selectable: bool,
) -> [Rect; 3] {
    let mut actions = [Rect::default(); 3];
    let mut x = area.x;
    if area.is_empty() {
        return actions;
    }

    let bindings = [("Enter", "Apply"), ("Esc", "Cancel"), ("Space", "Toggle")];

    let compact = theme::shortcuts(&bindings).width() > usize::from(area.width);
    for (target, (key, label)) in actions.iter_mut().zip(bindings) {
        let primary = key == "Enter";
        if !selectable && key != "Esc" {
            continue;
        }

        let line = if compact {
            let space = if area.width < 35 && key == "Space" {
                ""
            } else {
                " "
            };
            Line::from(vec![
                Span::styled(
                    key,
                    if primary {
                        theme::primary_action()
                    } else {
                        theme::keycap(key).style
                    },
                ),
                Span::styled(format!("{space}{label}"), theme::muted()),
            ])
        } else {
            theme::dialog_keys(&[(key, label)], primary)
        };

        let width = line.width() as u16;
        if width > area.right().saturating_sub(x) {
            break;
        }

        *target = Rect::new(x, area.y, width, 1);
        frame.render_widget(line, *target);
        x += width + if compact { 1 } else { CONTROL_GAP as u16 };
    }

    actions
}

pub(in crate::workspace) fn dialog_content(area: Rect) -> Rect {
    let inner = footer_content(Block::bordered().inner(area));
    // On short screens preserve a choice, its context and the action row.
    let top_gap = u16::from(inner.height >= 6);
    super::below_header(inner, top_gap)
}

use theme::footer_rule;
pub(in crate::workspace) use theme::{draw_footer_rule, shortcut_rows};

fn compact_shortcut(key: &str, label: &str, style: Style) -> Line<'static> {
    shortcut_with_gap(key, label, style, " ")
}

fn shortcut_with_gap(key: &str, label: &str, style: Style, gap: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(key.to_owned(), theme::text().bg(theme::KEYCAP)),
        Span::styled(format!("{gap}{label}"), style),
    ])
}

#[derive(Clone, Copy)]
pub(in crate::workspace) enum StatusCommand {
    Prefix(char),
    FocusToolbar,
    SubmitFind,
    SubmitChat,
    Actions,
    FocusPdf,
    EditorControl(char),
    OpenNotebook,
    Key(KeyCode),
    RetryNoteMembership,
    OpenQueue,
}

#[derive(Default)]
pub(in crate::workspace) struct PaneFooter {
    pane: Option<Rect>,
    area: Rect,
    rule: Rect,
    lines: Vec<Line<'static>>,
    actions: Vec<(usize, u16, u16, StatusCommand)>,
    gap: usize,
    pub(super) saved_warning: bool,
    width: usize,
    max_rows: usize,
}

impl PaneFooter {
    fn new(width: u16, max_rows: usize) -> Self {
        Self {
            width: usize::from(width),
            max_rows,
            gap: CONTROL_GAP,
            ..Self::default()
        }
    }

    fn dock(&mut self, area: Rect) {
        self.area = area;
    }

    fn place(&mut self, pane: Rect, content: Rect, min_body: u16) {
        if self.lines.is_empty() {
            return;
        }

        let rows = self.lines.len() as u16;
        let [_, rule, keys] = shortcut_rows(content, rows, min_body);
        self.area = keys;
        self.rule = rule;
        self.pane = Some(pane);
    }

    pub(super) fn height(&self) -> u16 {
        self.area.height + self.rule.height
    }

    pub(super) fn body_for(&self, pane: Rect) -> Option<Rect> {
        if self.pane == Some(pane) && !self.area.is_empty() {
            return Some(Rect {
                height: pane.height - self.height(),
                ..pane
            });
        }

        None
    }

    fn dim_controls(&mut self) {
        for line in &mut self.lines {
            for span in &mut line.spans {
                span.style = span.style.add_modifier(Modifier::DIM);
            }
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        draw_footer_rule(frame, self.rule);

        for (line, row) in self.lines.iter().zip(self.area.rows()) {
            frame.render_widget(line, row);
        }
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        for &(row, start, end, _) in &self.actions {
            let bounds = Rect::new(
                self.area.x + start,
                self.area.y + row as u16,
                end - start,
                1,
            );
            hover.paint(frame, bounds.intersection(self.area));
        }
    }

    pub(super) fn command_at(&self, point: Position) -> Option<StatusCommand> {
        if !self.area.contains(point) {
            return None;
        }

        let x = point.x - self.area.x;
        let y = usize::from(point.y - self.area.y);
        self.actions
            .iter()
            .find(|&&(row, start, end, _)| row == y && start <= x && x < end)
            .map(|&(_, _, _, command)| command)
    }

    fn fits(&self, line: &Line<'_>) -> bool {
        self.fits_width(line.width())
    }

    fn fits_width(&self, width: usize) -> bool {
        let used = self.lines.last().map_or(0, Line::width);
        let gap = if used > 0 { self.gap } else { 0 };

        used + gap + width <= self.width
    }

    pub(in crate::workspace) fn push(
        &mut self,
        mut line: Line<'static>,
        command: Option<StatusCommand>,
    ) -> bool {
        if self.max_rows == 0 || line.width() > self.width {
            return false;
        }

        if self.lines.is_empty() || !self.fits(&line) {
            if self.lines.len() >= self.max_rows {
                return false;
            }
            self.lines.push(Line::default());
        }

        let row = self.lines.len() - 1;
        let current = &mut self.lines[row];
        if current.width() > 0 {
            current.push_span(" ".repeat(self.gap));
        }
        let start = current.width() as u16;
        current.spans.append(&mut line.spans);
        if let Some(command) = command {
            self.actions
                .push((row, start, current.width() as u16, command));
        }

        true
    }

    fn new_row(&mut self) {
        if self.lines.len() < self.max_rows {
            self.lines.push(Line::default());
        }
    }

    pub(in crate::workspace) fn disabled_shortcuts(&mut self, bindings: &[(&str, &str)]) {
        for &binding in bindings {
            let control = theme::shortcuts(&[binding]);
            if !self.fits(&control) {
                break;
            }

            self.push(theme::disabled_control(control), None);
        }
    }

    pub(in crate::workspace) fn shortcut(
        &mut self,
        command: StatusCommand,
        key: &str,
        label: &str,
    ) {
        let control = theme::shortcuts(&[(key, label)]);
        if self.fits(&control) {
            self.push(control, Some(command));
        } else {
            self.link(command, label);
        }
    }

    pub(in crate::workspace) fn cite_shortcut(&mut self) {
        let command = StatusCommand::Key(KeyCode::Char(cite::KEY));
        self.push(theme::shortcuts(&[(cite::HINT, "Cite")]), Some(command));
    }

    pub(in crate::workspace) fn open_shortcut(&mut self, label: &str) {
        let command = StatusCommand::Key(KeyCode::Enter);
        let style = theme::primary_action();
        let control = theme::keycap_action("Enter", label, style);

        if self.fits(&control) {
            self.push(control, Some(command));
        } else {
            self.push(Line::from(theme::action_label(label, style)), Some(command));
        }
    }

    pub(in crate::workspace) fn subject_controls(&mut self, star: &str) {
        let controls = [('s', star), ('f', "Filter"), ('v', "Lists")];
        let choose = theme::keycap_action("Enter", "Choose", theme::primary_action());
        let full_width = choose.width()
            + controls
                .iter()
                .map(|(key, label)| {
                    CONTROL_GAP + theme::shortcuts(&[(&key.to_string(), label)]).width()
                })
                .sum::<usize>();
        if self.fits_width(full_width) {
            self.open_shortcut("Choose");
            for (key, label) in controls {
                self.shortcut(
                    StatusCommand::Key(KeyCode::Char(key)),
                    &key.to_string(),
                    label,
                );
            }
            return;
        }

        // Keep all subject actions visible in a split terminal.
        self.gap = 1;
        let compact: Vec<_> = controls
            .into_iter()
            .map(|(key, label)| {
                let line = compact_shortcut(&key.to_string(), label, theme::muted());
                (StatusCommand::Key(KeyCode::Char(key)), line)
            })
            .collect();

        let reserved = compact
            .iter()
            .map(|(_, line)| self.gap + line.width())
            .sum::<usize>();
        if !self.fits_width(choose.width() + reserved) {
            let enter = theme::action_label("Enter", theme::primary_action());
            self.push(Line::from(enter), Some(StatusCommand::Key(KeyCode::Enter)));
        } else {
            self.open_shortcut("Choose");
        }

        for (command, line) in compact {
            self.push(line, Some(command));
        }
    }

    pub(in crate::workspace) fn browse_paper_controls(
        &mut self,
        dismiss: Option<&'static str>,
        escape_available: bool,
        actions: bool,
        queued: bool,
        has_preview_column: bool,
        has_pdf: bool,
    ) {
        let mut controls = Vec::new();
        if let Some(label) = dismiss {
            controls.push((StatusCommand::Key(KeyCode::Esc), "Esc", label));
        } else if !has_preview_column {
            controls.push(FINDINGS_CONTROL);
        }

        controls.push((
            StatusCommand::Key(KeyCode::Char(ABSTRACT_KEY)),
            ABSTRACT_HINT,
            "Abstract",
        ));
        if actions {
            controls.push((StatusCommand::Actions, ACTIONS_HINT, "Actions"));
        }

        let label = if has_pdf { "Open" } else { "Details" };
        self.paper_controls(label, PaperList::Browse, controls, queued, escape_available);
    }

    pub(in crate::workspace) fn preview_findings(&mut self, column: u16) {
        let (command, key, label) = FINDINGS_CONTROL;
        let shortcut = theme::shortcuts(&[(key, label)]);
        let start = usize::from(column.saturating_sub(self.area.x));
        if let Some(row) = self.lines.last_mut()
            && start + shortcut.width() <= self.width
            && start >= row.width() + self.gap
        {
            // Leave the normal inter-control gap for push so only the shortcut is clickable.
            let padding = start - row.width() - self.gap;
            row.push_span(" ".repeat(padding));
        }

        self.shortcut(command, key, label);
    }

    fn paper_controls_width(open: &Line<'_>, controls: &[(StatusCommand, &str, &str)]) -> usize {
        open.width()
            + controls
                .iter()
                .map(|(_, key, label)| CONTROL_GAP + theme::shortcuts(&[(key, label)]).width())
                .sum::<usize>()
    }

    fn compact_paper_controls(
        &mut self,
        label: &str,
        list: PaperList,
        controls: &[(StatusCommand, &str, &str)],
    ) -> bool {
        // Allow one space between commands and one between each key and label.
        let reserved = controls
            .iter()
            .map(|(_, key, label)| 2 + Line::raw(*key).width() + Line::raw(*label).width())
            .sum::<usize>();
        let mut primary = theme::keycap_action("Enter", label, theme::primary_action());
        if !self.fits_width(primary.width() + reserved) {
            primary = compact_shortcut("Enter", label, theme::primary_action());
        }
        if !self.fits_width(primary.width() + reserved) {
            // Keep the full Enter key on tiny queues with room for only the menu and keys.
            if list == PaperList::Library && self.width < COMPACT_FOOTER_COLUMNS {
                return false;
            }
            primary = compact_shortcut("↵", label, theme::primary_action());
        }
        let gap = if self.fits_width(primary.width() + reserved) {
            " "
        } else if list == PaperList::Browse
            && self.fits_width(primary.width() + reserved - controls.len())
        {
            // Framed Browse results can fit the keycaps directly beside their labels.
            ""
        } else {
            return false;
        };

        self.gap = 1;
        self.push(primary, OPEN_PAPER);
        for &(command, key, label) in controls {
            let line = shortcut_with_gap(key, label, theme::muted(), gap);
            self.push(line, Some(command));
        }
        true
    }

    fn paper_controls(
        &mut self,
        label: &str,
        list: PaperList,
        mut controls: Vec<(StatusCommand, &str, &'static str)>,
        queued: bool,
        escape_available: bool,
    ) {
        if queued {
            controls.push((
                StatusCommand::OpenQueue,
                OPEN_QUEUE_HINT,
                Command::OpenQueue.label(),
            ));
        }

        let open = theme::keycap_action("Enter", label, theme::primary_action());
        let full_width = Self::paper_controls_width(&open, &controls);
        if full_width > self.width {
            self.gap = 1;
            let tight_width = full_width - controls.len() * (CONTROL_GAP - self.gap);
            if tight_width > self.width
                && !queued
                && escape_available
                && self.compact_paper_controls(label, list, &controls)
            {
                return;
            }
        }

        // Keep the queue key and label together, then budget for every other
        // mouse target before expanding keycaps to full shortcuts.
        let queue_width =
            theme::shortcuts(&[(OPEN_QUEUE_HINT, Command::OpenQueue.label())]).width();
        let minimum = |command: StatusCommand, key: &str, label: &str, labels: bool| {
            if matches!(command, StatusCommand::OpenQueue) {
                queue_width
            } else if labels || (queued && matches!(command, StatusCommand::Actions)) {
                label.len()
            } else {
                theme::keycap(key).width()
            }
        };
        let controls_width = |labels| {
            controls
                .iter()
                .map(|&(command, key, label)| minimum(command, key, label, labels) + self.gap)
                .sum::<usize>()
        };

        let open_label = theme::action_label(label, theme::primary_action());
        let room_for_labels = open_label.width() + controls_width(true) <= self.width;
        let resume = !matches!(label, "Open" | "Details");
        let keep_enter = open.width() + controls_width(true) <= self.width
            || (resume && open.width() + controls_width(false) <= self.width);
        let show_labels = room_for_labels && !resume;
        let mut reserved = controls_width(show_labels);

        let primary = if keep_enter && self.fits(&open) {
            open
        } else if open_label.width() + reserved > self.width && resume {
            Line::from(theme::action_label("Open", theme::primary_action()))
        } else {
            Line::from(open_label)
        };
        self.push(primary, OPEN_PAPER);

        for (command, key, label) in controls {
            reserved -= minimum(command, key, label, show_labels) + self.gap;

            // The prefix consumes Escape, but clicking the label still dismisses Findings.
            if !escape_available && matches!(command, StatusCommand::Key(KeyCode::Esc)) {
                self.link(command, label);
                continue;
            }

            let shortcut = theme::shortcuts(&[(key, label)]);
            let control = if self.fits_width(shortcut.width() + reserved) {
                shortcut
            } else if self.fits_width(label.len() + reserved)
                && !matches!(command, StatusCommand::OpenQueue)
            {
                Line::styled(label, theme::muted())
            } else {
                Line::from(theme::keycap(key))
            };

            self.push(control, Some(command));
        }
    }

    pub(in crate::workspace) fn queue_shortcut(&mut self) {
        let shortcut = theme::shortcuts(&[(OPEN_QUEUE_HINT, Command::OpenQueue.label())]);
        if self.fits(&shortcut) {
            self.push(shortcut, Some(StatusCommand::OpenQueue));
        } else if self.fits_width(theme::keycap(OPEN_QUEUE_HINT).width()) {
            self.push(
                Line::from(theme::keycap(OPEN_QUEUE_HINT)),
                Some(StatusCommand::OpenQueue),
            );
        }
    }

    pub(in crate::workspace) fn link(&mut self, command: StatusCommand, label: &str) {
        self.push(
            Line::styled(label.to_owned(), theme::pane_title(true)),
            Some(command),
        );
    }

    fn notice(&mut self, message: &str, error: bool) -> bool {
        let style = if error {
            theme::muted().fg(theme::ERROR)
        } else {
            theme::muted()
        };
        let line = Line::styled(message.to_owned(), style);
        if self.fits(&line) {
            return self.push(line, None);
        }

        if self.lines.last().is_some_and(|line| line.width() == 0) {
            self.lines.pop();
        }
        let remaining = self.max_rows.saturating_sub(self.lines.len());
        let rows = wrapped_excerpt(message, self.width, remaining);
        let visible = !rows.is_empty();
        self.lines
            .extend(rows.into_iter().map(|row| Line::styled(row, style)));

        visible
    }

    fn project_feedback(&mut self, message: &str) {
        let label = Line::styled(message.to_owned(), theme::muted());
        if self.push(label, None) {
            return;
        }

        if self.lines.len() < self.max_rows {
            // Keep both the operation and the distinctive end of the destination.
            let first = wrapped_excerpt(message, self.width, 1);
            let start = first.first().map_or("", String::as_str);
            let lead =
                crate::workspace::text::truncate(start.trim_end_matches('…'), self.width / 2);
            let suffix = trailing_excerpt(message, self.width - Line::raw(&lead).width() - 1);
            self.lines
                .push(Line::styled(format!("{lead} {suffix}"), theme::muted()));
        }
    }
}

pub(super) fn place(workspace: &Workspace, layout: &mut WorkspaceLayout) {
    if workspace.browse.is_some() {
        let framed = super::browse_has_frame(layout.paper);
        let content = if framed {
            pane_content(layout.paper)
        } else {
            layout.paper
        };
        layout.footer = browse_footer(workspace, layout, footer_content(content));
        return;
    }

    if workspace.reader.is_some() {
        place_reader(workspace, layout);
        return;
    }

    // Keep the queue's height and scroll position while its Actions menu is open.
    let queue_actions = workspace.on_reading_queue() && workspace.actions.is_some();
    if workspace.overlay_open() && !workspace.assistant.model_picker_open() && !queue_actions {
        return;
    }

    // Saved can still report library errors and offer Retry in the tree.
    let saved = workspace.saved_landing();
    if layout.paper.is_empty() && !saved {
        return;
    }

    if workspace.project_screen() && workspace.destination == Destination::ManageProjects {
        place_project_manager(workspace, layout);
        return;
    }

    let project_papers = workspace.project_screen()
        && matches!(workspace.destination, Destination::ProjectPapers(_));

    let (pane, framed) = if layout.paper.is_empty() {
        (layout.tree, false)
    } else {
        (layout.paper, true)
    };
    let content = if framed { pane_content(pane) } else { pane };
    let paper_list =
        saved || project_papers || workspace.notes_screen() || workspace.activity_screen();
    let min_body_rows = if saved && workspace.dashboard.scope_visible() {
        SAVED_SCOPE_ROWS
    } else {
        MIN_PANE_ROWS
    };
    if content.height <= min_body_rows || content.width == 0 {
        return;
    }

    let queue = &workspace.dashboard.queue;
    if workspace.on_reading_queue() && queue.show_invitation(super::pane_with_shortcuts(content)) {
        // Never shrink the invitation out of view to make room for inactive keys.
        let [body, _, _] = shortcut_rows(content, 1, min_body_rows);
        if queue.show_invitation(super::pane_with_shortcuts(body)) {
            let content = footer_content(content);
            let mut footer = PaneFooter::new(content.width, 1);
            footer.disabled_shortcuts(&[
                ("f", "Finish"),
                (REMOVE_PAPER_HINT, "Remove"),
                (ACTIONS_HINT, "Actions"),
                (cite::HINT, "Cite"),
            ]);
            footer.place(pane, content, min_body_rows);
            layout.footer = footer;
        }
        return;
    }
    if workspace.on_reading_queue()
        && workspace.dashboard.empty()
        && let Some(row) = workspace
            .dashboard
            .queue
            .first_paper_action(super::pane_with_shortcuts(content))
    {
        let mut action = PaneFooter::new(row.width, 1);
        action.open_shortcut("Browse papers");
        action.dock(row);
        layout.footer = action;
        return;
    }

    let available = usize::from(content.height - min_body_rows);
    let content = footer_content(content);
    let queued_project = project_papers && workspace.queue_shortcut_target().is_some();
    let max_rows = if queued_project {
        // Wrapped project actions can use both rows before a warning or Notes and Cite.
        available.min(PAPER_LIST_FOOTER_ROWS + 1)
    } else if paper_list {
        available.min(PAPER_LIST_FOOTER_ROWS)
    } else {
        available.min(1)
    };
    let mut footer = PaneFooter::new(content.width, max_rows);
    if (workspace.notes_screen() || workspace.notebook_screen())
        && let Some(message) = workspace.graphics.borrow().note_feedback()
    {
        footer.notice(message, message == "Copy failed");
    }
    if workspace.activity_screen() {
        if workspace.activity.can_open() {
            footer.open_shortcut(workspace.activity.open_label());
        }
    } else if workspace.notes_screen() {
        if !workspace.all_notes.pristine() {
            workspace.note_controls(&mut footer);
        } else if content.height >= 14 {
            footer.disabled_shortcuts(&[("Enter", "Edit"), ("p", "Paper"), ("o", "Notebook")]);
        }
    } else if saved {
        saved_controls(workspace, &mut footer, content);

        // Enter already belongs to Browse papers in the empty list.
        if framed && workspace.dashboard.empty() && footer.lines.is_empty() && content.height >= 12
        {
            footer.disabled_shortcuts(&[
                (REMOVE_PAPER_HINT, "Remove"),
                (ACTIONS_HINT, "Actions"),
                (cite::HINT, "Cite"),
            ]);
        }
    } else if workspace.on_reading_queue() {
        queue_controls(workspace, &mut footer, available);
    } else {
        if project_papers {
            project_paper_controls(workspace, &mut footer);
        }
        route_controls(workspace, &mut footer);
    }

    if workspace.focus.get() == Focus::Content && workspace.paper_row_note().is_some() {
        let key = KeyCode::Char(crate::workspace::all_notes::NOTE_KEY);
        footer.push(
            theme::shortcuts(&[("n", "Notes")]),
            Some(StatusCommand::Key(key)),
        );
    }

    let queue_actions = workspace.on_reading_queue() && !workspace.dashboard.queue.searching();
    if (saved || queue_actions || project_papers) && workspace.cite_target().is_some() {
        footer.cite_shortcut();
    }

    footer.place(pane, content, min_body_rows);

    // These views draw their own shortcuts immediately above any route feedback.
    if workspace.inbox_screen() || workspace.notebook_screen() {
        footer.rule = Rect::default();
    }

    layout.footer = footer;
}

fn browse_footer(workspace: &Workspace, layout: &WorkspaceLayout, content: Rect) -> PaneFooter {
    const MIN_FOOTER_HEIGHT: u16 = 5;
    const MIN_RESULTS_ROWS: u16 = 4;
    const MIN_SUBJECT_ROWS: u16 = 5;

    if content.height < MIN_FOOTER_HEIGHT || content.width == 0 {
        return PaneFooter::default();
    }

    let mut footer = PaneFooter::new(content.width, 1);
    workspace_feedback(workspace, &mut footer);
    if let Some(feedback) = workspace.project_ui.feedback() {
        footer.project_feedback(feedback);
    }

    if let Some(message) = workspace.discovery.page_error() {
        footer.notice(message, true);
    }

    if layout.browse_note_status.is_empty()
        && let Some((paper, source)) = workspace.action_target()
    {
        paper_feedback(workspace, &mut footer, &paper.id, source);
    }

    // A short subject tree needs both the expanded category and its first child.
    let min_body = if workspace.discovery.actions_available() {
        MIN_RESULTS_ROWS
    } else {
        MIN_SUBJECT_ROWS
    };
    let rows = footer.lines.len() as u16 + 1;
    let [body, rule, _] = shortcut_rows(content, rows, min_body);
    let area = super::below_header(content, body.height);

    // Count the divider as a line between feedback and keys so clicks and hover
    // use the same row offsets as the rendered controls.
    if !rule.is_empty() {
        footer.lines.push(footer_rule(rule.width));
    }

    footer.dock(area);
    footer.max_rows = usize::from(area.height);
    footer.new_row();
    // Populate the shortcuts after Browse has measured the visible Preview column.
    footer
}

fn place_project_manager(workspace: &Workspace, layout: &mut WorkspaceLayout) {
    const MIN_MANAGER_BODY_ROWS: u16 = 3;

    let pane = layout.paper;
    let content = pane_content(pane);
    let content = footer_content(content);
    if content.width == 0 || content.height <= MIN_MANAGER_BODY_ROWS {
        return;
    }

    let available = usize::from(content.height - MIN_MANAGER_BODY_ROWS);
    let manager = &workspace.project_ui;
    let error = manager.manager_error();
    let feedback = manager.feedback();
    let has_message = error.is_some() || feedback.is_some();

    // Keep a row available for the action result, even when shortcuts wrap.
    let max_rows = available.min(PAPER_LIST_FOOTER_ROWS + usize::from(has_message));
    let message_row = has_message && max_rows > 1;
    let mut footer = PaneFooter::new(content.width, max_rows - usize::from(message_row));

    if !manager.first_project() {
        manager_controls(manager, &mut footer);
    } else if !has_message {
        footer.disabled_shortcuts(&[
            ("Enter", "Open project"),
            ("f", "Show archived"),
            (ACTIONS_HINT, "Actions"),
        ]);
    }

    if message_row {
        footer.max_rows = max_rows;
        footer.new_row();
    }
    if let Some(error) = error {
        footer.notice(error, true);
    } else if let Some(feedback) = feedback {
        footer.notice(feedback, false);
    }

    footer.place(pane, content, MIN_MANAGER_BODY_ROWS);
    layout.footer = footer;
}

fn manager_controls(manager: &crate::workspace::projects::ProjectUi, footer: &mut PaneFooter) {
    for (key, label, command) in manager.manager_shortcuts() {
        if command == KeyCode::Enter {
            footer.open_shortcut(label);

            // Count the green label's trailing space toward the next gap to avoid an extra footer row.
            footer.gap = CONTROL_GAP - 1;
            continue;
        }

        let command = StatusCommand::Key(command);
        let shortcut = theme::shortcuts(&[(key, label)]);
        if !footer.push(shortcut, Some(command)) {
            footer.link(command, label);
        }
        footer.gap = CONTROL_GAP;
    }
}

impl Workspace {
    fn saved_landing(&self) -> bool {
        self.destination == super::super::sidebar::Destination::Saved
            && self.browse.is_none()
            && self.reader.is_none()
            && !self.notebook_screen()
    }
}

fn saved_controls(workspace: &Workspace, footer: &mut PaneFooter, content: Rect) {
    let dashboard = &workspace.dashboard;
    let warning = dashboard.compact_load_warning(content);
    let retry = workspace.can_retry_saved_library();
    let compact = footer.width <= COMPACT_FOOTER_COLUMNS;
    let project_feedback = workspace.project_ui.feedback();
    if workspace.focus.get() == Focus::Content && !dashboard.editing_filter() {
        if let Some(paper) = dashboard.openable_paper() {
            let open_label = dashboard.open_label(&paper.id);
            let queue = &dashboard.queue;
            let queue_notice = queue.add_notice(&paper.id);
            let warning_needs_room = compact && retry && warning.is_some();
            let show_remove = !compact || (queue_notice.is_none() && project_feedback.is_none());
            if workspace.queue_shortcut_target().is_some() && !warning_needs_room {
                queued_saved_controls(footer, &open_label, show_remove);
            } else {
                footer.open_shortcut(&open_label);
                if !warning_needs_room {
                    if show_remove {
                        footer.shortcut(
                            StatusCommand::Key(KeyCode::Char(REMOVE_PAPER_KEY)),
                            REMOVE_PAPER_HINT,
                            "Remove",
                        );
                    }
                    add_actions(workspace, footer);
                }
            }

            if compact && queue_notice.is_some() {
                footer.new_row();
            }
            if queue.retry_opened(&paper.id).is_some() {
                footer.notice("Could not record successful open", true);
            } else if let Some(notice) = queue_notice {
                footer.notice(notice, false);
            }
        } else if dashboard.is_refreshing() {
            footer.notice("Refreshing…", false);
        }
    }

    if retry {
        let command = StatusCommand::Key(KeyCode::Char('r'));
        if warning.is_some() {
            footer.link(command, "Retry");
        } else {
            footer.shortcut(command, "r", "Retry");
        }
    }
    if let Some((_, error)) = &dashboard.removal_error {
        footer.notice(error, true);
    } else if let Some(warning) = warning {
        footer.saved_warning = footer.notice(warning, true);
    }
    if let Some(feedback) = project_feedback {
        footer.project_feedback(feedback);
    }
    if dashboard.pane_save_failed {
        footer.notice("Could not save pane sizes", true);
    }
}

fn queued_saved_controls(footer: &mut PaneFooter, label: &str, show_remove: bool) {
    let actions = (StatusCommand::Actions, ACTIONS_HINT, "Actions");
    if !show_remove {
        footer.paper_controls(label, PaperList::Library, vec![actions], true, true);
        return;
    }

    let remove = (
        StatusCommand::Key(KeyCode::Char(REMOVE_PAPER_KEY)),
        REMOVE_PAPER_HINT,
        "Remove",
    );
    let remove_link = theme::shortcuts(&[(remove.1, remove.2)]);
    let actions_link = theme::shortcuts(&[(actions.1, actions.2)]);
    let queue_link = theme::shortcuts(&[(OPEN_QUEUE_HINT, Command::OpenQueue.label())]);
    let open = theme::action_label(label, theme::primary_action());

    // A bare removal key next to "Actions" reads as one shortcut. Wrap between
    // controls when each pair fits but the complete row does not.
    let gap = 1;
    let first = open.width() + gap + queue_link.width();
    let second = remove_link.width() + gap + actions_link.width();
    let pairs_fit = footer.max_rows > 1 && first.max(second) <= footer.width;
    if !pairs_fit || first + gap + second <= footer.width {
        footer.paper_controls(label, PaperList::Library, vec![remove, actions], true, true);
        return;
    }

    footer.gap = gap;
    if first + theme::keycap("Enter").width() <= footer.width {
        footer.open_shortcut(label);
    } else {
        footer.push(Line::from(open), Some(StatusCommand::Key(KeyCode::Enter)));
    }
    footer.push(queue_link, Some(StatusCommand::OpenQueue));

    // Leave room for the optional Notes shortcut after Actions.
    footer.new_row();
    footer.push(remove_link, Some(remove.0));
    footer.push(actions_link, Some(actions.0));
}

fn queue_controls(workspace: &Workspace, footer: &mut PaneFooter, available: usize) {
    let dashboard = &workspace.dashboard;
    let queue = &dashboard.queue;
    let enter = StatusCommand::Key(KeyCode::Enter);

    if queue.searching() {
        footer.shortcut(enter, "Enter", "Apply");
        footer.shortcut(StatusCommand::Key(KeyCode::Esc), "Esc", "Cancel");
        return;
    }

    let mut recovery = Vec::new();
    if queue.has_retry() {
        recovery.push((StatusCommand::Key(KeyCode::Char('r')), "r", "Retry"));
    }
    if queue.has_undo() {
        recovery.push((StatusCommand::Key(KeyCode::Char('u')), "u", "Undo"));
    }

    let Some(id) = queue.selected_id() else {
        for (command, key, label) in recovery {
            footer.shortcut(command, key, label);
        }
        if queue.can_browse() {
            let label = if dashboard.empty() {
                "Browse papers"
            } else {
                "Browse saved papers"
            };
            footer.shortcut(enter, "Enter", label);
        }
        return;
    };

    let open_label = dashboard.open_label(id);
    let finish = (StatusCommand::Key(KeyCode::Char('f')), "f", "Finish");
    let remove = (
        StatusCommand::Key(KeyCode::Char(REMOVE_PAPER_KEY)),
        REMOVE_PAPER_HINT,
        "Remove",
    );
    let actions = (StatusCommand::Actions, ACTIONS_HINT, "Actions");
    let controls = [finish, remove, actions]
        .into_iter()
        .chain(recovery.iter().copied())
        .collect::<Vec<_>>();
    let open = theme::keycap_action("Enter", &open_label, theme::primary_action());
    let full_width = PaneFooter::paper_controls_width(&open, &controls);

    if footer.fits_width(full_width) {
        footer.open_shortcut(&open_label);
        for (command, key, label) in controls {
            footer.shortcut(command, key, label);
        }
        return;
    }

    if footer.compact_paper_controls(&open_label, PaperList::Library, &controls) {
        return;
    }

    // Keep recovery visible without dropping labels from the ordinary queue commands.
    if available >= 2
        && footer.width >= COMPACT_FOOTER_COLUMNS
        && footer.compact_paper_controls(&open_label, PaperList::Library, &recovery)
    {
        footer.max_rows = 2;
        footer.new_row();
        for (command, key, label) in [finish, remove, actions] {
            footer.shortcut(command, key, label);
        }
        return;
    }

    footer.open_shortcut(&open_label);
    // Reserve the menu link so the queue actions remain discoverable on narrow terminals.
    let menu_width = Line::raw(actions.2).width() + CONTROL_GAP;
    for (command, key, label) in recovery {
        let shortcut = theme::shortcuts(&[(key, label)]);
        if footer.fits_width(shortcut.width() + menu_width) {
            footer.push(shortcut, Some(command));
        } else {
            queue_footer_keycap(footer, command, key, menu_width);
        }
    }
    for (command, key, _) in [finish, remove] {
        queue_footer_keycap(footer, command, key, menu_width);
    }
    footer.shortcut(actions.0, actions.1, actions.2);
}

fn queue_footer_keycap(
    footer: &mut PaneFooter,
    command: StatusCommand,
    key: &str,
    menu_width: usize,
) {
    let keycap = Line::from(theme::keycap(key));
    if footer.fits_width(keycap.width() + menu_width) {
        footer.push(keycap, Some(command));
    }
}

fn project_paper_controls(workspace: &Workspace, footer: &mut PaneFooter) {
    let export = StatusCommand::Key(KeyCode::Char(EXPORT_KEY));
    let add_papers = StatusCommand::Key(KeyCode::Char(ADD_PAPERS_KEY));
    if let Some(paper) = workspace.selected_project_paper() {
        let open_label = workspace.dashboard.open_label(&paper.id);
        if workspace.queue_shortcut_target().is_some() {
            let controls = [
                (add_papers, ADD_PAPERS_HINT, "Add papers"),
                (export, EXPORT_HINT, "Export"),
                (
                    StatusCommand::Key(KeyCode::Char(REMOVE_PAPER_KEY)),
                    REMOVE_PAPER_HINT,
                    "Remove",
                ),
                (StatusCommand::Actions, ACTIONS_HINT, "Actions"),
                (
                    StatusCommand::OpenQueue,
                    OPEN_QUEUE_HINT,
                    Command::OpenQueue.label(),
                ),
            ];
            queued_project_controls(
                footer,
                &open_label,
                controls,
                workspace.project_ui.feedback().is_some(),
            );
            return;
        }

        footer.shortcut(StatusCommand::Key(KeyCode::Enter), "Enter", &open_label);
        footer.shortcut(add_papers, ADD_PAPERS_HINT, "Add papers");
        footer.shortcut(export, EXPORT_HINT, "Export");
        footer.shortcut(
            StatusCommand::Key(KeyCode::Char(REMOVE_PAPER_KEY)),
            REMOVE_PAPER_HINT,
            "Remove",
        );
    } else if let Destination::ProjectPapers(id) = workspace.destination
        && workspace
            .project_ui
            .projects()
            .get(id)
            .is_some_and(|project| !project.is_archived())
    {
        footer.shortcut(add_papers, ADD_PAPERS_HINT, "Browse saved papers");
    }
}

fn queued_project_controls(
    footer: &mut PaneFooter,
    label: &str,
    controls: [(StatusCommand, &str, &'static str); 5],
    has_feedback: bool,
) {
    let open = theme::keycap_action("Enter", label, theme::primary_action());
    let wrap = PaneFooter::paper_controls_width(&open, &controls) > footer.width;
    let [add, export, remove, actions, queue] = controls;
    if wrap && (footer.max_rows < 2 || has_feedback) {
        // Leave room for the project confirmation, as Saved papers does.
        footer.paper_controls(label, PaperList::Library, vec![actions], true, true);
        return;
    }

    // Wrap whole shortcuts. A bare removal key beside Actions would suggest
    // that pressing it opens the menu.
    let project = [add, export];
    let compact = PaneFooter::paper_controls_width(&open, &project) > footer.width;
    if wrap {
        footer.gap = 1;
    }

    if compact {
        if !footer.compact_paper_controls(label, PaperList::Library, &project)
            && !footer.compact_paper_controls("Open", PaperList::Library, &project)
        {
            footer.paper_controls(label, PaperList::Library, vec![actions], true, true);
            return;
        }
    } else {
        footer.push(open, OPEN_PAPER);
        for (command, key, label) in project {
            footer.shortcut(command, key, label);
        }
    }

    if wrap {
        footer.new_row();
    }

    for (command, key, label) in [remove, actions, queue] {
        if compact {
            footer.push(compact_shortcut(key, label, theme::muted()), Some(command));
        } else {
            footer.shortcut(command, key, label);
        }
    }
}

fn workspace_feedback(workspace: &Workspace, footer: &mut PaneFooter) {
    if workspace.dashboard.pane_save_failed {
        let message = "Could not save pane sizes";
        if workspace.reader.is_none() || message.len() <= footer.width {
            footer.notice(message, true);
        } else {
            footer.notice("Layout unsaved", true);
        }
    }

    if workspace.notebook.appended.is_some() {
        let notebook_hint = workspace
            .editor_settings
            .prefix_key
            .expand(OPEN_NOTEBOOK_HINT);
        footer.shortcut(
            StatusCommand::OpenNotebook,
            if workspace.direct_notebook_shortcut() {
                "o"
            } else {
                &notebook_hint
            },
            "Open notebook",
        );
    }
}

fn route_controls(workspace: &Workspace, footer: &mut PaneFooter) {
    workspace_feedback(workspace, footer);
    if workspace.notebook_screen() {
        return;
    }

    if let Some(feedback) = workspace.project_ui.feedback() {
        footer.project_feedback(feedback);
    }
    if workspace.can_retry_saved_library() {
        footer.shortcut(StatusCommand::Key(KeyCode::Char('r')), "r", "Retry");
    }

    if let Some(error) = workspace.notes.error() {
        footer.notice(&error, true);
    }
    if !workspace.on_reading_queue()
        && let Some((paper, source)) = workspace.action_target()
    {
        paper_feedback(workspace, footer, &paper.id, source);
    }

    let queued = workspace.queue_shortcut_target().is_some();
    if !workspace.inbox_screen() && !(queued && workspace.project_screen()) {
        add_actions(workspace, footer);
        if queued {
            footer.queue_shortcut();
        }
    }
}

fn editor_navigation_width(prefix: PrefixKey) -> usize {
    Line::raw(prefix.expand("prefix+a Actions Esc Back prefix+p PDF ")).width()
}

fn place_reader(workspace: &Workspace, layout: &mut WorkspaceLayout) {
    if workspace.can_retry_saved_library() && !layout.tree.is_empty() {
        let mut retry = PaneFooter::new(layout.tree.width, 1);
        retry.shortcut(StatusCommand::Key(KeyCode::Char('r')), "r", "Retry");
        retry.place(layout.tree, layout.tree, MIN_PANE_ROWS);
        layout.footer = retry;
    }

    let pdf = footer_content(workspace.pdf_content(pane_content(layout.paper)));
    let editor = pane_content(layout.chat);
    let side = if pdf.is_empty() && !workspace.showing_citations() {
        // Give the standalone editor's navigation and save status priority over padding.
        let status = editor_save_width(workspace).max("Saved".len());
        let minimum =
            (editor_navigation_width(workspace.editor_settings.prefix_key) + status) as u16;
        let inset = theme::PANEL_PADDING.min(editor.width.saturating_sub(minimum) / 2);
        editor.inner(Margin::new(inset, 0))
    } else {
        footer_content(editor)
    };
    if pdf.is_empty() && side.is_empty() {
        return;
    }

    let mut paper_keys = PaneFooter::new(pdf.width, 1);
    let mut side_keys = PaneFooter::new(side.width, 1);

    if pdf.height > MIN_PANE_ROWS {
        pdf_controls(workspace, &mut paper_keys);
    }
    // At minimum height the borderless editor needs the entire pane.
    if side.height > MIN_SIDE_ROWS {
        if workspace.showing_citations() {
            let selected = workspace.citations.selected();
            if selected.is_some() {
                side_keys.shortcut(
                    StatusCommand::Key(KeyCode::Char(crate::workspace::cite::KEY)),
                    crate::workspace::cite::HINT,
                    "Cite",
                );
                side_keys.shortcut(StatusCommand::Actions, "a", "Actions");
                side_keys.shortcut(StatusCommand::Key(KeyCode::Char('n')), "n", "Notes");
            }
            if pdf.is_empty() {
                side_keys.shortcut(StatusCommand::FocusPdf, "Esc", "PDF");
            }

            if let Some(paper) = selected {
                side_keys.max_rows = READER_FEEDBACK_ROWS;
                let source = Source::ReaderCitation {
                    readable: workspace.citations.can_read(),
                };
                paper_feedback(workspace, &mut side_keys, &paper.id, source);
            }
        } else if workspace.notes.visible {
            if let Some(message) = workspace.graphics.borrow().note_feedback() {
                side_keys.notice(message, message == "Copy failed");
            }
            side_controls(workspace, &mut side_keys, pdf.is_empty());
            if let Some(status) = workspace.notes.save_status() {
                // Keep the editor shortcuts intact when the status needs its own row.
                side_keys.max_rows = 2;
                side_keys.push(Line::styled(status, theme::muted()), None);
            }
        } else {
            chat_controls(workspace, &mut side_keys, pdf.is_empty());
        }
    }

    if workspace.focus.get() != Focus::Content {
        paper_keys.dim_controls();
    }
    if workspace.focus.get() != Focus::Assistant {
        side_keys.dim_controls();
    }

    let feedback = if pdf.is_empty() {
        &mut side_keys
    } else {
        &mut paper_keys
    };
    if !feedback.lines.is_empty() {
        reader_feedback(workspace, layout, feedback);
    }

    // Queue feedback may wrap. Keep both separators on the same row in columns.
    if pdf.y == side.y && !side.is_empty() && !pdf.is_empty() {
        let rows = paper_keys.lines.len().max(side_keys.lines.len());
        paper_keys.lines.resize(rows, Line::default());
        side_keys.lines.resize(rows, Line::default());
    }

    paper_keys.place(layout.paper, pdf, MIN_PANE_ROWS);
    side_keys.place(layout.chat, side, MIN_SIDE_ROWS);
    layout.pdf_footer = paper_keys;
    // Borderless Citations uses the last pane row for results or pagination.
    // A footer positioned inside the original border would cover that row.
    if workspace.showing_citations()
        && let Some(body) = side_keys.body_for(layout.chat)
        && super::paper_side_inner(body) == body
    {
        return;
    }
    layout.side_footer = side_keys;
}

fn pdf_controls(workspace: &Workspace, footer: &mut PaneFooter) {
    let queued = workspace.content_queue_target().is_some();
    let ready = workspace.active_document().is_some();

    let reader = workspace.reader.as_ref();
    if reader.is_some_and(|reader| reader.search_field.is_some()) {
        footer.shortcut(StatusCommand::SubmitFind, "Enter", "Find");
        footer.shortcut(StatusCommand::Key(KeyCode::Esc), "Esc", "Cancel");
        return;
    }

    let searching = reader.is_some_and(|reader| reader.search.borrow().is_some());
    let graphics = workspace.graphics.borrow();
    let selection = graphics.selection_status();

    if !ready {
        if searching || selection.is_some() {
            pdf_back_control(footer, queued, "Clear");
        } else {
            footer.shortcut(StatusCommand::Key(KeyCode::Esc), "Esc", "Back");
            if let Some(action) = reader.and_then(|reader| reader.recovery())
                && action != Recovery::Back
            {
                let (key, caption, label) = action.control();
                footer.shortcut(StatusCommand::Key(key), caption, label);
            }
        }
        return;
    }

    if graphics.palette.is_some() {
        pdf_actions(footer, queued, "Cancel");
    } else if selection.is_some_and(|(_, active)| active) || graphics.has_unsaved_highlights() {
        selection_controls(footer, queued, graphics.show_copy_confirmation());
    } else if searching || selection.is_some() || graphics.has_link_focus() {
        pdf_actions(footer, queued, "Clear");
    } else {
        pdf_actions(footer, queued, "Back");
        if !queued
            && reader.is_some_and(|reader| {
                !reader.pages.borrow().focused && reader.toolbar_focus.get().is_none()
            })
        {
            let toolbar = theme::shortcuts(&[("Enter", "Toolbar")]);
            if footer.fits(&toolbar) {
                footer.push(toolbar, Some(StatusCommand::FocusToolbar));
            }
        }
    }
}

fn selection_controls(footer: &mut PaneFooter, queued: bool, copied: bool) {
    let width = footer.width;

    // Keep the keycaps and their mouse targets stable while feedback comes and goes.
    let mut minimum =
        theme::keycap("Esc").width() + CONTROL_GAP + theme::keycap(ACTIONS_HINT).width();
    if queued {
        minimum += theme::keycap(OPEN_QUEUE_HINT).width() + CONTROL_GAP;
    }

    let mut highlight = theme::shortcuts(&[("h", "Highlight")]);
    let check = theme::copy_confirmation(0);
    if width < minimum + highlight.width() + check.width() + 2 * CONTROL_GAP {
        highlight = Line::from(theme::keycap("h"));
    }
    let reserved = highlight.width() + CONTROL_GAP;
    let show_highlight = width >= minimum + reserved;
    if show_highlight {
        minimum += reserved;
    }

    let confirmation = theme::copy_confirmation(width.saturating_sub(minimum + CONTROL_GAP));
    if width >= minimum + CONTROL_GAP + confirmation.width() {
        footer.width -= confirmation.width() + CONTROL_GAP;
    }

    if show_highlight {
        footer.width -= reserved;
    }

    pdf_actions(footer, queued, "Clear");
    footer.width = width;
    if show_highlight {
        footer.push(highlight, Some(StatusCommand::Key(KeyCode::Char('h'))));
    }

    if copied {
        append_copy_confirmation(footer, confirmation);
    }
}

fn append_copy_confirmation(footer: &mut PaneFooter, confirmation: Span<'static>) {
    if let Some(line) = footer.lines.first_mut()
        && line.width() + confirmation.width() < footer.width
    {
        let padding = footer.width - line.width() - confirmation.width();
        line.push_span(" ".repeat(padding));
        line.push_span(confirmation);
    }
}

fn pdf_actions(footer: &mut PaneFooter, queued: bool, label: &'static str) {
    pdf_back_control(footer, queued, label);

    let actions = theme::shortcuts(&[(ACTIONS_HINT, "Actions")]);
    let queue_space = if queued {
        theme::keycap(OPEN_QUEUE_HINT).width() + footer.gap
    } else {
        0
    };
    if footer.fits_width(actions.width() + queue_space) {
        footer.push(actions, Some(StatusCommand::Actions));
    } else {
        let key = Line::from(theme::keycap(ACTIONS_HINT));
        footer.push(key, Some(StatusCommand::Actions));
    }

    if queued {
        footer.queue_shortcut();
    }
}

fn pdf_back_control(footer: &mut PaneFooter, queued: bool, label: &'static str) {
    let controls = theme::shortcuts(&[("Esc", label), (ACTIONS_HINT, "Actions")]);
    let mut required = controls.width();
    if queued {
        let queue = theme::shortcuts(&[(OPEN_QUEUE_HINT, Command::OpenQueue.label())]);
        if required + CONTROL_GAP + queue.width() > footer.width {
            footer.gap = 1;
        }
        required += theme::keycap(OPEN_QUEUE_HINT).width();
    }

    // Keep Actions reachable even when a resized PDF only fits one keycap.
    let escape = StatusCommand::Key(KeyCode::Esc);
    if required <= footer.width {
        footer.shortcut(escape, "Esc", label);
    } else {
        let back = Line::from(theme::keycap("Esc"));
        let minimum = back.width() + footer.gap + theme::keycap(ACTIONS_HINT).width();
        if minimum <= footer.width {
            footer.push(back, Some(escape));
        }
    }
}

fn chat_controls(workspace: &Workspace, footer: &mut PaneFooter, standalone: bool) {
    // Leave room for a checkmark and a space so the shortcuts stay put during feedback.
    const MIN_CONFIRMATION_WIDTH: usize = 2;
    let width = footer.width;
    footer.width = width.saturating_sub(MIN_CONFIRMATION_WIDTH);
    side_controls(workspace, footer, standalone);
    footer.width = width;

    if workspace.assistant.chat_selection_requested_copy()
        && workspace.graphics.borrow().show_chat_copy_confirmation()
    {
        let used = footer.lines.first().map_or(0, Line::width);
        let confirmation = theme::copy_confirmation(width.saturating_sub(used + 1));
        append_copy_confirmation(footer, confirmation);
    }
}

fn side_controls(workspace: &Workspace, footer: &mut PaneFooter, standalone: bool) {
    let prefix = workspace.editor_settings.prefix_key;
    let chat = prefix.expand("prefix+1");
    let explain = prefix.expand("prefix+e");
    let suggestions = !workspace.notes.visible && workspace.assistant.command_suggestions_open();
    if suggestions && workspace.focus.get() == Focus::Assistant {
        suggestion_controls(footer, standalone, prefix);
        return;
    }

    let escape = if !workspace.notes.visible && workspace.assistant.is_pending() {
        Some("Cancel")
    } else if workspace.reader_notes_use_vim() {
        workspace.notes.vim_escape_label()
    } else {
        standalone.then_some("Back")
    };

    let extra = if workspace.notes.visible {
        if let Some((key, hint, label)) = workspace.notes.save_action() {
            footer.shortcut(
                StatusCommand::EditorControl(key),
                &prefix.expand(hint),
                label,
            );
        }
        None
    } else if suggestions {
        Some((StatusCommand::Prefix('1'), chat.as_str(), "Chat"))
    } else if workspace.assistant.can_submit_draft() {
        Some((StatusCommand::SubmitChat, "Enter", "Send"))
    } else {
        (!workspace.assistant.is_pending()).then_some((
            StatusCommand::EditorControl('e'),
            explain.as_str(),
            "Explain",
        ))
    };

    if standalone {
        let mut reserved = editor_save_width(workspace);
        if workspace.notes.visible
            && workspace.notes.save_status().is_some()
            && !footer.fits_width(editor_navigation_width(prefix) + reserved)
        {
            reserved = 0;
        }
        standalone_editor_controls(footer, escape, extra, reserved, prefix);
        return;
    }

    footer.shortcut(
        StatusCommand::Actions,
        &prefix.expand(EDITOR_ACTIONS_HINT),
        "Actions",
    );
    // Back already lives below the PDF. Show Escape here when the editor handles it first.
    let command = StatusCommand::Key(KeyCode::Esc);
    if let Some(label) = escape {
        footer.shortcut(command, "Esc", label);
    }

    if let Some((command, key, label)) = extra {
        footer.shortcut(command, key, label);
    }
}

fn suggestion_controls(footer: &mut PaneFooter, standalone: bool, prefix: PrefixKey) {
    let dismiss = StatusCommand::Key(KeyCode::Esc);
    let select = StatusCommand::SubmitChat;
    let bindings = [("Enter", "Select"), ("Esc", "Dismiss")];
    let pdf = standalone.then(|| theme::shortcuts(&[(&prefix.expand("prefix+p"), "PDF")]));
    let mut required = theme::shortcuts(&bindings).width() + footer.gap + "Actions".len();
    if let Some(pdf) = &pdf {
        required += footer.gap + pdf.width();
    }

    if footer.fits_width(required) {
        footer.shortcut(select, "Enter", "Select");
        footer.shortcut(dismiss, "Esc", "Dismiss");
    } else {
        footer.gap = 1;
        let enter = compact_shortcut("Enter", "Select", theme::muted());
        let mut escape = compact_shortcut("Esc", "Dismiss", theme::muted());
        let controls_width = enter.width() + escape.width() + footer.gap;
        if controls_width + footer.gap + "Actions".len() > footer.width {
            escape = compact_shortcut("Esc", "Hide", theme::muted());
        }

        if enter.width() + escape.width() + footer.gap <= footer.width {
            footer.push(enter, Some(select));
            footer.push(escape, Some(dismiss));
        } else {
            footer.push(Line::from(theme::keycap("Esc")), Some(dismiss));
            footer.push(enter, Some(select));
        }
    }

    if let Some(pdf) = pdf {
        if footer.fits_width(pdf.width() + footer.gap + "Actions".len()) {
            footer.push(pdf, Some(StatusCommand::FocusPdf));
        } else {
            footer.link(StatusCommand::FocusPdf, "PDF");
        }
    }
    footer.shortcut(
        StatusCommand::Actions,
        &prefix.expand(EDITOR_ACTIONS_HINT),
        "Actions",
    );
}

fn editor_save_width(workspace: &Workspace) -> usize {
    if let Some(status) = workspace.notes.save_status() {
        return status.len();
    }
    if workspace.notes.save_action().is_some() {
        return 0;
    }

    if workspace.notes.visible
        && let Some(reader) = &workspace.reader
        && let Some(status) = workspace.dashboard.save_status(&reader.paper.id)
    {
        return Line::raw(status).width();
    }
    0
}

fn standalone_editor_controls(
    footer: &mut PaneFooter,
    escape: Option<&str>,
    extra: Option<(StatusCommand, &str, &str)>,
    save_width: usize,
    prefix: PrefixKey,
) {
    let actions_hint = prefix.expand(EDITOR_ACTIONS_HINT);
    let pdf_hint = prefix.expand("prefix+p");
    let back = StatusCommand::Key(KeyCode::Esc);
    let navigation = [
        Some((StatusCommand::Actions, actions_hint.as_str(), "Actions")),
        escape.map(|label| (back, "Esc", label)),
        Some((StatusCommand::FocusPdf, pdf_hint.as_str(), "PDF")),
    ];
    let bindings = navigation
        .into_iter()
        .flatten()
        .chain(extra)
        .map(|(_, key, label)| (key, label))
        .collect::<Vec<_>>();
    let status_width = |gap| {
        if save_width > 0 { gap + save_width } else { 0 }
    };
    if footer.fits_width(theme::shortcuts(&bindings).width() + status_width(footer.gap)) {
        for (command, key, label) in navigation.into_iter().flatten().chain(extra) {
            footer.shortcut(command, key, label);
        }
        return;
    }

    footer.gap = 1;
    let actions = compact_shortcut(&actions_hint, "Actions", theme::muted());
    let escape = escape.map(|label| compact_shortcut("Esc", label, theme::muted()));
    let pdf = compact_shortcut(&pdf_hint, "PDF", theme::muted());

    let escape_width = escape.as_ref().map_or(0, |line| line.width() + footer.gap);
    let reserved = escape_width + pdf.width() + footer.gap + status_width(footer.gap);
    if actions.width() + reserved <= footer.width {
        footer.push(actions, Some(StatusCommand::Actions));
    } else {
        footer.link(StatusCommand::Actions, "Actions");
    }

    // Keep the current Escape action visible before shortening the PDF shortcut.
    if let Some(escape) = escape
        && !footer.push(escape, Some(back))
    {
        footer.push(Line::from(theme::keycap("Esc")), Some(back));
    }
    if !footer.push(pdf, Some(StatusCommand::FocusPdf)) {
        footer.link(StatusCommand::FocusPdf, "PDF");
    }
    if let Some((command, key, label)) = extra
        && !footer.push(compact_shortcut(key, label, theme::muted()), Some(command))
    {
        footer.link(command, label);
    }
}

fn reader_feedback(workspace: &Workspace, layout: &WorkspaceLayout, footer: &mut PaneFooter) {
    let Some(reader) = &workspace.reader else {
        return;
    };
    let id = &reader.paper.id;
    let side_notice = super::note_error_in_side_pane(layout, workspace);
    if workspace.notes.visible
        && let Some(message) = side_notice
    {
        // A short editor cannot show both the warning and the draft. Move the
        // complete warning to the footer only when it will not fit above.
        let content = footer_content(pane_content(layout.chat));
        footer.place(layout.chat, content, MIN_SIDE_ROWS);
        let body = footer.body_for(layout.chat).unwrap_or(layout.chat);
        let notes = super::notes_content(body, side_notice);

        if notes.height < super::super::notes::MIN_FEEDBACK_ROWS {
            let rows = super::super::notes::feedback_rows(message, content.width);
            footer.max_rows += usize::from(rows);
            footer.notice(message, true);
        }
        return;
    }

    footer.max_rows = READER_FEEDBACK_ROWS;
    workspace_feedback(workspace, footer);
    if let Some(feedback) = workspace.project_ui.feedback() {
        footer.project_feedback(feedback);
    }
    if layout.paper.is_empty()
        && workspace.notes.visible
        && workspace.notes.error().is_none()
        && workspace.notes.save_status().is_none()
        && let Some(status) = workspace.dashboard.save_status(id)
    {
        let label = Line::styled(status.to_owned(), theme::muted());
        if footer.fits(&label) {
            footer.push(label, None);
        }
    }

    if (!workspace.notes.visible || layout.chat.is_empty())
        && let Some(error) = workspace.notes.error()
    {
        footer.notice(&error, true);
    }

    if let Some((failed_id, error)) = &workspace.dashboard.removal_error
        && failed_id == id
    {
        footer.notice(error, true);
    }
    paper_feedback(workspace, footer, id, Source::ReaderPdf);
}

fn paper_feedback(
    workspace: &Workspace,
    footer: &mut PaneFooter,
    id: &crate::paper::PaperId,
    source: Source,
) {
    let dashboard = &workspace.dashboard;
    let queue = &dashboard.queue;
    if queue.retry_opened(id).is_some() {
        footer.notice("Could not record successful open", true);
    }
    if let Some(error) = dashboard.membership_error(id) {
        footer.notice(error, true);
    } else if let Some(feedback) = queue.add_notice(id) {
        footer.notice(feedback, false);
    } else if !queue.contains(id)
        && matches!(
            source,
            Source::Browse | Source::Inbox | Source::ReaderCitation { .. }
        )
        && let Some(status) = dashboard.browse_save_status(id)
    {
        footer.notice(status, false);
    }
}

fn add_actions(workspace: &Workspace, footer: &mut PaneFooter) {
    if let Some((paper, source)) = workspace.action_target()
        && !workspace.available_actions(paper, source).is_empty()
    {
        footer.shortcut(StatusCommand::Actions, ACTIONS_HINT, "Actions");
    }
}

struct GlobalStatus {
    indicator: Option<Span<'static>>,
    tree: Line<'static>,
    tree_area: Rect,
    controls: PaneFooter,
}

impl GlobalStatus {
    fn new(layout: &WorkspaceLayout, workspace: &Workspace) -> Self {
        let area = layout.status;
        let width = usize::from(area.width);
        let indicator = if workspace.prefix.armed && !workspace.overlay_open() {
            Self::prefix_indicator(width)
        } else {
            None
        };
        let indicator_width = indicator.as_ref().map_or(0, Span::width);
        let width = width - indicator_width;

        let prefix = workspace.editor_settings.prefix_key.label();
        let tree_key = format!("{prefix} t");
        let tree_label = if layout.tree.is_empty() {
            "Show tree"
        } else {
            "Hide tree"
        };
        let tree = theme::shortcuts(&[(&tree_key, tree_label)]);
        let controls = Self::right_controls(area, width, tree.width(), &prefix);

        let tree_width = if tree.width() + CONTROL_GAP <= width - usize::from(controls.area.width) {
            tree.width() as u16
        } else {
            0
        };
        let tree_area = Rect::new(
            area.x + indicator_width as u16,
            area.y,
            tree_width,
            area.height,
        );

        Self {
            indicator,
            tree,
            tree_area,
            controls,
        }
    }

    fn right_controls(area: Rect, width: usize, tree_width: usize, prefix: &str) -> PaneFooter {
        let settings_key = format!("{prefix} {SETTINGS_KEY}");
        let keybindings_key = format!("{prefix} {KEYBINDINGS_KEY}");
        let settings = theme::shortcuts(&[(&settings_key, "Settings")]);
        let settings_keycap = Line::from(theme::keycap(&settings_key));
        let keybindings_keycap = Line::from(theme::keycap(&keybindings_key));
        let (settings_keycap, keybindings_keycap) = if settings_keycap.width() > width {
            (
                Line::from(theme::keycap(&SETTINGS_KEY.to_string())),
                Line::from(theme::keycap(&KEYBINDINGS_KEY.to_string())),
            )
        } else {
            (settings_keycap, keybindings_keycap)
        };

        let both_keycaps = settings_keycap.width() + CONTROL_GAP + keybindings_keycap.width();
        let labeled_settings_and_keycap =
            settings.width() + CONTROL_GAP + keybindings_keycap.width();
        let compact_settings = both_keycaps <= width && labeled_settings_and_keycap > width;
        let settings = if compact_settings || settings.width() > width {
            settings_keycap
        } else {
            settings
        };

        let keybindings = Self::keybindings_control(
            &keybindings_key,
            keybindings_keycap,
            width.saturating_sub(settings.width() + CONTROL_GAP),
            tree_width,
        );
        let actions_width = settings.width()
            + keybindings
                .as_ref()
                .map_or(0, |line| CONTROL_GAP + line.width());

        let prefix_hint = theme::shortcuts(&[(prefix, "Prefix")]);
        let mut controls = PaneFooter::new(width as u16, 1);
        if tree_width + CONTROL_GAP + prefix_hint.width() + CONTROL_GAP + actions_width <= width {
            controls.push(prefix_hint, Some(StatusCommand::Prefix('/')));
        }

        controls.push(settings, Some(StatusCommand::Prefix(SETTINGS_KEY)));
        if let Some(keybindings) = keybindings {
            controls.push(keybindings, Some(StatusCommand::Prefix(KEYBINDINGS_KEY)));
        }

        let used = controls.lines.first().map_or(0, Line::width) as u16;
        controls.dock(Rect::new(area.right() - used, area.y, used, area.height));
        controls
    }

    fn keybindings_control(
        key: &str,
        keycap: Line<'static>,
        available: usize,
        tree_width: usize,
    ) -> Option<Line<'static>> {
        let keybindings = theme::shortcuts(&[(key, "Keybindings")]);
        let help = theme::shortcuts(&[(key, "Help")]);
        let with_tree = available.saturating_sub(tree_width + CONTROL_GAP);

        // Try shorter labels before dropping the tree toggle.
        if keybindings.width() <= with_tree {
            return Some(keybindings);
        }
        if help.width() <= with_tree {
            return Some(help);
        }
        if keycap.width() <= with_tree {
            return Some(keycap);
        }

        [help, keycap]
            .into_iter()
            .find(|line| line.width() <= available)
    }

    fn prefix_indicator(width: usize) -> Option<Span<'static>> {
        const LABEL: &str = "PREFIX";

        let mut indicator = theme::keycap(LABEL);
        if indicator.width() > width {
            indicator = Span::raw(LABEL);
        }

        let style = theme::text().fg(theme::CANVAS).bg(theme::ACCENT).bold();
        (indicator.width() <= width).then(|| indicator.style(style))
    }
}

pub(super) fn global_command(
    layout: &WorkspaceLayout,
    workspace: &Workspace,
    point: Position,
) -> Option<StatusCommand> {
    if !layout.status.contains(point) {
        return None;
    }

    let status = GlobalStatus::new(layout, workspace);
    if status.tree_area.contains(point) {
        return Some(StatusCommand::Prefix('t'));
    }

    status.controls.command_at(point)
}

pub(super) fn draw_status_bar(frame: &mut Frame, layout: &WorkspaceLayout, workspace: &Workspace) {
    let area = layout.status;
    if area.is_empty() {
        return;
    }

    let status = GlobalStatus::new(layout, workspace);
    frame.render_widget(Block::default().style(theme::text()), area);
    if let Some(label) = status.indicator {
        let indicator_area = Rect {
            width: label.width() as u16,
            ..area
        };
        frame.render_widget(Line::from(label), indicator_area);
    }

    frame.render_widget(Paragraph::new(status.tree), status.tree_area);
    status.controls.draw(frame);

    if !workspace.overlay_open() {
        let hover = workspace.hover.borrow();
        hover.paint(frame, status.tree_area);
        status.controls.hover_actions(frame, &hover);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_copy_feedback_preserves_reader_controls() {
        for width in [24, 30, 33, 58] {
            for queued in [false, true] {
                let mut selected = PaneFooter::new(width, 1);
                selection_controls(&mut selected, queued, false);

                let mut copied = PaneFooter::new(width, 1);
                selection_controls(&mut copied, queued, true);

                let original = selected.lines[0].to_string();
                let result = copied.lines[0].to_string();
                let confirmation = match (width, queued) {
                    (58, _) | (30, true) => "✓ Copied",
                    _ => "✓",
                };
                assert!(result.starts_with(&original));
                assert!(result.ends_with(confirmation), "{result}");
                assert_eq!(copied.actions.len(), if queued { 4 } else { 3 });
                assert!(original.contains(" h "));
                if width >= 33 {
                    assert!(original.contains("Highlight"));
                }
                assert_eq!(copied.lines[0].width(), usize::from(width));
            }
        }
    }

    #[test]
    fn wrapped_controls_share_one_rule_and_give_it_up_before_the_body() {
        let area = Rect::new(4, 5, 50, 5);
        let [body, rule, keys] = shortcut_rows(area, 2, 2);

        assert_eq!(body, Rect::new(4, 5, 50, 2));
        assert_eq!(rule, Rect::new(4, 7, 50, 1));
        assert_eq!(keys, Rect::new(4, 8, 50, 2));

        let short = Rect { height: 4, ..area };
        let [short_body, short_rule, short_keys] = shortcut_rows(short, 2, 2);

        assert_eq!(short_body, body);
        assert!(short_rule.is_empty());
        assert_eq!(short_keys.height, keys.height);
        assert_eq!(short_keys.bottom(), short.bottom());
    }

    #[test]
    fn open_action_fits_exactly_and_keeps_its_padding_when_compacted() {
        let available =
            theme::keycap_action("Enter", "Open", theme::primary_action()).width() as u16;

        for (width, expected) in [(available, " Enter  Open "), (available - 1, " Open ")] {
            let mut footer = PaneFooter::new(width, 1);
            footer.dock(Rect::new(0, 0, width, 1));
            footer.open_shortcut("Open");

            let line = &footer.lines[0];
            assert_eq!(line.to_string(), expected);
            assert!(matches!(
                footer.command_at(Position::new(line.width() as u16 - 1, 0)),
                Some(StatusCommand::Key(KeyCode::Enter))
            ));
            assert!(
                footer
                    .command_at(Position::new(line.width() as u16, 0))
                    .is_none()
            );
        }
    }
}
