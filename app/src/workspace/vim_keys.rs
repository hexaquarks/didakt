//! Opt-in Vim-style navigation.
//!
//! Most sequences replay the standard shortcut for their action, so each action keeps one
//! implementation. Text fields and dialogs receive their keys unchanged.

use std::ops::ControlFlow;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{EditorInputMode, Focus, Workspace, paper_side::PaperSideMode, sidebar::Destination};

const MAX_COUNT: usize = 999;
const CHAT_HALF_PAGE: i32 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pane {
    Text,
    Dialog,
    /// Dialogs and toolbars whose choices only move with the arrows.
    Menu,
    /// A note in Normal mode, which keeps its own motions.
    Editor,
    Chat,
    ChatSelection,
    Page,
    PageSelection,
    List,
}

#[derive(Clone, Copy)]
enum Action {
    Keys(&'static str),
    FocusPane(char),
    HalfPages(i32),
    GoToPage { last: bool },
    Close,
    Open(Destination),
    FindPaper,
    Chat,
    ChooseModel,
    ExplainPage,
    Type,
    ChatLines(i32),
    ChatEnd(bool),
    Citation(bool),
    OpenViewer,
    SelectText,
    SelectLine,
    Extend(KeyCode),
    AskAboutSelection,
}

use Action::*;

type Binding = (&'static str, Action, &'static str);

const PANES: &str = "Go to the left, lower, upper or right pane";
const RESIZE: &str = "Resize the pane";
const ZOOM: &str = "Zoom or restore the pane";
const PREVIOUS_TAB: &str = "Previous paper tab";
const NEXT_TAB: &str = "Next paper tab";
const HALF_PAGE: &str = "Scroll half a page down / up";
const FULL_PAGE: &str = "Scroll a page down / up";
const ENDS: &str = "First / last item";
const MOTIONS: &str = "Move by letter or line";
const WORDS: &str = "Next word / previous word / word end";
const LINE_ENDS: &str = "Line start / end";

const EVERYWHERE: &[Binding] = &[
    ("<C-h>", FocusPane('h'), PANES),
    ("<C-j>", FocusPane('j'), PANES),
    ("<C-k>", FocusPane('k'), PANES),
    ("<C-l>", FocusPane('l'), PANES),
    ("<C-w>h", FocusPane('h'), PANES),
    ("<C-w>j", FocusPane('j'), PANES),
    ("<C-w>k", FocusPane('k'), PANES),
    ("<C-w>l", FocusPane('l'), PANES),
    ("<C-w>w", Keys("<C-x>c"), "Next pane"),
    ("<C-w>=", Keys("<C-x>="), "Reset pane sizes"),
    ("<C-w>o", Keys("<C-x>z"), ZOOM),
    ("<leader>wm", Keys("<C-x>z"), ZOOM),
    ("<leader>uZ", Keys("<C-x>z"), ZOOM),
    (
        "<leader>wd",
        Keys("<C-x>0"),
        "Show or hide the reader sidebar",
    ),
    ("<C-Left>", Keys("<C-x>H"), RESIZE),
    ("<C-Down>", Keys("<C-x>J"), RESIZE),
    ("<C-Up>", Keys("<C-x>K"), RESIZE),
    ("<C-Right>", Keys("<C-x>L"), RESIZE),
    ("H", Keys("<C-x>["), PREVIOUS_TAB),
    ("[b", Keys("<C-x>["), PREVIOUS_TAB),
    ("gT", Keys("<C-x>["), PREVIOUS_TAB),
    ("L", Keys("<C-x>]"), NEXT_TAB),
    ("]b", Keys("<C-x>]"), NEXT_TAB),
    ("gt", Keys("<C-x>]"), NEXT_TAB),
    ("[B", Keys("<C-x>{"), "Move the paper tab left / right"),
    ("]B", Keys("<C-x>}"), "Move the paper tab left / right"),
    ("<leader>bd", Keys("<C-x>w"), "Close the paper tab"),
    ("<leader>bp", Keys("<C-x>P"), "Pin or unpin the paper tab"),
    ("<leader>bb", Keys("<C-x>W"), "Paper tab menu"),
    ("<leader>e", Keys("<C-x>t"), "Show or hide the library tree"),
    ("<leader><space>", FindPaper, "Find a saved paper"),
    ("<leader>ff", FindPaper, "Find a saved paper"),
    (
        "<leader>fq",
        Open(Destination::ReadingQueue),
        "Reading queue",
    ),
    ("<leader>fr", Open(Destination::Activity), "Recent activity"),
    ("<leader>fp", Open(Destination::ManageProjects), "Projects"),
    ("<leader>fi", Open(Destination::Inbox), "What's new"),
    ("<leader>fn", Keys("<C-x>n"), "Browse for a new paper"),
    ("<leader>fc", Keys("<C-x>s"), "Settings"),
    ("<leader>.", Keys("<C-x>2"), "Paper notes"),
    ("<leader>n", Keys("<C-x>2"), "Paper notes"),
    ("<leader>S", Open(Destination::AllNotes), "All notes"),
    ("<leader>aa", Chat, "Ask in AI Chat, or close it"),
    ("<leader>am", ChooseModel, "Choose the AI model"),
    ("<leader>ae", ExplainPage, "Explain the current PDF page"),
    ("<leader>ac", Keys("<C-x>3"), "Citations"),
    ("<leader>?", Keys("<C-x>?"), "Keybindings"),
    ("<leader>sk", Keys("<C-x>?"), "Keybindings"),
    (":", Keys("<C-x>/"), "Workspace actions"),
    ("<leader>sC", Keys("<C-x>/"), "Workspace actions"),
    ("<leader>qq", Keys("<C-x>q"), "Quit"),
];

const PAGE: &[Binding] = &[
    ("<C-d>", HalfPages(1), HALF_PAGE),
    ("<C-u>", HalfPages(-1), HALF_PAGE),
    ("<C-f>", HalfPages(2), FULL_PAGE),
    ("<C-b>", HalfPages(-2), FULL_PAGE),
    ("<C-e>", Keys("j"), "Scroll a line down / up"),
    ("<C-y>", Keys("k"), "Scroll a line down / up"),
    (
        "gg",
        GoToPage { last: false },
        "First / last page, or page {count}",
    ),
    (
        "G",
        GoToPage { last: true },
        "First / last page, or page {count}",
    ),
    ("<C-o>", Keys("b"), "Jump back / forward"),
    ("<C-i>", Keys("f"), "Jump back / forward"),
    ("zh", Keys("["), "Pan left / right"),
    ("zl", Keys("]"), "Pan left / right"),
    ("]l", Keys("v"), "Next / previous link"),
    ("[l", Keys("V"), "Next / previous link"),
    ("gx", OpenViewer, "Open the PDF in the system viewer"),
    ("gO", Keys("t"), "Sections"),
    ("<leader>ss", Keys("t"), "Sections"),
    ("<leader>cs", Keys("t"), "Sections"),
    ("<leader>sm", Keys("A"), "Annotations"),
    ("v", SelectText, "Place a caret to select text"),
    ("V", SelectLine, "Select the line, then more with j"),
    ("q", Close, "Close the outline or the paper"),
    ("<C-c>", Keys("<Esc>"), "Clear the search"),
];

const PAGE_SELECTION: &[Binding] = &[
    ("h", Extend(KeyCode::Left), MOTIONS),
    ("j", Extend(KeyCode::Down), MOTIONS),
    ("k", Extend(KeyCode::Up), MOTIONS),
    ("l", Extend(KeyCode::Right), MOTIONS),
    ("w", Extend(KeyCode::Char('w')), WORDS),
    ("b", Extend(KeyCode::Char('b')), WORDS),
    ("e", Extend(KeyCode::Char('e')), WORDS),
    ("0", Extend(KeyCode::Home), LINE_ENDS),
    ("$", Extend(KeyCode::End), LINE_ENDS),
    ("v", SelectText, "Start selecting at the caret"),
    ("V", SelectLine, "Select the line"),
    ("y", Keys("<CR><Esc>"), "Copy"),
    ("m", Keys("h"), "Highlight"),
    ("U", Keys("U"), "Underline"),
    ("c", Keys("c"), "Choose the annotation color"),
    ("x", Keys("u"), "Remove the annotation"),
    ("t", Keys("t"), "Add to notes"),
    ("go", AskAboutSelection, "Ask AI Chat about the text"),
    (
        "<leader>aa",
        AskAboutSelection,
        "Ask AI Chat about the text",
    ),
    ("q", Keys("<Esc>"), "Clear the selection"),
];

const CHAT_SELECTION: &[Binding] = &[
    ("h", Extend(KeyCode::Left), MOTIONS),
    ("j", Extend(KeyCode::Down), MOTIONS),
    ("k", Extend(KeyCode::Up), MOTIONS),
    ("l", Extend(KeyCode::Right), MOTIONS),
    ("0", Extend(KeyCode::Home), LINE_ENDS),
    ("$", Extend(KeyCode::End), LINE_ENDS),
    ("v", SelectText, "Start selecting at the caret"),
    ("y", Keys("<CR><Esc>"), "Copy"),
    ("q", Keys("<Esc>"), "Clear the selection"),
];

const CHAT: &[Binding] = &[
    ("i", Type, "Type a question"),
    ("a", Type, "Type a question"),
    ("j", ChatLines(1), "Scroll a line down / up"),
    ("k", ChatLines(-1), "Scroll a line down / up"),
    ("gg", ChatEnd(false), "First / latest message"),
    ("G", ChatEnd(true), "First / latest message"),
    ("<C-d>", HalfPages(1), HALF_PAGE),
    ("<C-u>", HalfPages(-1), HALF_PAGE),
    ("<C-f>", HalfPages(2), FULL_PAGE),
    ("<C-b>", HalfPages(-2), FULL_PAGE),
    ("f", Citation(true), "Next / previous page citation"),
    ("F", Citation(false), "Next / previous page citation"),
    ("v", SelectText, "Place a caret to select text"),
    ("q", Close, "Close the reader sidebar"),
];

const LIST: &[Binding] = &[
    ("gg", Keys("<Home>"), ENDS),
    ("G", Keys("<End>"), ENDS),
    ("<C-d>", Keys("<PageDown>"), FULL_PAGE),
    ("<C-u>", Keys("<PageUp>"), FULL_PAGE),
    ("<C-f>", Keys("<PageDown>"), FULL_PAGE),
    ("<C-b>", Keys("<PageUp>"), FULL_PAGE),
    ("gs", Keys("g"), "The list's own g shortcut"),
    ("za", Keys("<space>"), "Citations with an available PDF"),
    ("q", Close, "Close the tree or citations, or go back"),
    ("<C-c>", Keys("<Esc>"), "Cancel"),
];

const MENU: &[Binding] = &[
    ("h", Keys("<Left>"), "Move between choices"),
    ("j", Keys("<Down>"), "Move between choices"),
    ("k", Keys("<Up>"), "Move between choices"),
    ("l", Keys("<Right>"), "Move between choices"),
    ("gg", Keys("<Home>"), ENDS),
    ("G", Keys("<End>"), ENDS),
    ("<C-d>", Keys("<PageDown>"), FULL_PAGE),
    ("<C-u>", Keys("<PageUp>"), FULL_PAGE),
    ("q", Keys("<Esc>"), "Close"),
];

fn tables(pane: Pane) -> [&'static [Binding]; 2] {
    match pane {
        Pane::Text | Pane::Dialog => [&[], &[]],
        Pane::Menu => [MENU, &[]],
        Pane::Editor => [&[], EVERYWHERE],
        Pane::Chat => [CHAT, EVERYWHERE],
        Pane::ChatSelection => [CHAT_SELECTION, EVERYWHERE],
        Pane::Page => [PAGE, EVERYWHERE],
        Pane::PageSelection => [PAGE_SELECTION, EVERYWHERE],
        Pane::List => [LIST, EVERYWHERE],
    }
}

/// Rows for the keybindings dialog. Sequences for the same action share a row.
pub(super) fn help_rows() -> Vec<(&'static str, String, &'static str)> {
    let mut rows: Vec<(&'static str, String, &'static str)> = Vec::new();
    for (group, table) in [
        ("Vim navigation", EVERYWHERE),
        ("Vim navigation: PDF", PAGE),
        ("Vim navigation: selected PDF text", PAGE_SELECTION),
        ("Vim navigation: chat", CHAT),
        ("Vim navigation: lists", LIST),
    ] {
        for &(keys, _, label) in table {
            match rows.last_mut() {
                Some((_, listed, last)) if *last == label => {
                    listed.push_str(" / ");
                    listed.push_str(keys);
                }
                _ => rows.push((group, keys.to_owned(), label)),
            }
        }
    }
    rows
}

/// Parse Vim notation such as `<leader>ff`, `<C-w>h` or `gg`.
fn parse_keys(notation: &str) -> Option<Vec<KeyEvent>> {
    let mut keys = Vec::new();
    let mut rest = notation;
    while let Some(first) = rest.chars().next() {
        let named = rest.strip_prefix('<').and_then(|rest| rest.split_once('>'));
        if let Some((name, tail)) = named {
            keys.push(named_key(name)?);
            rest = tail;
        } else {
            keys.push(KeyCode::Char(first).into());
            rest = &rest[first.len_utf8()..];
        }
    }
    (!keys.is_empty()).then_some(keys)
}

fn named_key(name: &str) -> Option<KeyEvent> {
    let code = match name.to_ascii_lowercase().as_str() {
        "leader" | "space" => KeyCode::Char(' '),
        "cr" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        _ => {
            let key = name.strip_prefix("C-")?;
            let mut characters = key.chars();
            let code = match (characters.next(), characters.next()) {
                (Some(character), None) => KeyCode::Char(character),
                _ => named_key(key)?.code,
            };
            return Some(KeyEvent::new(code, KeyModifiers::CONTROL));
        }
    };
    Some(code.into())
}

// Terminals differ in whether a shifted symbol or Tab still carries Shift.
fn plain(key: KeyEvent) -> KeyEvent {
    match key.code {
        KeyCode::BackTab => KeyCode::BackTab.into(),
        KeyCode::Tab if key.modifiers == KeyModifiers::SHIFT => KeyCode::BackTab.into(),
        KeyCode::Char(character) if !character.is_alphabetic() => {
            KeyEvent::new(key.code, key.modifiers - KeyModifiers::SHIFT)
        }
        _ => KeyEvent::new(key.code, key.modifiers),
    }
}

enum Match<T> {
    Found(T),
    Partial,
    Missing,
}

fn find<'a, T>(typed: &[KeyEvent], mappings: impl Iterator<Item = (&'a str, T)>) -> Match<T> {
    let mut partial = false;
    for (notation, target) in mappings {
        let Some(sequence) = parse_keys(notation) else {
            continue;
        };
        if sequence == typed {
            return Match::Found(target);
        }
        partial |= sequence.starts_with(typed);
    }
    if partial {
        Match::Partial
    } else {
        Match::Missing
    }
}

