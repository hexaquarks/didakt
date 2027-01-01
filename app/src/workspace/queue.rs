use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};

use crossterm::event::{KeyCode, MouseEvent};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::Line,
};
use time::OffsetDateTime;

use crate::{
    library::{SaveOutcome, SavedPapers},
    paper::{Paper, PaperId},
    scrollbar::ListScroll,
    theme,
};

use super::{
    Focus, Workspace,
    actions::Source,
    input::{is_list_navigation, move_list_selection},
    keybindings::REMOVE_PAPER_KEY,
    library::{Dashboard, search::Search},
    library_worker::Request,
    navigation::ReaderOrigin,
    queue_worker::{QueueJob, QueuePdfStatus, QueueReply},
    research::{MoveDirection, QueueOutcome, QueueUndo, ReadingQueue},
    sidebar::Destination,
};

mod filter;
mod rows;

pub(super) const TITLE: &str = "Reading queue";

const HEADING_ROWS: u16 = 2;

#[derive(Default)]
pub(super) struct QueueView {
    queue: ReadingQueue,
    pdfs: RefCell<VisiblePdfs>,
    paper_ids: Vec<PaperId>,
    reading_count: usize,
    repeated_titles: HashSet<String>,
    selected: usize,
    query: String,
    search: Option<Search<filter::Origin>>,
    hidden_selection: Option<PaperId>,
    undo: Option<(QueueUndo, PaperId)>,
    restore_selection: Option<PaperId>,
    offer_undo: bool,
    retry: Option<QueueJob>,
    open_retries: HashMap<PaperId, OffsetDateTime>,
    notice: Option<String>,
    add_retries: HashMap<PaperId, (&'static str, QueueJob)>,
    adding: HashSet<PaperId>,
    working: bool,
    loading: bool,
    geometry: RefCell<Geometry>,
}

#[derive(Default)]
struct VisiblePdfs {
    checked: HashMap<PaperId, QueuePdfStatus>,
    pending: Option<(Arc<PaperId>, Receiver<QueuePdfStatus>)>,
}

impl VisiblePdfs {
    fn update<'a>(
        &mut self,
        mut rows: impl Iterator<Item = &'a PaperId> + Clone,
        dashboard: &Dashboard,
    ) {
        let visible = |id: &PaperId| rows.clone().any(|row| row == id);
        self.checked.retain(|id, _| visible(id));

        if let Some((id, _)) = &self.pending {
            if visible(id) {
                return;
            }

            self.pending = None;
        }

        // Schedule one file per redraw so scrolling cannot queue a batch of expensive checks.
        let Some(next) = rows.find(|id| !self.checked.contains_key(*id)) else {
            return;
        };

        let id = Arc::new(next.clone());
        let (sender, receiver) = mpsc::channel();
        // A failed send disconnects the receiver, which poll reports as unavailable.
        dashboard.send(Request::CheckQueuePdf(Arc::downgrade(&id), sender));
        self.pending = Some((id, receiver));
    }

    fn poll(&mut self) -> bool {
        let Some((id, receiver)) = &self.pending else {
            return false;
        };

        let status = match receiver.try_recv() {
            Ok(status) => status,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => QueuePdfStatus::Unavailable,
        };

        self.checked.insert(id.as_ref().clone(), status);
        self.pending = None;
        true
    }
}

#[derive(Default)]
struct Geometry {
    controls: Vec<(Rect, FilterControl)>,
    hits: Vec<super::library::row::Hit>,
    obscured_selection: Option<usize>,
    pinned_count: usize,
    scroll: ListScroll,
}

#[derive(Clone, Copy)]
pub(super) enum FilterControl {
    Search,
    Clear,
}

pub(super) enum Action {
    Open(PaperId),
    Browse,
    Work(QueueJob),
}

