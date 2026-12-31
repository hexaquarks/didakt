mod about;
mod actions;
mod activity;
mod all_notes;
mod choice_picker;
mod cite;
mod confirmation;
mod discovery;
mod empty;
pub mod inbox;
mod input;
mod keybindings;
mod library;
mod library_worker;
mod list;
mod navigation;
mod notebook;
mod notebook_capture;
mod notebook_routes;
mod notebook_sources;
mod notebook_store;
mod notes;
mod pane_navigation;
mod paper_information;
mod paper_side;
mod paper_tabs;
mod pdf_loading;
mod pdf_loads;
mod pdf_viewer;
mod projects;
mod provider_catalog;
mod provider_picker;
mod queue;
mod queue_worker;
mod reader;
mod reader_citations;
mod reading_progress;
pub mod research;
mod settings;
mod shortcut_help;
mod sidebar;
mod slide;
mod source_picker;
mod terminal_icons;
mod text;
mod view;
mod vim_keys;
mod workspace_state;
mod zotero;

#[cfg(test)]
pub(crate) mod dialog_tests;
#[cfg(test)]
mod graphics_tests;

use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent};
use directories::ProjectDirs;
use ratatui::{Frame, layout::Rect};

use crate::assistant::{Assistant, AssistantTransport, ChatPaper, Findings, ReplyUpdate};
use crate::discovery::{Completion, Request};
use crate::library::ReadingPosition;
use crate::page_graphics::PageGraphics;
use crate::paper::{Paper, PaperId};
use crate::pdf::{PdfCache, PdfDocument};
use confirmation::Confirmation;
use keybindings::Prefix;
use navigation::{BrowseVisit, ReaderOrigin};
use notes::Notes;
use pane_navigation::PaneDrag;
use pdf_loads::{LoadMode, PdfLoads};
pub use settings::EditorInputMode;
use settings::{EditorSettings, SettingsDialog};
use shortcut_help::ShortcutHelp;
use sidebar::{Destination, Sidebar};
use workspace_state::PaneSizes;

pub struct Workspace {
    sidebar: Sidebar,
    about_logo: sidebar::brand::Brand,
    wide_tree_visible: bool,
    screen: Cell<Rect>,
    reader_pane: Cell<Rect>,
    hover: RefCell<crate::theme::Hover>,
    pane_sizes: PaneSizes,
    pane_drag: Option<PaneDrag>,
    zoom: Option<Focus>,
    prefix: Prefix,
    vim: vim_keys::VimKeys,
    cite: Option<cite::Dialog>,
    cite_write_pending: bool,
    source_dialog: Option<Box<source_picker::Dialog>>,
    zotero: Option<Box<zotero::Dialog>>,
    export_dialog: Option<Box<projects::ExportDialog>>,
    paper_information: Option<paper_information::Dialog>,
    provider_picker: Option<provider_picker::Picker>,
    choice_picker: Option<choice_picker::Picker>,
    settings: Option<SettingsDialog>,
    editor_settings: EditorSettings,
    editor_settings_path: Option<PathBuf>,
    about: Option<about::Dialog>,
    release_check: about::release::Check,
    shortcuts: Option<ShortcutHelp>,
    actions: Option<actions::Menu>,
    confirmation: Option<Confirmation>,
    quit_confirmed: bool,
    pending_quit: Option<PendingQuit>,
    destination: Destination,
    browse: Option<BrowseVisit>,
    reader_origin: Option<ReaderOrigin>,
    focus: Cell<Focus>,
    last_work_pane: Focus,
    dashboard: library::Dashboard,
    project_ui: projects::ProjectUi,
    project_papers: projects::ProjectPapers,
    discovery: discovery::Discovery,
    client: Option<Rc<crate::discovery::Client>>,
    inbox: inbox::session::Inbox,
    session: Option<paper_tabs::Session>,
    tabs: paper_tabs::Tabs,
    reader: Option<reader::Reader>,
    terminal_focused: bool,
    page_visit: Option<reading_progress::PageVisit>,
    pdf_loads: Option<PdfLoads>,
    graphics_warning_shown: Cell<bool>,
    pdf_loading: pdf_loading::PdfLoading,
    library_directory: Option<PathBuf>,
    graphics: RefCell<PageGraphics>,
    artwork: RefCell<empty::Artwork>,
    invitations: RefCell<empty::Invitations>,
    assistant: Assistant,
    all_notes: all_notes::AllNotes,
    notes: Notes,
    citations: reader_citations::Panel,
    citation_generation: u64,
    notebook: notebook::Notebook,
    citation: Option<notebook_routes::CitationPdf>,
    notebook_origin: Option<navigation::NotebookOrigin>,
    // Drop after all producers have finished their pending writes.
    activity: activity::Activity,
}