#[derive(Default)]
pub(super) struct VimKeys {
    pending: Vec<KeyEvent>,
    count: usize,
    typing: bool,
    /// Motions extend the chat selection instead of moving its caret.
    extending: bool,
}

impl VimKeys {
    fn cancel(&mut self) -> bool {
        let waiting = !self.pending.is_empty() || self.count > 0;
        self.pending.clear();
        self.count = 0;
        waiting
    }
}

impl Workspace {
    pub fn vim_navigation(&self) -> bool {
        self.editor_settings.navigation == EditorInputMode::Vim
    }

    pub(super) fn vim_typing(&self) -> bool {
        self.vim.typing
    }

    /// The mode and any unfinished sequence, as in Vim's status line.
    pub(super) fn vim_status(&self) -> Option<String> {
        if !self.vim_navigation() {
            return None;
        }

        let mut status = match self.vim_pane() {
            Pane::Text => "INSERT",
            Pane::PageSelection | Pane::ChatSelection => "VISUAL",
            _ => "NORMAL",
        }
        .to_owned();
        if !self.vim.pending.is_empty() || self.vim.count > 0 {
            status.push(' ');
            if self.vim.count > 0 {
                status.push_str(&self.vim.count.to_string());
            }
            for key in &self.vim.pending {
                match key.code {
                    KeyCode::Char(' ') => status.push_str("Space"),
                    KeyCode::Char(character) if key.modifiers == KeyModifiers::CONTROL => {
                        status.push_str(&format!("Ctrl-{character}"));
                    }
                    KeyCode::Char(character) => status.push(character),
                    _ => {}
                }
            }
        }
        Some(status)
    }

