use std::ops::ControlFlow;

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use zeroize::Zeroize;

use crate::{
    assistant::{CitationKey, SelectionAction},
    page_graphics::{Ink, PaletteAction, PassageAction},
    paper::Paper,
    scrollbar::is_wheel,
};

use super::{
    Destination, Focus, Workspace,
    all_notes::NOTE_KEY,
    confirmation::{Confirmation, ConfirmedAction, DialogAction},
    keybindings::{
        ACTIONS_KEY, CLEAR_SAVED_FILTERS_KEY, EXPORT_KEY, INSERT_SOURCE_KEY, KEYBINDINGS_KEY,
        NOTEBOOK_SOURCES_KEY, OPEN_NOTEBOOK_KEY, OPEN_QUEUE_KEY, PrefixInput, PrefixKey,
        REMOVE_PAPER_KEY, SETTINGS_KEY,
    },
    notebook_sources::SourceLink,
    paper_side,
    queue::FilterControl,
    reader::{Recovery, ToolbarInput},
    research::SavedMemberships,
    settings::SettingsDialog,
    shortcut_help::ShortcutHelp,
    view,
};

fn reader_wheel_key(kind: MouseEventKind) -> Option<KeyCode> {
    match kind {
        MouseEventKind::ScrollUp => Some(KeyCode::Up),
        MouseEventKind::ScrollDown => Some(KeyCode::Down),
        MouseEventKind::ScrollLeft => Some(KeyCode::Char('[')),
        MouseEventKind::ScrollRight => Some(KeyCode::Char(']')),
        _ => None,
    }
}

impl Workspace {
    pub fn saving_chat_model(&self) -> bool {
        self.assistant.saving_model()
    }

    pub fn vim_insert_cursor(&self) -> bool {
        if self.notebook_screen() {
            return self.focus.get() == Focus::Content
                && !self.overlay_open()
                && self.notebook.vim_inserting();
        }

        if self.notes_focused() {
            return self.all_notes.editor.vim_inserting();
        }
        self.notes.visible && self.notes.vim_inserting() && self.paper_side_has_focus()
    }