struct PendingQuit {
    wait_for_highlight: bool,
    notes: Vec<PaperId>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            sidebar: Sidebar::default(),
            about_logo: sidebar::brand::Brand::default(),
            wide_tree_visible: true,
            screen: Cell::default(),
            reader_pane: Cell::default(),
            hover: RefCell::default(),
            pane_sizes: PaneSizes::default(),
            pane_drag: None,
            zoom: None,
            prefix: Prefix::default(),
            vim: Default::default(),
            cite: None,
            cite_write_pending: false,
            source_dialog: None,
            zotero: None,
            export_dialog: None,
            paper_information: None,
            provider_picker: None,
            choice_picker: None,
            settings: None,
            editor_settings: EditorSettings::default(),
            editor_settings_path: None,
            about: None,
            release_check: Default::default(),
            shortcuts: None,
            actions: None,
            confirmation: None,
            quit_confirmed: false,
            pending_quit: None,
            destination: Destination::Saved,
            browse: None,
            reader_origin: None,
            focus: Cell::default(),
            last_work_pane: Focus::Content,
            dashboard: library::Dashboard::default(),
            project_ui: projects::ProjectUi::default(),
            project_papers: projects::ProjectPapers::default(),
            discovery: discovery::Discovery::default(),
            client: None,
            inbox: inbox::session::Inbox::default(),
            session: None,
            tabs: paper_tabs::Tabs::default(),
            reader: None,
            terminal_focused: true,
            page_visit: None,
            pdf_loads: None,
            graphics_warning_shown: Cell::default(),
            pdf_loading: pdf_loading::PdfLoading::default(),
            library_directory: None,
            graphics: RefCell::default(),
            artwork: RefCell::default(),
            invitations: RefCell::default(),
            assistant: Assistant::default(),
            all_notes: all_notes::AllNotes::default(),
            notes: Notes::default(),
            citations: reader_citations::Panel::default(),
            citation_generation: 0,
            notebook: notebook::Notebook::default(),
            citation: None,
            notebook_origin: None,
            activity: activity::Activity::default(),
        }
    }
}

impl Workspace {
    pub fn local() -> io::Result<Self> {
        let directories = ProjectDirs::from("", "", "didakt")
            .ok_or_else(|| io::Error::other("Could not locate Didakt's local data directories"))?;

        Self::with_profile(
            directories.data_local_dir().join("library"),
            directories.cache_dir().join("pdf"),
        )
    }

    pub fn with_profile(library_dir: PathBuf, cache_dir: PathBuf) -> io::Result<Self> {
        let assistant = Assistant::with_profile(library_dir.join("assistant/provider.json"));
        let mut all_notes = all_notes::AllNotes::with_profile(&library_dir, &cache_dir);
        let mut notes = Notes::with_profile(&library_dir, &cache_dir);
        let cache = PdfCache::new(cache_dir);
        let mut discovery = discovery::Discovery::with_profile(&library_dir);
        *discovery.preview.get_mut() = discovery::preview::Preview::with_cache(cache.clone());

        let sizes_path = PaneSizes::path(&library_dir);
        let pane_sizes = workspace_state::load(&sizes_path);
        let settings_path = EditorSettings::path(&library_dir);
        let editor_settings: EditorSettings = workspace_state::load(&settings_path);
        cache.repositories.configure(editor_settings.sources);
        cache.europe.set_enabled(
            editor_settings
                .sources
                .allows(crate::discovery::Provider::EuropePmc),
        );
        discovery.include_without_pdf = editor_settings.include_without_pdf;
        discovery.set_sources(editor_settings.browse_sources());

        let mut notebook = notebook::Notebook::in_profile(library_dir.clone());
        let mut inbox = inbox::session::Inbox::with_profile(&library_dir, cache.clone())?;
        inbox.filter_pdfs(editor_settings.include_without_pdf);
        inbox.filter_providers(
            editor_settings.inbox_sources(),
            editor_settings.inbox_provider,
        );

        let activity = activity::Activity::new(&library_dir);
        notes.activity = activity.recorder.clone();
        all_notes.editor.activity = activity.recorder.clone();
        notebook.activity = activity.recorder.clone();
        discovery.record_activity(activity.recorder.clone());

        let dashboard =
            library::Dashboard::new(library_dir.clone(), sizes_path, pane_sizes, cache.clone())?;
        dashboard.send(library_worker::Request::RecordActivity(
            activity.recorder.clone(),
        ));
        dashboard.refresh_note_summaries();
        dashboard.request_projects();

        let mut workspace = Self {
            session: paper_tabs::Session::load(&library_dir).ok(),
            library_directory: Some(library_dir),
            activity,
            all_notes,
            notes,
            notebook,
            inbox,
            dashboard,
            pane_sizes,
            editor_settings,
            editor_settings_path: Some(settings_path),
            pdf_loads: Some(PdfLoads::new(cache)),
            discovery,
            assistant,
            ..Self::default()
        };
        workspace.apply_reading_defaults();
        Ok(workspace)
    }

    /// Substitute a transport for an isolated profile or deterministic session.
    pub fn with_assistant_transport(mut self, transport: impl AssistantTransport) -> Self {
        self.assistant.set_transport(transport);

        self
    }