    fn vim_pane(&self) -> Pane {
        let menu = self.confirmation.is_some()
            || self.about.is_some()
            || self.actions.is_some()
            || self
                .shortcuts
                .as_ref()
                .is_some_and(|help| !help.searching())
            || self.tabs.menu_open();
        if menu {
            return Pane::Menu;
        }
        if self.overlay_open() {
            return Pane::Dialog;
        }

        match self.focus.get() {
            Focus::Navigation => Pane::List,
            Focus::Content => self.vim_content_pane(),
            Focus::Assistant => match self.paper_side_mode() {
                PaperSideMode::Citations => Pane::List,
                PaperSideMode::Notes => self.vim_editor(self.notes.vim_escape_label().is_none()),
                PaperSideMode::Chat if self.assistant.selecting_text() => Pane::ChatSelection,
                PaperSideMode::Chat
                    if self.vim.typing || self.assistant.command_suggestions_open() =>
                {
                    Pane::Text
                }
                PaperSideMode::Chat => Pane::Chat,
            },
        }
    }

    fn vim_editor(&self, idle: bool) -> Pane {
        if idle && self.editor_input_mode() == EditorInputMode::Vim {
            Pane::Editor
        } else {
            Pane::Text
        }
    }

    fn vim_content_pane(&self) -> Pane {
        if self.browse.is_some() {
            return if self.discovery.typing() {
                Pane::Text
            } else {
                Pane::List
            };
        }
        if self.notes_screen() && self.all_notes.typing() {
            let idle =
                self.all_notes.editing() && self.all_notes.editor.vim_escape_label().is_none();
            return self.vim_editor(idle);
        }
        if self.notebook_screen() && self.notebook.is_editing() {
            return self.vim_editor(self.notebook.vim_idle());
        }
        if self.library_field_has_focus()
            || self.queue_search_focused()
            || self.editing_pdf_search()
            || self.editing_sections()
        {
            return Pane::Text;
        }

        let Some(reader) = self
            .reader
            .as_ref()
            .filter(|reader| reader.document().is_some())
        else {
            return Pane::List;
        };
        let graphics = self.graphics.borrow();
        if graphics.palette.is_some()
            || graphics.picker_open()
            || reader.toolbar_focus.get().is_some()
        {
            Pane::Menu
        } else if reader.pages.borrow().focused {
            Pane::List
        } else if graphics
            .selection_status()
            .is_some_and(|(_, active)| active)
        {
            Pane::PageSelection
        } else {
            Pane::Page
        }
    }