    fn editing_pdf_search(&self) -> bool {
        self.focus.get() == Focus::Content
            && self.browse.is_none()
            && self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.search_field.is_some())
    }

    pub fn accepts_paste(&self) -> bool {
        if self.notes_screen() || self.notebook_screen() || self.notebook.capture.is_some() {
            return true;
        }
        if self.project_ui.has_dialog() {
            return true;
        }

        // Bracket pastes outside text fields too, so clipboard text cannot trigger local shortcuts.
        self.zotero.is_some()
            || self.export_dialog.is_some()
            || self.source_dialog.is_some()
            || self.about.is_some()
            || self.shortcuts.is_some()
            || self.cite.is_some()
            || self.paper_information.is_some()
            || self.notebook.appended.is_some()
            || self.provider_picker.is_some()
            || self.choice_picker.is_some()
            || self.settings.is_some()
            || self.actions.is_some()
            || self.inbox_overlay_open()
            || self.accepts_provider_paste()
            || self.editing_sections()
            || self.editing_pdf_search()
            || self.discovery_has_focus()
            || self.confirmation.is_some()
            || self.selected_library_paper().is_some()
            || self.queue_has_focus()
            || (self.focus.get() == Focus::Content
                && self.project_screen()
                && matches!(self.destination, Destination::ProjectPapers(_)))
            || self.library_field_has_focus()
            || self.paper_side_has_focus()
    }

    pub(super) fn discovery_has_focus(&self) -> bool {
        self.browse.is_some() && self.focus.get() == Focus::Content && !self.overlay_open()
    }

    pub fn accepts_provider_paste(&self) -> bool {
        self.confirmation.is_none() && self.assistant.accepts_provider_paste()
    }

    pub fn handle_paste(&mut self, mut text: String) -> bool {
        self.session_input();
        if self.about.is_some() || self.confirmation.is_some() {
            text.zeroize();
            return false;
        }

        if let Some(dialog) = &mut self.zotero {
            return dialog.paste(&text);
        }
        if let Some(dialog) = &mut self.export_dialog {
            return dialog.paste(&text);
        }
        if let Some(dialog) = &mut self.source_dialog {
            return dialog.paste(&text);
        }

        self.dismiss_tab_menu();

        if let Some(help) = &mut self.shortcuts {
            self.prefix.cancel();
            let handled = help.paste(&text);
            text.zeroize();
            return handled;
        }

        if let Some(settings) = &mut self.settings {
            let handled = settings.paste(&text);
            text.zeroize();
            return handled;
        }

        if self.cite.is_some()
            || self.paper_information.is_some()
            || self.provider_picker.is_some()
            || self.choice_picker.is_some()
        {
            text.zeroize();
            return false;
        }

        if self.notebook.capture.is_some() {
            return self.notebook.paste(&text);
        }
        if self.notes_focused() && !self.overlay_open() {
            self.prefix.cancel();
            return self.all_notes.paste(&text, self.editor_input_mode());
        }
        if self.notebook_screen() && self.focus.get() == Focus::Content && !self.overlay_open() {
            self.prefix.cancel();
            return self.notebook.paste(&text);
        }
        if self.project_ui.has_dialog() {
            return self.project_ui.paste(&text);
        }

        if self.inbox_overlay_open() {
            return self.handle_inbox_overlay(Event::Paste(text));
        }

        if self.editing_sections() {
            self.paste_sections(&text);
            return true;
        }

        if self.accepts_provider_paste() {
            return self.assistant.handle_provider_dialog(Event::Paste(text));
        }

        if self.focus.get() == Focus::Content
            && self.browse.is_none()
            && !self.overlay_open()
            && let Some(reader) = &mut self.reader
            && reader.search_field.is_some()
        {
            self.prefix.cancel();
            return reader.paste_search(&text);
        }

        if self.discovery_has_focus() && self.discovery.handle_paste(&text) {
            return true;
        }

        if self.queue_search_focused() {
            self.prefix.cancel();
            self.dashboard.queue.paste_search(&text);
            self.dashboard.reconcile_queue();
            return true;
        }

        if self.library_field_has_focus() && self.dashboard.paste(&text) {
            return true;
        }

        if self.paper_side_has_focus() && !self.showing_citations() {
            self.cancel_pending_input();
            if self.notes.visible {
                let mode = self.editor_input_mode();
                return self.notes.handle_paste(&text, mode);
            }

            self.finish_chat_press();
            self.assistant.paste_into_draft(&text);

            return true;
        }

        // A queued paste can arrive after its text field has lost ownership.
        text.zeroize();
        false
    }

    fn compact_tree_visible(&self, screen: Rect) -> bool {
        self.focus.get() == Focus::Navigation && !view::fits_wide_panes(screen)
    }

    fn queue_search_focused(&self) -> bool {
        self.queue_has_focus() && self.dashboard.queue.searching() && !self.overlay_open()
    }

    fn library_field_has_focus(&self) -> bool {
        self.destination == Destination::Saved
            && self.focus.get() == Focus::Content
            && self.browse.is_none()
            && self.reader.is_none()
            && self.dashboard.editing_filter()
            && !self.overlay_open()
    }

    fn paper_side_has_focus(&self) -> bool {
        self.focus.get() == Focus::Assistant
            && self.browse.is_none()
            && !self.overlay_open()
            && self.active_document().is_some()
    }

    pub(super) fn active_prefix(&self) -> PrefixKey {
        let prefix = self.editor_settings.prefix_key;
        if prefix == prefix.while_typing() {
            return prefix;
        }

        // Vim normal mode can use the configured leader. A pending Vim
        // command, selection or search owns its next key just like Insert.
        let standard = self.editor_input_mode() == super::EditorInputMode::Standard;
        let typing = if self.paper_side_has_focus() {
            !self.showing_citations()
                && (!self.notes.visible || standard || self.notes.vim_escape_label().is_some())
        } else if self.notes_focused() {
            self.all_notes.typing()
                && (!self.all_notes.editing()
                    || standard
                    || self.all_notes.editor.vim_escape_label().is_some())
        } else if self.focus.get() == Focus::Content && self.notebook_screen() {
            self.notebook.is_editing() && (standard || self.notebook.vim_owns_input())
        } else {
            self.library_field_has_focus()
                || self.queue_search_focused()
                || self.editing_pdf_search()
                || self.editing_sections()
                || (self.discovery_has_focus() && self.discovery.editing_input())
        };

        if typing {
            prefix.while_typing()
        } else {
            prefix
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> ControlFlow<()> {
        if key.kind == KeyEventKind::Release {
            return ControlFlow::Continue(());
        }
        self.session_input();

        // Recording owns even global shortcuts such as Quit.
        if self
            .settings
            .as_ref()
            .is_some_and(|dialog| dialog.recording())
        {
            self.handle_settings(Event::Key(key), self.screen.get());
            return ControlFlow::Continue(());
        }

        if let Some(dialog) = &mut self.about {
            if dialog.key(key) {
                self.about = None;
            }
            return ControlFlow::Continue(());
        }

        if let Some(dialog) = &mut self.zotero {
            if dialog.key(key, &self.dashboard) {
                self.zotero = None;
            }
            return ControlFlow::Continue(());
        }
        self.project_ui.clear_feedback();

        if let Some(dialog) = &mut self.export_dialog {
            if dialog.key(key) {
                self.export_dialog = None;
            }
            return ControlFlow::Continue(());
        }

        if self.cite.is_some() {
            self.handle_cite(Event::Key(key));
            return ControlFlow::Continue(());
        }

        if !matches!(
            key.code,
            KeyCode::Char('v' | 'V') | KeyCode::Esc | KeyCode::Enter
        ) {
            self.graphics.get_mut().clear_link_focus();
        }

        if self.source_key(key) || self.tab_key(key.code) {
            return ControlFlow::Continue(());
        }

        self.pane_drag = None;
        if self.handle_passage_picker_key(key) {
            return ControlFlow::Continue(());
        }
        self.graphics.get_mut().end_drag();
        self.cancel_list_drags();
        if self.confirmation.is_some() {
            self.handle_confirmation(Event::Key(key), self.screen.get());
            return if self.quit_confirmed {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            };
        }
        if self.project_ui.has_dialog() {
            self.handle_project_key(key);
            return ControlFlow::Continue(());
        }
        if self.paper_information.is_some() && !self.is_quit_shortcut(key) {
            self.handle_paper_information(Event::Key(key));
            return ControlFlow::Continue(());
        }

        // A chosen prefix wins over a direct shortcut, including Quit. Leave
        // ordinary keystrokes with the active editor or search field.
        if !self.overlay_open() {
            match self.prefix.handle(key, self.active_prefix()) {
                PrefixInput::Pending => return ControlFlow::Continue(()),
                PrefixInput::Action(KeyCode::Char('q')) => return self.request_quit(),
                PrefixInput::Action(KeyCode::Char(command)) => {
                    self.handle_prefix_action(command, self.screen.get());
                    return ControlFlow::Continue(());
                }
                PrefixInput::Action(_) => return ControlFlow::Continue(()),
                PrefixInput::Pass => {}
            }
        }

        let editing_sections = !self.prefix.armed && self.editing_sections();
        if editing_sections && self.pages_key(key) {
            return ControlFlow::Continue(());
        }

        if self.handle_note_selection(key) || self.handle_selection_shortcut(key) {
            return ControlFlow::Continue(());
        }
        if (key.code, key.modifiers) == (KeyCode::Char('c'), KeyModifiers::CONTROL)
            && self.queue_has_focus()
            && self.dashboard.queue.has_search()
            && !self.overlay_open()
            && !self.prefix.armed
        {
            self.clear_queue_search();
            return ControlFlow::Continue(());
        }
        if self.is_quit_shortcut(key) {
            return self.request_quit();
        }
        if self.assistant.handle_provider_dialog(Event::Key(key)) {
            return ControlFlow::Continue(());
        }
        if self.notebook_dialog_key(key) {
            return ControlFlow::Continue(());
        }
        if self.handle_actions(Event::Key(key), self.screen.get()) {
            return if self.quit_confirmed {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            };
        }

        if let Some(help) = self.shortcuts.as_mut() {
            // Keep the help dialog's own search, scrolling and dismissal keys.
            match self.prefix.handle(key, help.prefix_key.while_typing()) {
                PrefixInput::Action(KeyCode::Char('/')) => {
                    self.shortcuts = None;
                    self.open_workspace_actions();
                    return ControlFlow::Continue(());
                }
                PrefixInput::Pending | PrefixInput::Action(_) => return ControlFlow::Continue(()),
                PrefixInput::Pass => {}
            }
            if help.handle(Event::Key(key), self.screen.get()) {
                self.shortcuts = None;
            }
            return ControlFlow::Continue(());
        }
        if self.handle_choice_picker(Event::Key(key), self.screen.get())
            || self.handle_settings(Event::Key(key), self.screen.get())
            || self.handle_provider_picker(Event::Key(key))
        {
            return ControlFlow::Continue(());
        }
        if self.handle_inbox_overlay(Event::Key(key)) {
            return ControlFlow::Continue(());
        }
        // Escape belongs to the visible tree. A hidden Browse draft or reader must stay open.
        if key.code == KeyCode::Esc && self.compact_tree_visible(self.screen.get()) {
            return ControlFlow::Continue(());
        }

        if self.queue_search_focused() {
            if self.dashboard.queue.search_key(key) {
                self.dashboard.reconcile_queue();
            }
            return ControlFlow::Continue(());
        }

        if self.notes_focused() && self.all_notes.typing() {
            self.notes_key(key);
            return ControlFlow::Continue(());
        }

        if self.focus.get() == Focus::Content
            && self.browse.is_none()
            && !self.overlay_open()
            && !editing_sections
            && self.pages_key(key)
        {
            return ControlFlow::Continue(());
        }

        if self.focus.get() == Focus::Content
            && self.browse.is_none()
            && !self.overlay_open()
            && let Some(reader) = &mut self.reader
            && reader.document().is_some()
        {
            if reader.link_key(key, self.graphics.get_mut()) {
                return ControlFlow::Continue(());
            }

            match reader.toolbar_input(key) {
                ToolbarInput::Handled => return ControlFlow::Continue(()),
                ToolbarInput::Activate(action) => {
                    self.activate_reader_control(action);
                    return ControlFlow::Continue(());
                }
                ToolbarInput::Pass => {
                    if reader.search_key(key, self.graphics.get_mut()) {
                        return ControlFlow::Continue(());
                    }
                    if key.code == KeyCode::Char('i') && key.modifiers.is_empty() {
                        self.activate_reader_control(key.code);
                        return ControlFlow::Continue(());
                    }
                    if key.code == KeyCode::Esc && reader.viewer.dismiss_visible() {
                        return ControlFlow::Continue(());
                    }
                }
            }
        }

        if key.code == KeyCode::Char(super::cite::KEY)
            && key.modifiers.is_empty()
            && self.cite_target().is_some()
        {
            self.cite_selected();
            return ControlFlow::Continue(());
        }

        if (key.code, key.modifiers) == (KeyCode::Char(OPEN_QUEUE_KEY), KeyModifiers::NONE)
            && let Some(id) = self.queue_shortcut_target().cloned()
        {
            self.open_queue_entry(id);
        } else if (key.code, key.modifiers) == (KeyCode::Char('d'), KeyModifiers::CONTROL)
            && !(self.notes.visible
                && self.paper_side_has_focus()
                && self.editor_input_mode() == super::EditorInputMode::Vim)
            && (!self.notebook_screen()
                || (!self.notebook.is_editing() && !self.notebook.sources_open()))
        {
            self.show_discovery();
        } else if (key.code, key.modifiers)
            == (KeyCode::Char(OPEN_NOTEBOOK_KEY), KeyModifiers::NONE)
            && self.direct_notebook_shortcut()
            && self.notebook.appended.is_some()
        {
            self.open_appended_notebook();
        } else if self.browse.is_some() {
            self.handle_browse_key(key);
        } else if self.library_field_has_focus() {
            self.dashboard.handle_key(key);
        } else {
            self.handle_pane_key(key);
        }
        ControlFlow::Continue(())
    }

    fn handle_browse_key(&mut self, key: KeyEvent) {
        match (key.code, key.modifiers) {
            (KeyCode::Char('t'), KeyModifiers::CONTROL) => self.toggle_treeview(self.screen.get()),
            (KeyCode::Esc, KeyModifiers::NONE) => self.handle_discovery_key(key),
            (code, KeyModifiers::NONE) if self.focus.get() == Focus::Navigation => {
                self.handle_tree_key(code);
            }
            (KeyCode::Char(ACTIONS_KEY), KeyModifiers::NONE) if self.action_target().is_some() => {
                self.open_actions();
            }
            _ if self.focus.get() == Focus::Content => self.handle_discovery_key(key),
            _ => {}
        }
    }

    fn note_shortcut_target(&self) -> Option<&Paper> {
        match self.destination {
            Destination::Saved | Destination::ReadingQueue if self.reader.is_none() => {
                self.action_target().map(|(paper, _)| paper)
            }
            _ => self.paper_row_note(),
        }
    }

    fn handle_pane_key(&mut self, key: KeyEvent) {
        if self.focus.get() == Focus::Content
            && key.modifiers.is_empty()
            && key.kind == KeyEventKind::Press
            && self.invitation_key(key.code)
        {
            return;
        }

        let tab = matches!(key.code, KeyCode::Tab | KeyCode::BackTab);
        if self.notes_focused()
            && !tab
            && key.code != KeyCode::Char('?')
            && !key.modifiers.contains(KeyModifiers::CONTROL)
        {
            self.notes_key(key);
            return;
        }
        if self.focus.get() == Focus::Content
            && (key.code, key.modifiers) == (KeyCode::Char(NOTE_KEY), KeyModifiers::NONE)
            && let Some(paper) = self.note_shortcut_target().cloned()
        {
            self.edit_paper_note(paper);
            return;
        }

        let help = key.code == KeyCode::Char('?') && !self.notebook.is_editing();
        if self.notebook_screen()
            && self.focus.get() == Focus::Content
            && (!tab || self.notebook.is_editing())
            && !help
        {
            self.notebook_key(key);
            return;
        }

        match (key.code, key.modifiers) {
            (KeyCode::Char(ACTIONS_KEY), KeyModifiers::NONE)
                if self.focus.get() == Focus::Content =>
            {
                self.open_actions();
            }
            (KeyCode::Char('t'), KeyModifiers::CONTROL) => self.toggle_treeview(self.screen.get()),
            (KeyCode::Char('j'), KeyModifiers::CONTROL) if self.focus.get() != Focus::Assistant => {
                if self.workspace_layout(self.screen.get()).chat.is_empty() {
                    self.toggle_reader_sidebar();
                } else {
                    self.focus_pane(Focus::Assistant);
                }
            }
            (KeyCode::Char('r'), KeyModifiers::NONE) if self.can_retry_saved_library() => {
                self.dashboard.retry_load();
            }
            _ if self.focus.get() == Focus::Assistant && self.handle_right_pane_key(key) => {}
            (KeyCode::Char(REMOVE_PAPER_KEY), KeyModifiers::NONE)
                if self.selected_library_paper().is_some() =>
            {
                self.confirmation = self
                    .selected_library_paper()
                    .and_then(|paper| self.library_removal_confirmation(paper));
            }
            (KeyCode::Tab, KeyModifiers::NONE) => self.cycle_pane(false),
            (KeyCode::BackTab, _) | (KeyCode::Tab, KeyModifiers::SHIFT) => self.cycle_pane(true),
            (KeyCode::Char('?'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                self.open_shortcut_help()
            }
            (KeyCode::Esc, KeyModifiers::NONE) if self.reader.is_some() => self.return_from_paper(),
            (code, KeyModifiers::NONE) if self.focus.get() == Focus::Navigation => {
                self.handle_tree_key(code)
            }
            (code, KeyModifiers::NONE)
                if self.activity_screen() && self.focus.get() == Focus::Content =>
            {
                self.activity_key(code)
            }
            (KeyCode::Char('+'), KeyModifiers::SHIFT) if self.inbox_has_focus() => {
                self.handle_inbox_key(KeyCode::Char('+'));
            }
            (code, KeyModifiers::NONE) if self.inbox_has_focus() => self.handle_inbox_key(code),
            (KeyCode::Char('+'), KeyModifiers::SHIFT) if self.focus.get() == Focus::Content => {
                self.handle_content_key(KeyCode::Char('+'))
            }
            (KeyCode::Char('i'), KeyModifiers::NONE)
                if self.focus.get() == Focus::Content
                    && self.reader.as_ref().and_then(|reader| reader.recovery())
                        == Some(Recovery::Abstract) =>
            {
                self.activate_reader_control(key.code);
            }
            (code, KeyModifiers::NONE) if self.focus.get() == Focus::Content => {
                self.handle_content_key(code)
            }
            _ => {}
        }
    }

    pub(super) fn can_retry_saved_library(&self) -> bool {
        if self.destination != Destination::Saved
            || self.browse.is_some()
            || self.overlay_open()
            || !self.dashboard.can_retry()
        {
            return false;
        }

        match self.focus.get() {
            Focus::Navigation => true,
            Focus::Content => self.reader.is_none() && !self.dashboard.editing_filter(),
            Focus::Assistant => false,
        }
    }

    pub(super) fn selected_library_paper(&self) -> Option<&Paper> {
        if self.project_screen() || self.notebook_screen() {
            return None;
        }
        match self.focus.get() {
            Focus::Content
                if self.destination == Destination::Saved
                    && self.reader.is_none()
                    && !self.dashboard.editing_filter() =>
            {
                self.dashboard.selected_paper()
            }
            _ => None,
        }
        .filter(|paper| self.dashboard.can_remove(&paper.id))
    }

    pub(super) fn library_removal_confirmation(&self, paper: &Paper) -> Option<Confirmation> {
        let record = self
            .dashboard
            .saved()
            .entries()
            .iter()
            .find(|entry| entry.paper.id == paper.id)?;

        let memberships = SavedMemberships {
            projects: self.project_ui.projects().memberships(&paper.id),
            queued_since: self.dashboard.queue.active_since(&paper.id),
            finished: self.dashboard.queue.is_finished(&paper.id),
        };

        Some(Confirmation::remove(record, memberships))
    }

    fn apply_chat_selection(&mut self, action: SelectionAction) -> bool {
        match action {
            SelectionAction::Pass => false,
            SelectionAction::Handled => true,
            SelectionAction::Copy(text) => {
                self.graphics.get_mut().copy_chat_text(text);
                true
            }
        }
    }

    // A keystroke or paste may reach the editor before the release event.
    // Commit the click first, unless the pointer has started a selection.
    fn finish_chat_press(&mut self) -> bool {
        let Some(point) = self.assistant.pressed_chat_text() else {
            return false;
        };

        let layout = self.workspace_layout(self.screen.get());
        let area = layout.content_pane(layout.chat);
        let inner = view::chat_pane_content(self, area);
        self.assistant.place_draft_caret(inner, point);
        true
    }

    pub(super) fn reader_notes_use_vim(&self) -> bool {
        self.notes.visible
            && self.editor_input_mode() == super::EditorInputMode::Vim
            && self.notes.editor_loaded()
    }

    fn handle_right_pane_key(&mut self, key: KeyEvent) -> bool {
        if self.showing_citations() {
            return self.reader_citation_key(key);
        }
        if self.notes.visible {
            let mode = self.editor_input_mode();
            let handled = self.notes.handle_key(key, mode);
            self.ensure_noted_paper();

            // In Normal mode, Escape must not fall through to the reader's Back action.
            handled || (key.code == KeyCode::Esc && self.reader_notes_use_vim())
        } else {
            self.finish_chat_press();
            let action = self.assistant.chat_selection_key(key);
            if self.apply_chat_selection(action) {
                return true;
            }

            match self.assistant.citation_key(key) {
                CitationKey::Pass => self.handle_assistant_key(key),
                CitationKey::Handled => true,
                CitationKey::Open(page) => {
                    self.follow_chat_citation(page);
                    true
                }
            }
        }
    }

    fn handle_prefix_action(&mut self, command: char, screen: Rect) {
        match command {
            'h' | 'j' | 'k' | 'l' => self.select_directional_pane(command, screen),
            'H' | 'J' | 'K' | 'L' => self.resize_directional_pane(command, screen),
            '=' => self.reset_pane_sizes(),
            '/' => self.open_workspace_actions(),
            '[' | ']' | '{' | '}' | 'P' | 'w' => self.tab_command(command),
            'W' => self.open_active_tab_menu(screen),
            'c' => self.cycle_pane(false),
            '0' => self.toggle_reader_sidebar(),
            '1' => self.select_paper_side(paper_side::PaperSideMode::Chat),
            '2' => self.select_paper_side(paper_side::PaperSideMode::Notes),
            '3' => self.select_paper_side(paper_side::PaperSideMode::Citations),
            'm' if self.notes.visible && self.reader_sidebar_visible() => {
                self.select_paper_side(paper_side::PaperSideMode::Chat)
            }
            'm' => self.select_paper_side(paper_side::PaperSideMode::Notes),
            'p' => self.focus_pane(Focus::Content),
            'n' => self.show_discovery(),
            't' => self.toggle_treeview(screen),
            'r' => self.show_tree(),
            // The wide workspace has one row of work panes, so both commands use the same zoom.
            'z' | 'u' => self.toggle_workspace_expansion(),
            'A' => self.open_about(),
            SETTINGS_KEY => self.open_settings(),
            KEYBINDINGS_KEY => self.open_shortcut_help(),
            OPEN_NOTEBOOK_KEY
                if self.notebook.appended.is_some() && !self.direct_notebook_shortcut() =>
            {
                self.open_appended_notebook()
            }
            EXPORT_KEY
                if self.notes_focused()
                    || (self.focus.get() == Focus::Content && self.notebook_screen())
                    || (self.paper_side_has_focus() && self.notes.visible) =>
            {
                self.export_note()
            }
            INSERT_SOURCE_KEY if self.focus.get() == Focus::Content && self.notebook_screen() => {
                self.begin_insert_source()
            }
            INSERT_SOURCE_KEY | NOTEBOOK_SOURCES_KEY
                if (self.notes_focused() && self.all_notes.editing())
                    || (self.paper_side_has_focus() && self.notes.visible) =>
            {
                if command == INSERT_SOURCE_KEY {
                    self.begin_insert_source();
                } else {
                    self.open_note_sources();
                }
            }
            _ if self.notes_focused() && self.all_notes.editing() => {
                self.note_editor_command(command)
            }
            _ if self.focus.get() == Focus::Content && self.notebook_screen() => {
                self.notebook.editor_command(command)
            }
            _ if self.paper_side_has_focus() => self.side_command(command),
            _ => {}
        }
    }

    pub(super) fn direct_notebook_shortcut(&self) -> bool {
        self.focus.get() == Focus::Content
            && self.browse.is_none()
            && self.reader.as_ref().is_some_and(|reader| {
                reader.search_field.is_none() && reader.toolbar_focus.get().is_none()
            })
            && self.queue_shortcut_target().is_none()
    }

    pub(super) fn side_command(&mut self, command: char) {
        if command == ACTIONS_KEY {
            self.open_actions();
            return;
        }

        if self.showing_citations() {
            return;
        }
        if self.notes.visible {
            self.notes.editor_command(command);
            self.ensure_noted_paper();
            return;
        }

        self.finish_chat_press();
        match command {
            'v' => self.assistant.start_chat_selection(),
            'f' if !self.assistant.command_suggestions_open() => {
                self.assistant.clear_chat_selection();
                self.assistant.move_citation_focus(true);
            }
            'e' => {
                self.assistant.clear_chat_selection();
                self.assistant.clear_citation_focus();
                let (assistant, context) = self.assistant_with_paper();
                if let Some(paper) = context {
                    assistant.explain(paper);
                }
            }
            'i' | 'd' => {
                self.assistant.clear_chat_selection();
                self.assistant.clear_citation_focus();
                self.assistant.change_level(command == 'i');
            }
            _ => {}
        }
    }

    fn select_paper_side(&mut self, mode: paper_side::PaperSideMode) {
        if self.browse.is_some() || self.active_document().is_none() {
            return;
        }

        self.set_paper_side(mode);
        self.focus_pane(Focus::Assistant);
    }

    pub(super) fn set_paper_side(&mut self, mode: paper_side::PaperSideMode) {
        if mode != self.paper_side_mode() {
            self.assistant.clear_citation_focus();
            self.assistant.clear_chat_selection();
            self.cancel_reader_citations();
            self.citations.visible = mode == paper_side::PaperSideMode::Citations;
            self.notes.clear_selection();
            self.notes.visible = mode == paper_side::PaperSideMode::Notes;
            self.attach_notes();
        }
    }

    fn handle_tree_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('i') if self.sidebar.saved_selected() && self.reader.is_none() => {
                if self.show_saved_papers() {
                    self.apply_library_action(Some(super::library::Action::Import));
                }
            }
            KeyCode::Char('f')
                if self.sidebar.saved_selected()
                    && self.dashboard.can_filter()
                    && !self.dashboard.editing_filter() =>
            {
                if self.show_saved_papers() {
                    self.dashboard.handle_key(KeyEvent::from(code));
                }
            }
            KeyCode::Char(CLEAR_SAVED_FILTERS_KEY)
                if self.sidebar.saved_selected()
                    && self.reader.is_none()
                    && !self.dashboard.editing_filter() =>
            {
                self.dashboard.handle_key(KeyEvent::from(code));
            }
            _ => {
                let following = self.discovery.followed_subjects();
                if let Some(action) = self.sidebar.handle_key(code, &following) {
                    self.apply_sidebar_action(action);
                }
            }
        }
    }

    fn open_about(&mut self) {
        self.cancel_pending_input();
        self.graphics.get_mut().set_occluded(true);
        if self.library_directory.is_some() {
            self.release_check.start();
        }
        self.about = Some(super::about::Dialog::default());
    }

    fn open_settings(&mut self) {
        self.cancel_pending_input();
        self.graphics.get_mut().set_occluded(true);
        self.settings = Some(SettingsDialog::new(self.editor_settings));
    }

    pub(super) fn open_shortcut_help(&mut self) {
        self.graphics.get_mut().set_occluded(true);
        self.shortcuts = Some(ShortcutHelp::new(self.editor_settings.prefix_key));
    }

    pub fn cancel_pending_input(&mut self) {
        self.tabs.cancel_press();
        self.sidebar.hover(None);
        self.hover.get_mut().clear();
        self.prefix.cancel();
        self.pane_drag = None;
        self.graphics.get_mut().dismiss_picker();
        self.graphics.get_mut().end_drag();
        self.cancel_list_drags();
    }

    fn cancel_list_drags(&mut self) {
        self.citations.cancel_drag();
        if let Some(dialog) = &mut self.cite {
            dialog.cancel_drag();
        }

        self.all_notes.cancel_drag();
        self.sidebar.cancel_scroll_drag();
        self.dashboard.cancel_scroll_drag();
        self.dashboard.queue.cancel_drag();
        self.discovery.cancel_drag();
        self.inbox.view.cancel_drag();
        self.assistant.cancel_list_drag();
        self.notebook.cancel_drag();

        if let Some(reader) = &mut self.reader {
            reader.pages.get_mut().cancel_drag();
        }

        if let Some(dialog) = &mut self.paper_information {
            dialog.cancel_drag();
        }

        if let Some(help) = &mut self.shortcuts {
            help.cancel_drag();
        }
    }

    /// Settle the reader before dispatching a key or button against its new position.
    pub fn finish_reader_scroll_before(&mut self, event: &Event) -> bool {
        // During a passthrough tmux briefly disables mouse reporting. Ghostty
        // can then send a plain arrow in the middle of a wheel burst.
        if matches!(event, Event::Key(key) if key.modifiers.is_empty()
            && matches!(key.code, KeyCode::Up | KeyCode::Down))
            && self.focus.get() == Focus::Content
            && self.reader.is_some()
            && self.browse.is_none()
            && !self.overlay_open()
            && self.tmux_scroll_pending()
        {
            return false;
        }

        self.graphics.get_mut().finish_wheel_scroll()
    }

    /// Use the last drawn pane to follow pointer movement during a swipe.
    pub fn over_reader(&self, mouse: MouseEvent, screen: Rect) -> bool {
        let point = Position::new(mouse.column, mouse.row);

        self.reader.is_some()
            && self.browse.is_none()
            && !self.overlay_open()
            && self.screen.get() == screen
            && self.reader_pane.get().contains(point)
            && !self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.pages.borrow().contains(point))
    }

    pub fn repeatable_toolbar_press(&self, mouse: MouseEvent, screen: Rect) -> bool {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left)
            || !mouse.modifiers.is_empty()
            || self.tabs.former_menu_click(mouse, screen)
            || !self.over_reader(mouse, screen)
        {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        let action = self
            .reader
            .as_ref()
            .and_then(|reader| reader.toolbar_key(point));
        matches!(
            action,
            Some(KeyCode::Left | KeyCode::Right | KeyCode::Char('+' | '-'))
        )
    }

    /// Route mouse events through the topmost dialog before the workspace. Returns whether to redraw.
    pub fn handle_mouse(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        if mouse.kind != MouseEventKind::Moved {
            self.session_input();
        }

        // A resize can arrive before the next frame recalculates modal hit targets.
        if self.screen.get() != screen && self.overlay_open() {
            return true;
        }

        // Only the stationary tab strip and tree have stable hit targets during a slide.
        if !self.overlay_open()
            && let Some((pane, _)) = self.reader.as_ref().and_then(|reader| reader.sidebar_slide)
            && mouse.row >= pane.y
            && mouse.row < pane.bottom()
            && mouse.column >= self.reader_pane.get().x
        {
            return true;
        }

        if let Some(dialog) = &mut self.about {
            if mouse.kind == MouseEventKind::Moved {
                return self.update_mouse_hover(mouse, screen);
            }
            if dialog.mouse(mouse) {
                self.about = None;
            }
            return true;
        }

        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self.screen.get() == screen
            && !self.overlay_open()
            && !self.tabs.menu_open()
            && self
                .sidebar
                .brand
                .bounds
                .get()
                .contains(Position::new(mouse.column, mouse.row))
        {
            self.open_about();
            return true;
        }

        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && !self.overlay_open()
            && let Some(reader) = &self.reader
            && reader
                .viewer
                .dismiss_at(Position::new(mouse.column, mouse.row))
        {
            return true;
        }

        if matches!(mouse.kind, MouseEventKind::Down(_))
            && (mouse.kind != MouseEventKind::Down(MouseButton::Left)
                || !self.over_reader(mouse, screen))
        {
            self.graphics.get_mut().end_drag();
        }

        if self.tabs.consume_former_menu_click(mouse, screen) {
            self.prefix.cancel();
            return true;
        }

        if let Some(dialog) = &mut self.zotero {
            if mouse.kind == MouseEventKind::Moved {
                return self.update_mouse_hover(mouse, screen);
            }
            if dialog.mouse(mouse, &self.dashboard) {
                self.zotero = None;
            }
            return true;
        }
        if let Some(dialog) = &mut self.export_dialog {
            if mouse.kind == MouseEventKind::Moved {
                return self.update_mouse_hover(mouse, screen);
            }
            if dialog.mouse(mouse) {
                self.export_dialog = None;
            }
            return true;
        }

        if self.cite.is_some() {
            if mouse.kind == MouseEventKind::Moved {
                return self.update_mouse_hover(mouse, screen);
            }
            self.handle_cite(Event::Mouse(mouse));
            return true;
        }

        if self.source_dialog.is_some() {
            if mouse.kind == MouseEventKind::Moved {
                return self.update_mouse_hover(mouse, screen);
            }
            return self.source_mouse(mouse);
        }

        if mouse.kind == MouseEventKind::Moved {
            // A button-free move can be the first event after a release outside the terminal.
            let cancelled = self.tabs.cancel_press();
            let menu_changed = self.hover_tab_menu(Position::new(mouse.column, mouse.row));
            return self.update_mouse_hover(mouse, screen) || cancelled || menu_changed;
        }

        // A click or scroll can arrive without hover support, such as from a terminal
        // that reports button events only. Follow non-move events after tracking starts.
        let hover_changed =
            self.hover.get_mut().has_pointer() && self.update_mouse_hover(mouse, screen);

        // Hit-test the status that was displayed before the mouse event clears the prefix.
        let prefix_was_armed = self.prefix.armed;
        let menu_was_open = self.tabs.menu_open();
        let activated = !menu_was_open && self.activate_passage_action(mouse, screen);
        let dismissed = mouse.kind != MouseEventKind::Up(MouseButton::Right)
            && self.graphics.get_mut().dismiss_picker();
        let handled = activated
            || (!menu_was_open && self.open_passage_picker(mouse, screen))
            || self.handle_mouse_action(mouse, screen);

        // Hit-test the visible footer before dismissing a project confirmation.
        // A release can belong to the click that submitted the project change.
        if handled && !matches!(mouse.kind, MouseEventKind::Up(_)) {
            self.project_ui.clear_feedback();
        }

        let link_cleared = self.graphics.get_mut().clear_link_focus();
        self.prefix.cancel();

        let menu_dismissed = menu_was_open && !self.tabs.menu_open();
        handled || link_cleared || dismissed || hover_changed || prefix_was_armed || menu_dismissed
    }

    fn update_mouse_hover(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        let position = Position::new(mouse.column, mouse.row);
        let point = (self.screen.get() == screen && screen.contains(position)).then_some(position);
        let picker_changed =
            mouse.kind == MouseEventKind::Moved && self.graphics.get_mut().hover_picker(point);
        let controls_changed = self.hover.get_mut().move_to(point);
        let sidebar_point = if self.overlay_open() { None } else { point };
        let sidebar_changed = self.sidebar.hover(sidebar_point);

        picker_changed || controls_changed || sidebar_changed
    }

    fn handle_mouse_action(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        if self.confirmation.is_none() && self.paper_information.is_some() {
            self.handle_paper_information(Event::Mouse(mouse));
            return true;
        }

        if self.tab_mouse(mouse, screen) {
            return true;
        }

        if self.graphics.get_mut().palette.is_some()
            && let MouseEventKind::Down(button) = mouse.kind
        {
            let point = Position::new(mouse.column, mouse.row);
            if button == MouseButton::Left
                && self.screen.get() == screen
                && let Some(action) = self.graphics.get_mut().palette_action_at(point)
            {
                self.choose_palette_action(action);
            } else {
                self.graphics.get_mut().palette = None;
            }
            return true;
        }

        // Rebuilding the layout and sidebar for every tick can leave a reversal
        // queued behind several frames of movement in the old direction.
        if mouse.modifiers.is_empty()
            && let Some(key) = reader_wheel_key(mouse.kind)
            && self.over_reader(mouse, screen)
        {
            self.pane_drag = None;
            self.graphics.get_mut().end_drag();

            let reader = self.reader.as_mut().expect("wheel over reader");
            let previous = reader.position;
            let graphics = self.graphics.get_mut();
            reader.handle_key(key, graphics);

            if matches!(key, KeyCode::Up | KeyCode::Down) {
                graphics.animate_wheel(previous, reader.position);
            }
            return true;
        }

        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            self.assistant
                .begin_chat_click(Position::new(mouse.column, mouse.row));
            self.sidebar.cancel_scroll_drag();
            self.dashboard.cancel_scroll_drag();
        }

        if self.confirmation.is_some() {
            self.handle_confirmation(Event::Mouse(mouse), screen);
            return true;
        }
        if self.assistant.handle_provider_dialog(Event::Mouse(mouse)) {
            return true;
        }
        if self.project_ui.has_dialog() {
            return self.handle_project_mouse(mouse, screen);
        }
        if self.notebook_dialog_mouse(mouse, screen) {
            return true;
        }
        if self.handle_actions(Event::Mouse(mouse), screen) {
            return true;
        }
        if let Some(help) = self.shortcuts.as_mut() {
            let point = Position::new(mouse.column, mouse.row);
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && screen == self.screen.get()
                && help.workspace_button(screen).contains(point)
            {
                self.shortcuts = None;
                self.open_workspace_actions();
            } else if help.handle(Event::Mouse(mouse), screen) {
                self.shortcuts = None;
            }
            return true;
        }
        if self.handle_choice_picker(Event::Mouse(mouse), screen)
            || self.handle_settings(Event::Mouse(mouse), screen)
            || self.handle_provider_picker(Event::Mouse(mouse))
        {
            return true;
        }
        if self.handle_inbox_overlay(Event::Mouse(mouse)) {
            return true;
        }

        // A status press can replace the entire content pane before its release arrives.
        // Route even drags and releases to the visible tree, never to the previous pane.
        if self.compact_tree_visible(screen) {
            return self.handle_compact_tree_mouse(mouse, screen);
        }

        // Browse can route wheel reports from the last frame's hit areas. Rebuilding
        // the pane layout and favorites for each tick delays queued reversals.
        if self.browse.is_some() && is_wheel(mouse) && self.pane_drag.is_none() {
            return self.screen.get() == screen
                && (self.sidebar.wheel(mouse) || self.handle_discovery_mouse(mouse, screen));
        }

        if self.browse.is_none()
            && self.screen.get() == screen
            && !self.reader_pane.get().is_empty()
            && self.pane_drag.is_none()
            && self.pages_mouse(mouse)
        {
            return true;
        }

        if self.screen.get() == screen && self.handle_note_drag(mouse) {
            return true;
        }

        let filter_focused = self.library_field_has_focus();
        if self.notebook_screen() && self.notebook.scrollbar_mouse(mouse) {
            self.focus_pane(Focus::Content);
            return true;
        }

        let mut layout = self.workspace_layout(screen);
        let point = Position::new(mouse.column, mouse.row);
        let clicked = self.screen.get() == screen
            && mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && screen.contains(point);

        if clicked && self.sidebar_opener(&layout) == Some(point) {
            self.toggle_reader_sidebar();
            return true;
        }

        if clicked && let Some(key) = self.invitations.get_mut().at(point) {
            self.focus_pane(Focus::Content);
            if self.invitation_key(key) {
                return true;
            }
        }

        // Hit-test the displayed footer before dismissing its Apply and Back controls.
        let command = if clicked {
            view::status_command(&mut layout, self, point)
        } else {
            None
        };
        let search_blurred = clicked
            && self.browse.is_some()
            && !matches!(command, Some(view::StatusCommand::Key(_)))
            && self.discovery.blur_input_on_click(point);

        if self.browse.is_some() && self.discovery.drag_subjects(mouse, screen) {
            self.focus_pane(Focus::Content);
            return true;
        }
        if (!filter_focused || is_wheel(mouse)) && self.handle_list_mouse(mouse, screen, &layout) {
            return true;
        }
        if self.handle_pane_drag(mouse, screen) {
            self.graphics.get_mut().end_drag();
            return true;
        }
        if let Some(command) = command {
            self.handle_status_command(command, &layout, point, screen);
            return true;
        }
        if self.browse.is_some() {
            return self.handle_browse_mouse(mouse, screen, &layout) || search_blurred;
        }
        if filter_focused {
            return self.handle_library_field_mouse(mouse, screen, &layout);
        }
        if self.activity_screen() && self.activity_mouse(mouse, layout.paper) {
            return true;
        }
        if self.notes_screen() && self.notes_mouse(mouse, layout.paper) {
            return true;
        }
        if self.notebook_screen()
            && matches!(
                mouse.kind,
                MouseEventKind::Down(MouseButton::Left)
                    | MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
            )
            && layout.paper.contains(point)
        {
            if !is_wheel(mouse) || !self.notebook.sources_open() {
                self.focus_pane(Focus::Content);
            }
            self.notebook_mouse(mouse);
            return true;
        }
        let content = layout.content_pane(layout.paper);
        if self.handle_project_mouse(mouse, content) {
            return true;
        }

        // Activate only on release over the same link so a drag can select text.
        if mouse.kind == MouseEventKind::Drag(MouseButton::Left) {
            self.assistant.clear_citation_focus();
        }

        let mut released_chat_press = false;
        if self.paper_side_has_focus()
            && self.paper_side_mode() == paper_side::PaperSideMode::Chat
            && self.screen.get() == screen
        {
            if mouse.kind == MouseEventKind::Up(MouseButton::Left) {
                released_chat_press = self.finish_chat_press();
            }

            let action =
                self.assistant
                    .drag_chat_text(mouse.kind, point, self.editor_settings.auto_copy);
            if self.apply_chat_selection(action) {
                return true;
            }
        }

        if mouse.kind == MouseEventKind::Up(MouseButton::Left)
            && let Some(page) = self.assistant.release_citation(point)
            && self.screen.get() == screen
            && layout.chat.contains(point)
            && self.paper_side_mode() == paper_side::PaperSideMode::Chat
        {
            self.follow_chat_citation(page);
            return true;
        }

        released_chat_press
            || self.handle_pdf_drag(mouse)
            || self.handle_workspace_mouse(mouse, &layout)
    }

    fn handle_compact_tree_mouse(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        if self.screen.get() != screen {
            self.cancel_list_drags();
            return false;
        }

        if self
            .sidebar
            .scroll_mouse(mouse, &self.discovery.followed_subjects())
        {
            return true;
        }

        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        let mut layout = self.workspace_layout(screen);
        if let Some(command) = view::status_command(&mut layout, self, point) {
            self.handle_status_command(command, &layout, point, screen);
            return true;
        }

        self.handle_workspace_mouse(mouse, &layout)
    }

    fn handle_library_field_mouse(
        &mut self,
        mouse: MouseEvent,
        screen: Rect,
        layout: &view::WorkspaceLayout,
    ) -> bool {
        if self.screen.get() != screen {
            return false;
        }
        if self.dashboard.scroll_mouse(mouse) {
            return true;
        }

        let point = Position::new(mouse.column, mouse.row);
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self.dashboard.searching()
            && layout.tree.contains(point)
        {
            // Keep the search field focused behind the Browse picker.
            self.handle_sidebar_click(point);
            return true;
        }
        if !layout.paper.contains(point) {
            return false;
        }

        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }
        let action = self.dashboard.click(point);
        self.apply_library_action(action);
        true
    }

    fn handle_list_mouse(
        &mut self,
        mouse: MouseEvent,
        screen: Rect,
        layout: &view::WorkspaceLayout,
    ) -> bool {
        if self.screen.get() != screen {
            self.cancel_list_drags();
            return false;
        }

        let wheel = is_wheel(mouse);
        if !layout.chat.is_empty() && self.showing_citations() && self.citations.scroll(mouse) {
            if !wheel {
                self.focus_pane(Focus::Assistant);
            }
            return true;
        }
        if !layout.tree.is_empty()
            && self
                .sidebar
                .scroll_mouse(mouse, &self.discovery.followed_subjects())
        {
            if !wheel {
                self.focus_pane(Focus::Navigation);
            }
            return true;
        }
        if self.inbox_screen()
            && self.handle_inbox_mouse(
                mouse,
                view::inbox_content(layout.content_pane(layout.paper)),
            )
        {
            return true;
        }
        if self.on_reading_queue() && !layout.paper.is_empty() && self.dashboard.queue.scroll(mouse)
        {
            if !wheel {
                self.focus_pane(Focus::Content);
            }
            return true;
        }
        if self.browse.is_none()
            && self.destination == Destination::Saved
            && self.reader.is_none()
            && !layout.paper.is_empty()
            && self.dashboard.scroll_mouse(mouse)
        {
            if !wheel {
                self.focus_pane(Focus::Content);
            }
            return true;
        }
        if !layout.chat.is_empty() && self.paper_side_mode() == paper_side::PaperSideMode::Chat {
            if self.assistant.handle_chat_scroll(mouse) {
                return true;
            }
            if self.focus.get() == Focus::Assistant {
                if self.assistant.select_clicked_command(mouse) {
                    self.handle_assistant_key(KeyCode::Enter.into());
                    return true;
                }
                return self.assistant.handle_command_mouse(mouse);
            }
        }

        false
    }

    fn open_passage_picker(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        if mouse.kind != MouseEventKind::Down(MouseButton::Right)
            || !mouse.modifiers.is_empty()
            || !self.over_reader(mouse, screen)
            || self.editing_pdf_search()
            || self.prefix.armed
            || self.active_document().is_none()
        {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        let chat_available = self.can_quote_passage();
        if !self.graphics.get_mut().open_picker(point, chat_available) {
            return false;
        }

        self.graphics.get_mut().palette = None;

        // A click in Chat or Notes can leave the PDF highlight visible.
        self.focus_pane(Focus::Content);
        true
    }

    fn can_quote_passage(&self) -> bool {
        !self.assistant.is_pending()
            && self
                .active_document()
                .is_some_and(|(paper, _, _)| self.assistant.citation_paper() == Some(&paper.id))
    }

    fn handle_passage_picker_key(&mut self, key: KeyEvent) -> bool {
        if !self.graphics.get_mut().picker_open() {
            return false;
        }

        if key.modifiers.is_empty() && self.accepts_pdf_selection_keys() {
            match key.code {
                KeyCode::Up | KeyCode::Down => {
                    self.graphics
                        .get_mut()
                        .move_picker(key.code == KeyCode::Down);
                    return true;
                }
                KeyCode::Enter => {
                    if let Some(action) = self.graphics.get_mut().focused_passage_action() {
                        self.apply_passage_action(action);
                    }
                    self.graphics.get_mut().dismiss_picker();
                    return true;
                }
                _ => {}
            }
        }

        self.graphics.get_mut().dismiss_picker();
        key.code == KeyCode::Esc
    }

    fn activate_passage_action(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left)
            || screen != self.screen.get()
            || !self.accepts_pdf_selection_keys()
        {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        let Some(action) = self.graphics.get_mut().passage_action_at(point) else {
            return false;
        };

        self.apply_passage_action(action);
        true
    }

    fn apply_passage_action(&mut self, action: PassageAction) {
        match action {
            PassageAction::RemoveHighlight => self.graphics.get_mut().remove_clicked_highlight(),
            PassageAction::Highlight => {
                let graphics = self.graphics.get_mut();
                graphics.change_highlight(Some(graphics.ink));
            }
            PassageAction::Underline => self.graphics.get_mut().underline_selection(),
            PassageAction::Copy => self.graphics.get_mut().copy_selection(),
            PassageAction::AddToNotes(passage) => self.add_passage_to_notes(&passage),
            PassageAction::QuoteWithSource {
                first,
                last,
                passage,
            } => {
                let Some((paper, document, position)) = self.active_document() else {
                    return;
                };
                if !self.graphics.borrow().can_quote_from(document, position)
                    || last > document.page_count()
                {
                    return;
                }

                let Some(quote) = SourceLink::quote(paper, first, last, &passage) else {
                    return;
                };

                let id = paper.id.clone();
                self.select_paper_side(paper_side::PaperSideMode::Notes);
                if self
                    .notes
                    .append_quote(&id, &quote, self.editor_input_mode())
                {
                    self.graphics.get_mut().clear_selection();
                }
            }
            PassageAction::Ask { source, passage } => {
                if self.can_quote_passage() {
                    self.graphics.get_mut().clear_selection();
                    self.select_paper_side(paper_side::PaperSideMode::Chat);
                    self.assistant.append_pdf_quote(&source, &passage);
                }
            }
        }
    }

    pub(super) fn finish_requested_note(&mut self) {
        if let Some(passage) = self.graphics.get_mut().take_requested_note()
            && self.accepts_pdf_selection_keys()
        {
            self.add_passage_to_notes(&passage);
        }
    }

    fn add_passage_to_notes(&mut self, passage: &str) {
        self.select_paper_side(paper_side::PaperSideMode::Notes);
        if let Some(reader) = &self.reader
            && self
                .notes
                .append_passage(&reader.paper.id, passage, self.editor_input_mode())
        {
            self.graphics.get_mut().clear_selection();
        }
    }

    fn handle_pdf_drag(&mut self, mouse: MouseEvent) -> bool {
        let graphics = self.graphics.get_mut();
        let point = Position::new(mouse.column, mouse.row);

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => false,
            MouseEventKind::Drag(MouseButton::Left) => graphics.drag_to(point),
            MouseEventKind::Up(MouseButton::Left) => {
                if mouse.modifiers.is_empty()
                    && let Some(reader) = &mut self.reader
                    && graphics.presented_request(reader.position)
                    && !graphics.can_retry()
                    && let Some(target) = graphics.clicked_link(point)
                {
                    graphics.end_drag();
                    reader.follow_link(target, graphics);
                    return true;
                }

                graphics.release_drag(point, self.editor_settings.auto_copy)
            }
            _ => {
                graphics.end_drag();
                false
            }
        }
    }

    fn accepts_pdf_selection_keys(&self) -> bool {
        self.focus.get() == Focus::Content
            && self.browse.is_none()
            && !self.overlay_open()
            && !self.editing_pdf_search()
            && !self.prefix.armed
            && self.active_document().is_some()
    }

    pub fn dragging_pdf_text(&self) -> bool {
        self.graphics.borrow().dragging_text()
    }

    pub fn pdf_selection_active(&self) -> bool {
        self.graphics
            .borrow()
            .selection_status()
            .is_some_and(|(_, can_copy)| can_copy)
            && self.accepts_pdf_selection_keys()
    }

    fn choose_palette_action(&mut self, action: PaletteAction) {
        let graphics = self.graphics.get_mut();
        graphics.palette = None;

        let PaletteAction::Color(ink) = action else {
            let count = graphics.highlight_count();
            if graphics.can_clear_highlights()
                && let Some((paper, _, _)) = self.active_document()
            {
                self.confirmation = Some(Confirmation::clear_highlights(paper.id.clone(), count));
            }
            return;
        };

        self.choose_highlight_color(ink);
    }

    fn choose_highlight_color(&mut self, ink: Ink) {
        let graphics = self.graphics.get_mut();
        graphics.palette = None;
        graphics.ink = ink;
        if graphics
            .selection_status()
            .is_some_and(|(_, active)| active)
        {
            graphics.change_highlight(Some(ink));
        }
    }

    fn highlight_key(&mut self, key: KeyCode) -> bool {
        let graphics = self.graphics.get_mut();
        if let Some(focused) = graphics.palette.take() {
            match key {
                KeyCode::Up | KeyCode::Left | KeyCode::BackTab => {
                    graphics.move_palette(focused, false);
                }
                KeyCode::Down | KeyCode::Right | KeyCode::Tab => {
                    graphics.move_palette(focused, true);
                }
                KeyCode::Enter => self.choose_palette_action(focused),
                KeyCode::Esc | KeyCode::Char('c') => {}
                KeyCode::Char(digit) => {
                    let Some((_, ink)) = Ink::choices().find(|&(key, _)| key == digit) else {
                        return false;
                    };
                    self.choose_highlight_color(ink);
                }
                _ => return false,
            }
            return true;
        }

        let selected = graphics
            .selection_status()
            .is_some_and(|(_, active)| active);
        match key {
            KeyCode::Char('c') => {
                graphics.palette_anchor = self
                    .reader
                    .as_ref()
                    .and_then(|reader| reader.palette_anchor());
                graphics.palette = Some(PaletteAction::Color(graphics.ink));
            }
            KeyCode::Char('h') if selected || graphics.has_unsaved_highlights() => {
                graphics.change_highlight(Some(graphics.ink));
            }
            KeyCode::Char('U') if selected || graphics.has_unsaved_highlights() => {
                graphics.underline_selection();
            }
            KeyCode::Char('u') if selected => graphics.change_highlight(None),
            _ => return false,
        }

        if let Some(reader) = &mut self.reader {
            reader.toolbar_focus.set(None);
        }
        true
    }

    pub(super) fn focused_note_body(&mut self) -> Option<super::notes::Body<'_>> {
        if self.notes_focused() {
            self.all_notes.body()
        } else if self.notebook_screen() && self.focus.get() == Focus::Content {
            self.notebook.body()
        } else if self.notes.visible && self.paper_side_has_focus() {
            self.notes.body()
        } else {
            None
        }
    }

    fn handle_note_drag(&mut self, mouse: MouseEvent) -> bool {
        let released = mouse.kind == MouseEventKind::Up(MouseButton::Left);
        if !released && mouse.kind != MouseEventKind::Drag(MouseButton::Left) {
            return false;
        }

        let mode = self.editor_input_mode();
        let auto_copy = released && self.editor_settings.auto_copy;
        let Some(mut body) = self.focused_note_body() else {
            return false;
        };
        if !body.mouse(mouse, mode) {
            return false;
        }

        // Keep Visual active so an explicit yank still updates the Vim register.
        if auto_copy && let Some(text) = body.selected_text().filter(|text| !text.is_empty()) {
            self.graphics.get_mut().copy_note_text(text);
        }
        true
    }

    fn handle_note_selection(&mut self, key: KeyEvent) -> bool {
        if self.prefix.armed || self.overlay_open() || self.compact_tree_visible(self.screen.get())
        {
            return false;
        }
        let mode = self.editor_input_mode();
        let Some(text) = self
            .focused_note_body()
            .and_then(|mut body| body.copy_key(key, mode))
        else {
            return false;
        };

        if !text.is_empty() {
            self.graphics.get_mut().copy_note_text(text);
        }
        true
    }

    fn handle_selection_shortcut(&mut self, key: KeyEvent) -> bool {
        let sections_focused = self
            .reader
            .as_ref()
            .is_some_and(|reader| reader.pages.borrow().sections_focused());

        // Modified copy shortcuts must still reach the selection before
        // Ctrl+C can be interpreted as Quit.
        let copy_key = !key.modifiers.is_empty()
            && matches!(key.code, KeyCode::Char('c' | 'C') | KeyCode::Insert);
        if !sections_focused || copy_key {
            return self.handle_selection_key(key);
        }

        // The palette sits above Sections. A key that dismisses it belongs
        // to the drawer, even if text is still selected in the PDF.
        let palette_open = self.graphics.get_mut().palette.is_some();
        (palette_open || key.code == KeyCode::Char('c'))
            && self.accepts_pdf_selection_keys()
            && self.handle_highlight_shortcut(key)
    }

    fn handle_highlight_shortcut(&mut self, key: KeyEvent) -> bool {
        let highlight_key = match (key.code, key.modifiers) {
            (code, KeyModifiers::NONE) => Some(code),
            (KeyCode::Char('U'), KeyModifiers::SHIFT) => Some(key.code),
            (KeyCode::Tab | KeyCode::BackTab, KeyModifiers::SHIFT) => Some(KeyCode::BackTab),
            _ => None,
        };
        highlight_key.is_some_and(|code| self.highlight_key(code))
    }

    fn handle_selection_key(&mut self, key: KeyEvent) -> bool {
        if !self.accepts_pdf_selection_keys() {
            return false;
        }

        if self.handle_highlight_shortcut(key) {
            return true;
        }

        let graphics = self.graphics.get_mut();
        if key.modifiers == KeyModifiers::SHIFT
            && matches!(
                key.code,
                KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
            )
            && let Some(reader) = &self.reader
        {
            graphics.extend_selection(key.code, reader.position);
            return true;
        }

        let Some((_, can_copy)) = graphics.selection_status() else {
            return false;
        };
        if key.code == KeyCode::Esc && key.modifiers.is_empty() {
            graphics.clear_selection();
            return true;
        }

        if can_copy
            && matches!(key.code, KeyCode::Char('T') | KeyCode::Menu)
            && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        {
            let chat_available = self.can_quote_passage();
            return self.graphics.get_mut().open_selection_menu(chat_available);
        }

        if key.code == KeyCode::Char('t') && key.modifiers.is_empty() && can_copy {
            graphics.request_note();
            self.finish_requested_note();
            return true;
        }

        // A remote terminal can use a different platform's copy shortcut.
        let enter = key.code == KeyCode::Enter
            && key.modifiers.is_empty()
            && self.reader.as_ref().is_some_and(|reader| {
                !reader.pages.borrow().focused && reader.toolbar_focus.get().is_none()
            });
        let copy = super::notes::copy_key(key) || enter;

        if copy && can_copy {
            graphics.copy_selection();
            return true;
        }

        if key.code == KeyCode::Char('/') && key.modifiers.is_empty() {
            // Keep the original range for retry if writing fails during Find.
            if graphics.highlight_pending() {
                graphics.stop_following_selection();
            } else {
                graphics.clear_selection();
            }
        }
        false
    }

    fn handle_browse_mouse(
        &mut self,
        mouse: MouseEvent,
        screen: Rect,
        layout: &view::WorkspaceLayout,
    ) -> bool {
        if self.screen.get() != screen {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        if layout.tree.contains(point) {
            return self.handle_workspace_mouse(mouse, layout);
        }
        let clicked_pane =
            layout.paper.contains(point) && mouse.kind == MouseEventKind::Down(MouseButton::Left);
        let focus_changed = clicked_pane && self.focus.get() != Focus::Content;
        if clicked_pane {
            self.focus_pane(Focus::Content);
            if view::browse_has_frame(layout.paper)
                && !view::pane_content(layout.paper).contains(point)
            {
                return true;
            }
        }

        self.handle_discovery_mouse(mouse, screen) || focus_changed
    }

    fn handle_discovery_mouse(&mut self, mouse: MouseEvent, screen: Rect) -> bool {
        let (redraw, action) = self.discovery.handle_mouse(mouse, screen);
        self.apply_discovery_action(action);
        redraw
    }

    fn handle_workspace_mouse(
        &mut self,
        mouse: MouseEvent,
        layout: &view::WorkspaceLayout,
    ) -> bool {
        let point = Position::new(mouse.column, mouse.row);
        let pane = layout
            .panes()
            .into_iter()
            .find(|(_, area)| area.contains(point));

        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((focus, area)) = pane
        {
            if focus == Focus::Assistant
                && self.notes.visible
                && self.notes.page_link_at(point).is_none()
            {
                let mode = self.editor_input_mode();
                if let Some(mut body) = self.notes.body() {
                    body.mouse(mouse, mode);
                }
            }
            self.handle_pane_click(focus, layout.content_pane(area), point, mouse.modifiers);
            return true;
        }
        if let Some((focus, _)) = pane {
            return self.scroll_pane(focus, mouse);
        }
        false
    }

    fn handle_status_command(
        &mut self,
        command: view::StatusCommand,
        layout: &view::WorkspaceLayout,
        point: Position,
        screen: Rect,
    ) {
        if self.browse.is_none() && self.reader.is_some() {
            if layout.paper.contains(point) {
                self.focus_pane(Focus::Content);

                if matches!(command, view::StatusCommand::Key(KeyCode::Char('h'))) {
                    self.highlight_key(KeyCode::Char('h'));
                    return;
                }

                if matches!(command, view::StatusCommand::Key(KeyCode::Esc)) {
                    if self.graphics.get_mut().clear_link_focus()
                        || self.handle_selection_key(KeyCode::Esc.into())
                    {
                        return;
                    }

                    if let Some(reader) = &mut self.reader
                        && reader.search_key(KeyCode::Esc.into(), self.graphics.get_mut())
                    {
                        return;
                    }
                }
            } else if layout.chat.contains(point) {
                self.focus_pane(Focus::Assistant);
            }
        }

        match command {
            view::StatusCommand::Key(KeyCode::Char(super::cite::KEY))
                if self.reader.is_none() || self.browse.is_some() =>
            {
                self.focus_pane(Focus::Content);
                self.cite_selected();
            }
            view::StatusCommand::FocusToolbar => {
                if let Some(reader) = &mut self.reader {
                    reader.toolbar_input(KeyCode::Enter.into());
                }
            }
            view::StatusCommand::SubmitFind => {
                if self.editing_pdf_search() {
                    self.activate_reader_control(KeyCode::Enter);
                }
            }
            view::StatusCommand::SubmitChat => {
                self.finish_chat_press();
                self.assistant.clear_chat_selection();
                self.assistant.clear_citation_focus();
                self.handle_assistant_key(KeyCode::Enter.into());
            }
            view::StatusCommand::OpenQueue => {
                self.open_selected_queue_entry();
            }
            view::StatusCommand::RetryNoteMembership => self.retry_browse_note_membership(),
            view::StatusCommand::Prefix(command) => self.handle_prefix_action(command, screen),
            view::StatusCommand::Actions => {
                if self.on_reading_queue() {
                    self.focus_pane(Focus::Content);
                }
                self.open_actions();
            }
            view::StatusCommand::EditorControl(key) => {
                self.side_command(key);
            }
            view::StatusCommand::FocusPdf => self.focus_pane(Focus::Content),
            view::StatusCommand::OpenNotebook => self.open_appended_notebook(),
            view::StatusCommand::Key(key) if self.browse.is_some() => {
                self.focus_pane(Focus::Content);
                self.handle_browse_key(KeyEvent::from(key));
            }
            view::StatusCommand::Key(key) if self.on_reading_queue() => {
                self.focus_pane(Focus::Content);
                let _ = self.handle_key(key.into());
            }
            view::StatusCommand::Key(key) if self.activity_screen() => {
                self.focus_pane(Focus::Content);
                self.activity_key(key);
            }
            view::StatusCommand::Key(key) if self.notes_screen() => {
                self.focus_pane(Focus::Content);
                self.notes_key(KeyEvent::from(key));
            }
            view::StatusCommand::Key(KeyCode::Char(NOTE_KEY))
                if self.paper_row_note().is_some() =>
            {
                self.focus_pane(Focus::Content);
                self.handle_pane_key(KeyCode::Char(NOTE_KEY).into());
            }
            view::StatusCommand::Key(key) if self.project_screen() => {
                self.focus_pane(Focus::Content);
                self.handle_project_key(KeyEvent::from(key));
            }
            view::StatusCommand::Key(key) => self.handle_pane_key(KeyEvent::from(key)),
        }
    }

    fn handle_paper_information(&mut self, event: Event) {
        let Some(dialog) = &mut self.paper_information else {
            return;
        };
        dialog.auto_copy = self.editor_settings.auto_copy;
        dialog.selection.prefix_key = self.editor_settings.prefix_key;
        let prefix = matches!(&event, Event::Key(key) if dialog.selection.prefix_key.matches(*key));
        if !prefix && super::cite::requested(&event, dialog.cite.get()) {
            dialog.cancel_drag();
            let paper = dialog.paper.clone();
            self.open_citation(&paper);
        } else if dialog.handle(event, self.graphics.get_mut()) {
            self.paper_information = None;
        }
    }

    fn activate_reader_control(&mut self, key: KeyCode) {
        self.graphics.get_mut().end_drag();

        if key == KeyCode::Char('o') {
            if let Some(reader) = &mut self.reader {
                reader.open_in_viewer();
            }
            return;
        }

        // The square opens the same menu as the arrow when there is nothing to mark.
        if key == KeyCode::Char('h') && !self.pdf_selection_active() {
            self.highlight_key(KeyCode::Char('c'));
            return;
        }
        if self.highlight_key(key) {
            return;
        }

        match key {
            KeyCode::Char('i') => {
                self.paper_information = self.reader.as_ref().map(|reader| {
                    if reader.failed() {
                        return super::paper_information::Dialog::with_availability(
                            &reader.paper,
                            "PDF unavailable",
                        );
                    }

                    let preview =
                        super::library::PaperPreview::new(&reader.paper, self.dashboard.saved());
                    super::paper_information::Dialog::new(preview)
                });
            }
            KeyCode::Char('p') => self.toggle_pages(),
            KeyCode::Char('t') => self.toggle_sections(),
            KeyCode::Char('?') => self.open_shortcut_help(),
            KeyCode::Char('N' | 'n') => {
                if let Some(reader) = &mut self.reader {
                    reader.search_key(key.into(), self.graphics.get_mut());
                }
            }
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('/') => {
                if self.handle_selection_key(key.into()) {
                    return;
                }

                let reader = self.reader.as_mut().expect("reader control");
                reader.toolbar_focus.set(None);
                if !reader.search_key(key.into(), self.graphics.get_mut()) && key == KeyCode::Esc {
                    self.return_from_paper();
                }
            }
            _ => self.handle_content_key(key),
        }
    }

    fn handle_pane_click(
        &mut self,
        focus: Focus,
        area: Rect,
        point: Position,
        modifiers: KeyModifiers,
    ) {
        if focus == Focus::Assistant
            && self.paper_side_mode() == paper_side::PaperSideMode::Chat
            && self.assistant.click_back_to_bottom(point)
        {
            return;
        }

        self.focus_pane(focus);

        match focus {
            Focus::Navigation => self.handle_sidebar_click(point),
            Focus::Content if self.inbox_screen() => {}
            Focus::Content => {
                let Some(reader) = &mut self.reader else {
                    if self.on_reading_queue() {
                        match self.dashboard.queue.filter_control(point) {
                            Some(FilterControl::Search) => {
                                self.handle_content_key(KeyCode::Char('/'))
                            }
                            Some(FilterControl::Clear) => self.clear_queue_search(),
                            None if self.dashboard.queue.click(point) => {
                                self.open_selected_paper_notes()
                            }
                            None => {}
                        }
                    } else {
                        let action = self.dashboard.click(point);
                        self.apply_library_action(action);
                    }
                    return;
                };

                reader.leave_pages();
                reader.toolbar_focus.set(None);
                match reader.toolbar_key(point) {
                    Some(key) => self.activate_reader_control(key),
                    None if reader.search_field.is_some() => {}
                    None => {
                        let graphics = self.graphics.get_mut();
                        let document = if modifiers.is_empty()
                            && graphics.presented_request(reader.position)
                        {
                            reader.document()
                        } else {
                            None
                        };

                        graphics.palette = None;
                        graphics.begin_drag(point, document);
                    }
                }
            }
            Focus::Assistant => {
                let heading = view::paper_side_heading(self, area);
                if let Some(mode) = paper_side::mode_at(heading, point) {
                    self.select_paper_side(mode);
                } else if self.showing_citations() {
                    self.click_reader_citation(point);
                } else if self.notes.visible {
                    if let Some(link) = self.notes.page_link_at(point) {
                        self.visit_note_source(link);
                    }
                } else if self.active_document().is_some() {
                    let inner = view::chat_pane_content(self, area);
                    if self.assistant.remove_pdf_quote(inner, point) {
                        return;
                    }

                    self.assistant.press_citation(point);
                    self.assistant.press_chat_text(point);

                    // Moving the caret can remove an empty wrap row and shift the
                    // anchor. Wait for a click release when text can be dragged.
                    if self.assistant.pressed_chat_text().is_none() {
                        self.assistant.place_draft_caret(inner, point);
                    }
                }
            }
        }
    }

    fn handle_sidebar_click(&mut self, point: Position) {
        let following = self.discovery.followed_subjects();
        if let Some(action) = self.sidebar.click(point, &following) {
            self.apply_sidebar_action(action);
        }
    }

    fn scroll_pane(&mut self, focus: Focus, mouse: MouseEvent) -> bool {
        let down = match mouse.kind {
            MouseEventKind::ScrollUp => false,
            MouseEventKind::ScrollDown => true,
            _ => return false,
        };
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        match focus {
            Focus::Navigation => return false,
            Focus::Content if self.reader.is_some() => {
                if mouse.modifiers.contains(KeyModifiers::CONTROL)
                    && let Some(reader) = &mut self.reader
                {
                    let point = Position::new(mouse.column, mouse.row);
                    return reader.zoom_at(self.graphics.get_mut(), point, !down);
                }

                self.handle_content_key(code);
            }
            Focus::Content => return false,
            Focus::Assistant if self.showing_citations() => return false,
            Focus::Assistant if self.notes.visible => {
                return self.notes.scroll(mouse, self.editor_input_mode());
            }
            Focus::Assistant => {
                if self.active_document().is_some() {
                    self.assistant.scroll_chat(down);
                }
            }
        }
        true
    }

    fn is_quit_shortcut(&self, key: KeyEvent) -> bool {
        if self.editor_settings.prefix_key.matches(key) {
            return false;
        }

        if (key.code, key.modifiers) == (KeyCode::Char('q'), KeyModifiers::CONTROL) {
            return true;
        }
        if key.code == KeyCode::Char('q') && self.editing_pdf_search() {
            return false;
        }

        if self.overlay_open()
            || self.browse.is_some()
            || self.library_field_has_focus()
            || self.queue_search_focused()
            || self.focus.get() == Focus::Assistant
            || (self.notes_focused() && self.all_notes.typing())
            || (self.notebook_screen() && self.notebook.is_editing())
        {
            return false;
        }
        matches!(
            (key.code, key.modifiers),
            (KeyCode::Char('q'), KeyModifiers::NONE) | (KeyCode::Char('c'), KeyModifiers::CONTROL)
        ) && !self.prefix.armed
    }

    pub(super) fn request_quit(&mut self) -> ControlFlow<()> {
        if self.confirmation.is_some() {
            return ControlFlow::Continue(());
        }

        let capture = self.notebook.capture.as_ref();
        if capture.is_some_and(|capture| capture.append_pending()) {
            return ControlFlow::Continue(());
        }

        let has_edited_excerpt = capture.is_some_and(|capture| capture.has_edited_excerpt());
        let has_unsaved_chat = self
            .assistant
            .has_unsaved_conversations(|id| self.dashboard.persisted_chat_turns(id));

        let Some(dialog) = Confirmation::quit(has_unsaved_chat, has_edited_excerpt) else {
            self.quit_confirmed = self.flush_notes_for_exit();
            return if self.quit_confirmed {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            };
        };

        self.prefix.cancel();
        self.graphics.get_mut().set_occluded(true);
        self.confirmation = Some(dialog);
        ControlFlow::Continue(())
    }

    fn handle_confirmation(&mut self, event: Event, screen: Rect) {
        let dialog = self
            .confirmation
            .as_mut()
            .expect("confirmation owns this event");
        match dialog.handle(event, screen) {
            Some(DialogAction::Cancel) => self.confirmation = None,
            Some(DialogAction::Submit) => {
                let confirmed = self.confirmation.take().expect("confirmation is open");
                match confirmed.into_action() {
                    ConfirmedAction::RemoveHighlight(paper, highlight) => {
                        if self
                            .active_document()
                            .is_some_and(|(active, _, _)| active.id == paper)
                            && !self.graphics.get_mut().highlight_pending()
                        {
                            self.graphics.get_mut().remove_highlight(highlight);
                        }
                    }
                    ConfirmedAction::ClearHighlights(id, count) => {
                        let same_paper = self
                            .active_document()
                            .is_some_and(|(paper, _, _)| paper.id == id);
                        let graphics = self.graphics.get_mut();
                        if same_paper
                            && graphics.highlight_count() == count
                            && graphics.can_clear_highlights()
                        {
                            graphics.clear_highlights();
                        }
                    }
                    ConfirmedAction::Quit => {
                        self.quit_confirmed = self.flush_notes_for_exit();
                    }
                    ConfirmedAction::Remove(id, expected) => {
                        // A pending note autosave would otherwise add the paper back.
                        if self.reader.is_none() || self.flush_notes_before_leaving() {
                            self.dashboard.remove(id, expected);
                        }
                    }
                }
            }
            None => {}
        }
    }

    /// Mouse and keyboard can both confirm a request to leave the event loop.
    pub fn quit_confirmed(&self) -> bool {
        self.quit_confirmed
    }
}

pub(super) fn is_list_navigation(key: KeyCode) -> bool {
    matches!(
        key,
        KeyCode::Up
            | KeyCode::Down
            | KeyCode::Char('j' | 'k')
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End
    )
}

pub(super) fn move_list_selection(
    key: KeyCode,
    selected: usize,
    count: usize,
    page: usize,
) -> usize {
    let last = count.saturating_sub(1);
    let page = page.max(1);
    match key {
        KeyCode::Up | KeyCode::Char('k') => selected.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => selected.saturating_add(1).min(last),
        KeyCode::PageUp => selected.saturating_sub(page),
        KeyCode::PageDown => selected.saturating_add(page).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => selected,
    }
}