    /// Detect PDF graphics before entering the terminal event loop.
    pub fn detect_pdf_graphics(&mut self) {
        let graphics = PageGraphics::detect();
        self.discovery
            .preview
            .get_mut()
            .set_renderer(graphics.thumbnail_renderer());
        self.dashboard
            .thumbnails
            .get_mut()
            .set_renderer(graphics.thumbnail_renderer());
        self.artwork.get_mut().renderer = graphics.thumbnail_renderer();
        self.assistant
            .crow
            .set_renderer(graphics.thumbnail_renderer());
        self.sidebar.brand.renderer = graphics.thumbnail_renderer();
        self.about_logo.renderer = graphics.thumbnail_renderer();
        *self.graphics.get_mut() = graphics;
        self.apply_reading_defaults();
    }

    /// Let Ghostty synchronize the reader directly. Asking tmux to synchronize
    /// repaints the entire window even when only the page origin has moved.
    pub fn draw_synchronized<W: Write>(
        &mut self,
        writer: &mut W,
        draw: impl FnOnce(&mut Self, &mut W) -> io::Result<()>,
    ) -> io::Result<()> {
        let passthrough = self.reader.is_some()
            && self.browse.is_none()
            && !self.overlay_open()
            && self.graphics.borrow().uses_ghostty_tmux();

        crate::page_graphics::sync_frame(writer, passthrough, |writer| draw(self, writer))
    }

    /// The physical page occupying most of the reader once the requested view is visible.
    pub fn visible_pdf_page(&self) -> Option<usize> {
        let reader = self.reader.as_ref()?;
        self.graphics.borrow().visible_page_for(reader.position)
    }

    pub fn tmux_scroll_pending(&self) -> bool {
        self.graphics.borrow().tmux_scroll_pending()
    }

    pub fn pdf_graphics_pending(&self) -> bool {
        self.reader.as_ref().is_some_and(|reader| {
            reader.sidebar_slide.is_some()
                || reader.pages.borrow().pending()
                || reader
                    .search
                    .borrow()
                    .as_ref()
                    .is_some_and(|search| search.pending())
        }) || self.graphics.borrow().is_pending()
            || self.dashboard.queue.checking_pdf()
            || self.dashboard.thumbnails.borrow().is_pending()
            || self.discovery.preview.borrow().is_pending()
    }

    pub fn assistant_reply_pending(&self) -> bool {
        self.assistant.any_pending() || self.discovery.findings_pending()
    }

    pub fn flush_pdf_graphics(&mut self, writer: &mut impl Write) -> io::Result<()> {
        self.sidebar.brand.flush(writer)?;
        self.about_logo.flush(writer)?;
        self.artwork.get_mut().flush(writer)?;
        self.assistant.crow.flush(writer)?;
        self.graphics.get_mut().flush(writer)?;
        self.discovery.preview.get_mut().flush_retired(writer)?;
        self.dashboard.thumbnails.get_mut().flush(writer)
    }

    pub fn recover_pdf_uploads(&mut self, writer: &mut impl Write) -> io::Result<bool> {
        let pages = self.graphics.get_mut().recover_uploads(writer)?;
        let strip = self.dashboard.thumbnails.get_mut().recover_upload(writer)?;
        Ok(pages || strip)
    }

    /// Record the reading position after the terminal publishes the frame.
    pub fn record_pdf_presentation(&mut self) {
        if self.browse.is_some() || self.overlay_open() {
            return;
        }

        let Some(reader) = &mut self.reader else {
            return;
        };

        reader.record_jump(self.graphics.get_mut());
        let hit = reader
            .search
            .get_mut()
            .as_mut()
            .and_then(|search| search.presented.take());
        if let Some(position) = hit {
            reader.position = position;
        }

        if !reader.tracks_reading_position()
            || self
                .reader_origin
                .as_ref()
                .and_then(ReaderOrigin::notebook_source)
                .is_some()
        {
            return;
        }

        // A resize can change a displayed row without moving the reader's requested anchor.
        let requested = reader.position;
        if requested == reader.last_presented_request {
            return;
        }

        // During a cold turn the graphics can still show the last requested page.
        let Some(displayed) = self
            .graphics
            .get_mut()
            .displayed_resume_position_for(requested)
        else {
            return;
        };
        reader.last_presented_request = requested;

        self.dashboard.update_position(&reader.paper.id, displayed);
    }

    pub fn stop_pdf_graphics(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let reader = self.graphics.get_mut().shutdown(writer);
        let preview = self.discovery.preview.get_mut().shutdown(writer);
        let thumbnails = self.dashboard.thumbnails.get_mut().shutdown(writer);

        let crow = self.assistant.crow.shutdown(writer);
        self.artwork.get_mut().begin_frame(false);
        let artwork = self.artwork.get_mut().flush(writer);

        self.sidebar.brand.bounds.set(Rect::ZERO);
        let brand = self.sidebar.brand.flush(writer);
        self.about_logo.bounds.set(Rect::ZERO);
        let about = self.about_logo.flush(writer);

        reader
            .and(preview)
            .and(thumbnails)
            .and(crow)
            .and(artwork)
            .and(brand)
            .and(about)
    }

