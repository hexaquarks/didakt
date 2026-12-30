use std::collections::HashSet;

use crate::paper::{Paper, PaperId};
use crate::projects::ProjectId;

use super::{
    Focus, Workspace, discovery, library,
    notebook::Document as NotebookDocument,
    notebook_capture::Target as NotebookTarget,
    sidebar::{self, Action, Destination},
};

pub(super) enum ReaderOrigin {
    Activity,
    AllNotes,
    Saved(library::Origin),
    ReadingQueue(PaperId),
    Inbox,
    Browse(Box<BrowseOrigin>),
    ProjectPapers(ProjectId),
    ProjectNotebook(Box<NotebookSourceOrigin>),
    Note(Box<NoteOrigin>),
}

pub(super) struct NoteOrigin {
    panes: PaneOrigin,
    reader: Option<PaperId>,
    pub(super) detached: Option<super::all_notes::SuspendedNote>,
    pub(super) original: Option<super::paper_tabs::Parked>,
}

pub(super) struct NotebookOrigin {
    panes: PaneOrigin,
    reader: Option<PaperId>,
}

pub(super) struct NotebookSourceOrigin {
    project: ProjectId,
    document: NotebookDocument,
    pub(super) original: Option<super::paper_tabs::Parked>,
    behind: Option<NotebookOrigin>,
}

// A strip visit temporarily overrides the reader's original citation or list route.
pub(super) struct TabReturn {
    panes: PaneOrigin,
    browse: Option<BrowseOrigin>,
    notebook: Option<Box<NotebookSourceOrigin>>,
    saved: Option<library::Origin>,
    pub(super) note: Option<super::all_notes::SuspendedNote>,
    covered_return: Option<Box<TabReturn>>,
}

pub(super) struct BrowseVisit {
    destination: Destination,
    behind: PaneOrigin,
    closed_reader: Option<ClosedReader>,
    entry: BrowseEntry,
}