fn repeated_reading_titles(saved: &SavedPapers, reading: &[&PaperId]) -> HashSet<String> {
    let mut repeated = HashSet::new();
    if reading.len() < 2 {
        return repeated;
    }

    let mut seen = HashSet::new();
    for id in reading {
        if let Some(record) = saved.record(id)
            && !seen.insert(&record.paper.title)
        {
            repeated.insert(record.paper.title.clone());
        }
    }

    repeated
}

impl QueueView {
    pub(super) fn hide_pdfs(&self) {
        *self.pdfs.borrow_mut() = VisiblePdfs::default();
    }

    pub(super) fn checking_pdf(&self) -> bool {
        self.pdfs.borrow().pending.is_some()
    }

    pub(super) fn poll_pdf(&mut self) -> bool {
        self.pdfs.get_mut().poll()
    }

    pub(super) fn up_next_count(&self) -> usize {
        self.queue.up_next().len()
    }

    pub(super) fn selected_id(&self) -> Option<&PaperId> {
        self.paper_ids.get(self.selected)
    }

    pub(super) fn select(&mut self, id: PaperId) {
        self.geometry.get_mut().scroll.reveal_selection();
        if let Some(index) = self.paper_ids.iter().position(|entry| *entry == id) {
            self.selected = index;
        } else {
            self.restore_selection = Some(id);
        }
    }

    pub(super) fn contains(&self, id: &PaperId) -> bool {
        self.active_since(id).is_some()
    }

    pub(super) fn active_since(&self, id: &PaperId) -> Option<OffsetDateTime> {
        self.queue.active_since(id)
    }

    pub(super) fn is_up_next(&self, id: &PaperId) -> bool {
        self.queue.up_next().iter().any(|entry| entry.id == *id)
    }

    pub(super) fn is_finished(&self, id: &PaperId) -> bool {
        self.queue.is_finished(id)
    }

    pub(super) fn depart(&mut self) {
        *self.pdfs.get_mut() = VisiblePdfs::default();
        self.search = None;
        self.offer_undo = false;
        self.undo = None;
        self.restore_selection = None;
        self.geometry.get_mut().clear();
    }

    pub(super) fn reconcile(&mut self, saved: &SavedPapers) {
        let previous = self
            .restore_selection
            .take()
            .or_else(|| self.selected_id().cloned());

        let query = self.query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let visible = |id: &&PaperId| {
            saved
                .record(id)
                .is_some_and(|entry| filter::matches(&entry.paper, &terms))
        };

        let mut ids: Vec<_> = self
            .queue
            .reading()
            .iter()
            .map(|paper| &paper.id)
            .filter(visible)
            .collect();
        self.reading_count = ids.len();
        self.repeated_titles = repeated_reading_titles(saved, &ids);

        ids.extend(
            self.queue
                .up_next()
                .iter()
                .map(|paper| &paper.id)
                .filter(visible),
        );

        if !self.paper_ids.iter().eq(ids.iter().copied()) {
            self.paper_ids = ids.into_iter().cloned().collect();
            let geometry = self.geometry.get_mut();
            *self.pdfs.get_mut() = VisiblePdfs::default();
            geometry.clear();
            geometry.scroll.reveal_selection();
        }

        // Retain the last selection through a temporarily empty search.
        let previous = previous.or_else(|| self.hidden_selection.take());
        if self.paper_ids.is_empty() && !self.query.is_empty() {
            self.hidden_selection = previous;
            self.selected = 0;
            return;
        }
        self.hidden_selection = None;
        let retained = previous
            .as_ref()
            .and_then(|id| self.paper_ids.iter().position(|entry| entry == id));
        if retained.is_none() {
            self.geometry.get_mut().scroll.reveal_selection();
        }
        self.selected =
            retained.unwrap_or_else(|| self.selected.min(self.paper_ids.len().saturating_sub(1)));
    }