    pub(super) fn vim_key(&mut self, key: KeyEvent) -> ControlFlow<()> {
        let pane = self.vim_pane();
        if self.prefix.armed || matches!(pane, Pane::Text | Pane::Dialog) {
            self.vim.cancel();
            return self.vim_text_key(key);
        }

        let key = plain(key);
        if key.code == KeyCode::Esc && self.vim.cancel() {
            return ControlFlow::Continue(());
        }

        // The note editor counts for itself.
        if self.vim.pending.is_empty()
            && !matches!(pane, Pane::Editor | Pane::Menu)
            && let KeyEvent {
                code: KeyCode::Char(character),
                modifiers: KeyModifiers::NONE,
                ..
            } = key
            && let Some(digit) = character.to_digit(10)
            && (digit > 0 || self.vim.count > 0)
        {
            self.vim.count = (self.vim.count * 10 + digit as usize).min(MAX_COUNT);
            return ControlFlow::Continue(());
        }

        self.vim.pending.push(key);
        let bindings = tables(pane).into_iter().flatten();
        match find(
            &self.vim.pending,
            bindings.map(|&(keys, action, _)| (keys, action)),
        ) {
            Match::Partial => ControlFlow::Continue(()),
            Match::Found(action) => {
                let count = self.vim.count;
                self.vim.cancel();
                self.run_vim_action(action, count)
            }
            Match::Missing => {
                let count = self.vim.count.max(1);
                let keys = std::mem::take(&mut self.vim.pending);
                self.vim.cancel();
                self.vim_unmapped(pane, &keys, count)
            }
        }
    }

