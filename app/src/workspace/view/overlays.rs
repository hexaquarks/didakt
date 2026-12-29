use ratatui::{Frame, style::Modifier};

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
    About(&'a crate::workspace::about::Dialog),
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
            self.about.as_ref().map(Overlay::About),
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
                dialog.draw(frame, workspace.graphics.borrow().paper_feedback());
            }
            Overlay::Providers(dialog) => dialog.draw(frame),
            Overlay::Choice(dialog) => dialog.draw(frame),
            Overlay::Inbox => workspace.draw_inbox_overlay(frame),
            Overlay::NotebookCapture(capture) => capture.draw(frame),
            Overlay::Settings(dialog) => dialog.draw(frame, workspace.inbox.quota),
            Overlay::About(dialog) => dialog.draw(frame, &workspace.about_logo),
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
    // The top dialog clears its own cells. Resolve and dim everything left
    // underneath it once, after the frame's palette has been selected.
    for cell in &mut frame.buffer_mut().content {
        cell.modifier.insert(Modifier::DIM);
    }
}
