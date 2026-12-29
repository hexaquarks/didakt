pub(super) mod browser;
pub(super) mod row;
pub(super) mod search;
pub(super) mod thumbnails;
mod view;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    widgets::{Paragraph, Wrap},
};

use crate::conversation_storage::{CompletedTurn, ConversationStorage};
use crate::library::{
    Library, ReadingPosition, ReadingProgress, SaveOutcome, SavedPaper, SavedPapers,
};
use crate::paper::{Paper, PaperId};
use crate::paper_notes::NoteSummary;
use crate::pdf::PdfCache;
use crate::theme;

pub(super) use browser::Origin;
use browser::{Bookmark, Browser, Filters};
use search::Search;
use thumbnails::Thumbnails;
pub(super) use view::{paper_list_body, paper_list_heading};

use super::inbox::picker::Picker;
use super::keybindings::CLEAR_SAVED_FILTERS_KEY;
use super::library_worker::{LibraryWorker, ProjectReply, Reply, Request};
use super::projects::ProjectWrite;
use super::research::{ProgressUpdate, RemovalConsent};
use super::workspace_state::PaneSizes;
use super::{
    queue::QueueView,
    queue_worker::{QueueJob, QueueReply},
};

pub(super) struct PaperPreview<'a> {
    pub paper: &'a Paper,
    pub(super) linked: bool,
}

impl<'a> PaperPreview<'a> {
    pub(super) fn new(paper: &'a Paper, saved: &SavedPapers) -> Self {
        // A linked edition can open separately. Keep the record's own notes
        // and never start a second PDF request just to draw its preview.
        Self {
            paper,
            linked: saved.readable_copy(&paper.id).is_some(),
        }
    }

    pub(super) fn notice(&self) -> Option<&'static str> {
        if self.linked {
            return Some("PDF saved");
        }

        // A failed check doesn't establish whether a download exists or why it failed.
        if !self.paper.id.has_pdf() && self.paper.pdf_check_failed {
            return Some("PDF access unknown");
        }

        None
    }

    pub(super) fn record_label(&self, width: u16) -> &'static str {
        let label = self.notice().unwrap_or("No PDF found");
        if self.linked || label.len() <= usize::from(width) {
            return label;
        }

        if self.paper.pdf_check_failed {
            "PDF unknown"
        } else {
            "No PDF"
        }
    }

    pub(super) fn draw_record_label(&self, frame: &mut Frame, area: Rect, center: u16) {
        // Narrow thumbnails can wrap the full notice unless the card is partially scrolled offscreen.
        let height = (area.bottom() - center).min(2);
        let label = if height == 2 && area.width >= 10 {
            self.notice().unwrap_or("No PDF found")
        } else {
            self.record_label(area.width)
        };

        let bounds = Rect::new(area.x, center, area.width, height);
        let text = Paragraph::new(label)
            .style(theme::muted())
            .centered()
            .wrap(Wrap { trim: true });
        frame.render_widget(text, bounds);
    }
}

pub(super) const TITLE: &str = "Saved papers";
const METADATA_SEPARATOR: &str = "  |  ";
pub(super) const SAVED_STATUS: &str = "Saved";
pub(super) const REMOVING_STATUS: &str = "Removing…";
pub(super) const NOTE_MEMBERSHIP_ERROR: &str = "Note saved locally. Retry adding paper to library";
const WORKER_UNAVAILABLE: &str = "Library worker is unavailable";
const PDF_AVAILABILITY_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Dashboard {
    worker: Option<LibraryWorker>,
    pub(super) note_summaries: HashMap<PaperId, NoteSummary>,
    saved: SavedPapers,
    pub(super) queue: QueueView,
    project_replies: Vec<ProjectReply>,
    pub(super) new_bookmarks: Vec<PaperId>,
    browser: Browser,
    restore_bookmark: Option<Bookmark>,
    search: Option<Box<Search<SearchOrigin>>>,
    pub(super) subject_picker: Option<Box<Picker>>,
    controls: RefCell<Vec<(Rect, KeyEvent)>>,
    pub(super) thumbnails: RefCell<Thumbnails>,
    loading: bool,
    refresh_after_load: bool,
    initialized: bool,
    initial_empty: bool,
    pub(super) pane_save_failed: bool,
    load_error: Option<String>,
    positions: HashMap<PaperId, LocalPosition>,
    pending_progress: HashMap<PaperId, PendingProgress>,
    pending: HashMap<PaperId, PendingSave>,
    removing: HashSet<PaperId>,
    pub(super) removal_error: Option<(PaperId, String)>,
    write_errors: HashMap<PaperId, WriteError>,
    cached_pdf: Option<CachedPdfCheck>,
    chat_checkpoints: HashMap<PaperId, ChatCheckpoint>,
}

struct CachedPdfCheck {
    id: PaperId,
    checked_at: Instant,
    exists: Option<bool>,
}

pub(super) enum Action {
    OpenPaper(Box<Paper>),
    OpenNotes,
    Import,
    Browse,
}

struct SearchOrigin {
    cancel: Origin,
    // Keep the last explicit choice through partial prefixes and empty previews.
    selection: browser::Cursor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveKind {
    Position,
    Metadata,
    Note,
}

struct PendingSave {
    kind: SaveKind,
    for_queue: bool,
    initial_position: Option<ReadingPosition>,
    position_after_save: Option<ReadingPosition>,
    resume_from: Option<BookmarkPosition>,
    visits: ReadingProgress,
}

enum WriteError {
    Save(String),
    Position(String),
    NoteMembership(Option<ReadingPosition>),
}

#[derive(Default)]
struct PendingProgress {
    save_id: uuid::Uuid,
    pages: ReadingProgress,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BookmarkPosition {
    save_id: uuid::Uuid,
    position: ReadingPosition,
}

impl From<&SavedPaper> for BookmarkPosition {
    fn from(record: &SavedPaper) -> Self {
        Self {
            save_id: record.save_id,
            position: record.position,
        }
    }
}

#[derive(Default)]
struct LocalPosition {
    confirmed: Option<BookmarkPosition>,
    latest: ReadingPosition,
    updates_in_flight: usize,
}

#[derive(Default)]
struct ChatCheckpoint {
    loading: bool,
    loaded: bool,
    persisted_turns: usize,
    error: Option<ChatError>,
    failed_bookmark: Option<BookmarkPosition>,
}

enum ChatError {
    Load(String),
    Conflict(String),
    Write(String),
}

impl ChatCheckpoint {
    fn should_load(&self, refresh: bool) -> bool {
        if self.loading {
            return false;
        }

        let load_failed = matches!(self.error, Some(ChatError::Load(_)));

        refresh || (!self.loaded && !load_failed)
    }