    fn vim_unmapped(&mut self, pane: Pane, keys: &[KeyEvent], count: usize) -> ControlFlow<()> {
        let &[key] = keys else {
            // Only the note editor has sequences of its own, such as `gg` and `gj`.
            if pane == Pane::Editor {
                for &key in keys {
                    self.standard_key(key)?;
                }
            }
            return ControlFlow::Continue(());
        };

        // Letters are commands until the composer is in Insert mode.
        let letter = matches!(key.code, KeyCode::Char(_))
            && (key.modifiers - KeyModifiers::SHIFT).is_empty();
        if letter && matches!(pane, Pane::Chat | Pane::ChatSelection) {
            return ControlFlow::Continue(());
        }

        let motion = matches!(
            key.code,
            KeyCode::Char('h' | 'j' | 'k' | 'l' | 'n' | 'N')
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
        );
        for _ in 0..if motion { count } else { 1 } {
            self.standard_key(key)?;
        }
        ControlFlow::Continue(())
    }

    fn vim_text_key(&mut self, key: KeyEvent) -> ControlFlow<()> {
        // Escape still closes an open slash menu first.
        if key.code == KeyCode::Esc
            && self.vim.typing
            && self.chat_focused()
            && !self.assistant.command_suggestions_open()
        {
            self.vim.typing = false;
            return ControlFlow::Continue(());
        }
        self.standard_key(key)
    }