    pub(super) fn begin(&mut self, job: &QueueJob) -> bool {
        match job {
            QueueJob::Opened(..) => true,
            QueueJob::SaveAndAdd { paper, .. } => self.adding.insert(paper.id.clone()),
            QueueJob::Refresh if !self.loading => {
                self.loading = true;
                if matches!(self.retry, Some(QueueJob::Refresh)) {
                    self.retry = None;
                    self.notice = None;
                }
                true
            }
            QueueJob::Refresh => false,
            _ if self.working => false,
            _ => {
                self.working = true;
                self.offer_undo = matches!(job, QueueJob::Finish(..) | QueueJob::Remove(..));
                true
            }
        }
    }

    pub(super) fn finish(&mut self, reply: QueueReply) -> Option<SaveOutcome> {
        let add = reply.job.add_target();
        if let Some(id) = add {
            self.adding.remove(id);
            if let Err(error) = &reply.result {
                let message = if reply.saved.is_some() {
                    "Bookmarked. Couldn’t add to queue. Retry."
                } else if error.kind() == std::io::ErrorKind::NotFound {
                    "Paper removed from Library. Retry."
                } else {
                    "Could not bookmark paper. Retry."
                };

                self.add_retries
                    .insert(id.clone(), (message, reply.job.clone()));
            } else {
                self.add_retries.remove(id);
            }
        }
        let is_add = add.is_some();
        let is_open = if let QueueJob::Opened(id, at) = &reply.job {
            if reply.result.is_err() {
                let pending = self.open_retries.entry(id.clone()).or_insert(*at);
                *pending = (*pending).max(*at);
            } else if self
                .open_retries
                .get(id)
                .is_some_and(|pending| pending <= at)
            {
                self.open_retries.remove(id);
            }
            true
        } else {
            false
        };
        let is_refresh = matches!(reply.job, QueueJob::Refresh);
        if is_refresh {
            self.loading = false;
        } else if !is_open && !is_add {
            self.working = false;
            self.retry = None;
            self.notice = None;
        }

        let snapshot = match reply.result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                if !is_open && !is_add {
                    self.notice = Some(match reply.job {
                        QueueJob::Refresh => format!("Could not load reading queue: {error}"),
                        _ => format!("Could not update reading queue: {error}"),
                    });
                    self.retry = Some(reply.job);
                }
                return reply.saved;
            }
        };

        if is_open && matches!(self.retry, Some(QueueJob::Refresh)) {
            self.retry = None;
            self.notice = None;
        }

        if let Some(id) = reply.job.add_target()
            && let Some(pending) = self.open_retries.get(id)
            && snapshot
                .queue
                .reading()
                .iter()
                .any(|entry| &entry.id == id && entry.last_opened >= *pending)
        {
            self.open_retries.remove(id);
        }

        self.queue = snapshot.queue;

        // Drop the old receiver too, so a late check cannot describe the refreshed queue.
        *self.pdfs.get_mut() = VisiblePdfs::default();

        match snapshot.outcome {
            QueueOutcome::UndoAvailable(token) => {
                if self.offer_undo
                    && let QueueJob::Finish(id, _) | QueueJob::Remove(id, _) = reply.job
                {
                    self.undo = Some((token, id));
                }
            }
            QueueOutcome::Conflict => {
                self.undo = None;
                self.notice = Some("Queue changed. Review queue.".into());
            }
            QueueOutcome::Changed => {
                if matches!(reply.job, QueueJob::Undo(_)) {
                    self.restore_selection = self.undo.take().map(|(_, id)| id);
                } else {
                    self.undo = None;
                }
            }
            QueueOutcome::Unchanged => {}
        }

        reply.saved
    }

    pub(super) fn add_notice(&self, id: &PaperId) -> Option<&str> {
        if self.adding.contains(id) {
            return Some("Adding to reading queue…");
        }

        self.add_retries.get(id).map(|(feedback, _)| *feedback)
    }

    pub(super) fn retry_opened(&self, id: &PaperId) -> Option<QueueJob> {
        self.open_retries
            .get(id)
            .map(|at| QueueJob::Opened(id.clone(), *at))
    }

    pub(super) fn retry_add(&self, id: &PaperId) -> Option<QueueJob> {
        self.add_retries.get(id).map(|(_, job)| job.clone())
    }

    fn retry_hidden(&self) -> bool {
        if self.query.is_empty() {
            return false;
        }

        match &self.retry {
            Some(QueueJob::Move(..)) => true,
            Some(QueueJob::Finish(id, _) | QueueJob::Remove(id, _)) => !self.paper_ids.contains(id),
            _ => false,
        }
    }

    pub(super) fn retry(&self) -> Option<QueueJob> {
        if self.working || self.retry_hidden() {
            return None;
        }

        if let Some(retry) = self
            .retry
            .as_ref()
            .filter(|job| !matches!(job, QueueJob::Refresh))
        {
            return Some(retry.clone());
        }
        let pending_open = self
            .selected_id()
            .and_then(|id| self.open_retries.get_key_value(id))
            .or_else(|| {
                self.open_retries
                    .iter()
                    .filter(|(id, _)| self.query.is_empty() || self.paper_ids.contains(id))
                    .max_by_key(|(id, at)| (**at, *id))
            });
        if let Some((id, at)) = pending_open {
            // An open can be recorded as soon as the worker finishes an existing refresh.
            return Some(QueueJob::Opened(id.clone(), *at));
        }

        (!self.loading).then(|| self.retry.clone()).flatten()
    }

    pub(super) fn move_available(&self, id: &PaperId, direction: MoveDirection) -> bool {
        // Moves swap neighbors in the stored queue, including hidden papers.
        if !self.query.is_empty() {
            return false;
        }

        let pending = self.queue.up_next();
        let Some(index) = pending.iter().position(|paper| paper.id == *id) else {
            return false;
        };

        match direction {
            MoveDirection::Earlier => index > 0,
            MoveDirection::Later => index + 1 < pending.len(),
        }
    }

    pub(super) fn key(&mut self, key: KeyCode) -> Option<Action> {
        if key == KeyCode::Char('/') && self.can_search() {
            self.start_search();
            return None;
        }
        if key == KeyCode::Char('r') {
            return self.retry().or(Some(QueueJob::Refresh)).map(Action::Work);
        }
        if key == KeyCode::Char('u') {
            return self
                .undo
                .as_ref()
                .map(|(token, _)| Action::Work(QueueJob::Undo(token.clone())));
        }

        let Some(id) = self.selected_id() else {
            return (key == KeyCode::Enter && self.can_browse()).then_some(Action::Browse);
        };
        let action = match key {
            KeyCode::Enter => Action::Open(id.clone()),
            KeyCode::Char('f') => {
                Action::Work(QueueJob::Finish(id.clone(), Some(self.active_since(id)?)))
            }
            KeyCode::Char(REMOVE_PAPER_KEY) => {
                Action::Work(QueueJob::Remove(id.clone(), self.active_since(id)?))
            }
            _ => {
                let geometry = self.geometry.get_mut();
                if key == KeyCode::End {
                    geometry.scroll.reveal_end();
                } else if is_list_navigation(key) {
                    geometry.scroll.reveal_selection();
                }

                let visible = geometry.hits.len().saturating_sub(geometry.pinned_count);
                self.selected =
                    move_list_selection(key, self.selected, self.paper_ids.len(), visible);
                return None;
            }
        };

        // Wheel scrolling can leave just the byline, or no part of the target, on screen.
        let geometry = self.geometry.get_mut();
        if geometry.obscured_selection == Some(self.selected) {
            geometry.scroll.reveal_selection();
            return None;
        }

        Some(action)
    }

    pub(super) fn has_search(&self) -> bool {
        self.searching() || !self.query.is_empty()
    }

    pub(super) fn filter_control(&self, point: Position) -> Option<FilterControl> {
        self.geometry
            .borrow()
            .controls
            .iter()
            .find(|(area, _)| area.contains(point))
            .map(|(_, control)| *control)
    }

    pub(super) fn cancel_drag(&mut self) {
        self.geometry.get_mut().scroll.cancel_drag();
    }

    /// Select the clicked row and report whether the pointer hit its Notes link.
    pub(super) fn click(&mut self, point: Position) -> bool {
        let geometry = self.geometry.get_mut();
        let Some(hit) = geometry.hits.iter().find(|hit| hit.area.contains(point)) else {
            return false;
        };

        self.search = None;
        self.selected = hit.index;
        geometry.scroll.reveal_selection();
        hit.notes.is_some_and(|area| area.contains(point))
    }

    pub(super) fn has_retry(&self) -> bool {
        self.retry().is_some()
    }

    pub(super) fn has_undo(&self) -> bool {
        self.undo.is_some()
    }

    pub(super) fn can_browse(&self) -> bool {
        self.query.is_empty() && self.paper_ids.is_empty() && !self.loading && !self.has_retry()
    }

    pub(super) fn show_invitation(&self, area: Rect) -> bool {
        self.can_browse()
            && !self.searching()
            && !self.has_undo()
            && area.width >= 28
            && area.height >= HEADING_ROWS + 8
    }

    pub(super) fn first_paper_action(&self, area: Rect) -> Option<Rect> {
        if !self.can_browse() || self.searching() || self.has_undo() {
            return None;
        }

        // Leave a blank line after the message and keep the last row free for notices.
        let offset = HEADING_ROWS + 2;
        if area.height <= offset + 1 {
            return None;
        }

        Some(Rect::new(area.x, area.y + offset, area.width, 1))
    }

    pub(super) fn scroll(&mut self, mouse: MouseEvent) -> bool {
        self.geometry
            .get_mut()
            .scroll
            .scroll_list(mouse, &mut self.selected)
    }

    fn visible_notice(&self) -> Option<&str> {
        // Returning from the reader can fail a refresh before the next draw.
        // Match Retry, which records pending opens ahead of a refresh.
        if matches!(self.retry(), Some(QueueJob::Opened(..))) {
            return Some("Could not record successful open");
        }

        if self.retry_hidden() {
            return Some("Clear search to retry queue update");
        }

        self.notice.as_deref()
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect, workspace: &Workspace, focused: bool) {
        let mut geometry = self.geometry.borrow_mut();
        geometry.hits.clear();
        geometry.obscured_selection = Some(self.selected);
        if area.is_empty() {
            self.hide_pdfs();
            geometry.clear();
            return;
        }

        let title = Line::styled(TITLE, theme::page_title(focused));
        let heading = Destination::ReadingQueue.heading(title, area.width);
        let title_width = heading.width() as u16;
        frame.render_widget(heading, area);

        let content = self.draw_filter(frame, area, title_width, focused, &mut geometry);
        let notice = self
            .visible_notice()
            .or_else(|| workspace.project_ui.feedback());
        let notice_rows = u16::from(notice.is_some() && content.height >= 2);
        let list = Rect {
            height: content.height.saturating_sub(notice_rows),
            ..content
        };
        if let Some(message) = notice
            && notice_rows > 0
        {
            let notice_area = Rect::new(content.x, list.bottom(), content.width, notice_rows);
            let style = if self.retry.is_some() || !self.open_retries.is_empty() {
                theme::muted().fg(theme::ERROR)
            } else {
                theme::muted()
            };
            frame.render_widget(Line::styled(message, style), notice_area);
        }

        if self.paper_ids.is_empty() {
            self.hide_pdfs();
            geometry.scroll.clear_geometry();
            if self.show_invitation(area) {
                super::empty::draw_header_rule(frame, area, 1, list);
                workspace.draw_invitation(frame, list);
                return;
            }
            let message = if self.loading {
                "Loading reading queue…"
            } else if matches!(self.retry, Some(QueueJob::Refresh)) {
                "Reading queue unavailable"
            } else if !self.query.is_empty() {
                "No matching queued papers"
            } else {
                "No papers in the queue"
            };
            let style = if self.retry.is_some() {
                theme::muted().fg(theme::ERROR)
            } else {
                theme::muted()
            };
            frame.render_widget(Line::styled(message, style), list);
            return;
        }

        self.draw_rows(frame, list, workspace, focused, &mut geometry);
    }
}