    fn show_record(&mut self, paper: &Paper) -> bool {
        if paper.id.has_pdf() {
            return false;
        }
        let preview = library::PaperPreview::new(paper, self.dashboard.saved());
        self.paper_information = Some(paper_information::Dialog::new(preview));
        true
    }

    /// Open a paper in the reading workspace.
    pub fn open(&mut self, paper: Paper) {
        if self.show_record(&paper) {
            return;
        }
        if !self.prepare_paper_change() {
            return;
        }

        self.dismiss_browse();
        self.destination = Destination::Saved;
        self.start_reader(paper, ReaderOrigin::Saved(self.dashboard.origin()));
    }

    fn start_reader(&mut self, paper: Paper, origin: ReaderOrigin) {
        self.start_reader_instance(reader::Reader::new(paper), origin);
    }

    fn start_reader_instance(&mut self, mut reader: reader::Reader, origin: ReaderOrigin) {
        if self.show_record(&reader.paper) {
            return;
        }

        self.project_ui.clear_feedback();
        self.page_visit = None;
        self.park_reader();
        if self.reopen_tab(&reader, origin) {
            self.record_reader_open();
            return;
        }

        self.zoom = None;
        self.assistant.activate_tab(None);
        self.assistant.clear_pdf_notice(&reader.paper.id);
        self.graphics.get_mut().clear();

        if let Some(loads) = &mut self.pdf_loads {
            let mode = if reader.activity_visit.is_some() {
                LoadMode::Restore
            } else {
                LoadMode::Open
            };
            loads.request(&reader.paper, mode);
        } else {
            let error = io::Error::other("PDF cache is unavailable.");
            reader.finish_open(Err(error), ReadingPosition::default());
        }

        self.graphics
            .get_mut()
            .open_highlights(self.library_directory.as_deref(), &reader.paper.id);
        // A page link can carry a live note editor even when Back leads to Saved.
        let continuing_note = self.notes.draft_id().as_ref() == Some(&reader.paper.id);
        self.reader = Some(reader);

        if let Some(tab) = self.editor_settings.sidebar_tab
            && !continuing_note
            && !matches!(
                self.reader_origin,
                Some(ReaderOrigin::AllNotes | ReaderOrigin::Note(_))
            )
        {
            self.set_paper_side(tab);
        }
        self.focus_pane(Focus::Content);
    }

    /// Persist edits before leaving the terminal.
    pub fn finish_notes(&mut self) -> io::Result<()> {
        let detached = self.all_notes.editor.finish();
        self.notes
            .finish()
            .and(self.notebook.finish())
            .and(detached)?;
        self.ensure_noted_paper();
        Ok(())
    }

    /// Keep the current paper and surface its draft if a write fails.
    pub fn flush_notes_before_leaving(&mut self) -> bool {
        // Parking a tab drops its extraction worker and the active selection.
        !self.graphics.get_mut().highlight_pending() && self.flush_note_edits()
    }

    fn flush_note_edits(&mut self) -> bool {
        if self.all_notes.editing() && !self.finish_note_edit() {
            self.dismiss_browse();
            self.focus_pane(Focus::Content);
            return false;
        }

        if !self.notebook.ready_to_leave() {
            if self.notebook_screen() && self.notebook.is_editing() {
                self.focus_pane(Focus::Content);
            }
            return false;
        }

        if self.notes.flush().is_ok() {
            self.ensure_noted_paper();
            if self.reader.is_some() {
                self.dashboard.refresh_note_summaries();
            }
            return true;
        }

        self.dismiss_browse();
        self.about = None;
        self.shortcuts = None;
        self.notes.visible = true;
        self.focus_pane(Focus::Assistant);
        false
    }

    /// A terminal shutdown can arrive just after a failed Append releases its write job.
    pub fn flush_notes_before_quitting(&mut self) -> bool {
        if self.notebook.capture.is_some() {
            return self.request_quit().is_break();
        }

        self.flush_notes_for_exit()
    }

    /// Let released highlights and pending library writes finish before closing.
    fn flush_notes_for_exit(&mut self) -> bool {
        if let Some(session) = &mut self.session {
            // Flushing a detached editor returns to its list. Remember only the edition.
            session.note = if self.all_notes.editing() {
                self.all_notes.editor.draft_id()
            } else {
                None
            };
        }
        if !self.flush_note_edits() {
            return false;
        }

        let notes = self.dashboard.notes_waiting_for_membership();
        let wait_for_highlight = self.graphics.get_mut().highlight_pending();
        if wait_for_highlight || !notes.is_empty() || self.reader_writes_pending() {
            self.pending_quit = Some(PendingQuit {
                notes,
                wait_for_highlight,
            });
            return false;
        }

        true
    }

    fn prepare_paper_change(&mut self) -> bool {
        if !self.flush_notes_before_leaving() {
            return false;
        }

        self.park_reader();
        true
    }

    /// The active paper, its cached PDF, and the current physical reading position.
    pub fn active_document(&self) -> Option<(&Paper, &PdfDocument, ReadingPosition)> {
        self.reader.as_ref().and_then(ready_document)
    }

