use std::cell::{Cell, RefCell};

use crossterm::event::{Event, KeyCode, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Position, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::workspace::view::{
    dialog_content, draw_dialog_actions, draw_footer_rule, shortcut_rows,
};
use crate::{
    scrollbar::{ListRows, ListScroll, Scroll},
    theme,
};

use super::keybindings::{
    ABSTRACT_HINT, ACTIONS_HINT, ADD_PAPERS_HINT, CLEAR_SAVED_FILTERS_HINT, EDITOR_ACTIONS_HINT,
    EDITOR_RECOVERY_HINT, EXPORT_HINT, INSERT_SOURCE_HINT, NOTEBOOK_SOURCES_HINT, NOTES_RETRY_HINT,
    OPEN_QUEUE_HINT, PrefixKey, REMOVE_PAPER_HINT,
};
use super::library::search::Search;

const HELP_WIDTH: u16 = 96;
const HELP_HEIGHT: u16 = 37;
const KEY_COLUMN_WIDTH: usize = 28;
const COLUMN_GAP: usize = 2;
const MODAL_MARGIN: u16 = 1;
const HEADER_AND_FOOTER_ROWS: u16 = 4;
const HEADER_AND_GROUP_ROWS: u16 = 4;
const SPACIOUS_HEIGHT: u16 = 12;
const WHEEL_ROWS: usize = 3;

const BINDINGS: &[(&str, &str, &str)] = &[
    ("General", "prefix+?", "Keybindings"),
    ("General", "prefix+s", "Open Settings"),
    (
        "General",
        "prefix+q / Ctrl+Q",
        "Quit (q or Ctrl+C in tree/PDF)",
    ),
    (
        "General",
        "prefix+n / Ctrl+D",
        "Open Browse for a new paper tab",
    ),
    ("General", "prefix+/", "Workspace actions"),
    ("General", "prefix+A", "About Didakt"),
    ("Panes", "prefix+h/j/k/l", "Select pane"),
    ("Panes", "prefix+H/J/K/L", "Resize pane"),
    ("Panes", "prefix+=", "Reset pane sizes to defaults"),
    ("Panes", "prefix+[ / prefix+]", "Previous or next paper"),
    (
        "Panes",
        "prefix+{ / prefix+}",
        "Move paper tab left or right",
    ),
    ("Panes", "prefix+P", "Pin or unpin paper tab"),
    ("Panes", "prefix+W", "Paper tab menu"),
    ("Panes", "prefix+w", "Close paper tab"),
    ("Panes", "prefix+c", "Cycle pane"),
    ("Panes", "prefix+z / prefix+u", "Zoom or restore pane"),
    ("Panes", "prefix+t", "Toggle tree"),
    ("Panes", "prefix+r", "Focus library tree"),
    ("Panes", "prefix+p", "Focus PDF preview"),
    ("Panes", "Ctrl+J", "Focus chat or notes"),
    ("Panes", "prefix+m", "Switch between AI Chat and Notes"),
    ("Panes", "prefix+0", "Show or hide reader sidebar"),
    ("Panes", "prefix+1", "Focus AI Chat"),
    ("Panes", "prefix+2", "Focus Notes"),
    ("Panes", "prefix+3", "Focus Citations"),
    (
        "Paper tab menu",
        "↑/↓, Enter",
        "Choose a tab action, including bulk close",
    ),
    ("Citations", "+", "Load more when visible"),
    ("Citations", "←/→", "References or Cited by"),
    ("Citations", "Space", "Toggle Available PDF"),
    ("Citations", "Enter", "Open paper, details or load more"),
    ("Citations", "y / n / a", "Cite, notes or actions"),
    ("Citations", "e", "Open externally"),
    ("Library", "↑/↓ or j/k", "Move tree selection"),
    (
        "Library",
        "←/→ or h/l",
        "Collapse or expand Following and projects",
    ),
    ("Library", "Enter", "Open selection or toggle Following"),
    ("Activity", "↑/↓, Enter", "Select and open an event"),
    (
        "Paper lists",
        "n / y / o",
        "Paper notes, cite or open queue when available",
    ),
    ("Paper lists", "a, ↑/↓, Enter", "Choose a paper action"),
    ("Saved papers", "i", "Import from Zotero"),
    ("Saved papers", "/", "Search title, authors or paper ID"),
    ("Saved papers", "f", "Choose saved subjects"),
    (
        "Saved papers",
        CLEAR_SAVED_FILTERS_HINT,
        "Clear search and subjects",
    ),
    (
        "Saved papers",
        "Enter / Esc",
        "Open a paper or apply / cancel an edit",
    ),
    ("Saved papers", "r", "Retry loading the library"),
    (
        "Saved papers",
        ACTIONS_HINT,
        "Actions for the selected paper",
    ),
    (
        "Saved papers",
        REMOVE_PAPER_HINT,
        "Remove selected saved paper",
    ),
    ("Filter saved papers", "Space", "Toggle the focused subject"),
    (
        "Import from Zotero",
        "Enter / y",
        "Review file / confirm import",
    ),
    ("Projects", "r", "Retry loading projects"),
    ("Projects", "n", "New project in Manage projects"),
    ("Projects", "f", "Show active or archived projects"),
    (
        "Projects",
        ACTIONS_HINT,
        "Actions for the project or selected paper",
    ),
    (
        "Project papers",
        "s",
        "Choose title, first author, newest or original order",
    ),
    (
        "Project papers",
        ADD_PAPERS_HINT,
        "Browse saved papers to add",
    ),
    (
        "Project papers",
        REMOVE_PAPER_HINT,
        "Remove the selected edition from this project",
    ),
    ("Project papers", EXPORT_HINT, "Export bibliography"),
    ("Add papers", "Tab", "Focus search or paper rows"),
    ("Add papers", "Space", "Toggle the selected edition"),
    ("Add papers", "Enter", "Add selected papers"),
    ("Browse", "Tab", "Switch between Subjects and Papers"),
    ("Browse", "←/→ or h/l", "Navigate subject branches"),
    ("Browse", "f / v", "Filter subjects / switch subject lists"),
    ("Browse", "u", "Choose paper providers"),
    ("Browse", "t", "Choose trending papers when available"),
    ("Browse", "/", "Search papers"),
    ("Browse", "x", "Clear paper search"),
    ("Browse", "r", "Retry loading papers"),
    ("Browse", "Enter / Esc", "Open selection or apply / go back"),
    ("Browse", "g", "Search all subjects"),
    (
        "Browse",
        "s",
        "Toggle a star for Favorites and What's new, or sort papers",
    ),
    ("Browse", "d", "Change the publication date filter"),
    ("Browse", ABSTRACT_HINT, "Open Abstract"),
    ("Browse", "i", "Open Findings"),
    ("Browse", ACTIONS_HINT, "Actions for the selected paper"),
    ("What's new", "u", "Choose paper providers"),
    ("What's new", "s / g", "Filter subjects / jump to a date"),
    ("What's new", "p", "Open compact preview"),
    ("What's new", ACTIONS_HINT, "Actions for the selected paper"),
    ("What's new", "f", "Filter all or unread papers"),
    ("What's new", "m", "Mark read or unread"),
    ("What's new", "r", "Refresh starred subjects"),
    ("What's new", "c / Esc", "Cycle or close coverage details"),
    ("What's new", "b", "Browse subjects"),
    (
        "What's new",
        "+",
        "Show more papers in the selected subject group",
    ),
    (
        "What's new",
        "Enter / Esc",
        "Activate selection / return to inbox",
    ),
    ("Reading queue", "/", "Search the queue"),
    ("Reading queue", "Ctrl+C", "Clear queue search"),
    ("Reading queue", "r", "Retry loading the queue"),
    ("Reading queue", "Enter", "Open selected edition"),
    ("Reading queue", "f", "Finish selected paper"),
    (
        "Reading queue",
        REMOVE_PAPER_HINT,
        "Remove selected paper from queue",
    ),
    ("Reading queue", "u", "Undo finish or removal"),
    (
        "Reading queue",
        ACTIONS_HINT,
        "Actions for the selected edition",
    ),
    ("PDF reader", "←/→, PgUp/PgDn or h/l", "Turn page"),
    ("PDF reader", "↑/↓ or j/k", "Scroll page"),
    ("PDF reader", "+ or = / -", "PDF zoom in / out"),
    ("PDF reader", "b / f", "PDF history back / forward"),
    ("PDF reader", "i", "Paper details"),
    ("PDF reader", "m", "Toggle text view when available"),
    ("PDF reader", "/", "Find text in the PDF"),
    ("PDF reader", "Enter / Esc", "Apply / cancel Find"),
    ("PDF reader", "n / N", "Next / previous Find match"),
    (
        "PDF reader",
        "Ctrl+N / Ctrl+P",
        "Next / previous Find match",
    ),
    ("PDF reader", "p", "Toggle the Pages thumbnail grid"),
    ("PDF reader", "t / A", "Sections list / Annotations"),
    ("PDF reader", "Tab", "Focus the visible grid or drawer"),
    ("PDF reader", "v / V", "Next or previous visible PDF link"),
    (
        "PDF reader",
        "Enter",
        "Follow PDF link, focus toolbar or activate control",
    ),
    ("PDF reader", "Shift+arrows", "Select PDF text"),
    ("PDF reader", "T", "Open selected text actions"),
    ("PDF reader", "Enter / Ctrl+C", "Copy selected text"),
    ("PDF reader", "t", "Add selected text to notes"),
    ("PDF reader", "h", "Highlight selected text"),
    ("PDF reader", "U", "Underline selected text"),
    ("PDF reader", "c", "Choose annotation color"),
    ("PDF reader", "u", "Remove annotation at selection"),
    (
        "PDF reader",
        "1–4",
        "Choose a color in the annotation palette",
    ),
    ("PDF reader", "w", "Fit PDF width"),
    ("PDF reader", "0", "Fit whole PDF page"),
    ("PDF reader", "[ / ]", "Pan PDF left / right"),
    ("PDF reader", "s", "Add or remove bookmark"),
    (
        "PDF reader",
        OPEN_QUEUE_HINT,
        "Open queue for the selected paper",
    ),
    (
        "PDF reader",
        ACTIONS_HINT,
        "Actions for the displayed PDF page",
    ),
    (
        "PDF reader",
        "r / Esc",
        "Retry / return to results or library",
    ),
    ("PDF toolbar", "←/→ or Tab", "Move between enabled controls"),
    (
        "PDF toolbar",
        "Enter, Tab…, Enter",
        "Tab to Open in PDF viewer when shown, then activate",
    ),
    ("PDF toolbar", "Esc", "Return to the page"),
    (
        "PDF Pages grid",
        "↑/↓, Enter / Esc",
        "Change page / return to PDF",
    ),
    ("PDF Sections list", "/", "Filter headings"),
    (
        "PDF Sections list",
        "←/→ or h/l",
        "Collapse / expand unfiltered headings",
    ),
    (
        "PDF Sections and Annotations",
        "↑/↓, Enter",
        "Select and jump to a heading or annotation",
    ),
    (
        "PDF Sections and Annotations",
        "Esc",
        "Clear filter while typing or close drawer",
    ),
    (
        "PDF Annotations",
        "T, →, Enter",
        "Remove the selected annotation",
    ),
    ("PDF viewer", "Esc", "Dismiss viewer notice"),
    ("Paper details", "Tab / Enter", "Focus / activate a link"),
    ("Paper details", "d / y", "Copy DOI / cite paper"),
    ("Paper details", "Shift+arrows", "Select text"),
    ("Paper details", "Enter / Ctrl+C", "Copy selection"),
    (
        "Cite paper",
        "←/→, Enter",
        "Choose format and copy citation",
    ),
    (
        "Settings",
        "Tab / Shift+Tab",
        "Switch between sidebar, content and footer",
    ),
    (
        "Settings",
        "↑/↓, ←/→",
        "Move between rows, choices or buttons",
    ),
    ("Dialogs", "Enter / Esc", "Activate selection / cancel"),
    ("Confirmations", "←/→ or Tab", "Choose cancel or confirm"),
    ("Providers", "Space / Enter", "Toggle provider / apply"),
    (
        "Providers",
        "/login / /logout",
        "Connect or disconnect a provider",
    ),
    ("Providers", "/model", "Choose a model"),
    ("Providers", "/", "Filter the model list"),
    ("Keybindings", "/", "Search commands or shortcuts"),
    ("Keybindings", "PgUp / PgDn", "Scroll by page"),
    ("Keybindings", "Home / End", "First / last shortcut"),
    ("Chat", "/level", "Choose explanation level"),
    ("Chat", "←/→", "Change level with empty draft"),
    ("Chat", "prefix+d / prefix+i", "Change level while typing"),
    ("Chat", "↑/↓", "Scroll transcript"),
    ("Chat", "Enter", "Send question"),
    ("Chat", EDITOR_ACTIONS_HINT, "Actions for the reading pane"),
    ("Chat", "prefix+e", "Explain current PDF page"),
    ("Chat", "prefix+f", "Focus citations"),
    ("Chat", "prefix+v", "Select text with Shift+arrows"),
    (
        "Chat",
        "←/→, Enter, Esc",
        "Select citation, open page, return to draft",
    ),
    ("Chat", "Ctrl+J", "Insert a line break"),
    ("Chat", "Esc", "Cancel response or return to latest message"),
    ("Chat", "Ctrl+C", "Clear draft when idle"),
    (
        "Pickers and slash suggestions",
        "↓ or Ctrl+N",
        "Select next item",
    ),
    (
        "Pickers and slash suggestions",
        "↑ or Ctrl+P",
        "Select previous item",
    ),
    ("Slash suggestions", "Tab / Enter", "Complete / run command"),
    ("All notes", "/", "Search notes"),
    (
        "All notes",
        "s / t / f",
        "Filter by subject, note type or project",
    ),
    ("All notes", "r", "Sort notes or retry a failed load"),
    ("All notes", "→ / ←", "Preview note / return to list"),
    ("All notes", "e / a", "Edit note / open actions"),
    ("All notes", "p / o", "Open paper / notebook"),
    (
        "Notes and Notebook",
        EDITOR_RECOVERY_HINT,
        "Keep a recovery copy",
    ),
    ("Notes and Notebook", "Tab / Shift+Tab", "Indent / outdent"),
    (
        "Notes and Notebook (Standard)",
        "Ctrl-u / Ctrl-r",
        "Undo / redo",
    ),
    (
        "Notes and Notebook (Vim)",
        "h/j/k/l or arrows",
        "Move the caret",
    ),
    ("Notes and Notebook (Vim)", "w/b/e", "Move by word"),
    ("Notes and Notebook (Vim)", "u / Ctrl-r", "Undo / redo"),
    ("Notes and Notebook (Vim)", "i / Esc", "Insert / Normal"),
    (
        "Notes and Notebook (Vim)",
        "v / V / Ctrl-v",
        "Visual / line / block",
    ),
    ("Notes and Notebook (Vim)", "/ or ?", "Find next / previous"),
    ("Notes and Notebook (Vim)", "n / N", "Next / previous match"),
    ("All notes (editing)", EDITOR_ACTIONS_HINT, "Note actions"),
    ("Paper notes", EDITOR_ACTIONS_HINT, "Reader actions"),
    ("Paper notes", NOTES_RETRY_HINT, "Retry after an error"),
    ("Notebook", "o / prefix+o", "Open after appending"),
    ("Notebook (controls)", "g", "Show Sources"),
    ("Notebook (controls)", "r / k", "Retry / keep recovery copy"),
    ("Notebook", "x", "Export note as Markdown"),
    ("Notebook", "p", "Project paper notes"),
    ("Notebook", "e / g", "Edit / show Sources"),
    ("Notebook", "Enter", "Write the first note"),
    ("Notebook", "r", "Retry loading"),
    (
        "Notes and Notebook (editing)",
        INSERT_SOURCE_HINT,
        "Insert source",
    ),
    (
        "Notes and Notebook (editing)",
        NOTEBOOK_SOURCES_HINT,
        "Show Sources",
    ),
    ("Notes and Notebook", "prefix+e", "Export note as Markdown"),
    ("Sources", EXPORT_HINT, "Export cited bibliography"),
    (
        "Notebook (editing)",
        EDITOR_ACTIONS_HINT,
        "Focus editor / footer",
    ),
    ("Notebook (editing)", "Esc", "Back or finish editing"),
    ("Notebook (footer)", "← / → / Enter", "Choose / activate"),
    ("Notebook Sources", "j / k or ↓ / ↑", "Select a citation"),
    ("Notebook Sources", "Enter / Esc", "Open reader / go back"),
];

fn keycaps(keys: &str) -> Line<'static> {
    let mut line = Line::default();
    for (index, key) in keys.split(" / ").enumerate() {
        if index > 0 {
            line.push_span(Span::styled("/", theme::muted()));
        }
        line.push_span(theme::keycap(key).bold());
    }
    line
}