impl Geometry {
    fn clear(&mut self) {
        self.controls.clear();
        self.hits.clear();
        self.scroll.cancel_drag();
        self.scroll.clear_geometry();
    }
}

impl Workspace {
    pub(super) fn save_and_queue(&mut self, paper: Paper, opened_at: Option<OffsetDateTime>) {
        if !paper.id.has_pdf() {
            return;
        }
        self.queue_with_current_reader(QueueJob::SaveAndAdd {
            paper: Box::new(paper),
            opened_at,
            initial_position: None,
        });
    }

    pub(super) fn retry_queue_add(&mut self, id: &PaperId) {
        if let Some(job) = self.dashboard.queue.retry_add(id) {
            self.queue_with_current_reader(job);
        }
    }

    pub(super) fn queue_with_current_reader(&mut self, mut job: QueueJob) {
        if let QueueJob::SaveAndAdd {
            paper,
            opened_at,
            initial_position,
        } = &mut job
            && let Some(reader) = self.reader.as_ref()
            && reader.paper.id == paper.id
            && reader.document().is_some()
        {
            // Shortcut Browse leaves its reader and displayed position available.
            *opened_at = reader.opened_at.or(*opened_at);
            if let Some(displayed) = self.graphics.borrow().displayed_resume_position() {
                *initial_position = Some(displayed);
            }
        }

        // Adding to the queue can also retry a failed note bookmark.
        let note_retry = job
            .add_target()
            .filter(|id| self.dashboard.note_membership_failed(id))
            .filter(|id| !self.dashboard.note_membership_pending(id))
            .cloned();
        self.dashboard.queue_job(job);

        if let Some(id) = note_retry {
            self.checkpoint_chat(&id);
        }
    }