    /// Apply completed background work and report whether the terminal needs to redraw.
    pub fn poll(&mut self) -> bool {
        let now = Instant::now();
        let about_changed = self
            .about
            .as_mut()
            .is_some_and(|dialog| dialog.poll(&mut self.release_check));
        let information_changed = self.cite.is_none()
            && self
                .paper_information
                .as_mut()
                .is_some_and(|dialog| dialog.poll(now));
        let viewer_changed = self
            .reader
            .as_mut()
            .is_some_and(|reader| reader.viewer.poll(now));
        self.poll_reading_progress(now);

        let import_changed = self.poll_zotero();
        let dashboard_changed = self.poll_library();
        let queue_pdf_changed = self.dashboard.queue.poll_pdf();
        if dashboard_changed {
            self.poll_projects();
            self.remember_tab_memberships();
            self.restore_session();
        }
        self.finish_pending_quit();
        let browse_started = !self.session_pending()
            && self.dashboard.take_initial_empty()
            && self.zotero.is_none()
            && self.reader.is_none()
            && self.browse.is_none()
            && self.destination == Destination::Saved;
        if browse_started {
            self.start_in_browse();
        }
        self.poll_selected_pdf_availability(now);

        let preview_visible = self.browse.is_some() || self.inbox_screen();
        let preview = self.discovery.preview.get_mut();
        if !preview_visible {
            preview.hide();
        }
        let preview_changed = preview.poll(now);
        let thumbnails_changed = self.dashboard.thumbnails.get_mut().poll();
        let graphics_changed = self.graphics.get_mut().poll();
        let cite_changed = self.poll_cite_write()
            || self
                .cite
                .as_mut()
                .is_some_and(|dialog| dialog.scroll_drag(now));
        let mut selection_moved = false;
        if let Some(reader) = &mut self.reader
            && let Some(position) = self.graphics.get_mut().selection_scroll(reader.position)
        {
            reader.manual_move(position);
            selection_moved = true;
        }

        self.finish_requested_note();

        let citation_changed = self.poll_citation();
        let sources_changed = self.poll_sources();
        let sections_changed = self.reader.as_mut().is_some_and(|reader| {
            let sliding = reader.sidebar_slide.is_some();
            if reader
                .sidebar_slide
                .is_some_and(|(_, slide)| slide.finished())
            {
                reader.sidebar_slide = None;
            }
            reader.pages.get_mut().poll() || sliding
        });
        let index_changed = self.poll_reader_citations();
        let search_changed = self
            .reader
            .as_mut()
            .and_then(|reader| reader.search.get_mut().as_mut())
            .is_some_and(|search| search.poll());
        let page_check = self.poll_source_page();
        let reader_changed = page_check.is_none() && self.citation.is_none() && self.poll_reader();

        if dashboard_changed || reader_changed {
            self.load_reader_chat(reader_changed);
        }
        let assistant_changed = self.poll_assistant();
        let detached_changed = self.all_notes.editor.poll(now);
        // The catalog can arrive before the saved titles needed for imported notes.
        let catalog_changed = !self.dashboard.is_loading()
            && self
                .all_notes
                .poll(self.dashboard.saved(), self.notes_screen());
        let notes_changed = self.notes.poll(now);
        let notebook_changed = self.notebook.poll(now);
        if notebook_changed && let Some(navigation) = self.notebook.take_saved_navigation() {
            self.apply_notebook_navigation(navigation);
        }

        self.ensure_noted_paper();
        let chat_progress_changed =
            self.assistant.advance_progress(now) && self.chat_feedback_visible();
        let findings_changed = self.discovery.poll_findings(now);
        let favorites_changed = self.discovery.poll_favorites();
        self.observe_follow_changes();
        let inbox_changed = self.inbox.poll();

        self.poll_activity()
            || import_changed
            || browse_started
            || dashboard_changed
            || queue_pdf_changed
            || preview_changed
            || thumbnails_changed
            || cite_changed
            || page_check == Some(true)
            || sources_changed
            || citation_changed
            || sections_changed
            || index_changed
            || search_changed
            || about_changed
            || information_changed
            || viewer_changed
            || reader_changed
            || selection_moved
            || graphics_changed
            || assistant_changed
            || detached_changed
            || catalog_changed
            || notes_changed
            || notebook_changed
            || chat_progress_changed
            || findings_changed
            || favorites_changed
            || inbox_changed
            || self.pdf_loading.needs_redraw(now)
            || (self.assistant.crow.needs_redraw(now) && !self.overlay_open())
    }

    fn finish_pending_quit(&mut self) {
        let Some(pending) = &self.pending_quit else {
            return;
        };

        let graphics = self.graphics.get_mut();
        if graphics.highlight_pending() {
            return;
        }

        // A new range may already be selected when the previous highlight finishes.
        if pending.wait_for_highlight && graphics.highlight_needs_attention() {
            self.pending_quit = None;
            return;
        }

        let note_pending = pending
            .notes
            .iter()
            .any(|id| self.dashboard.note_membership_pending(id));
        if note_pending || self.reader_writes_pending() {
            return;
        }

        self.quit_confirmed = !pending
            .notes
            .iter()
            .any(|id| self.dashboard.note_membership_failed(id));
        self.pending_quit = None;
    }