    pub(super) fn chat_focused(&self) -> bool {
        self.focus.get() == Focus::Assistant
            && !self.overlay_open()
            && self.paper_side_mode() == PaperSideMode::Chat
    }

    fn run_vim_action(&mut self, action: Action, count: usize) -> ControlFlow<()> {
        let times = count.max(1);
        match action {
            Keys(notation) => {
                let keys = parse_keys(notation).expect("built-in sequence");
                // Never repeat a command that closes, opens or quits something.
                let times = if keys.len() == 1 { times } else { 1 };
                for _ in 0..times {
                    for &key in &keys {
                        self.standard_key(key)?;
                    }
                }
            }
            FocusPane(direction) => self.vim_focus_pane(direction),
            HalfPages(pages) => {
                let rows = pages * times as i32;
                if self.focus.get() == Focus::Assistant {
                    self.scroll_chat_lines(rows * CHAT_HALF_PAGE);
                } else if let Some(reader) = &mut self.reader {
                    let half = i32::from(self.reader_pane.get().height / 2).max(1);
                    reader.scroll_rows(rows.saturating_mul(half), self.graphics.get_mut());
                }
            }
            GoToPage { last } => {
                let page = match count {
                    0 if last => usize::MAX,
                    0 => 1,
                    page => page,
                };
                if let Some(reader) = &mut self.reader {
                    reader.go_to_page(page, self.graphics.get_mut());
                }
            }
            Close => match self.focus.get() {
                Focus::Navigation => self.toggle_treeview(self.screen.get()),
                Focus::Assistant => self.toggle_reader_sidebar(),
                Focus::Content => {
                    // The outline closes before the paper, as in Vim's `gO` window.
                    let paper = self.browse.is_none()
                        && self
                            .reader
                            .as_ref()
                            .is_some_and(|reader| !reader.outline_open());
                    if !paper {
                        return self.standard_key(KeyCode::Esc.into());
                    }
                    self.return_from_paper();
                }
            },
            Open(destination) => {
                self.apply_sidebar_action(super::sidebar::Action::Navigate(destination));
            }
            FindPaper => {
                if self.show_saved_papers() {
                    // Start from an empty search, like a file picker.
                    self.standard_key(KeyCode::Char('c').into())?;
                    self.standard_key(KeyCode::Char('/').into())?;
                }
            }
            Chat => {
                if self.chat_focused() {
                    self.toggle_reader_sidebar();
                } else {
                    self.select_paper_side(PaperSideMode::Chat);
                    self.vim.typing = self.chat_focused();
                }
            }
            ChooseModel => {
                self.select_paper_side(PaperSideMode::Chat);
                self.assistant.choose_model();
            }
            ExplainPage => {
                self.select_paper_side(PaperSideMode::Chat);
                if self.chat_focused() {
                    self.side_command('e');
                }
            }
            Type => self.vim.typing = true,
            ChatLines(rows) => self.scroll_chat_lines(rows * times as i32),
            ChatEnd(latest) => {
                let offset = if latest { usize::MAX } else { 0 };
                self.assistant.set_chat_scroll(offset);
            }
            Citation(forward) => self.assistant.move_citation_focus(forward),
            OpenViewer => self.activate_reader_control(KeyCode::Char('o')),
            SelectText if self.focus.get() == Focus::Assistant => {
                if self.assistant.selecting_text() {
                    self.vim.extending = !self.vim.extending;
                } else {
                    self.vim.extending = false;
                    return self.run_vim_action(Keys("<C-x>v"), 0);
                }
            }
            Extend(motion) if self.focus.get() == Focus::Assistant => {
                let modifiers = if self.vim.extending {
                    KeyModifiers::SHIFT
                } else {
                    KeyModifiers::NONE
                };
                for _ in 0..times {
                    self.standard_key(KeyEvent::new(motion, modifiers))?;
                }
            }
            SelectText | SelectLine | Extend(_) => self.vim_select(action, times),
            AskAboutSelection => {
                if self.can_quote_passage()
                    && let Some(action) = self.graphics.get_mut().ask_about_selection()
                {
                    self.apply_passage_action(action);
                    self.vim.typing = self.chat_focused();
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn vim_select(&mut self, action: Action, times: usize) {
        let Some(reader) = &self.reader else {
            return;
        };
        let position = reader.position;
        let found = reader.found_text();
        let graphics = self.graphics.get_mut();
        match action {
            SelectText => graphics.toggle_caret(position, found),
            SelectLine => graphics.select_line(position, found),
            Extend(motion) => {
                for _ in 0..times {
                    graphics.extend_selection(motion, position);
                }
            }
            _ => {}
        }
    }

    fn scroll_chat_lines(&mut self, rows: i32) {
        for _ in 0..rows.unsigned_abs() {
            self.assistant.scroll_chat(rows > 0);
        }
    }

    fn vim_focus_pane(&mut self, direction: char) {
        if self.focus.get() == Focus::Content
            && matches!(direction, 'h' | 'l')
            && self.step_inner_pane(direction == 'l')
        {
            return;
        }

        self.select_directional_pane(direction, self.screen.get());
        self.vim.typing = false;
    }

    /// Browse and the PDF outline split the content pane once more.
    fn step_inner_pane(&mut self, right: bool) -> bool {
        if self.browse.is_some() {
            return self.discovery.step_pane(right);
        }
        self.reader
            .as_mut()
            .is_some_and(|reader| reader.step_outline(right))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE_KINDS: [Pane; 7] = [
        Pane::Menu,
        Pane::Editor,
        Pane::Chat,
        Pane::ChatSelection,
        Pane::Page,
        Pane::PageSelection,
        Pane::List,
    ];

    #[test]
    fn built_in_sequences_are_valid_and_never_hide_each_other() {
        for pane in PANE_KINDS {
            let bindings: Vec<_> = tables(pane).into_iter().flatten().collect();
            let sequences: Vec<_> = bindings
                .iter()
                .map(|(keys, action, _)| {
                    if let Keys(target) = action {
                        assert!(parse_keys(target).is_some(), "{target}");
                    }
                    parse_keys(keys).unwrap_or_else(|| panic!("{keys}"))
                })
                .collect();

            for (index, keys) in sequences.iter().enumerate() {
                for (other, longer) in sequences.iter().enumerate() {
                    // A pane may replace a shared sequence, but nothing can hide a longer one.
                    let shared = keys == longer && index != other;
                    let replaced = shared && index.min(other) < tables(pane)[0].len();
                    assert!(
                        index == other || replaced || !longer.starts_with(keys),
                        "{pane:?}: {} hides {}",
                        bindings[index].0,
                        bindings[other].0,
                    );
                }
            }
        }
    }

    #[test]
    fn notation_matches_terminal_key_events() {
        let control = |code| KeyEvent::new(code, KeyModifiers::CONTROL);
        assert_eq!(
            parse_keys("<leader><C-w>h"),
            Some(vec![
                KeyCode::Char(' ').into(),
                control(KeyCode::Char('w')),
                KeyCode::Char('h').into(),
            ])
        );
        assert_eq!(parse_keys("<C-Left>"), Some(vec![control(KeyCode::Left)]));
        assert_eq!(parse_keys("<A-x>"), None);
        assert_eq!(parse_keys(""), None);

        let shifted = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT);
        assert_eq!(plain(shifted), KeyCode::Char('?').into());
        let shifted = KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT);
        assert_eq!(plain(shifted), KeyCode::BackTab.into());
    }
}