    pub(super) fn on_reading_queue(&self) -> bool {
        self.destination == super::sidebar::Destination::ReadingQueue
            && self.reader.is_none()
            && self.browse.is_none()
    }

    pub(super) fn queue_has_focus(&self) -> bool {
        self.on_reading_queue() && self.focus.get() == Focus::Content
    }

    pub(super) fn queue_shortcut_target(&self) -> Option<&PaperId> {
        if self.focus.get() != Focus::Content {
            return None;
        }

        self.content_queue_target()
    }

    pub(super) fn content_queue_target(&self) -> Option<&PaperId> {
        // The abstract still belongs to the selected paper, even though its
        // other actions are hidden while reading the abstract.
        let paper = if self.browse.is_some() {
            if !self.discovery.paper_has_focus() {
                return None;
            }
            self.discovery.selected_paper()?
        } else {
            let (paper, source) = self.action_target_for(Focus::Content)?;
            match source {
                Source::ReadingQueue(_) => return None,
                Source::ProjectPapers if self.destination == Destination::ManageProjects => {
                    return None;
                }
                Source::ReaderPdf
                    if matches!(self.reader_origin, Some(ReaderOrigin::ReadingQueue(_))) =>
                {
                    return None;
                }
                _ => paper,
            }
        };

        (paper.id.has_pdf() && self.dashboard.queue.contains(&paper.id)).then_some(&paper.id)
    }