    fn needs_reload(&self) -> bool {
        matches!(
            self.error,
            Some(ChatError::Load(_) | ChatError::Conflict(_))
        )
    }
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        self.remember_saved_list(Instant::now());
    }
}

impl Dashboard {
    pub(super) fn new(
        directory: PathBuf,
        sizes_path: PathBuf,
        sizes: PaneSizes,
        pdfs: PdfCache,
    ) -> io::Result<Self> {
        let chats = ConversationStorage::new(&directory);
        let worker = LibraryWorker::start(
            Library::new(directory),
            chats,
            sizes_path,
            sizes,
            pdfs.clone(),
        )?;
        let mut dashboard = Self::default();
        dashboard.restore_bookmark = worker.saved_list.current().clone();
        dashboard.worker = Some(worker);
        dashboard.thumbnails = RefCell::new(Thumbnails::with_cache(pdfs));
        dashboard.queue_job(QueueJob::Refresh);

        Ok(dashboard)
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Option<Action> {
        if self.searching() {
            self.handle_search_key(key);
            return None;
        }

        self.handle_list_key(key.code)
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        let Some(search) = &mut self.search else {
            return;
        };

        match key.code {
            KeyCode::Enter => self.search = None,
            KeyCode::Esc => {
                let Some(search) = self.search.take() else {
                    return;
                };
                self.browser.restore(search.previous.cancel, &self.saved);
            }
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                if key.modifiers == KeyModifiers::NONE =>
            {
                let before = self.browser.selection_index();
                self.browser.handle_key(key.code);
                if self.browser.selection_index() != before {
                    self.remember_search_selection();
                }
            }
            _ => {
                let changed = match (key.code, key.modifiers) {
                    (KeyCode::Char('c'), KeyModifiers::CONTROL) => search.clear(),
                    _ => search.edit(key),
                };

                if changed {
                    self.preview_search();
                }
            }
        }
    }

    fn remember_search_selection(&mut self) {
        if let Some(search) = &mut self.search
            && self.browser.selected(&self.saved).is_some()
        {
            search.previous.selection = self.browser.cursor();
        }
    }

    fn preview_search(&mut self) {
        let Some(search) = &self.search else {
            return;
        };

        self.browser
            .preview_query(search.query(), &search.previous.selection, &self.saved);
    }

    pub(super) fn paste(&mut self, text: &str) -> bool {
        if let Some(search) = &mut self.search {
            search.paste(text);
            self.preview_search();
            return true;
        }

        false
    }

    fn handle_list_key(&mut self, key: KeyCode) -> Option<Action> {
        match key {
            KeyCode::Char('/') if self.can_filter() => {
                let query = self.browser.filters().query.clone();
                let origin = SearchOrigin {
                    cancel: self.origin(),
                    selection: self.browser.cursor(),
                };
                self.search = Some(Box::new(Search::new(query, origin)));
            }
            KeyCode::Char('f') if self.can_filter() => {
                let picker = Picker::saved_subjects(
                    self.browser.subjects(),
                    self.browser.filters().subjects(),
                );
                self.subject_picker = Some(Box::new(picker));
            }
            KeyCode::Char(CLEAR_SAVED_FILTERS_KEY) => {
                self.browser.filter(Filters::default(), &self.saved)
            }
            KeyCode::Char('i') => return Some(Action::Import),
            KeyCode::Char('r') => self.retry_load(),
            KeyCode::Enter if self.empty() => return Some(Action::Browse),
            KeyCode::Enter => {
                let paper = self.openable_paper()?.clone();
                return Some(Action::OpenPaper(Box::new(paper)));
            }
            _ => self.browser.handle_key(key),
        }

        None
    }

    pub(super) fn apply_subjects(&mut self, subjects: BTreeSet<String>) {
        let mut filters = self.browser.filters().clone();
        filters.set_subjects(subjects);
        self.browser.filter(filters, &self.saved);
    }

    pub(super) fn origin(&self) -> Origin {
        self.browser.origin()
    }

    pub(super) fn restore(&mut self, origin: Origin) {
        self.subject_picker = None;
        self.search = None;
        if !self.empty() {
            self.browser.restore(origin, &self.saved);
        }
    }

    pub(super) fn refresh(&mut self) {
        if self.loading {
            // An earlier read may already have captured membership from before this visit.
            self.refresh_after_load = true;
        } else if self.worker.is_some() {
            self.load();
        }
    }

    pub(super) fn openable_paper(&self) -> Option<&Paper> {
        self.selected_paper()
            .filter(|paper| self.membership_is_current() && !self.removing.contains(&paper.id))
    }

    pub(super) fn selected_paper(&self) -> Option<&Paper> {
        self.browser.selected(&self.saved)
    }

    pub(super) fn click(&mut self, point: Position) -> Option<Action> {
        let control = self
            .controls
            .get_mut()
            .iter()
            .find(|(area, _)| area.contains(point))
            .map(|&(_, key)| key);
        if let Some(key) = control {
            return self.handle_key(key);
        }

        let hit = self.browser.select_hit(point)?;
        if hit.notes.is_some_and(|area| area.contains(point)) {
            self.search = None;
            return Some(Action::OpenNotes);
        }

        self.remember_search_selection();
        None
    }

    pub(super) fn cancel_scroll_drag(&mut self) {
        self.browser.cancel_scroll_drag();
    }

    pub(super) fn scroll_mouse(&mut self, mouse: MouseEvent) -> bool {
        let before = self.browser.selection_index();
        let handled = self.browser.scroll_mouse(mouse);
        if self.browser.selection_index() != before {
            self.remember_search_selection();
        }
        handled
    }

    pub(super) fn saved_count(&self) -> usize {
        self.browser.counts().1
    }

    pub(super) fn can_filter(&self) -> bool {
        self.saved_count() > 0
    }

    pub(super) fn editing_filter(&self) -> bool {
        self.searching() || self.subject_picker.is_some()
    }

    pub(super) fn searching(&self) -> bool {
        self.search.is_some()
    }

    pub(super) fn empty(&self) -> bool {
        self.saved_count() == 0
            && (!self.loading || self.initialized)
            && self.load_error.is_none()
            && self.saved.unreadable_records() == 0
    }

    pub(super) fn hover_actions(&self, frame: &mut ratatui::Frame, hover: &crate::theme::Hover) {
        let controls = self.controls.borrow();
        hover.paint_all(frame, controls.iter().map(|&(area, _)| area));
    }

    pub(super) fn begin_frame(&self, dimmed: bool) {
        self.thumbnails.borrow_mut().begin_frame(dimmed);
    }

    pub(super) fn hide(&self) {
        self.browser.clear_hits();
        self.controls.borrow_mut().clear();
    }

    pub(super) fn remember_pane_sizes(&mut self, sizes: PaneSizes) {
        if let Some(worker) = &mut self.worker {
            worker.pane_save.remember(sizes, Instant::now());
        }
    }

    fn remember_saved_list(&mut self, now: Instant) {
        if !self.initialized {
            return;
        }

        let bookmark = match &self.search {
            Some(search) => search.previous.cancel.bookmark(),
            _ => self.origin().bookmark(),
        };
        if let Some(worker) = &mut self.worker {
            worker.saved_list.remember(bookmark, now);
        }
    }

    pub(super) fn poll(
        &mut self,
        dragging_divider: bool,
        mut on_chat_loaded: impl FnMut(PaperId, Vec<CompletedTurn>),
    ) -> bool {
        let now = Instant::now();
        self.remember_saved_list(now);
        if let Some(worker) = &mut self.worker
            && worker.saved_list.is_due(now)
        {
            worker.submit_saved_list();
        }

        if !dragging_divider
            && let Some(worker) = &mut self.worker
            && worker.pane_save.is_due(now)
        {
            worker.submit_pane_sizes();
        }

        let mut changed = false;
        while let Some(reply) = self
            .worker
            .as_ref()
            .and_then(|worker| worker.replies.try_recv().ok())
        {
            match reply {
                Reply::Project(reply) => self.project_replies.push(reply),
                Reply::SavedListWritten => continue,
                Reply::PaneSizesSaved(result) => self.pane_save_failed = result.is_err(),
                Reply::NoteSummaries(result) => {
                    if let Ok(summaries) = result {
                        self.note_summaries = summaries;
                    }
                }
                Reply::Loaded(result) => self.finish_load(result),
                Reply::Queue(reply) => self.finish_queue_job(*reply),
                Reply::Saved(id, result) => self.finish_save(id, result),
                Reply::CachedPdfChecked(id, exists) => {
                    if let Some(check) = &mut self.cached_pdf
                        && check.id == id
                    {
                        check.exists = Some(exists);
                    }
                }
                Reply::Removed(id) => {
                    self.removing.remove(&id);
                    self.write_errors.remove(&id);
                    self.forget_membership(&id);
                }
                Reply::Missing(id) => {
                    self.acknowledge_position_update(&id);
                    if matches!(self.write_errors.get(&id), Some(WriteError::Position(_))) {
                        self.write_errors.remove(&id);
                    }
                    self.forget_membership(&id);
                }
                Reply::RemovalFailed(id, error, saved) => {
                    self.removing.remove(&id);
                    let message = format!("Could not remove {id}: {error}");
                    self.removal_error = Some((id, message));
                    self.reconcile_load(saved);
                }
                Reply::ProgressUpdated(id, save_id, result) => {
                    self.finish_progress_update(id, save_id, result);
                }
                Reply::PositionUpdated(id, result) => self.finish_position_update(id, result),
                Reply::PositionAdvanced(id, record) => self.finish_position_advance(id, record),
                Reply::ChatLoaded(id, result) => {
                    if let Some(turns) = self.finish_chat_load(&id, result) {
                        on_chat_loaded(id, turns);
                    }
                }
                Reply::ChatCheckpointed(id, result) => self.finish_chat_checkpoint(id, result),
            }

            changed = true;
        }

        if changed {
            self.reconcile_queue();
        }
        changed
    }

    pub(super) fn saved(&self) -> &SavedPapers {
        &self.saved
    }

    pub(super) fn reconcile_queue(&mut self) {
        self.queue.reconcile(&self.saved);
    }

    pub(super) fn queue_job(&mut self, mut job: QueueJob) {
        if !self.queue.begin(&job) {
            return;
        }

        match &mut job {
            QueueJob::Refresh => self.load(),
            QueueJob::SaveAndAdd {
                paper,
                initial_position,
                ..
            } => {
                let id = &paper.id;
                let pending_position = self
                    .pending
                    .get(id)
                    .and_then(|save| save.position_after_save.or(save.initial_position));
                *initial_position = self
                    .note_retry_position(id)
                    .or(*initial_position)
                    .or(pending_position);

                if self.saved.position(id).is_none() && !self.pending.contains_key(id) {
                    let kind = if self.note_membership_failed(id) {
                        SaveKind::Note
                    } else {
                        SaveKind::Metadata
                    };
                    self.pending.insert(
                        id.clone(),
                        PendingSave {
                            kind,
                            for_queue: true,
                            initial_position: *initial_position,
                            position_after_save: None,
                            resume_from: None,
                            visits: ReadingProgress::default(),
                        },
                    );
                }
            }
            _ => {}
        }

        if !self.send(Request::Queue(job.clone())) {
            self.finish_queue_job(QueueReply {
                job,
                saved: None,
                result: Err(io::Error::other(WORKER_UNAVAILABLE)),
            });
        }
    }

    fn finish_queue_job(&mut self, reply: QueueReply) {
        let target = reply.job.add_target().cloned();
        let conflict = reply.result.as_ref().is_ok_and(|snapshot| {
            matches!(snapshot.outcome, super::research::QueueOutcome::Conflict)
        });
        let lost_membership = target.is_some()
            && reply
                .result
                .as_ref()
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        let saved = self.queue.finish(reply);

        if let Some(id) = target {
            self.finish_queue_membership(id, saved);
        }
        if conflict || lost_membership {
            self.refresh();
        }
    }

    fn finish_queue_membership(&mut self, id: PaperId, saved: Option<SaveOutcome>) {
        let pending_here = self.pending.get(&id).is_some_and(|save| save.for_queue);
        match (pending_here, saved) {
            (true, Some(outcome)) => self.finish_save(id, Ok(outcome)),
            (false, Some(outcome)) => {
                let resume = self.note_retry_position(&id).filter(|_| outcome.created);
                if self.membership_error(&id).is_some() {
                    self.write_errors.remove(&id);
                }
                self.install_save(outcome, resume, ReadingProgress::default());
            }
            (true, None) => {
                let pending = self
                    .pending
                    .remove(&id)
                    .expect("This queue job owns the pending save");
                if pending.kind == SaveKind::Note {
                    let resume = pending.position_after_save.or(pending.initial_position);
                    self.write_errors
                        .insert(id, WriteError::NoteMembership(resume));
                }
            }
            (false, None) => {}
        }
    }

    pub(super) fn refresh_note_summaries(&self) {
        self.send(Request::NoteSummaries);
    }

    pub(super) fn request_notes(
        &self,
        results: std::sync::mpsc::Sender<super::all_notes::Catalog>,
    ) {
        self.send(Request::Notes(results));
    }

    pub(super) fn request_projects(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.requests.send(Request::LoadProjects).is_ok())
    }

