use crossterm::style::Colored;
use ratatui::{
    Frame,
    style::{Color, Modifier},
};

use crate::page_graphics::KITTY_PLACEHOLDER;
use crate::theme::BACKDROP_CHANNEL_DIVISOR;
use crate::workspace::{
    Workspace, actions::Menu, confirmation::Confirmation, notebook_capture::Capture,
    settings::SettingsDialog, shortcut_help::ShortcutHelp,
};

enum Overlay<'a> {
    Source(&'a crate::workspace::source_picker::Dialog),
    Zotero(&'a crate::workspace::zotero::Dialog),
    Export(&'a crate::workspace::projects::ExportDialog),
    Provider,
    Inbox,
    PaperInformation(&'a super::super::paper_information::Dialog),
    Providers(&'a super::super::provider_picker::Picker),
    Choice(&'a super::super::choice_picker::Picker),
    NotebookCapture(&'a Capture),
    Settings(&'a SettingsDialog),
    Shortcuts(&'a ShortcutHelp),
    Actions(&'a Menu),
    Project,
    Cite(&'a super::super::cite::Dialog),
    Confirmation(&'a Confirmation),
}

impl Workspace {
    pub(in crate::workspace) fn overlay_open(&self) -> bool {
        self.open_overlays().next().is_some()
    }

    fn open_overlays(&self) -> impl Iterator<Item = Overlay<'_>> {
        [
            self.assistant
                .provider_dialog_open()
                .then_some(Overlay::Provider),
            self.notebook.capture.as_ref().map(Overlay::NotebookCapture),
            self.inbox_overlay_open().then_some(Overlay::Inbox),
            self.paper_information
                .as_ref()
                .map(Overlay::PaperInformation),
            self.provider_picker.as_ref().map(Overlay::Providers),
            self.choice_picker.as_ref().map(Overlay::Choice),
            self.settings.as_ref().map(Overlay::Settings),
            self.shortcuts.as_ref().map(Overlay::Shortcuts),
            self.actions.as_ref().map(Overlay::Actions),
            self.project_ui.has_dialog().then_some(Overlay::Project),
            self.confirmation.as_ref().map(Overlay::Confirmation),
            self.cite.as_ref().map(Overlay::Cite),
            self.source_dialog.as_deref().map(Overlay::Source),
            self.zotero.as_deref().map(Overlay::Zotero),
            self.export_dialog.as_deref().map(Overlay::Export),
        ]
        .into_iter()
        .flatten()
    }
}

pub(super) fn draw(frame: &mut Frame, workspace: &Workspace, layout: &super::WorkspaceLayout) {
    let mut overlays = workspace.open_overlays().peekable();

    while let Some(overlay) = overlays.next() {
        if overlays.peek().is_none() {
            // Fade the workspace and any visible parent dialog together.
            dim_backdrop(frame);
        }

        match overlay {
            Overlay::Zotero(dialog) => dialog.draw(frame),
            Overlay::Export(dialog) => dialog.draw(frame),
            Overlay::Source(dialog) => workspace.draw_source_dialog(frame, dialog),
            Overlay::Provider => {
                let pane = layout.content_pane(layout.chat);
                let chat = super::chat_pane_content(workspace, pane);
                workspace.assistant.draw_provider_dialog(frame, chat);
            }
            Overlay::Cite(dialog) => dialog.draw(frame),
            Overlay::PaperInformation(dialog) => {
                dialog.draw(frame, workspace.graphics.borrow().doi_feedback());
            }
            Overlay::Providers(dialog) => dialog.draw(frame),
            Overlay::Choice(dialog) => dialog.draw(frame),
            Overlay::Inbox => workspace.draw_inbox_overlay(frame),
            Overlay::NotebookCapture(capture) => capture.draw(frame),
            Overlay::Settings(dialog) => dialog.draw(frame, workspace.inbox.quota),
            Overlay::Shortcuts(help) => help.draw(frame),
            Overlay::Actions(menu) => menu.draw(frame),
            Overlay::Project => workspace
                .project_ui
                .draw_dialog(frame, workspace.dashboard.saved()),
            Overlay::Confirmation(dialog) => dialog.draw(frame),
        }
    }
}

fn dim_backdrop(frame: &mut Frame) {
    let monochrome = Colored::ansi_color_disabled_memoized();
    for cell in &mut frame.buffer_mut().content {
        if monochrome {
            cell.modifier.insert(Modifier::DIM);
        }

        // Kitty uses the foreground as the image ID. The image pixels are already dimmed.
        if !cell.symbol().starts_with(KITTY_PLACEHOLDER) {
            cell.fg = dim_color(cell.fg);
        }
        cell.bg = dim_color(cell.bg);
    }
}

fn dim_color(color: Color) -> Color {
    match color {
        Color::Rgb(red, green, blue) => Color::Rgb(
            red / BACKDROP_CHANNEL_DIVISOR,
            green / BACKDROP_CHANNEL_DIVISOR,
            blue / BACKDROP_CHANNEL_DIVISOR,
        ),
        // Transparent cells still inherit the terminal's color.
        color => color,
    }
}