    fn poll_selected_pdf_availability(&mut self, now: Instant) {
        if self.browse.is_none() {
            return;
        }
        let Some(paper) = self.discovery.selected_paper() else {
            return;
        };
        if self.dashboard.save_status(&paper.id) != Some(library::SAVED_STATUS) {
            return;
        }

        if let Some(loads) = &self.pdf_loads
            && let Ok(path) = loads.cache().cached_path(&paper.id)
        {
            self.dashboard.observe_cached_pdf(&paper.id, path, now);
        }
    }

    fn chat_feedback_visible(&self) -> bool {
        if self.notes.visible || self.showing_citations() {
            return false;
        }

        let chat = self.workspace_layout(self.screen.get()).chat;
        // The feedback needs a row in addition to the composer.
        chat.width > 0 && chat.height > 1
    }

    fn poll_library(&mut self) -> bool {
        let mut restored_papers = Vec::new();
        let changed = self.dashboard.poll(self.pane_drag.is_some(), |id, turns| {
            self.assistant.restore_chat(&id, turns);
            restored_papers.push(id);
        });

        // A reload can make previously conflicting local turns eligible to save again.
        for id in restored_papers {
            self.checkpoint_chat(&id);
        }

        changed
    }

    fn poll_assistant(&mut self) -> bool {
        let active = self.reader.as_ref().and_then(ready_document);
        self.assistant
            .activate_tab(active.map(|(paper, _, _)| &paper.id));

        let notice_changed =
            active.is_some_and(|(_, document, _)| self.assistant.finish_text_loading(document));

        let mut finalized_papers = Vec::new();
        let changed = self.assistant.poll_with_reply_updates(|update| {
            if let ReplyUpdate::Finalized { paper_id, .. } = update {
                finalized_papers.push(paper_id);
            }
        });

        for id in finalized_papers {
            self.checkpoint_chat(&id);
        }

        changed || notice_changed
    }

    fn load_reader_chat(&mut self, refresh: bool) {
        let Some((paper, document, _)) = self.reader.as_ref().and_then(ready_document) else {
            return;
        };

        self.dashboard
            .load_chat(&paper.id, document.page_count(), refresh);
    }

    fn checkpoint_chat(&mut self, id: &PaperId) {
        self.dashboard
            .checkpoint_chat(id, self.assistant.finalized_turns(id));
    }

    // Explicit opens count even when a loaded tab can be reused. Switching tabs does not.
    fn record_reader_open(&mut self) {
        let Some(reader) = self
            .reader
            .as_mut()
            .filter(|reader| reader.document().is_some())
        else {
            return;
        };

        let opened_at = time::OffsetDateTime::now_utc();
        reader.opened_at = Some(opened_at);
        self.dashboard.queue_job(queue_worker::QueueJob::Opened(
            reader.paper.id.clone(),
            opened_at,
        ));

        if !matches!(self.reader_origin, Some(ReaderOrigin::Activity)) {
            let event = if self.dashboard.saved().record(&reader.paper.id).is_none()
                && reader.tracks_reading_position()
                && !matches!(reader.paper.id, PaperId::Zotero { .. })
            {
                let event = activity::Event::browse_visit(&reader.paper);
                reader.activity_visit = Some(activity::VisitCursor {
                    id: event.id,
                    position: ReadingPosition::default(),
                });
                event
            } else {
                reader.activity_visit = None;
                activity::Event::paper(activity::Action::Opened, &reader.paper)
            };
            self.activity.recorder.record(event);
        }
    }

    fn poll_reader(&mut self) -> bool {
        // Wait for the saved position before presenting the document.
        if self.dashboard.is_loading() {
            return false;
        }

        let Some(loads) = &mut self.pdf_loads else {
            return false;
        };

        let reader = self.reader.as_mut().filter(|reader| reader.is_loading());
        let selected = reader.as_ref().map(|reader| &reader.paper.id);
        let outcome = loads.poll(selected);

        let Some(reader) = reader else {
            return false;
        };

        if let Some(outcome) = outcome {
            let restoring = reader.restoring;
            let resume = if restoring || reader.activity_visit.is_some() {
                reader.position
            } else {
                self.dashboard.position(&reader.paper.id)
            };
            let pages = outcome.as_ref().ok().map(PdfDocument::page_count);
            self.notebook.record_page_count(&reader.paper.id, pages);

            reader.finish_open(outcome, resume);
            if reader.original_page
                && let Some(document) = reader.document()
            {
                self.graphics.get_mut().resume_original(document);
            }

            let focus_notes = reader.focus_notes_on_open;
            if restoring && reader.failed() && self.focus.get() == Focus::Assistant {
                self.focus_pane(Focus::Content);
            }
            if !restoring {
                self.record_reader_open();
            }
            self.attach_notes();

            // In compact mode, following a citation should leave the PDF visible.
            let hidden_note = matches!(self.reader_origin, Some(ReaderOrigin::AllNotes))
                && self.workspace_layout(self.screen.get()).chat.is_empty()
                && self
                    .reader
                    .as_ref()
                    .is_some_and(reader::Reader::tracks_reading_position);

            if (focus_notes || hidden_note)
                && self.notes.visible
                && self.browse.is_none()
                && self.focus.get() == Focus::Content
            {
                self.focus_pane(Focus::Assistant);
            }

            return true;
        }

        reader.set_downloading(loads.is_downloading(&reader.paper.id))
    }