pub(super) struct ShortcutHelp {
    pub(super) prefix_key: PrefixKey,
    query: Search<()>,
    searching: bool,
    scroll: usize,
    scrollbar: RefCell<ListScroll>,
    buttons: Cell<[Rect; 2]>,
}

impl ShortcutHelp {
    pub(super) fn new(prefix_key: PrefixKey) -> Self {
        Self {
            prefix_key,
            query: Search::new(String::new(), ()),
            searching: false,
            scroll: 0,
            scrollbar: RefCell::default(),
            buttons: Cell::default(),
        }
    }

    pub(super) fn cancel_drag(&mut self) {
        self.scrollbar.get_mut().cancel_drag();
    }

    pub(super) fn paste(&mut self, text: &str) -> bool {
        if !self.searching {
            return false;
        }

        self.cancel_drag();
        self.query.paste(text);
        self.scroll = 0;
        true
    }

    fn shortcut_lines(&self, width: u16) -> Vec<Line<'static>> {
        let query = self.query.query().to_lowercase().replace("ctrl+", "ctrl-");
        let width = usize::from(width);
        let key_width = KEY_COLUMN_WIDTH.min(width / 2);
        let mut lines = Vec::new();
        let mut previous_group = "";

        let prefix = self.prefix_key.label();
        for &(group, shortcut, label) in BINDINGS {
            let shortcut = match (shortcut, prefix.as_str()) {
                ("prefix+q / Ctrl+Q", "Ctrl+q") => "prefix+q",
                ("prefix+n / Ctrl+D", "Ctrl+d") => "prefix+n",
                _ => shortcut,
            };
            let label = match (shortcut, prefix.as_str()) {
                ("prefix+q / Ctrl+Q", "q") => "Quit (Ctrl+C in tree/PDF)",
                ("prefix+q / Ctrl+Q", "Ctrl+c") => "Quit (q in tree/PDF)",
                _ => label,
            };
            let binding = match group {
                "Chat"
                | "Paper notes"
                | "Notes and Notebook"
                | "Notes and Notebook (editing)"
                | "All notes (editing)"
                | "Notebook (editing)" => self.prefix_key.while_typing(),
                _ => self.prefix_key,
            };
            let keys = binding.expand(shortcut);
            if !query.is_empty() {
                let alias = if shortcut == "prefix+?" { "help" } else { "" };
                let searchable = format!("{group} {shortcut} {keys} {label} {alias}")
                    .to_lowercase()
                    .replace("ctrl+", "ctrl-");
                if !query
                    .split_whitespace()
                    .all(|term| searchable.contains(term))
                {
                    continue;
                }
            }

            if group != previous_group {
                if !lines.is_empty() {
                    lines.push(Line::default());
                }
                let style = theme::title(true).fg(theme::FOCUS);
                let mut parts = textwrap::wrap(group, width.max(1));
                let last = parts.pop().unwrap_or_default();
                lines.extend(parts.into_iter().map(|part| Line::styled(part, style)));

                let heading = Span::styled(last, style);
                let rule = width.saturating_sub(heading.width() + 2);
                let mut line = Line::from(heading);
                if rule > 0 {
                    line.push_span(Span::raw("  "));
                    line.push_span(Span::raw("─".repeat(rule)).fg(theme::DIVIDER));
                }
                lines.push(line);
                previous_group = group;
            }

            let label_column = key_width + COLUMN_GAP;
            let mut line = keycaps(&keys);

            // Stack long keycaps instead of squeezing the description into a few cells.
            let indent = if line.width() > key_width || label_column >= width {
                if line.width() > width {
                    let available = width.saturating_sub(2).max(1);
                    for part in textwrap::wrap(&keys, available) {
                        lines.push(keycaps(&part));
                    }
                } else {
                    lines.push(line);
                }
                line = Line::default();
                0
            } else {
                label_column
            };

            for part in textwrap::wrap(label, (width - indent).max(1)) {
                let gap = indent - line.width();
                line.push_span(" ".repeat(gap));
                line.push_span(Span::styled(part, theme::title(false)));
                lines.push(line);
                line = Line::default();
            }
        }