    pub(super) fn open_selected_queue_entry(&mut self) {
        if let Some(id) = self.queue_shortcut_target().cloned() {
            self.open_queue_entry(id);
        }
    }

    pub(super) fn clear_queue_search(&mut self) {
        self.dashboard.queue.search = None;
        if !self.dashboard.queue.query.is_empty() {
            self.dashboard.queue.query.clear();
            self.dashboard.reconcile_queue();
        }
    }

    pub(super) fn open_queue_entry(&mut self, id: PaperId) {
        if self.show_reading_queue() {
            self.clear_queue_search();
            self.dashboard.queue.select(id);
        }
    }

    pub(super) fn show_reading_queue(&mut self) -> bool {
        if !self.prepare_paper_change() {
            return false;
        }

        self.dismiss_browse();
        self.reader_origin = None;
        self.reset_reader();
        self.destination = super::sidebar::Destination::ReadingQueue;
        self.dashboard.queue_job(QueueJob::Refresh);
        self.focus_pane(Focus::Content);
        true
    }

    pub(super) fn apply_queue_action(&mut self, action: Option<Action>) {
        match action {
            Some(Action::Open(id)) => {
                let paper = self
                    .dashboard
                    .saved()
                    .record(&id)
                    .map(|entry| entry.paper.clone());
                if let Some(paper) = paper
                    && self.prepare_paper_change()
                {
                    self.dashboard.queue.depart();
                    self.start_reader(paper, super::navigation::ReaderOrigin::ReadingQueue(id));
                }
            }
            Some(Action::Browse) if self.dashboard.empty() => self.show_discovery(),
            Some(Action::Browse) => {
                self.show_saved_papers();
            }
            Some(Action::Work(job)) => self.dashboard.queue_job(job),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io,
        num::NonZeroU32,
        thread,
        time::{Duration, Instant},
    };

    use crossterm::event::{KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::{
        library::Library,
        workspace::research::{QueueCommand, ResearchStore},
    };

    fn queue_workspace(root: &tempfile::TempDir, length: usize) -> Workspace {
        let directory = root.path().join("library");
        let library = Library::new(directory.clone());
        let store = ResearchStore::new(directory.clone());
        let feed = include_str!("../../tests/fixtures/arxiv/papers.xml");
        let mut paper = crate::arxiv::parse_feed(feed).unwrap().remove(0);
        paper.pdf_url.clear();

        for index in 0..length {
            paper.id = PaperId::new(format!("2501.{index:05}"), NonZeroU32::MIN);
            library.ensure_saved(paper.clone()).unwrap();
            store
                .apply_queue(QueueCommand::Add {
                    id: paper.id.clone(),
                    queued_at: OffsetDateTime::UNIX_EPOCH,
                    opened_at: None,
                })
                .unwrap();
        }

        let mut workspace = Workspace::with_profile(directory, root.path().join("pdf")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while workspace.dashboard.queue.up_next_count() != length {
            workspace.poll();
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        workspace
    }

    #[test]
    fn queue_validation_follows_visible_rows_and_discards_late_results() {
        const QUEUE_LENGTH: usize = 12;
        let root = tempfile::tempdir().unwrap();
        let mut workspace = queue_workspace(&root, QUEUE_LENGTH);
        assert!(!workspace.dashboard.queue.checking_pdf());
        assert!(workspace.dashboard.queue.pdfs.borrow().checked.is_empty());

        let deadline = Instant::now() + Duration::from_secs(5);

        assert!(workspace.show_reading_queue());
        let mut terminal = Terminal::new(TestBackend::new(55, 18)).unwrap();
        loop {
            workspace.poll();
            terminal.draw(|frame| workspace.draw(frame)).unwrap();
            let queue = &workspace.dashboard.queue;
            if !queue.loading && !queue.checking_pdf() {
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }

        let queue = &mut workspace.dashboard.queue;
        let last = queue.paper_ids.last().unwrap();
        let checked = &queue.pdfs.get_mut().checked;
        assert!(!checked.is_empty());
        assert!(checked.len() < QUEUE_LENGTH);
        assert!(!checked.contains_key(last));

        let (sender, receiver) = mpsc::channel();
        let pending = Arc::new(queue.paper_ids[0].clone());
        let request = Arc::downgrade(&pending);
        queue.pdfs.get_mut().pending = Some((pending, receiver));

        let toggle_tree = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        assert!(workspace.handle_key(toggle_tree).is_continue());
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert!(workspace.dashboard.queue.pdfs.borrow().checked.is_empty());
        assert!(request.upgrade().is_none());
        assert!(sender.send(QueuePdfStatus::Ready).is_err());

        assert!(workspace.handle_key(toggle_tree).is_continue());
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert!(workspace.dashboard.queue.checking_pdf());

        let (sender, receiver) = mpsc::channel();
        let queue = &mut workspace.dashboard.queue;
        let pending = Arc::new(queue.paper_ids[0].clone());
        queue.pdfs.get_mut().pending = Some((pending, receiver));

        workspace.destination = Destination::Saved;
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert!(sender.send(QueuePdfStatus::Ready).is_err());
        assert!(!workspace.dashboard.queue.checking_pdf());
    }

    #[test]
    fn a_visible_section_heading_does_not_keep_its_hidden_pdf_check_alive() {
        let root = tempfile::tempdir().unwrap();
        let mut workspace = queue_workspace(&root, 2);
        let queue = &mut workspace.dashboard.queue;
        queue.reading_count = 1;
        let upcoming = queue.paper_ids[1].clone();
        let mut terminal = Terminal::new(TestBackend::new(55, 12)).unwrap();

        let draw = |terminal: &mut Terminal<TestBackend>, workspace: &Workspace, height| {
            let mut geometry = Geometry::default();
            terminal
                .draw(|frame| {
                    let area = Rect::new(0, 0, 55, height);
                    workspace.dashboard.queue.draw_rows(
                        frame,
                        area,
                        workspace,
                        true,
                        &mut geometry,
                    );
                })
                .unwrap();
            geometry.hits.len()
        };

        let pdfs = queue.pdfs.get_mut();
        pdfs.checked
            .insert(queue.paper_ids[0].clone(), QueuePdfStatus::Missing);
        assert_eq!(draw(&mut terminal, &workspace, 12), 2);

        let (sender, receiver) = mpsc::channel();
        let pending = Arc::new(upcoming.clone());
        let request = Arc::downgrade(&pending);
        workspace.dashboard.queue.pdfs.get_mut().pending = Some((pending, receiver));

        assert_eq!(draw(&mut terminal, &workspace, 7), 1);
        assert!(terminal.backend().to_string().contains("Up next"));
        assert!(request.upgrade().is_none());
        assert!(sender.send(QueuePdfStatus::Ready).is_err());

        let pdfs = workspace.dashboard.queue.pdfs.get_mut();
        pdfs.checked
            .insert(upcoming.clone(), QueuePdfStatus::Missing);
        assert_eq!(draw(&mut terminal, &workspace, 7), 1);
        assert!(
            !workspace
                .dashboard
                .queue
                .pdfs
                .borrow()
                .checked
                .contains_key(&upcoming)
        );

        let path = root.path().join("pdf").join(format!("{upcoming}.pdf"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"broken").unwrap();
        assert_eq!(draw(&mut terminal, &workspace, 12), 2);

        let deadline = Instant::now() + Duration::from_secs(5);
        while !workspace.dashboard.queue.poll_pdf() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            workspace.dashboard.queue.pdfs.borrow().checked[&upcoming],
            QueuePdfStatus::Unavailable
        );
    }

    #[test]
    fn late_refresh_failure_keeps_the_open_retry_visible_on_the_first_draw() {
        let mut queue = QueueView::default();
        let id = PaperId::new("2601.12345", NonZeroU32::MIN);
        let opened = QueueJob::Opened(id.clone(), OffsetDateTime::UNIX_EPOCH);

        for job in [opened, QueueJob::Refresh] {
            assert!(queue.begin(&job));
            queue.finish(QueueReply {
                job,
                saved: None,
                result: Err(io::Error::other("invalid queue")),
            });
        }

        let workspace = Workspace::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        terminal
            .draw(|frame| queue.draw(frame, frame.area(), &workspace, true))
            .unwrap();

        let screen = terminal.backend().to_string();
        assert!(
            screen.contains("Could not record successful open"),
            "{screen}"
        );
        assert!(matches!(queue.retry(), Some(QueueJob::Opened(paper, _)) if paper == id));
        assert!(matches!(queue.retry, Some(QueueJob::Refresh)));
    }
}