    pub(super) fn write_project(&self, write: ProjectWrite) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.requests.send(Request::WriteProject(write)).is_ok())
    }

    pub(super) fn take_project_replies(&mut self) -> Vec<ProjectReply> {
        std::mem::take(&mut self.project_replies)
    }

    pub(super) fn initialized(&self) -> bool {
        self.initialized
    }

    pub(super) fn is_loading(&self) -> bool {
        self.loading
    }

    pub(super) fn take_initial_empty(&mut self) -> bool {
        std::mem::take(&mut self.initial_empty)
    }

    pub(super) fn is_refreshing(&self) -> bool {
        self.loading && self.initialized
    }

    pub(super) fn can_retry(&self) -> bool {
        !self.loading && (self.load_error.is_some() || self.saved.unreadable_records() > 0)
    }

    pub(super) fn retry_load(&mut self) {
        if self.can_retry() {
            self.load();
        }
    }

    pub(super) fn position(&self, id: &PaperId) -> ReadingPosition {
        self.positions
            .get(id)
            .map(|position| position.latest)
            .or_else(|| self.saved.position(id))
            .unwrap_or_default()
    }

    pub(super) fn resume_page(&self, id: &PaperId) -> Option<usize> {
        let position = self.position(id);
        (position != ReadingPosition::default()).then_some(position.page)
    }

    pub(super) fn open_label(&self, id: &PaperId) -> Cow<'static, str> {
        if !id.has_pdf() {
            return Cow::Borrowed("Details");
        }
        match self.resume_page(id) {
            Some(page) => Cow::Owned(format!("Resume p. {page}")),
            None => Cow::Borrowed("Open"),
        }
    }

    pub(super) fn save(&mut self, paper: Paper, position: ReadingPosition) {
        self.submit_save(paper, Some(position), SaveKind::Position);
    }

    fn reader_save_request(
        &self,
        paper: Paper,
        position: ReadingPosition,
    ) -> (Request, Option<BookmarkPosition>) {
        let id = &paper.id;
        let Some(record) = self.saved.record(id) else {
            return (Request::SaveMetadataAt(paper, position), None);
        };

        let current = BookmarkPosition::from(record);
        let confirmed = self.positions.get(id).and_then(|local| local.confirmed);
        if self.write_errors.contains_key(id)
            && let Some(previous) = confirmed
        {
            // A refresh may have replaced the bookmark since the failed write.
            if previous != current {
                return (Request::SaveMetadataAt(paper, position), None);
            }

            let request = Request::RetryPosition(record.clone(), position);
            let updated = BookmarkPosition {
                position,
                ..current
            };
            return (request, Some(updated));
        }

        // A refresh can also replace a bookmark between a chat failure and Save.
        let original = self
            .chat_checkpoints
            .get(id)
            .and_then(|chat| chat.failed_bookmark);
        let resume_from = original.or(Some(current));
        (Request::SaveMetadataAt(paper, position), resume_from)
    }

    pub(super) fn ensure_saved(&mut self, paper: Paper, initial_position: Option<ReadingPosition>) {
        self.submit_save(paper, initial_position, SaveKind::Metadata);
    }

    pub(super) fn ensure_saved_from_note(
        &mut self,
        paper: Paper,
        initial_position: Option<ReadingPosition>,
        turns: &[CompletedTurn],
    ) {
        let id = paper.id.clone();
        let position = self.note_retry_position(&id).or(initial_position);
        let checkpoint_queued = self
            .pending
            .get(&id)
            .is_some_and(|save| matches!(save.kind, SaveKind::Note | SaveKind::Position));
        self.submit_save(paper, position, SaveKind::Note);

        // The worker verifies membership before writing, even if the reader has switched tabs.
        if !checkpoint_queued {
            self.checkpoint_chat(&id, turns);
        }
    }

    pub(super) fn note_retry_position(&self, id: &PaperId) -> Option<ReadingPosition> {
        match self.write_errors.get(id) {
            Some(WriteError::NoteMembership(position)) => *position,
            _ => None,
        }
    }

    fn submit_save(&mut self, paper: Paper, position: Option<ReadingPosition>, kind: SaveKind) {
        let id = paper.id.clone();
        if let Some(pending) = self.pending.get_mut(&id) {
            if kind == SaveKind::Note {
                pending.kind = kind;
                pending.initial_position = pending.initial_position.or(position);
            }
            return;
        }

        let (request, resume_from) = match (kind, position) {
            (SaveKind::Position, Some(position)) => self.reader_save_request(paper, position),
            (SaveKind::Note, position) => {
                let request = Request::EnsureSavedAt(paper, position.unwrap_or_default());
                (request, None)
            }
            (SaveKind::Metadata, Some(initial)) => (Request::SaveMetadataAt(paper, initial), None),
            _ => (Request::Save { paper, position }, None),
        };

        if self.send(request) {
            self.write_errors.remove(&id);
            self.pending.insert(
                id,
                PendingSave {
                    kind,
                    for_queue: false,
                    initial_position: position,
                    position_after_save: None,
                    resume_from,
                    visits: ReadingProgress::default(),
                },
            );
        } else {
            self.record_save_failure(id, Some(kind), position, WORKER_UNAVAILABLE);
        }
    }

    fn finish_save(&mut self, id: PaperId, result: io::Result<SaveOutcome>) {
        let mut pending = self.pending.remove(&id);
        let kind = pending.as_ref().map(|save| save.kind);
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                if let Some(save) = &mut pending
                    && let Some(original) = save.resume_from
                {
                    // Retry both updates against the original bookmark, never its replacement.
                    self.keep_visits(&id, original.save_id, std::mem::take(&mut save.visits));
                    if let Some(latest) = save.position_after_save {
                        let local = self.positions.entry(id.clone()).or_default();
                        local.confirmed.get_or_insert(original);
                        local.latest = latest;
                    }
                }

                let position =
                    pending.and_then(|save| save.position_after_save.or(save.initial_position));
                self.record_save_failure(id, kind, position, &error.to_string());
                return;
            }
        };

        if !self.position_update_pending(&id) {
            self.positions.remove(&id);
        }
        self.write_errors.remove(&id);

        let mut resume = None;
        let mut visits = ReadingProgress::default();
        if let Some(save) = pending {
            let current = BookmarkPosition::from(&outcome.record);
            if outcome.created || save.resume_from == Some(current) {
                resume = save.position_after_save;
            }
            if outcome.created
                || save
                    .resume_from
                    .is_some_and(|before| before.save_id == current.save_id)
            {
                visits = save.visits;
            }
        }
        self.install_save(outcome, resume, visits);
    }

    fn install_save(
        &mut self,
        outcome: SaveOutcome,
        resume: Option<ReadingPosition>,
        visits: ReadingProgress,
    ) {
        let record = outcome.record;
        let id = record.paper.id.clone();
        let save_id = record.save_id;
        if let Some(position) = resume
            && position != record.position
        {
            let request = Request::AdvancePosition(record.clone(), position);
            self.submit_position_update(&id, position, request);
        }

        self.saved.insert(record);
        self.refresh_browser();

        if outcome.created {
            self.new_bookmarks.push(id.clone());
            if self.queue.is_finished(&id) {
                self.queue_job(QueueJob::Refresh);
            }
        }

        // Only visits during this save can start new coverage. Failed writes belong to the old bookmark.
        self.discard_replaced_progress(&id, save_id);
        self.keep_visits(&id, save_id, visits);
        if self.pending_progress.contains_key(&id) {
            self.submit_progress(&id, save_id);
        }
    }

    fn keep_visits(&mut self, id: &PaperId, save_id: uuid::Uuid, visits: ReadingProgress) {
        if visits.viewed.is_empty() {
            return;
        }

        let pending = self
            .pending_progress
            .entry(id.clone())
            .or_insert_with(|| PendingProgress {
                save_id,
                ..Default::default()
            });
        if pending.save_id == save_id {
            pending.pages.page_count = visits.page_count;
            pending.pages.viewed.extend(visits.viewed);
        }
    }

    fn record_save_failure(
        &mut self,
        id: PaperId,
        kind: Option<SaveKind>,
        position: Option<ReadingPosition>,
        error: &str,
    ) {
        let failure = if kind == Some(SaveKind::Note) {
            WriteError::NoteMembership(position)
        } else {
            WriteError::Save(format!("Bookmark failed: {error}"))
        };
        self.write_errors.insert(id, failure);
    }

    pub(super) fn note_membership_failed(&self, id: &PaperId) -> bool {
        matches!(
            self.write_errors.get(id),
            Some(WriteError::NoteMembership(_))
        )
    }

    pub(super) fn needs_note_membership(&self, id: &PaperId) -> bool {
        self.saved.position(id).is_none()
            && !self.removing.contains(id)
            && !self.note_membership_failed(id)
    }

    pub(super) fn note_membership_pending(&self, id: &PaperId) -> bool {
        self.pending
            .get(id)
            .is_some_and(|save| save.kind == SaveKind::Note)
    }

    pub(super) fn notes_waiting_for_membership(&self) -> Vec<PaperId> {
        self.pending
            .iter()
            .filter(|(_, save)| save.kind == SaveKind::Note)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) fn saving(&self, id: &PaperId) -> bool {
        self.pending.contains_key(id)
    }

    pub(super) fn has_positions_waiting_for_membership(&self) -> bool {
        self.pending.iter().any(|(id, save)| {
            save.position_after_save.is_some()
                || !save.visits.viewed.is_empty()
                || self.pending_progress.contains_key(id)
        })
    }

    pub(super) fn can_remove(&self, id: &PaperId) -> bool {
        self.membership_is_current()
            && !self.removing.contains(id)
            && !self.pending.contains_key(id)
    }

    fn membership_is_current(&self) -> bool {
        !self.loading && self.load_error.is_none()
    }

    pub(super) fn remove(&mut self, id: PaperId, expected: RemovalConsent) {
        if self.send(Request::Remove(id.clone(), expected)) {
            self.removing.insert(id);
            self.removal_error = None;
        } else {
            let message = format!("Could not remove {id}: {WORKER_UNAVAILABLE}");
            self.removal_error = Some((id, message));
        }
    }

    fn finish_load(&mut self, result: io::Result<SavedPapers>) {
        self.loading = false;

        if std::mem::take(&mut self.refresh_after_load) {
            self.load();
        } else {
            self.reconcile_load(result);
        }
    }

    fn reconcile_load(&mut self, result: io::Result<SavedPapers>) {
        match result {
            Ok(saved) => {
                if !self.initialized {
                    self.initial_empty =
                        saved.entries().is_empty() && saved.unreadable_records() == 0;
                }

                self.positions.retain(|id, position| {
                    // A read can finish ahead of a newly queued write. Keep its local
                    // value until the worker acknowledges it and a later read sees disk.
                    let writing = self.pending.contains_key(id) || position.updates_in_flight > 0;
                    let failed = self.write_errors.contains_key(id);
                    writing || (failed && saved.position(id).is_some())
                });
                self.pending_progress.retain(|id, pending| {
                    self.pending.contains_key(id)
                        || saved
                            .record(id)
                            .is_some_and(|record| record.save_id == pending.save_id)
                });
                self.saved = saved;
                self.refresh_browser();
                if let Some(bookmark) = self.restore_bookmark.take() {
                    self.browser.restore_bookmark(bookmark, &self.saved);
                }
                self.initialized = true;
                self.load_error = None;
            }
            Err(error) => self.load_error = Some(format!("Could not load saved papers: {error}")),
        }
    }

    fn forget_membership(&mut self, id: &PaperId) {
        self.saved.remove(id);
        self.refresh_browser();

        // A queued write can target an edition that another session has just re-saved.
        if !self.pending.contains_key(id) {
            self.pending_progress.remove(id);
            if !self.position_update_pending(id) {
                self.positions.remove(id);
            }
        }
    }

    fn refresh_browser(&mut self) {
        self.browser.refresh(&self.saved);

        if self.saved_count() == 0 && self.saved.unreadable_records() == 0 {
            self.subject_picker = None;
            self.search = None;
            self.browser.filter(Filters::default(), &self.saved);
            return;
        }

        if let Some(picker) = &mut self.subject_picker {
            picker.refresh_saved_subjects(self.browser.subjects());
        }
    }

    pub(super) fn load_chat(&mut self, id: &PaperId, page_count: usize, refresh: bool) {
        if self.saved.position(id).is_none() {
            return;
        }

        let should_load = self
            .chat_checkpoints
            .get(id)
            .is_none_or(|checkpoint| checkpoint.should_load(refresh));
        if !should_load {
            return;
        }

        let loading = self.send(Request::LoadChat(id.clone(), page_count));
        let checkpoint = self.chat_checkpoints.entry(id.clone()).or_default();
        checkpoint.loading = loading;

        if !loading {
            let message = format!("Could not load saved chat: {WORKER_UNAVAILABLE}");
            checkpoint.error = Some(ChatError::Load(message));
        }
    }

    pub(super) fn chat_needs_reload(&self, id: &PaperId) -> bool {
        self.chat_checkpoints
            .get(id)
            .is_some_and(ChatCheckpoint::needs_reload)
    }

    fn finish_chat_load(
        &mut self,
        id: &PaperId,
        result: io::Result<Vec<CompletedTurn>>,
    ) -> Option<Vec<CompletedTurn>> {
        let checkpoint = self.chat_checkpoints.entry(id.clone()).or_default();
        checkpoint.loading = false;

        match result {
            Ok(turns) => {
                checkpoint.loaded = true;
                checkpoint.persisted_turns = turns.len();
                checkpoint.failed_bookmark = None;
                checkpoint.error = None;
                Some(turns)
            }
            Err(error) => {
                let message = format!("Could not load saved chat: {error}");
                checkpoint.error = Some(ChatError::Load(message));
                None
            }
        }
    }

    fn finish_chat_checkpoint(&mut self, id: PaperId, result: io::Result<usize>) {
        // A turn can finish during removal. The worker checks membership before writing it.
        if self.saved.position(&id).is_none() {
            return;
        }

        let original = self.saved.record(&id).map(BookmarkPosition::from);
        let checkpoint = self.chat_checkpoints.entry(id).or_default();

        match result {
            Ok(count) => {
                checkpoint.persisted_turns = count.max(checkpoint.persisted_turns);
                checkpoint.failed_bookmark = None;
                checkpoint.error = None;
            }
            Err(error) => {
                let message = format!("Could not save chat: {error}");
                checkpoint.error = if error.kind() == io::ErrorKind::AlreadyExists {
                    Some(ChatError::Conflict(message))
                } else {
                    checkpoint.failed_bookmark = checkpoint.failed_bookmark.or(original);
                    Some(ChatError::Write(message))
                };
            }
        }
    }

    pub(super) fn persisted_chat_turns(&self, id: &PaperId) -> usize {
        self.chat_checkpoints
            .get(id)
            .map_or(0, |checkpoint| checkpoint.persisted_turns)
    }

    pub(super) fn checkpoint_chat(&mut self, id: &PaperId, turns: &[CompletedTurn]) {
        let saved_or_saving = self.saved.position(id).is_some() || self.pending.contains_key(id);
        if !saved_or_saving || turns.len() <= self.persisted_chat_turns(id) {
            return;
        }

        let waiting_for_history = self
            .chat_checkpoints
            .get(id)
            .is_some_and(|checkpoint| checkpoint.loading || checkpoint.needs_reload());
        if waiting_for_history {
            return;
        }

        if !self.send(Request::CheckpointChat(id.clone(), turns.to_vec())) {
            let original = self.saved.record(id).map(BookmarkPosition::from);
            let message = format!("Could not save chat: {WORKER_UNAVAILABLE}");
            let checkpoint = self.chat_checkpoints.entry(id.clone()).or_default();
            checkpoint.failed_bookmark = checkpoint.failed_bookmark.or(original);
            checkpoint.error = Some(ChatError::Write(message));
        }
    }

    pub(super) fn update_position(&mut self, id: &PaperId, position: ReadingPosition) {
        if let Some(save) = self.pending.get_mut(id) {
            // A preview can advance while its membership write is blocked.
            save.position_after_save = Some(position);
            return;
        }

        if self.saved.position(id).is_none()
            && let Some(WriteError::NoteMembership(latest)) = self.write_errors.get_mut(id)
        {
            *latest = Some(position);
            return;
        }

        let Some(record) = self.saved.record(id) else {
            return;
        };
        if self.position(id) == position {
            return;
        }

        let request = Request::UpdatePosition(id.clone(), record.save_id, position);
        self.submit_position_update(id, position, request);
    }

    /// Returns true once the visit belongs to a known bookmark.
    pub(super) fn record_page(&mut self, id: &PaperId, page: usize, page_count: usize) -> bool {
        if let Some(save) = self.pending.get_mut(id) {
            save.visits.page_count = page_count;
            save.visits.viewed.insert(page);
            return false;
        }

        let Some(saved) = self.saved.record(id) else {
            return false;
        };
        if saved.progress.viewed.contains(&page) {
            return true;
        }

        let save_id = saved.save_id;
        self.discard_replaced_progress(id, save_id);
        let pending = self.pending_progress.entry(id.clone()).or_default();
        pending.save_id = save_id;
        pending.pages.page_count = page_count;
        pending.pages.viewed.insert(page);
        self.submit_progress(id, save_id);
        true
    }

    fn discard_replaced_progress(&mut self, id: &PaperId, save_id: uuid::Uuid) {
        if self
            .pending_progress
            .get(id)
            .is_some_and(|pending| pending.save_id != save_id)
        {
            self.pending_progress.remove(id);
        }
    }

    fn submit_progress(&mut self, id: &PaperId, save_id: uuid::Uuid) {
        let request = Request::RecordPages {
            id: id.clone(),
            save_id,
            pages: self.pending_progress[id].pages.clone(),
        };
        if !self.send(request) {
            let error = io::Error::other(WORKER_UNAVAILABLE);
            self.finish_progress_update(id.clone(), save_id, Err(error));
        }
    }

    fn finish_progress_update(
        &mut self,
        id: PaperId,
        save_id: uuid::Uuid,
        result: io::Result<ProgressUpdate>,
    ) {
        let Some(pending) = self.pending_progress.get_mut(&id) else {
            return;
        };
        if pending.save_id != save_id || self.pending.contains_key(&id) {
            return;
        }

        match result {
            Ok(ProgressUpdate::Recorded(progress)) => {
                // A later visit can be in flight while an earlier write is acknowledged.
                pending
                    .pages
                    .viewed
                    .retain(|page| !progress.viewed.contains(page));
                if pending.pages.viewed.is_empty() {
                    self.pending_progress.remove(&id);
                }
                if let Some(current) = self.saved.progress_mut(&id) {
                    *current = progress;
                }
                if self.queue.is_finished(&id) {
                    self.queue_job(QueueJob::Refresh);
                }
            }
            Ok(ProgressUpdate::Finished) => {
                self.pending_progress.remove(&id);
                if !self.queue.is_finished(&id) {
                    self.queue_job(QueueJob::Refresh);
                }
            }
            Ok(ProgressUpdate::BookmarkChanged) => {
                self.pending_progress.remove(&id);
                self.queue_job(QueueJob::Refresh);
            }
            Err(error) => {
                pending.error = Some(format!("Could not save reading progress: {error}"));
            }
        }
    }

    fn submit_position_update(
        &mut self,
        id: &PaperId,
        position: ReadingPosition,
        request: Request,
    ) {
        let confirmed = match &request {
            Request::AdvancePosition(record, _) => Some(BookmarkPosition::from(record)),
            _ => self.saved.record(id).map(BookmarkPosition::from),
        };
        let sent = self.send(request);
        let local = self.positions.entry(id.clone()).or_default();
        if local.updates_in_flight == 0 {
            local.confirmed = confirmed;
        }
        local.latest = position;

        if sent {
            local.updates_in_flight += 1;
        } else {
            let message = format!("Could not save reading position: {WORKER_UNAVAILABLE}");
            self.write_errors
                .insert(id.clone(), WriteError::Position(message));
        }
    }

    fn position_update_pending(&self, id: &PaperId) -> bool {
        self.positions
            .get(id)
            .is_some_and(|position| position.updates_in_flight > 0)
    }

    fn finish_position_advance(&mut self, id: PaperId, record: SavedPaper) {
        self.finish_position_update(id.clone(), Ok(record.position));
        if !self.pending.contains_key(&id) && !self.position_update_pending(&id) {
            self.positions.remove(&id);
        }

        self.discard_replaced_progress(&id, record.save_id);
        self.saved.insert(record);
        self.refresh_browser();
    }

    fn finish_position_update(&mut self, id: PaperId, result: io::Result<ReadingPosition>) {
        self.acknowledge_position_update(&id);
        match result {
            Ok(position) => {
                if let Some(local) = self.positions.get_mut(&id)
                    && let Some(confirmed) = &mut local.confirmed
                {
                    let previous = *confirmed;
                    confirmed.position = position;

                    if let Some(save) = self.pending.get_mut(&id)
                        && save.resume_from == Some(previous)
                    {
                        save.resume_from = Some(*confirmed);
                    }

                    if let Some(chat) = self.chat_checkpoints.get_mut(&id)
                        && chat.failed_bookmark == Some(previous)
                    {
                        chat.failed_bookmark = Some(*confirmed);
                    }
                }

                self.saved.confirm_position(&id, position);
                if matches!(self.write_errors.get(&id), Some(WriteError::Position(_))) {
                    self.write_errors.remove(&id);
                }
            }
            Err(error) => {
                // The position write was queued before Save, but failed after submission.
                if let Some(save) = self.pending.get_mut(&id)
                    && let Some(local) = self.positions.get(&id)
                    && local.confirmed.is_some()
                    && save.resume_from == local.confirmed
                {
                    save.position_after_save.get_or_insert(local.latest);
                }

                let message = format!("Could not save reading position: {error}");
                self.write_errors.insert(id, WriteError::Position(message));
            }
        }
    }

    fn acknowledge_position_update(&mut self, id: &PaperId) {
        if let Some(position) = self.positions.get_mut(id) {
            position.updates_in_flight -= 1;
        }
    }

    pub(super) fn save_status(&self, id: &PaperId) -> Option<&'static str> {
        if self.saving(id) {
            Some("Saving…")
        } else if self.removing.contains(id) {
            Some(REMOVING_STATUS)
        } else if self.saved.position(id).is_some() {
            Some(SAVED_STATUS)
        } else {
            None
        }
    }

    pub(super) fn observe_cached_pdf(&mut self, id: &PaperId, path: PathBuf, now: Instant) {
        let previous = self.cached_pdf.as_ref().filter(|check| &check.id == id);
        if previous
            .is_some_and(|check| now.duration_since(check.checked_at) < PDF_AVAILABILITY_INTERVAL)
        {
            return;
        }

        let exists = previous.and_then(|check| check.exists);
        if self.send(Request::CheckCachedPdf(id.clone(), path)) {
            self.cached_pdf = Some(CachedPdfCheck {
                id: id.clone(),
                checked_at: now,
                exists,
            });
        }
    }

    pub(super) fn browse_save_status(&self, id: &PaperId) -> Option<&'static str> {
        let status = self.save_status(id)?;
        let needs_pdf = self
            .cached_pdf
            .as_ref()
            .is_some_and(|check| &check.id == id && check.exists == Some(false));
        if id.has_pdf() && status == SAVED_STATUS && needs_pdf {
            Some("Saved. PDF downloads on open")
        } else {
            Some(status)
        }
    }

    pub(super) fn membership_error(&self, id: &PaperId) -> Option<&str> {
        match self.write_errors.get(id) {
            Some(WriteError::Save(message)) => Some(message),
            Some(WriteError::NoteMembership(_)) => Some(NOTE_MEMBERSHIP_ERROR),
            _ => None,
        }
    }

    pub(super) fn write_error(&self, id: &PaperId) -> Option<&str> {
        if self.note_membership_failed(id) {
            return Some(NOTE_MEMBERSHIP_ERROR);
        }
        if let Some(WriteError::Save(message) | WriteError::Position(message)) =
            self.write_errors.get(id)
        {
            return Some(message);
        }
        if let Some(error) = self
            .pending_progress
            .get(id)
            .and_then(|pending| pending.error.as_deref())
        {
            return Some(error);
        }

        match self.chat_checkpoints.get(id)?.error.as_ref()? {
            ChatError::Load(message) | ChatError::Conflict(message) | ChatError::Write(message) => {
                Some(message)
            }
        }
    }

    fn load(&mut self) {
        if self.loading {
            return;
        }

        self.loading = self.send(Request::Load);
        if !self.loading {
            self.load_error = Some(format!("Could not load saved papers: {WORKER_UNAVAILABLE}"));
        }
    }

    pub(super) fn send(&self, request: Request) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.requests.send(request).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arxiv::parse_feed;
    use crate::workspace::research::ResearchStore;
    use std::fs;
    use std::time::Duration;

    fn page_read(page: usize, page_count: usize) -> ReadingProgress {
        ReadingProgress {
            page_count,
            viewed: [page].into(),
        }
    }

    #[test]
    fn unique_pages_survive_resume_writes_and_never_recreate_removed_editions() {
        let directory = tempfile::tempdir().unwrap();
        let library = Library::new(directory.path().to_owned());
        let other_session = Library::new(directory.path().to_owned());
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let paper = parse_feed(feed).unwrap().remove(0);
        let id = paper.id.clone();
        let first = library.ensure_saved(paper.clone()).unwrap();
        let resume = ReadingPosition {
            page: 9,
            ..ReadingPosition::default()
        };

        let reader = ResearchStore::new(directory.path().to_owned());
        let other_reader = ResearchStore::new(directory.path().to_owned());
        reader
            .record_pages(&id, first.save_id, &page_read(2, 10))
            .unwrap();
        other_session.advance_position_from(&first, resume).unwrap();
        other_reader
            .record_pages(&id, first.save_id, &page_read(7, 10))
            .unwrap();
        reader
            .record_pages(&id, first.save_id, &page_read(2, 10))
            .unwrap();

        let saved = library.load().unwrap();
        assert_eq!(saved.position(&id), Some(resume));
        let updated = library.save(paper, ReadingPosition::default()).unwrap();
        assert_eq!(updated.progress.page_count, 10);
        assert_eq!(updated.progress.viewed, [2, 7].into());

        library.remove(&id).unwrap();
        let outcome = other_reader
            .record_pages(&id, updated.save_id, &page_read(1, 10))
            .unwrap();
        assert_eq!(outcome, ProgressUpdate::BookmarkChanged);
        assert!(library.load().unwrap().entries().is_empty());
    }

    #[test]
    fn a_library_read_preserves_position_updates_queued_behind_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().to_owned();
        let library = Library::new(path.clone());
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let paper = parse_feed(feed).unwrap().remove(0);
        let id = paper.id.clone();
        let old = ReadingPosition::default();
        let next = ReadingPosition { page: 2, ..old };
        let latest = ReadingPosition { page: 3, ..old };
        let worker_deadline = Duration::from_secs(5);
        library.save(paper, old).unwrap();

        let mut dashboard = Dashboard::new(
            path.clone(),
            PaneSizes::path(&path),
            PaneSizes::default(),
            PdfCache::new(path.join("pdf")),
        )
        .unwrap();
        let replies = &dashboard.worker.as_ref().unwrap().replies;
        let Reply::Loaded(initial) = replies.recv_timeout(worker_deadline).unwrap() else {
            panic!("Expected the initial library read");
        };
        let Reply::Queue(queue) = replies.recv_timeout(worker_deadline).unwrap() else {
            panic!("Expected the initial reading queue read");
        };
        dashboard.finish_load(initial);
        dashboard.queue.finish(*queue);

        dashboard.refresh();
        dashboard.update_position(&id, next);
        dashboard.update_position(&id, latest);

        let replies = &dashboard.worker.as_ref().unwrap().replies;
        let Reply::Loaded(before_updates) = replies.recv_timeout(worker_deadline).unwrap() else {
            panic!("Expected the refresh read before the position writes");
        };
        assert_eq!(before_updates.as_ref().unwrap().position(&id), Some(old));
        dashboard.finish_load(before_updates);
        assert_eq!(dashboard.position(&id), latest);

        let deadline = Instant::now() + worker_deadline;
        while dashboard.position_update_pending(&id) {
            dashboard.poll(false, |_, _| {});
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(dashboard.saved.position(&id), Some(latest));
    }

    #[test]
    fn stale_reader_movement_cannot_overwrite_a_recreated_bookmark() {
        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, mut paper) = recovery_reader(profile.path());
        let id = paper.id.clone();
        library.remove(&id).unwrap();

        paper.title = "Independent replacement".into();
        let replacement = library
            .save(
                paper,
                ReadingPosition {
                    page: 9,
                    pdf_scroll_row: 12,
                    pdf_scroll_page_rows: 80,
                },
            )
            .unwrap();

        for page in [2, 3] {
            reader.update_position(
                &id,
                ReadingPosition {
                    page,
                    ..Default::default()
                },
            );
        }
        drain_recovery(&mut reader, &id);

        assert_eq!(
            library.load().unwrap().entries(),
            std::slice::from_ref(&replacement)
        );
        assert_eq!(reader.position(&id), replacement.position);
        assert_eq!(reader.saved.record(&id), Some(&replacement));
    }

    #[test]
    fn reading_progress_honors_another_windows_finish_before_the_write() {
        use crate::workspace::research::QueueCommand;

        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, paper) = recovery_reader(profile.path());
        let id = paper.id;
        let store = ResearchStore::new(profile.path().to_owned());
        store
            .apply_queue(QueueCommand::Add {
                id: id.clone(),
                queued_at: time::OffsetDateTime::UNIX_EPOCH,
                opened_at: None,
            })
            .unwrap();
        store.apply_queue(QueueCommand::Finish(id.clone())).unwrap();
        assert!(!reader.queue.is_finished(&id));

        reader.record_page(&id, 2, 10);
        drop(reader);

        assert!(store.load_queue().unwrap().is_finished(&id));
        let saved = library.load().unwrap();
        assert!(saved.record(&id).unwrap().progress.viewed.is_empty());
    }

    #[test]
    fn a_failed_visit_does_not_follow_a_replacement_discovered_by_a_page_turn() {
        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, paper) = recovery_reader(profile.path());
        let id = paper.id.clone();
        fail_page_write(&mut reader, profile.path(), &id);

        library.remove(&id).unwrap();
        let replacement = library.ensure_saved(paper).unwrap();
        reader.update_position(
            &id,
            ReadingPosition {
                page: 3,
                ..Default::default()
            },
        );
        drain_recovery(&mut reader, &id);
        assert_eq!(reader.saved.record(&id), Some(&replacement));

        reader.record_page(&id, 3, 10);
        drop(reader);

        let saved = library.load().unwrap();
        assert_eq!(saved.record(&id).unwrap().progress.viewed, [3].into());
    }

    #[test]
    fn a_queue_add_after_unlink_does_not_replay_failed_progress() {
        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, paper) = recovery_reader(profile.path());
        let id = paper.id.clone();
        fail_page_write(&mut reader, profile.path(), &id);
        let store = ResearchStore::new(profile.path().to_owned());
        store.unlink_saved(&id).unwrap();

        reader.queue_job(QueueJob::SaveAndAdd {
            paper: Box::new(paper),
            opened_at: None,
            initial_position: None,
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !reader.queue.contains(&id) {
            reader.poll(false, |_, _| {});
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(reader);

        assert_eq!(store.load_queue().unwrap().up_next()[0].id, id);
        let saved = library.load().unwrap();
        assert!(saved.record(&id).unwrap().progress.viewed.is_empty());
    }

    #[test]
    fn recreating_a_bookmark_counts_only_visits_during_the_new_save() {
        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, paper) = recovery_reader(profile.path());
        let id = paper.id.clone();
        fail_page_write(&mut reader, profile.path(), &id);
        ResearchStore::new(profile.path().to_owned())
            .unlink_saved(&id)
            .unwrap();

        reader.save(paper, ReadingPosition::default());
        reader.record_page(&id, 3, 10);
        drain_recovery(&mut reader, &id);
        drop(reader);

        let saved = library.load().unwrap();
        assert_eq!(saved.record(&id).unwrap().progress.viewed, [3].into());
    }

    #[test]
    fn progress_retry_keeps_the_failed_page_when_the_next_page_succeeds() {
        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, paper) = recovery_reader(profile.path());
        let id = paper.id.clone();
        fail_page_write(&mut reader, profile.path(), &id);
        reader.record_page(&id, 3, 10);
        reader.save(paper, ReadingPosition::default());
        drain_recovery(&mut reader, &id);
        drop(reader);

        let saved = library.load().unwrap();
        let progress = &saved.record(&id).unwrap().progress;
        assert_eq!(progress.viewed, [2, 3].into());
        assert_eq!(progress.page_count, 10);
    }

    fn fail_page_write(reader: &mut Dashboard, path: &std::path::Path, id: &PaperId) {
        let lock = path.join(".lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();

        reader.record_page(id, 2, 10);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !reader
            .write_error(id)
            .is_some_and(|error| error.contains("reading progress"))
        {
            reader.poll(false, |_, _| {});
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }

        fs::remove_dir(lock).unwrap();
    }

    #[test]
    fn a_qualified_visit_during_chat_recovery_survives_the_original_viewed_cache() {
        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, paper) = recovery_reader(profile.path());
        let id = paper.id.clone();
        let save_id = reader.saved.record(&id).unwrap().save_id;
        let store = ResearchStore::new(profile.path().to_owned());
        store.record_pages(&id, save_id, &page_read(2, 10)).unwrap();
        reader.refresh();
        drain_recovery(&mut reader, &id);
        let cached = reader.saved.record(&id).unwrap();
        assert_eq!(cached.progress.viewed, [2].into());
        library.remove(&id).unwrap();

        // Submit the visit before the worker's save reply reaches the reader.
        reader.save(paper, ReadingPosition::default());
        reader.record_page(&id, 2, 10);
        drain_recovery(&mut reader, &id);
        drop(reader);

        let saved = library.load().unwrap();
        assert_eq!(saved.record(&id).unwrap().progress.viewed, [2].into());
    }

    #[test]
    fn a_stale_page_visit_cannot_write_to_a_replacement_bookmark() {
        let profile = tempfile::tempdir().unwrap();
        let (library, mut reader, paper) = recovery_reader(profile.path());
        let id = paper.id.clone();
        library.remove(&id).unwrap();
        let replacement = library.ensure_saved(paper).unwrap();

        reader.record_page(&id, 2, 10);
        drop(reader);

        assert_eq!(library.load().unwrap().entries(), &[replacement]);
    }

    #[test]
    fn movement_during_chat_recovery_only_advances_the_original_bookmark() {
        for replace in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let (library, mut dashboard, paper) = recovery_reader(directory.path());
            let start = ReadingPosition::default();
            let next = ReadingPosition { page: 2, ..start };

            if replace {
                library.remove(&paper.id).unwrap();
                library.save(paper.clone(), start).unwrap();
            }

            dashboard.save(paper.clone(), start);
            dashboard.update_position(&paper.id, next);
            drain_recovery(&mut dashboard, &paper.id);
            let expected = if replace { start } else { next };
            assert_eq!(library.load().unwrap().position(&paper.id), Some(expected));
        }
    }

    #[test]
    fn failed_chat_recovery_keeps_deferred_page_on_retry_only_for_original() {
        for replace in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let (library, mut dashboard, paper) = recovery_reader(directory.path());
            let start = ReadingPosition::default();
            let next = ReadingPosition { page: 2, ..start };
            let lock = directory.path().join(".lock");
            fs::remove_file(&lock).unwrap();
            fs::create_dir(&lock).unwrap();

            dashboard.save(paper.clone(), start);
            dashboard.update_position(&paper.id, next);
            dashboard.record_page(&paper.id, next.page, 10);
            drain_recovery(&mut dashboard, &paper.id);
            assert!(dashboard.membership_error(&paper.id).is_some());

            fs::remove_dir(lock).unwrap();
            if replace {
                library.remove(&paper.id).unwrap();
                library.save(paper.clone(), start).unwrap();
            }

            dashboard.save(paper.clone(), next);
            drain_recovery(&mut dashboard, &paper.id);
            drop(dashboard);

            let reopened = library.load().unwrap();
            let saved = reopened.record(&paper.id).unwrap();
            let expected = if replace { start } else { next };
            assert_eq!(saved.position, expected);
            if replace {
                assert!(saved.progress.viewed.is_empty());
            } else {
                assert_eq!(saved.progress, page_read(next.page, 10));
            }
        }
    }

    #[test]
    fn position_failure_reported_during_chat_recovery_is_retried() {
        let directory = tempfile::tempdir().unwrap();
        let (library, mut dashboard, paper) = recovery_reader(directory.path());
        let next = ReadingPosition {
            page: 2,
            ..ReadingPosition::default()
        };
        let lock = directory.path().join(".lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        dashboard.update_position(&paper.id, next);

        // Hold the worker reply until the reader has requested Save.
        let replies = &dashboard.worker.as_ref().unwrap().replies;
        let (id, error) = loop {
            match replies.recv_timeout(Duration::from_secs(5)).unwrap() {
                Reply::Queue(_) => continue,
                Reply::PositionUpdated(id, Err(error)) => break (id, error),
                _ => panic!("expected a position failure"),
            }
        };

        fs::remove_dir(lock).unwrap();
        dashboard.save(paper.clone(), next);
        dashboard.finish_position_update(id, Err(error));
        drain_recovery(&mut dashboard, &paper.id);

        assert_eq!(library.load().unwrap().position(&paper.id), Some(next));
    }

    #[test]
    fn refreshed_chat_recovery_does_not_advance_a_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let (library, mut dashboard, paper) = recovery_reader(directory.path());
        let start = ReadingPosition::default();
        library.remove(&paper.id).unwrap();
        let replacement = library.save(paper.clone(), start).unwrap();
        dashboard.refresh();
        drain_recovery(&mut dashboard, &paper.id);

        dashboard.save(paper.clone(), start);
        dashboard.update_position(&paper.id, ReadingPosition { page: 2, ..start });
        drain_recovery(&mut dashboard, &paper.id);
        assert_eq!(library.load().unwrap().entries(), &[replacement]);
    }

    #[test]
    fn movement_before_and_during_chat_recovery_keeps_the_last_page() {
        let directory = tempfile::tempdir().unwrap();
        let (library, mut dashboard, paper) = recovery_reader(directory.path());
        let start = ReadingPosition::default();
        let next = ReadingPosition { page: 2, ..start };
        let latest = ReadingPosition { page: 3, ..start };

        dashboard.update_position(&paper.id, next);
        dashboard.save(paper.clone(), next);
        dashboard.update_position(&paper.id, latest);
        drain_recovery(&mut dashboard, &paper.id);

        assert_eq!(library.load().unwrap().position(&paper.id), Some(latest));
    }

    #[test]
    fn refreshing_after_a_failed_write_does_not_retarget_the_retry() {
        let directory = tempfile::tempdir().unwrap();
        let (library, mut dashboard, paper) = recovery_reader(directory.path());
        let lock = directory.path().join(".lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();

        let start = ReadingPosition::default();
        let next = ReadingPosition { page: 2, ..start };
        dashboard.update_position(&paper.id, next);
        drain_recovery(&mut dashboard, &paper.id);
        assert!(matches!(
            dashboard.write_errors.get(&paper.id),
            Some(WriteError::Position(_))
        ));

        fs::remove_dir(lock).unwrap();
        library.remove(&paper.id).unwrap();
        let replacement = library.save(paper.clone(), start).unwrap();
        dashboard.refresh();
        drain_recovery(&mut dashboard, &paper.id);
        assert_eq!(dashboard.saved.record(&paper.id), Some(&replacement));

        dashboard.save(paper.clone(), next);
        drain_recovery(&mut dashboard, &paper.id);
        assert_eq!(library.load().unwrap().entries(), &[replacement]);
        assert_eq!(dashboard.position(&paper.id), start);
    }

    fn recovery_reader(path: &std::path::Path) -> (Library, Dashboard, Paper) {
        let library = Library::new(path.to_owned());
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let paper = parse_feed(feed).unwrap().remove(0);
        library.ensure_saved(paper.clone()).unwrap();

        let mut dashboard = Dashboard::new(
            path.to_owned(),
            PaneSizes::path(path),
            PaneSizes::default(),
            PdfCache::new(path.join("pdf")),
        )
        .unwrap();
        drain_recovery(&mut dashboard, &paper.id);
        assert!(dashboard.can_remove(&paper.id));
        dashboard.finish_chat_checkpoint(paper.id.clone(), Err(io::Error::other("busy")));
        (library, dashboard, paper)
    }

    fn drain_recovery(dashboard: &mut Dashboard, id: &PaperId) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while dashboard.loading
            || dashboard.pending.contains_key(id)
            || dashboard.position_update_pending(id)
        {
            dashboard.poll(false, |_, _| {});
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn movement_during_first_save_applies_only_to_membership_created_here() {
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let paper = parse_feed(feed).unwrap().remove(0);
        let id = &paper.id;
        let mut next_edition = paper.clone();
        let next_version = std::num::NonZeroU32::new(id.version().unwrap().get() + 1).unwrap();
        next_edition.id = PaperId::new(id.work_id(), next_version);

        let start = ReadingPosition::default();
        let intermediate = ReadingPosition { page: 2, ..start };
        let latest = ReadingPosition { page: 3, ..start };
        let competing_position = ReadingPosition {
            page: 9,
            pdf_scroll_row: 6,
            pdf_scroll_page_rows: 42,
        };
        let worker_deadline = Duration::from_secs(5);
        let poll_interval = Duration::from_millis(5);

        for competing_save in [false, true] {
            let profile = tempfile::tempdir().unwrap();
            let path = profile.path().to_owned();
            let library = Library::new(path.clone());
            let neighboring_record = library
                .save(next_edition.clone(), competing_position)
                .unwrap();

            let mut dashboard = Dashboard::new(
                path.clone(),
                PaneSizes::path(&path),
                PaneSizes::default(),
                PdfCache::new(path.join("pdf")),
            )
            .unwrap();
            let replies = &dashboard.worker.as_ref().unwrap().replies;
            let Reply::Loaded(initial) = replies.recv_timeout(worker_deadline).unwrap() else {
                panic!("Expected the initial library read");
            };
            dashboard.finish_load(initial);

            let other_record = if competing_save {
                let mut other_paper = paper.clone();
                other_paper.title = "Metadata from the other client".into();
                Some(library.save(other_paper, competing_position).unwrap())
            } else {
                None
            };

            dashboard.ensure_saved(paper.clone(), Some(start));
            dashboard.update_position(id, intermediate);
            dashboard.record_page(id, intermediate.page, 10);
            dashboard.update_position(id, latest);

            let deadline = Instant::now() + worker_deadline;
            while dashboard.pending.contains_key(id) {
                assert!(Instant::now() < deadline, "Membership remained pending");
                dashboard.poll(false, |_, _| {});
                std::thread::sleep(poll_interval);
            }
            drop(dashboard);

            let saved = library.load().unwrap();
            assert_eq!(saved.entries().len(), 2);
            assert!(saved.entries().contains(&neighboring_record));
            if let Some(other_record) = other_record {
                assert!(saved.entries().contains(&other_record));
            } else {
                assert_eq!(saved.position(id), Some(latest));
                assert_eq!(
                    saved.record(id).unwrap().progress.viewed,
                    [intermediate.page].into()
                );
            }
        }
    }

    #[test]
    fn discovery_count_does_not_block_movement_during_first_save() {
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let mut paper = parse_feed(feed).unwrap().remove(0);
        paper.id = PaperId::openalex("W123", &"a".repeat(64)).unwrap();
        paper.publication = Some(Box::new(crate::paper::Publication {
            cited_by_count: Some(0),
            doi: Some("10.1234/example".into()),
            ..Default::default()
        }));

        let profile = tempfile::tempdir().unwrap();
        let library = Library::new(profile.path().to_owned());
        let initial = ReadingPosition::default();
        let latest = ReadingPosition { page: 3, ..initial };
        let written = library.ensure_saved_at(paper, initial).unwrap();
        library
            .advance_position_from(&written.record, latest)
            .unwrap();

        let saved = library.load().unwrap();
        assert_eq!(saved.position(&written.record.paper.id), Some(latest));
        let publication = written.record.paper.publication.unwrap();
        assert_eq!(publication.cited_by_count, None);
        assert_eq!(publication.doi.as_deref(), Some("10.1234/example"));
    }

    #[test]
    fn retry_preserves_another_windows_progress_on_the_same_bookmark() {
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let paper = parse_feed(feed).unwrap().remove(0);
        let profile = tempfile::tempdir().unwrap();
        let library = Library::new(profile.path().to_owned());
        let other_window = Library::new(profile.path().to_owned());

        let initial = ReadingPosition::default();
        let original = library.save(paper, initial).unwrap();
        let competing = ReadingPosition { page: 9, ..initial };
        other_window
            .update_position(&original.paper.id, competing)
            .unwrap();

        let retry = ReadingPosition { page: 3, ..initial };
        let current = library
            .advance_position_from(&original, retry)
            .unwrap()
            .unwrap();

        assert_eq!(current.position, competing);
        assert_eq!(library.load().unwrap().entries(), &[current]);
    }

    #[test]
    fn first_save_movement_keeps_a_record_changed_before_the_position_write() {
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let paper = parse_feed(feed).unwrap().remove(0);
        let profile = tempfile::tempdir().unwrap();
        let library = Library::new(profile.path().to_owned());
        let other_client = Library::new(profile.path().to_owned());
        let initial = ReadingPosition::default();
        let latest = ReadingPosition { page: 3, ..initial };
        let competing_position = ReadingPosition {
            page: 9,
            pdf_scroll_row: 6,
            pdf_scroll_page_rows: 42,
        };

        let written = library.ensure_saved_at(paper.clone(), initial).unwrap();
        let competing = other_client.save(paper, competing_position).unwrap();
        let current = library
            .advance_position_from(&written.record, latest)
            .unwrap();

        assert_eq!(current.as_ref(), Some(&competing));
        assert_eq!(library.load().unwrap().entries(), &[competing]);
    }

    #[test]
    fn a_turn_completed_during_a_failed_removal_is_checkpointed() {
        let directory = tempfile::tempdir().unwrap();
        let library = Library::new(directory.path().to_owned());
        let chats = ConversationStorage::new(directory.path());
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let paper = parse_feed(feed).unwrap().remove(0);
        let id = paper.id.clone();
        library.save(paper, ReadingPosition::default()).unwrap();

        let saved = library.load().unwrap();
        let sizes_path = PaneSizes::path(directory.path());
        let worker = LibraryWorker::start(
            library,
            chats,
            sizes_path,
            PaneSizes::default(),
            PdfCache::new(directory.path().join("pdf")),
        )
        .unwrap();
        let mut dashboard = Dashboard::default();
        dashboard.saved = saved;
        dashboard.worker = Some(worker);

        // Only the membership write fails. The separate conversation store is writable.
        let lock = directory.path().join(".lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(lock).unwrap();
        let turn = CompletedTurn {
            question: "Which page has the figure?".into(),
            answer: "The first page.".into(),
            cited_pages: vec![1],
        };

        let consent = RemovalConsent::new(&dashboard.saved.entries()[0], Default::default());
        dashboard.remove(id.clone(), consent);
        dashboard.checkpoint_chat(&id, std::slice::from_ref(&turn));
        drop(dashboard);

        let chats = ConversationStorage::new(directory.path());
        assert_eq!(chats.load(&id).unwrap(), [turn]);
    }
}