    pub fn discovery_client(&mut self) -> io::Result<Rc<crate::discovery::Client>> {
        if let Some(client) = &self.client {
            return Ok(client.clone());
        }

        let cache = self.pdf_loads.as_ref().map(|loads| loads.cache().clone());
        let client = Rc::new(crate::discovery::Client::start(cache)?);
        client.set_sources(self.editor_settings.sources);
        self.client = Some(client.clone());
        Ok(client)
    }

    pub fn take_discovery_update(&mut self) -> Option<Request> {
        if self.browse.is_some() {
            self.discovery.fill_verified();
        }

        self.discovery.take_update()
    }

    pub fn finish_discovery(&mut self, completion: Completion) -> bool {
        self.discovery.finish(completion)
    }

    pub fn selected_paper(&self) -> Option<&Paper> {
        self.discovery.selected_paper()
    }

    pub fn draw(&self, frame: &mut Frame) {
        let theme = self.draw_contents(frame);
        theme
            .palette()
            .paint(frame.buffer_mut(), self.overlay_open());
    }

    pub fn draw_monochrome(&self, frame: &mut Frame) {
        // Focus and selection still carry their original roles before palette resolution.
        self.draw_contents(frame);
        crate::theme::apply_monochrome(frame.buffer_mut());
    }

    fn draw_contents(&self, frame: &mut Frame) -> crate::theme::ThemeName {
        let area = frame.area();
        let resized = self.screen.replace(area) != area;
        if resized {
            self.tabs.cancel_press();
        }
        self.hover.borrow_mut().begin_frame(resized);

        // A Library visit in compact mode can end by expanding to a hidden wide sidebar.
        if view::fits_wide_panes(area)
            && !self.wide_tree_visible
            && self.focus.get() == Focus::Navigation
        {
            self.focus.set(self.last_work_pane);
        }

        let theme = self
            .settings
            .as_ref()
            .map_or(self.editor_settings.theme, SettingsDialog::preview_theme);
        self.graphics.borrow_mut().set_theme(theme);
        self.sidebar.brand.begin_frame(theme, self.overlay_open());
        self.about_logo.begin_frame(theme, false);
        self.assistant.crow.begin_frame(theme, self.overlay_open());
        self.pdf_loading.begin_frame(Instant::now());
        self.discovery.preview.borrow_mut().begin_frame();
        view::draw(frame, self);
        view::hover_dialog_actions(frame, self);
        self.discovery.preview.borrow_mut().end_frame();
        self.pdf_loading.end_frame();
        theme
    }

    fn reset_reader(&mut self) {
        self.project_ui.clear_feedback();
        self.park_reader();
        self.last_work_pane = Focus::Content;
        self.zoom = None;
        self.graphics.get_mut().clear();
        self.assistant.activate_tab(None);

        if let Some(loads) = &mut self.pdf_loads {
            loads.cancel_queued();
        }
    }

    fn attach_notes(&mut self) {
        if let Some(reader) = &self.reader
            && let Some(document) = reader.document()
        {
            self.notes
                .attach(&reader.paper, Some(document.page_count()));
        }
    }

    fn ensure_noted_paper(&mut self) {
        if let Some(paper) = self.notes.take_nonempty_write()
            && self.dashboard.needs_note_membership(&paper.id)
        {
            self.ensure_paper_membership(paper, true);
        }
    }

    fn ensure_paper_membership(&mut self, paper: Paper, from_note: bool) {
        let initial_position = self
            .reader
            .as_ref()
            .filter(|reader| self.browse.is_none() && reader.paper.id == paper.id)
            .and_then(|_| self.graphics.get_mut().displayed_resume_position());

        if from_note {
            let turns = self.assistant.finalized_turns(&paper.id);
            self.dashboard
                .ensure_saved_from_note(paper, initial_position, turns);
        } else {
            self.dashboard.ensure_saved(paper, initial_position);
        }
    }

    fn handle_assistant_key(&mut self, key: KeyEvent) -> bool {
        let (assistant, paper) = self.assistant_with_paper();
        match assistant.handle_chat_key(key, paper) {
            crate::assistant::ChatKey::Ignored => false,
            crate::assistant::ChatKey::Handled => true,
            crate::assistant::ChatKey::ChooseLevel => {
                self.choice_picker = Some(choice_picker::Picker::explanation_level(assistant));
                true
            }
        }
    }

    fn assistant_with_paper(&mut self) -> (&mut Assistant, Option<ChatPaper<'_>>) {
        let active = self.reader.as_ref().and_then(ready_document);
        let displayed = self.graphics.get_mut().displayed_position();
        let context = active.map(|(paper, document, position)| ChatPaper::Reader {
            id: &paper.id,
            title: &paper.title,
            current_page: displayed.unwrap_or(position).page,
            document,
        });

        (&mut self.assistant, context)
    }