enum ClosedReader {
    Tab(Box<TabReturn>),
    Note(Box<NoteOrigin>),
    Notebook(Box<NotebookSourceOrigin>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BrowseEntry {
    Shortcut,
    Destination,
    Startup,
}

pub(super) struct BrowseOrigin {
    visit: BrowseVisit,
    results: discovery::Origin,
    behind: Option<PaperId>,
    reopened_reader: Option<ReopenedReader>,
}

enum ReopenedReader {
    Activity,
    AllNotes,
    ReadingQueue(PaperId),
    Inbox,
    ProjectPapers(ProjectId),
    ProjectNotebook(Box<NotebookSourceOrigin>),
}

#[derive(Clone, Copy)]
pub(super) struct PaneOrigin {
    pub(super) destination: Destination,
    pub(super) focus: Focus,
    pub(super) last_work_pane: Focus,
    pub(super) zoom: Option<Focus>,
    sidebar: Option<(sidebar::Origin, bool)>,
}

impl ReaderOrigin {
    // A parked tab can return to its list repeatedly. Browse and notebook visits
    // instead hand their suspended state back to the caller on the first return.
    fn list_return(&self) -> Option<Self> {
        match self {
            Self::Activity => Some(Self::Activity),
            Self::AllNotes => Some(Self::AllNotes),
            Self::Saved(origin) => Some(Self::Saved(origin.clone())),
            Self::ReadingQueue(id) => Some(Self::ReadingQueue(id.clone())),
            Self::Inbox => Some(Self::Inbox),
            Self::ProjectPapers(id) => Some(Self::ProjectPapers(*id)),
            Self::Browse(_) | Self::ProjectNotebook(_) | Self::Note(_) => None,
        }
    }

    pub(super) fn notebook_source(&self) -> Option<&NotebookSourceOrigin> {
        match self {
            Self::ProjectNotebook(origin) => Some(origin),
            Self::Browse(origin) => match &origin.reopened_reader {
                Some(ReopenedReader::ProjectNotebook(origin)) => Some(origin),
                _ => None,
            },
            _ => None,
        }
    }

    fn into_notebook_source(self) -> Option<Box<NotebookSourceOrigin>> {
        match self {
            Self::ProjectNotebook(origin) => Some(origin),
            Self::Browse(origin) => match origin.reopened_reader {
                Some(ReopenedReader::ProjectNotebook(origin)) => Some(origin),
                _ => None,
            },
            _ => None,
        }
    }
}

impl Workspace {
    pub(super) fn pane_origin(&self) -> PaneOrigin {
        // Sidebar navigation can park a reader while Browse still covers it.
        if let Some(visit) = &self.browse {
            return visit.behind;
        }

        let focus = self.focus.get();
        PaneOrigin {
            destination: self.destination,
            focus,
            last_work_pane: self.last_work_pane,
            zoom: self.zoom,
            sidebar: (focus == Focus::Navigation)
                .then(|| (self.sidebar.origin(), self.wide_tree_visible)),
        }
    }

    fn restore_panes(&mut self, mut origin: PaneOrigin) {
        // The tab behind Browse or a notebook may have closed during the visit.
        if self.reader.is_none() {
            if origin.focus == Focus::Assistant {
                origin.focus = Focus::Content;
            }
            origin.last_work_pane = Focus::Content;
            origin.zoom = None;
        }

        self.destination = origin.destination;
        self.focus.set(origin.focus);
        self.last_work_pane = origin.last_work_pane;
        self.zoom = origin.zoom;
        self.reconcile_reader_sidebar();
        if let Some((sidebar, tree_visible)) = origin.sidebar {
            self.wide_tree_visible = tree_visible;
            self.sidebar
                .restore(sidebar, &self.discovery.followed_subjects());
        }
        self.reindex_project_papers();
    }

    fn restore_destination(&mut self, panes: PaneOrigin) {
        self.restore_panes(panes);

        // Closing a citing tab can also remove its suspended notebook.
        if self.notebook_screen()
            && let Destination::ProjectNotebook(project) = self.destination
            && !self.notebook.showing(project)
        {
            self.show_project_notebook(project, false);
        }
    }

    pub(super) fn show_discovery(&mut self) {
        self.show_browse(Destination::Browse, BrowseEntry::Shortcut);
    }

    pub(super) fn show_subject_shortcut(&mut self, code: &'static str) {
        self.show_browse(Destination::Followed(code), BrowseEntry::Shortcut);
    }

    pub(super) fn restore_browse_view(&mut self, code: Option<&'static str>, papers: bool) {
        let destination = code.map_or(Destination::Browse, Destination::Followed);
        self.browse = Some(BrowseVisit {
            destination,
            behind: self.pane_origin(),
            closed_reader: None,
            entry: BrowseEntry::Destination,
        });
        self.destination = destination;
        self.discovery.restore_browse_scope(code, papers);
    }

    pub(super) fn start_in_browse(&mut self) {
        self.show_browse(Destination::Browse, BrowseEntry::Startup);
        self.discovery.focus_papers();
    }

    pub(super) fn browse_inbox_subjects(&mut self) {
        let subjects = self.discovery.followed_subjects();
        let destination = match subjects.as_slice() {
            // Another window may have removed the last star since Browse was opened.
            [code] if !self.inbox.has_no_follows() => Destination::Followed(code),
            _ => Destination::Browse,
        };
        self.show_browse(destination, BrowseEntry::Shortcut);
        if self.browse.is_some() && !matches!(destination, Destination::Followed(_)) {
            self.discovery.show_inbox_subjects();
        }
    }

    fn show_browse(&mut self, destination: Destination, entry: BrowseEntry) {
        if entry == BrowseEntry::Shortcut
            && let Some(visit) = &mut self.browse
        {
            if visit.destination != destination {
                self.discovery.close_details();
                let scope = match destination {
                    Destination::Followed(code) => Some(code),
                    _ => None,
                };
                self.discovery.open_scope(scope);
                visit.destination = destination;
                self.destination = destination;
            }
            self.focus_pane(Focus::Content);
            return;
        }
        if !self.flush_notes_before_leaving() {
            return;
        }

        self.dashboard.queue.depart();
        self.project_ui.clear_feedback();
        let behind = self.pane_origin();
        self.discovery.close_details();
        if entry != BrowseEntry::Shortcut {
            self.reset_reader();
        }

        match (destination, entry) {
            (Destination::Followed(code), _) => self.discovery.open_scope(Some(code)),
            (Destination::Browse, BrowseEntry::Destination | BrowseEntry::Startup) => {
                let use_default_subject = entry == BrowseEntry::Destination;
                self.discovery.open_general(use_default_subject);
            }
            _ => self.discovery.open_scope(None),
        }

        self.browse = Some(BrowseVisit {
            destination,
            behind,
            closed_reader: None,
            entry,
        });
        self.destination = destination;
        self.focus_pane(Focus::Content);
        self.graphics.get_mut().set_occluded(true);
    }

    pub(super) fn back_from_browse(&mut self) {
        if !self.browse_can_go_back() {
            return;
        }

        let visit = self.browse.take().expect("Browse shortcut is active");
        self.discovery.close_details();
        match visit.closed_reader {
            Some(ClosedReader::Tab(origin)) => self.restore_tab_return(*origin, false),
            Some(ClosedReader::Note(source)) => {
                if let Some(note) = source.detached {
                    self.all_notes.resume_note(note);
                }
                self.restore_citing_reader(source.reader, source.panes);
            }
            Some(ClosedReader::Notebook(source)) => self.restore_notebook_source(*source),
            None => self.restore_destination(visit.behind),
        }
    }

    pub(super) fn browse_can_go_back(&self) -> bool {
        self.browse
            .as_ref()
            .is_some_and(|visit| visit.entry == BrowseEntry::Shortcut)
    }

    // Explicit navigation must not replace the selected document with a Back target.
    pub(super) fn dismiss_browse(&mut self) {
        if let Some(visit) = self.browse.take() {
            self.discovery.close_details();
            self.restore_panes(visit.behind);
        }
    }

    pub(super) fn apply_sidebar_action(&mut self, action: Action) {
        let Action::Navigate(destination) = action;
        if self.notebook_screen() {
            if destination == self.destination {
                self.focus_pane(Focus::Content);
                return;
            }
            if !self.flush_notes_before_leaving() {
                return;
            }

            self.notebook.close();
            self.notebook_origin = None;
        }

        self.activity.project_origin = None;
        self.activity.cancel_open();
        match destination {
            Destination::Activity => {
                self.show_activity();
                if self.activity_screen() {
                    self.activity.select_newest();
                }
            }
            Destination::AllNotes => self.show_all_notes(),
            Destination::Inbox => self.show_inbox(),
            Destination::ReadingQueue => {
                self.show_reading_queue();
            }
            Destination::Saved => {
                self.show_saved_papers();
            }
            Destination::Browse | Destination::Followed(_) => {
                self.show_browse(destination, BrowseEntry::Destination);
            }
            Destination::ManageProjects | Destination::ProjectPapers(_) => {
                self.show_project_destination(destination);
            }
            Destination::ProjectNotebook(id) => {
                self.show_project_notebook(id, false);
            }
        }
    }

    pub(super) fn show_saved_papers(&mut self) -> bool {
        if !self.prepare_paper_change() {
            return false;
        }

        self.dashboard.queue.depart();
        self.browse = None;
        self.discovery.close_details();
        self.reader_origin = None;
        self.reset_reader();
        self.destination = Destination::Saved;
        self.focus_pane(Focus::Content);
        self.dashboard.refresh();
        self.refresh_projects();
        true
    }

    pub(super) fn open_discovery_result(&mut self, paper: Paper) {
        if self.show_record(&paper) {
            return;
        }
        if self.browse.is_none() || !self.flush_notes_before_leaving() {
            return;
        }

        // Resolve the selected reader before choosing which return route to preserve.
        if let Some(visit) = &self.browse
            && visit.entry == BrowseEntry::Shortcut
            && self.browse_interrupted(&paper.id)
        {
            self.park_reader_with_panes(visit.behind);
            self.resume_tab(&paper.id);
        }

        // Reselecting the strip's reader is the same round trip as clicking its tab.
        if self.tabs.return_to.is_some()
            && self.reading_edition(&paper.id)
            && !self
                .active_document()
                .is_some_and(|(_, pdf, _)| pdf.was_replaced())
        {
            self.activate_edition(&paper.id);
            self.focus_pane(Focus::Content);
            return;
        }

        let results = self.discovery.origin();
        let mut visit = self.browse.take().expect("Browse produced the paper");
        self.discovery.clear_findings();
        self.discovery.preview.get_mut().hide();
        self.destination = visit.destination;

        if self.reading_edition(&paper.id) {
            // Reselecting the current edition updates its route without nesting another reader.
            let (behind, reopened_reader) = match self.reader_origin.take() {
                Some(ReaderOrigin::Browse(origin)) if visit.entry == BrowseEntry::Shortcut => {
                    visit.behind = origin.visit.behind;
                    (origin.behind, origin.reopened_reader)
                }
                Some(ReaderOrigin::Inbox) if visit.entry == BrowseEntry::Shortcut => {
                    visit.behind.destination = Destination::Inbox;
                    (None, Some(ReopenedReader::Inbox))
                }
                Some(ReaderOrigin::ReadingQueue(id)) if visit.entry == BrowseEntry::Shortcut => {
                    visit.behind.destination = Destination::ReadingQueue;
                    (None, Some(ReopenedReader::ReadingQueue(id)))
                }
                Some(ReaderOrigin::ProjectPapers(id)) if visit.entry == BrowseEntry::Shortcut => {
                    visit.behind.destination = Destination::ProjectPapers(id);
                    (None, Some(ReopenedReader::ProjectPapers(id)))
                }
                Some(ReaderOrigin::Activity) if visit.entry == BrowseEntry::Shortcut => {
                    visit.behind.destination = Destination::Activity;
                    (None, Some(ReopenedReader::Activity))
                }
                Some(ReaderOrigin::AllNotes) if visit.entry == BrowseEntry::Shortcut => {
                    visit.behind.destination = Destination::AllNotes;
                    (None, Some(ReopenedReader::AllNotes))
                }
                Some(ReaderOrigin::ProjectNotebook(origin))
                    if visit.entry == BrowseEntry::Shortcut =>
                {
                    visit.behind.destination = Destination::ProjectNotebook(origin.project);
                    (None, Some(ReopenedReader::ProjectNotebook(origin)))
                }
                _ => {
                    visit.behind = PaneOrigin::saved_list();
                    (None, None)
                }
            };
            let origin = ReaderOrigin::Browse(Box::new(BrowseOrigin {
                visit,
                results,
                behind,
                reopened_reader,
            }));
            if self
                .active_document()
                .is_some_and(|(_, document, _)| document.was_replaced())
            {
                self.start_reader(paper, origin);
                return;
            }

            self.reader_origin = Some(origin);
            self.focus_pane(Focus::Content);
            return;
        }

        let behind = self.park_reader_with_panes(visit.behind);

        let origin = ReaderOrigin::Browse(Box::new(BrowseOrigin {
            visit,
            results,
            behind,
            reopened_reader: None,
        }));
        self.start_reader(paper, origin);
    }

    pub(super) fn close_covered_reader(&mut self) -> bool {
        if !self.flush_notes_before_leaving() {
            return false;
        }

        // Browse owns the return route once its underlying reader is gone.
        let origin = self
            .tabs
            .return_to
            .take()
            .map(ClosedReader::Tab)
            .or_else(|| self.closed_source_return());

        if let Some(visit) = &mut self.browse {
            visit.closed_reader = origin;
        }
        self.park_reader();
        true
    }

    fn closed_source_return(&mut self) -> Option<ClosedReader> {
        // Closing an edition also closes earlier visits to that same PDF.
        match self.reader_origin.take()? {
            ReaderOrigin::Note(mut source) => {
                source.original = None;
                Some(ClosedReader::Note(source))
            }
            origin => {
                let mut source = origin.into_notebook_source()?;
                source.original = None;
                Some(ClosedReader::Notebook(source))
            }
        }
    }

    pub(super) fn capture_tab_return(
        &mut self,
        note: Option<super::all_notes::SuspendedNote>,
    ) -> Box<TabReturn> {
        let covered_return = self.tabs.return_to.take();
        let behind = self.park_reader();
        let browse = self.browse.take().map(|visit| {
            self.discovery.preview.get_mut().hide();
            BrowseOrigin {
                visit,
                results: self.discovery.origin(),
                behind,
                reopened_reader: None,
            }
        });
        let panes = self.pane_origin();
        let notebook = match self.destination {
            Destination::ProjectNotebook(project) if self.notebook.showing(project) => {
                Some(self.suspend_notebook(project))
            }
            _ => None,
        };
        // The live filter editor owns its draft and cursor while the reader covers it.
        let saved = (self.destination == Destination::Saved && !self.dashboard.editing_filter())
            .then(|| self.dashboard.origin());

        Box::new(TabReturn {
            panes,
            browse,
            notebook,
            saved,
            note,
            covered_return,
        })
    }

    fn restore_tab_return(&mut self, origin: TabReturn, closing: bool) {
        let id = self.park_reader();
        if let Some(note) = origin.note {
            self.all_notes.resume_note(note);
        }
        if let Some(saved) = origin.saved {
            self.dashboard.restore(saved);
        }
        if let Some(notebook) = origin.notebook {
            self.restore_notebook_source(*notebook);
        }
        if let Some(mut browse) = origin.browse {
            if closing && browse.behind == id {
                browse.behind = None;
            }
            self.restore_browse(browse);
            if self.reader.is_some() {
                self.tabs.return_to = origin.covered_return;
            } else if let Some(visit) = &mut self.browse
                && let Some(covered) = origin.covered_return
            {
                visit.closed_reader = Some(ClosedReader::Tab(covered));
            }
        }
        self.restore_panes(origin.panes);
    }

    pub(super) fn return_from_paper(&mut self) {
        // A Browse shortcut that reselected the same paper shares the live reader.
        let keep_reader = matches!(
            self.reader_origin.as_ref(),
            Some(ReaderOrigin::Browse(origin)) if origin.reopened_reader.is_some()
        );
        if !self.flush_notes_before_leaving() {
            return;
        }

        if let Some(origin) = self.tabs.return_to.take() {
            self.restore_tab_return(*origin, false);
            return;
        }

        self.leave_reader(keep_reader);
    }

    pub(super) fn leave_reader(&mut self, keep_reader: bool) {
        if let Some(origin) = self.tabs.return_to.take() {
            self.restore_tab_return(*origin, true);
            return;
        }

        let mut origin = self.reader_origin.take();
        let returned = self.tabs.return_note(&mut self.notes).is_some();
        if let Some(ReaderOrigin::Note(note)) = &mut origin {
            if let Some(detached) = note.detached.take() {
                self.all_notes.resume_note(detached);
            } else if !returned && let Some(original) = &mut note.original {
                original.notes.swap_draft(&mut self.notes);
            }
        }

        if !keep_reader {
            self.reader_origin = origin.as_ref().and_then(ReaderOrigin::list_return);
            self.notes.detach();
            self.reset_reader();
        }

        match origin {
            Some(ReaderOrigin::Note(origin)) => {
                if let Some(original) = origin.original {
                    self.tabs.restore_original(original);
                }
                self.restore_citing_reader(origin.reader, origin.panes);
            }
            Some(ReaderOrigin::Saved(origin)) => {
                self.dashboard.restore(origin);
                self.restore_panes(PaneOrigin::saved_list());
                self.dashboard.refresh();
            }
            Some(ReaderOrigin::Activity) => {
                self.destination = Destination::Activity;
                self.focus_pane(Focus::Content);
            }
            Some(ReaderOrigin::AllNotes) => {
                self.destination = Destination::AllNotes;
                self.focus_pane(Focus::Content);
                self.reload_notes();
            }
            Some(ReaderOrigin::ReadingQueue(id)) => {
                self.destination = Destination::ReadingQueue;
                self.dashboard.queue.select(id);
                self.dashboard
                    .queue_job(super::queue_worker::QueueJob::Refresh);
                self.focus_pane(Focus::Content);
            }
            Some(ReaderOrigin::Browse(mut origin)) => {
                if !keep_reader {
                    origin.reopened_reader = None;
                }
                self.reader_origin = origin.reopened_reader.take().map(|reader| match reader {
                    ReopenedReader::ReadingQueue(id) => ReaderOrigin::ReadingQueue(id),
                    ReopenedReader::Activity => ReaderOrigin::Activity,
                    ReopenedReader::AllNotes => ReaderOrigin::AllNotes,
                    ReopenedReader::Inbox => ReaderOrigin::Inbox,
                    ReopenedReader::ProjectPapers(id) => ReaderOrigin::ProjectPapers(id),
                    ReopenedReader::ProjectNotebook(origin) => {
                        ReaderOrigin::ProjectNotebook(origin)
                    }
                });
                self.restore_browse(*origin);
            }
            Some(ReaderOrigin::Inbox) => self.restore_inbox_origin(),
            Some(ReaderOrigin::ProjectNotebook(origin)) => self.restore_notebook_source(*origin),
            Some(ReaderOrigin::ProjectPapers(id)) => {
                self.destination = Destination::ProjectPapers(id);
                self.focus_pane(Focus::Content);
                self.dashboard.refresh();
                self.refresh_projects();
                self.reindex_project_papers();
            }
            None => self.restore_panes(PaneOrigin::saved_list()),
        }
    }

    fn restore_citing_reader(&mut self, reader: Option<PaperId>, panes: PaneOrigin) {
        if let Some(id) = reader
            && self.resume_tab(&id)
        {
            self.load_reader_chat(false);
        }
        self.restore_destination(panes);
    }

    pub(super) fn show_project_notebook(&mut self, id: ProjectId, remember_origin: bool) {
        let Some(target) = self.notebook_target(id) else {
            return;
        };
        self.open_notebook_target(target, remember_origin);
    }

    pub(super) fn open_notebook_target(&mut self, target: NotebookTarget, remember_origin: bool) {
        let id = target.id;
        if !self.flush_notes_before_leaving() || !self.notebook.open(target) {
            return;
        }

        self.notebook.set_input_mode(self.editor_input_mode());
        self.dismiss_browse();
        self.notebook_origin = remember_origin.then(|| {
            let panes = self.pane_origin();
            let reader = self.park_reader();

            NotebookOrigin { panes, reader }
        });
        self.reset_reader();
        self.destination = Destination::ProjectNotebook(id);
        self.notebook.appended = None;
        self.focus_pane(Focus::Content);
    }

    pub(super) fn close_notebook_destination(&mut self) {
        self.notebook.close();
        if let Some(origin) = self.notebook_origin.take() {
            if origin.panes.destination == Destination::AllNotes {
                self.reload_notes();
            }
            if let Some(reader) = origin.reader {
                self.resume_tab(&reader);
                self.load_reader_chat(false);
            }
            self.restore_panes(origin.panes);
        } else if let Destination::ProjectNotebook(id) = self.destination {
            self.show_project_destination(Destination::ProjectPapers(id));
        }
    }

    pub(super) fn visit_note_source(&mut self, link: super::notebook_sources::SourceLink) {
        let panes = self.pane_origin();
        let (paper, detached) = if self.notes_screen() {
            let Some(current) = self.all_notes.editor.link_paper() else {
                return;
            };
            let shared = &current.id == link.paper_id();
            let paper = if shared {
                current.clone()
            } else {
                self.paper_for_source(&link)
            };
            let Some(editor) = self.all_notes.suspend_note() else {
                return;
            };
            if shared {
                self.notes.visible = true;
            }
            (paper, Some(editor))
        } else {
            if self
                .reader
                .as_ref()
                .is_some_and(|reader| &reader.paper.id == link.paper_id())
            {
                if let Some(page) = link.page() {
                    self.follow_page_link(link.paper_id(), page);
                } else {
                    self.focus_pane(Focus::Content);
                }
                return;
            }
            if !self.flush_notes_before_leaving() {
                return;
            }
            (self.paper_for_source(&link), None)
        };

        let origin = ReaderOrigin::Note(Box::new(NoteOrigin {
            panes,
            reader: self.reader.as_ref().map(|reader| reader.paper.id.clone()),
            detached,
            original: None,
        }));
        self.start_source_reader(paper, &link, origin);
    }

    pub(super) fn leave_notebook_for_source(&mut self, project: ProjectId) -> ReaderOrigin {
        ReaderOrigin::ProjectNotebook(self.suspend_notebook(project))
    }

    pub(super) fn suspend_notebook(&mut self, project: ProjectId) -> Box<NotebookSourceOrigin> {
        let document = self.notebook.suspend();
        Box::new(NotebookSourceOrigin {
            project,
            document,
            original: None,
            behind: self.notebook_origin.take(),
        })
    }

    pub(super) fn return_to_citing_notebook(&mut self, project: ProjectId) -> bool {
        let source = self
            .reader_origin
            .as_ref()
            .and_then(ReaderOrigin::notebook_source);
        if !source.is_some_and(|source| source.project == project) {
            return false;
        }
        if !self.flush_notes_before_leaving() {
            return true;
        }

        self.dismiss_browse();
        // The notebook is already behind this reader. Reuse it when the reader appends to it.
        let origin = self
            .reader_origin
            .take()
            .and_then(ReaderOrigin::into_notebook_source)
            .expect("the cited notebook matches the capture destination");
        self.reset_reader();
        self.restore_notebook_source(*origin);
        true
    }

    pub(super) fn restore_notebook_source(&mut self, origin: NotebookSourceOrigin) {
        self.destination = Destination::ProjectNotebook(origin.project);
        if let Some(original) = origin.original {
            self.tabs.restore_original(original);
        }

        self.notebook_origin = origin.behind;
        self.notebook.appended = None;
        self.notebook.resume(origin.document);
        self.notebook.set_input_mode(self.editor_input_mode());
        self.focus_pane(Focus::Content);
    }

    fn restore_browse(&mut self, origin: BrowseOrigin) {
        if let Some(behind) = origin.behind {
            self.resume_tab(&behind);
        }
        self.restore_panes(origin.visit.behind);
        if self.reader.is_none() {
            self.dashboard.refresh();
        }

        self.discovery.restore(origin.results);
        self.destination = origin.visit.destination;
        self.browse = Some(origin.visit);
        self.focus_pane(Focus::Content);
    }

    // Only readers on this Browse return path can be resumed without a new visit.
    // Other open tabs need the current reader as their new return address.
    fn browse_interrupted(&self, id: &PaperId) -> bool {
        let mut visited = HashSet::new();
        let mut origin = self.reader_origin.as_ref();
        while let Some(ReaderOrigin::Browse(visit)) = origin {
            let Some(behind) = &visit.behind else {
                return false;
            };
            if behind == id {
                return self.tabs.contains_parked(id);
            }

            // Restoring a notebook citation can reconnect two older return paths.
            if !visited.insert(behind) {
                return false;
            }
            origin = self.tabs.parked_origin(behind);
        }

        false
    }

    fn reading_edition(&self, id: &PaperId) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|reader| reader.paper.id == *id)
    }
}

impl PaneOrigin {
    fn saved_list() -> Self {
        Self {
            destination: Destination::Saved,
            focus: Focus::Content,
            last_work_pane: Focus::Content,
            zoom: None,
            sidebar: None,
        }
    }
}