        if lines.is_empty() {
            lines.push(Line::styled("No matching shortcuts", theme::muted()));
        }
        lines
    }

    fn shortcut_modal_area(screen: Rect) -> Rect {
        let available = screen.inner(Margin::new(MODAL_MARGIN, MODAL_MARGIN));
        let width = available.width.min(HELP_WIDTH);
        let height = available.height.min(HELP_HEIGHT);
        Rect::new(
            screen.x + (screen.width - width) / 2,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        )
    }

    fn shortcut_layout(area: Rect) -> [Rect; 5] {
        let inner = dialog_content(area);
        let header_height = u16::from(inner.height > HEADER_AND_FOOTER_ROWS);
        let spacing = u16::from(area.height >= SPACIOUS_HEIGHT);

        let [body, rule, footer] = shortcut_rows(inner, header_height, HEADER_AND_FOOTER_ROWS);

        // Keep the first binding visible below its group, even if the prefix hint has to go.
        let prefix_height = u16::from(body.height > HEADER_AND_GROUP_ROWS);
        let [prefix, search, _, content] = Layout::vertical([
            Constraint::Length(prefix_height),
            Constraint::Length(header_height),
            Constraint::Length(spacing),
            Constraint::Min(0),
        ])
        .areas(body);

        [prefix, search, content, rule, footer]
    }

    fn shortcut_body(&self, content: Rect) -> (Rect, Vec<Line<'static>>) {
        let mut lines = self.shortcut_lines(content.width);
        let body = ListRows::single_lines(lines.len(), content.height).body(content);

        // Reserving the scrollbar can add another line to a description.
        if body.width != content.width {
            lines = self.shortcut_lines(body.width);
        }

        (body, lines)
    }

    /// Return whether the event dismissed the help overlay.
    pub(super) fn handle(&mut self, event: Event, screen: Rect) -> bool {
        let modal = Self::shortcut_modal_area(screen);
        let [_, search, content, _, _] = Self::shortcut_layout(modal);
        self.handle_list(event, modal, search, content)
    }

    fn settings_layout(&self, area: Rect) -> [Rect; 2] {
        let search_height = u16::from(area.height > 1 || self.searching);
        Layout::vertical([Constraint::Length(search_height), Constraint::Min(0)])
            .spacing(u16::from(area.height >= SPACIOUS_HEIGHT))
            .areas(area)
    }

    pub(super) fn handle_settings(&mut self, event: Event, area: Rect) -> bool {
        if !self.searching && matches!(&event, Event::Key(key) if key.code == KeyCode::Enter) {
            self.searching = true;
            return false;
        }

        let [search, content] = self.settings_layout(area);
        self.handle_list(event, area, search, content)
    }

    pub(super) fn searching(&self) -> bool {
        self.searching
    }

    pub(super) fn hover_settings(&self, frame: &mut Frame, hover: &theme::Hover, area: Rect) {
        let [search, _] = self.settings_layout(area);
        hover.paint(frame, search);
    }

    fn handle_list(&mut self, event: Event, area: Rect, search: Rect, content: Rect) -> bool {
        if let Event::Key(_) = event {
            self.scrollbar.get_mut().cancel_drag();
        } else if let Event::Mouse(mouse) = event
            && let Some(update) = self.scrollbar.get_mut().mouse(mouse)
        {
            if let Scroll::To(window) = update {
                self.scroll = window.start;
            }
            return false;
        }

        let event = if let Event::Mouse(mouse) = event
            && mouse.kind == MouseEventKind::Down(MouseButton::Left)
        {
            let point = Position::new(mouse.column, mouse.row);
            let [primary, back] = self.buttons.get();
            if back.contains(point) {
                Event::Key(KeyCode::Esc.into())
            } else if self.searching && primary.contains(point) {
                Event::Key(KeyCode::Enter.into())
            } else if primary.contains(point) || search.contains(point) {
                self.searching = true;
                return false;
            } else {
                return !area.contains(point);
            }
        } else {
            event
        };

        if let Event::Key(key) = event
            && self.searching
            && !matches!(
                key.code,
                KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
            )
        {
            match key.code {
                KeyCode::Esc => {
                    self.searching = false;
                    self.query = Search::new(String::new(), ());
                    self.scroll = 0;
                }
                KeyCode::Enter => self.searching = false,
                _ if self.query.edit(key) => self.scroll = 0,
                _ => {}
            }
            return false;
        }

        let page = usize::from(content.height.max(1));
        let (_, lines) = self.shortcut_body(content);
        let limit = lines.len().saturating_sub(usize::from(content.height));
        self.scroll = self.scroll.min(limit);

        match event {
            Event::Key(key) => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') => return true,
                KeyCode::Char('/') => self.searching = true,
                KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => self.scroll = (self.scroll + 1).min(limit),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(page),
                KeyCode::PageDown => self.scroll = (self.scroll + page).min(limit),
                KeyCode::Home => self.scroll = 0,
                KeyCode::End => self.scroll = limit,
                _ => {}
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => self.scroll = self.scroll.saturating_sub(WHEEL_ROWS),
                MouseEventKind::ScrollDown => self.scroll = (self.scroll + WHEEL_ROWS).min(limit),
                _ => {}
            },
            _ => {}
        }
        false
    }

    pub(super) fn workspace_button(&self, screen: Rect) -> Rect {
        let [prefix, ..] = Self::shortcut_layout(Self::shortcut_modal_area(screen));
        let width = prefix
            .width
            .min("Prefix: ".len() as u16 + Line::raw(self.prefix_key.label()).width() as u16);
        Rect { width, ..prefix }
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        hover.paint_all(frame, self.buttons.get());
        hover.paint(frame, self.workspace_button(frame.area()));
        if !self.searching {
            let area = Self::shortcut_modal_area(frame.area());
            let [_, search, _, _, _] = Self::shortcut_layout(area);
            hover.paint(frame, search);
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let area = Self::shortcut_modal_area(frame.area());
        let [prefix, search, content, rule, footer] = Self::shortcut_layout(area);
        theme::draw_dialog(frame, area, "Keybindings");
        frame.render_widget(
            Paragraph::new(format!("Prefix: {}", self.prefix_key.label())).style(theme::muted()),
            prefix,
        );
        self.draw_list(frame, search, content, true);
        draw_footer_rule(frame, rule);
        let buttons = if self.searching {
            draw_dialog_actions(frame, footer, [("Enter", "Apply"), ("Esc", "Clear")], true)
        } else {
            draw_dialog_actions(frame, footer, [("/", "Search"), ("Esc", "Close")], false)
        };
        self.buttons.set(buttons);
    }

    pub(super) fn draw_settings(&self, frame: &mut Frame, area: Rect, focused: bool) {
        let [search, content] = self.settings_layout(area);
        self.draw_list(frame, search, content, focused);
    }

    fn draw_list(&self, frame: &mut Frame, search: Rect, content: Rect, focused: bool) {
        let [prompt, field] =
            Layout::horizontal([Constraint::Length(3), Constraint::Fill(1)]).areas(search);
        frame.render_widget(theme::keycap("/").bold(), prompt);
        if self.searching || !self.query.query().is_empty() {
            self.query.draw(frame, field, focused && self.searching);
        } else {
            frame.render_widget(
                Span::styled("Search commands or shortcuts", theme::muted()),
                field,
            );
        }

        let (body, lines) = self.shortcut_body(content);
        let rows = ListRows::single_lines(lines.len(), content.height);
        let scroll = self
            .scroll
            .min(lines.len().saturating_sub(usize::from(content.height)));
        frame.render_widget(Paragraph::new(lines).scroll((scroll as u16, 0)), body);
        self.scrollbar
            .borrow_mut()
            .draw(frame, content, rows, scroll, focused);
    }
}

#[test]
fn dialog_search_modes() {
    let mut help = ShortcutHelp::new(PrefixKey::default());
    super::dialog_tests::assert_compact_footer(20, 10, "/  Search", |frame| help.draw(frame));
    help.searching = true;
    super::dialog_tests::assert_compact_footer(26, 12, "Enter  Apply", |frame| help.draw(frame));

    for query in ["", "note", "unmatched query"] {
        help.query = Search::new(query.into(), ());
        super::dialog_tests::assert_dialog("Keybindings", "Enter", |frame| help.draw(frame));
    }
}