    fn handle_discovery_key(&mut self, key: KeyEvent) {
        let action = self.discovery.handle_key(key);
        self.apply_discovery_action(action);
    }

    fn apply_discovery_action(&mut self, action: Option<discovery::Action>) {
        self.discovery.discard_mismatched_findings();
        match action {
            Some(discovery::Action::RecentPapers) => self.pick_recent_paper(),
            Some(discovery::Action::Providers) => self.open_provider_picker(),
            Some(discovery::Action::Choose(picker)) => self.choice_picker = Some(*picker),
            Some(discovery::Action::Dismiss) => self.back_from_browse(),
            Some(discovery::Action::OpenPaper(paper)) => self.open_discovery_result(paper),
            Some(discovery::Action::RequestFindings(paper)) => self.request_findings(paper),
            None => {}
        }
    }

    fn request_findings(&mut self, paper: Paper) {
        let document = self
            .active_document()
            .filter(|(open, _, _)| open.id == paper.id)
            .map(|(_, document, _)| document.clone());
        let cache = self.pdf_loads.as_ref().map(|loads| loads.cache().clone());
        let findings = Findings::request(&mut self.assistant, paper, document, cache);

        self.discovery.set_findings(findings);
    }

    fn toggle_reader_bookmark(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };

        let paper = &reader.paper;
        let id = &paper.id;

        // The save key also retries failed writes and chat loads.
        if self.dashboard.save_status(id).is_some() {
            if !self.dashboard.can_remove(id) {
                return;
            }

            if self.dashboard.write_error(id).is_none() {
                self.confirmation = self.library_removal_confirmation(paper);
                return;
            }
        }

        let position = self
            .graphics
            .get_mut()
            .displayed_resume_position()
            .unwrap_or_else(|| self.dashboard.position(id));
        self.dashboard.save(paper.clone(), position);

        let id = id.clone();
        if self.dashboard.chat_needs_reload(&id) {
            self.load_reader_chat(true);
        }
        self.checkpoint_chat(&id);
    }

    fn handle_content_key(&mut self, key: KeyCode) {
        if let Some(reader) = &mut self.reader {
            let graphics = self.graphics.get_mut();
            let previous = reader.position;
            let action = reader.handle_key(key, graphics);
            if matches!(key, KeyCode::Up | KeyCode::Down) && graphics.tmux_scroll_pending() {
                graphics.animate_wheel(previous, reader.position);
            }

            match action {
                Some(reader::Action::ToggleBookmark) => self.toggle_reader_bookmark(),
                Some(reader::Action::RetryGraphics) => {
                    self.graphics.get_mut().retry();
                    self.dashboard.thumbnails.get_mut().retry_pages();
                }
                Some(reader::Action::Retry) => {
                    if let Some(loads) = &mut self.pdf_loads {
                        loads.request(&reader.paper, LoadMode::Retry);
                        reader.begin_retry();
                    }
                }
                None => {}
            }

            return;
        }

        if self.on_reading_queue() {
            let action = self.dashboard.queue.key(key);
            self.apply_queue_action(action);
            return;
        }
        if self.handle_project_key(KeyEvent::from(key)) {
            return;
        }

        let action = self.dashboard.handle_key(KeyEvent::from(key));
        self.apply_library_action(action);
    }

    fn open_selected_paper_notes(&mut self) {
        if let Some(paper) = self.paper_row_note().filter(|paper| !paper.id.has_pdf()) {
            self.edit_paper_note(paper.clone());
            return;
        }
        self.handle_content_key(KeyCode::Enter);
        if let Some(reader) = &mut self.reader {
            self.notes.visible = true;
            if reader.document().is_some() {
                self.attach_notes();
                self.focus_pane(Focus::Assistant);
            } else {
                reader.focus_notes_on_open = true;
            }
        }
    }

    fn apply_library_action(&mut self, action: Option<library::Action>) {
        match action {
            Some(library::Action::OpenPaper(paper)) => self.open(*paper),
            Some(library::Action::OpenNotes) => self.open_selected_paper_notes(),
            Some(library::Action::Import) => {
                self.cancel_pending_input();
                self.zotero = Some(Box::new(zotero::Dialog::new()));
            }
            Some(library::Action::Browse) => self.show_discovery(),
            None => {}
        }
    }
}

fn ready_document(reader: &reader::Reader) -> Option<(&Paper, &PdfDocument, ReadingPosition)> {
    Some((&reader.paper, reader.document()?, reader.position))
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Focus {
    #[default]
    Navigation,
    Content,
    Assistant,
}

impl Focus {
    fn next(self) -> Self {
        match self {
            Self::Navigation => Self::Content,
            Self::Content => Self::Assistant,
            Self::Assistant => Self::Navigation,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Navigation => Self::Assistant,
            Self::Content => Self::Navigation,
            Self::Assistant => Self::Content,
        }
    }
}
