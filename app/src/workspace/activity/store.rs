use std::collections::HashMap;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{Action, Event, ReadingPosition, Target, Visit, VisitCursor};
use crate::library::Library;
use crate::workspace::notebook_capture::Target as NotebookTarget;
use crate::workspace::{notebook_store, research::ResearchStore, workspace_state};
use crate::{
    paper::{Paper, PaperId},
    paper_notes::PaperNotes,
    projects::ProjectId,
};
use uuid::Uuid;

const CAPACITY: usize = 500;

#[derive(Clone, Default)]
pub(in crate::workspace) struct Recorder(Option<Sender<Request>>);

enum Request {
    Stop,
    Checkpoint(VisitCursor, ReadingPosition),
    Resolve(Event, Option<PathBuf>, Sender<Option<Resolution>>),
    Refresh,
    Record(Event),
}

impl Recorder {
    pub(in crate::workspace) fn record(&self, event: Event) {
        if let Some(sender) = &self.0 {
            let _ = sender.send(Request::Record(event));
        }
    }

    pub(in crate::workspace) fn checkpoint(&self, visit: VisitCursor, position: ReadingPosition) {
        if visit.position == position {
            return;
        }

        if let Some(sender) = &self.0 {
            let _ = sender.send(Request::Checkpoint(visit, position));
        }
    }

    pub(super) fn resolve(
        &self,
        event: Event,
        path: Option<PathBuf>,
    ) -> Receiver<Option<Resolution>> {
        let (reply, results) = mpsc::channel();
        if let Some(sender) = &self.0 {
            let _ = sender.send(Request::Resolve(event, path, reply));
        }
        results
    }

    pub(super) fn refresh(&self) {
        if let Some(sender) = &self.0 {
            let _ = sender.send(Request::Refresh);
        }
    }
}

pub(super) struct Worker {
    pub(super) results: Receiver<io::Result<Vec<Event>>>,
    stop: Sender<Request>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(super) fn start(library: Library) -> io::Result<(Recorder, Self)> {
        let (sender, requests) = mpsc::channel();
        let (results, receiver) = mpsc::channel();

        let thread = thread::Builder::new()
            .name("activity-history".into())
            .spawn(move || run_worker(library, requests, results))?;

        Ok((
            Recorder(Some(sender.clone())),
            Self {
                stop: sender,
                results: receiver,
                thread: Some(thread),
            },
        ))
    }
}

fn run_worker(
    library: Library,
    requests: Receiver<Request>,
    results: Sender<io::Result<Vec<Event>>>,
) {
    let mut pending = Vec::new();
    let mut positions = HashMap::<Uuid, Movement>::new();
    while let Ok(first) = requests.recv() {
        // A stalled peer should cost one lock wait per batch, even during shutdown.
        let mut refresh = false;
        let mut lookups = Vec::new();
        for request in std::iter::once(first).chain(requests.try_iter()) {
            match request {
                Request::Stop => {
                    if !pending.is_empty() || !positions.is_empty() {
                        let _ = sync_batch(&library, &mut pending, &mut positions);
                    }
                    return;
                }
                Request::Resolve(event, path, reply) => lookups.push((event, path, reply)),
                Request::Checkpoint(visit, position) => {
                    // Coalesce movement during lock contention without losing the original anchor.
                    let movement = positions.entry(visit.id).or_insert(Movement {
                        from: visit.position,
                        to: position,
                    });
                    movement.to = position;
                }
                Request::Refresh => refresh = true,
                Request::Record(event) => {
                    if pending.len() == CAPACITY {
                        pending.remove(0);
                    }
                    pending.push(event);
                }
            }
        }

        if refresh || !pending.is_empty() || !positions.is_empty() {
            let _ = results.send(sync_batch(&library, &mut pending, &mut positions));
        }

        for (event, path, reply) in lookups {
            let result = match resolve(&library, event) {
                Some(Resolution::Cached(_)) if !path.is_some_and(|path| path.is_file()) => {
                    Some(Resolution::Missing)
                }
                other => other,
            };
            let _ = reply.send(result);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Drain queued changes even if a detached producer retains a sender.
        let _ = self.stop.send(Request::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// Creating the research workspace on a first open would trigger queue recovery
// and take the library write lock even for a paper that has never been saved.
fn history_path(library: &Library) -> std::path::PathBuf {
    library.directory().join("activity/events.json")
}

pub(super) fn load(library: &Library) -> io::Result<Vec<Event>> {
    let path = history_path(library);
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };

    // A damaged file must never be interpreted as an empty history on the next write.
    let mut events: Vec<Event> = serde_json::from_reader(std::io::BufReader::new(file))?;
    events.truncate(CAPACITY);
    Ok(events)
}

fn lock_history(library: &Library) -> io::Result<File> {
    let directory = library.directory().join("activity");
    std::fs::create_dir_all(&directory)?;
    let path = directory.join("events.lock");
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;

    // Keep a stalled peer from delaying shutdown indefinitely.
    const LOCK_TIMEOUT: Duration = Duration::from_millis(500);
    const LOCK_INTERVAL: Duration = Duration::from_millis(10);
    let deadline = Instant::now() + LOCK_TIMEOUT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(LOCK_INTERVAL);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

struct Movement {
    from: ReadingPosition,
    to: ReadingPosition,
}

// Keep unsaved actions until the whole batch is committed. A refresh after
// contention must retry the write instead of hiding the failure with a read.
fn sync_batch(
    library: &Library,
    pending: &mut Vec<Event>,
    positions: &mut HashMap<Uuid, Movement>,
) -> io::Result<Vec<Event>> {
    if pending.is_empty() && positions.is_empty() {
        return load(library).map(group_events);
    }

    let _lock = lock_history(library)?;
    let mut events = load(library)?;
    events.splice(..0, pending.iter().rev().cloned());
    events.sort_by_key(|event| std::cmp::Reverse(event.at));
    events.truncate(CAPACITY);

    // Update only the original visit. Never recreate a pruned entry or overwrite a later visit.
    for event in &mut events {
        if let Some(movement) = positions.get(&event.id)
            && let Some(visit) = &mut event.visit
            && visit.position == movement.from
        {
            visit.position = movement.to;
        }
    }

    // A peer may later write a removal between two visits. Keep their original
    // IDs on disk so a refresh can split the group and reject the earlier visit.
    workspace_state::save(&history_path(library), &events)?;
    pending.clear();
    positions.clear();
    Ok(group_events(events))
}

fn group_events(events: Vec<Event>) -> Vec<Event> {
    let mut rows: Vec<Event> = Vec::new();
    for event in events.into_iter().rev() {
        if let Some(previous) = rows.last_mut()
            && previous.merge(&event)
        {
            continue;
        }
        rows.push(event);
    }

    rows.reverse();
    rows
}

pub(super) enum Resolution {
    Paper(Paper),
    Browse(PaperId),
    Cached(Box<Visit>),
    Missing,
    Note(Paper),
    Project(ProjectId),
    Notebook(NotebookTarget),
    LibraryBusy,
}

// Another window may have removed this edition since Activity was drawn.
// Only allow the exact visit while it still exists and no removal supersedes it.
fn live_visit(library: &Library, visit: &Event) -> Option<Event> {
    let history = load(library).ok()?;

    let mut found_visit = None;
    for event in history {
        if event.target != visit.target {
            continue;
        }

        // History is newest first. A save without a library record can mean
        // a peer has deleted the paper but its removal is still queued.
        match event.action {
            Action::Saved => return None,
            Action::Removed => return found_visit,
            Action::Opened if event.id == visit.id => found_visit = Some(event),
            _ => {}
        }
    }
    found_visit
}

fn resolve(library: &Library, event: Event) -> Option<Resolution> {
    match event.target {
        Target::Paper(ref id) => {
            if let Some(paper) = library.saved_paper(id).ok()? {
                return Some(Resolution::Paper(paper));
            }

            if event.action != Action::Opened {
                return None;
            }

            let live = live_visit(library, &event)?;
            if let Some(mut visit) = live.visit {
                if visit.paper.id != *id || !id.has_pdf() {
                    return None;
                }
                visit.paper.pdf_url.clear();
                return Some(Resolution::Cached(visit));
            }

            Some(Resolution::Browse(id.clone()))
        }
        Target::Note(id) => {
            let notes = PaperNotes::new(library.directory());
            if notes.read(&id).ok()??.trim().is_empty() {
                return None;
            }
            let paper = notes
                .metadata(&id)
                .ok()?
                .or_else(|| library.saved_paper(&id).ok().flatten())?;
            Some(Resolution::Note(paper))
        }
        Target::Project(id) | Target::Notebook(id) => {
            let store = ResearchStore::new(library.directory().to_owned());
            // A peer can restore or rename a notebook's project while Activity is open.
            let name = match store.with_active_project(id, |project| Ok(project.name().to_owned()))
            {
                Ok(name) => name,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    return Some(Resolution::LibraryBusy);
                }
                Err(_) => return None,
            };

            if matches!(event.target, Target::Project(_)) {
                return Some(Resolution::Project(id));
            }
            let path = notebook_store::path(library.directory(), id);
            let text = notebook_store::load(&path).ok()??;
            (!text.trim().is_empty()).then_some(Resolution::Notebook(NotebookTarget { id, name }))
        }
        Target::Subject { .. } | Target::ExportFile => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sync_history(library: &Library, pending: &mut Vec<Event>) -> io::Result<Vec<Event>> {
        sync_batch(library, pending, &mut HashMap::new())
    }

    fn event() -> Event {
        let target = Target::Subject {
            id: "cs.AI".into(),
            native: None,
        };
        Event::new(Action::Starred, target, "Artificial intelligence")
    }

    #[test]
    fn missing_saved_papers_stay_unavailable_while_removal_is_pending() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        let paper = super::super::tests::paper();
        let visit = Event::paper(Action::Opened, &paper);
        let save = Event::paper(Action::Saved, &paper);
        let path = history_path(&library);

        workspace_state::save(&path, &[save.clone(), visit.clone()]).unwrap();
        let lock = lock_history(&library).unwrap();
        assert!(resolve(&library, visit.clone()).is_none());
        drop(lock);
        assert!(resolve(&library, visit.clone()).is_none());

        workspace_state::save(&path, &[visit.clone(), save.clone()]).unwrap();
        assert!(resolve(&library, visit.clone()).is_none());

        let removal = Event::paper(Action::Removed, &paper);
        workspace_state::save(&path, &[visit.clone(), removal, save]).unwrap();
        assert!(matches!(
            resolve(&library, visit),
            Some(Resolution::Browse(_))
        ));
    }

    #[test]
    fn closing_a_stale_reader_cannot_revive_a_removed_visit_or_move_a_new_one() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        let paper = super::super::tests::paper();
        let original = Event::browse_visit(&paper);
        let removal = Event::paper(Action::Removed, &paper);
        let latest = Event::browse_visit(&paper);
        let mut events = vec![original.clone(), removal, latest.clone()];
        sync_history(&library, &mut events).unwrap();

        let position = ReadingPosition {
            page: 3,
            ..ReadingPosition::default()
        };
        let movement = Movement {
            from: ReadingPosition::default(),
            to: position,
        };
        let mut positions = HashMap::from([(original.id, movement)]);
        sync_batch(&library, &mut Vec::new(), &mut positions).unwrap();

        assert!(resolve(&library, original).is_none());
        let Some(Resolution::Cached(visit)) = resolve(&library, latest) else {
            panic!("the later visit should still be available");
        };
        assert_eq!(visit.position, ReadingPosition::default());
    }

    #[test]
    fn a_cached_visit_cannot_redirect_to_a_different_edition() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        let paper = super::super::tests::paper();
        let visit = Event::browse_visit(&paper);
        let mut changed = visit.clone();
        let next = paper.id.version().unwrap().checked_add(1).unwrap();
        changed.visit.as_mut().unwrap().paper.id = PaperId::new(paper.id.work_id(), next);

        sync_history(&library, &mut vec![changed]).unwrap();
        assert!(resolve(&library, visit).is_none());
    }

    #[test]
    fn a_late_removal_separates_visits_and_invalidates_only_the_earlier_one() {
        let paper = super::super::tests::paper();
        let first = Event::paper(Action::Opened, &paper);
        let mut removed = Event::paper(Action::Removed, &paper);
        removed.at = first.at + time::Duration::minutes(2);
        let mut last = Event::paper(Action::Opened, &paper);
        last.at = first.at + time::Duration::minutes(4);

        for order in [[&first, &removed, &last], [&first, &last, &removed]] {
            let root = tempfile::tempdir().unwrap();
            let library = Library::new(root.path().to_owned());
            for event in order {
                sync_history(&library, &mut vec![event.clone()]).unwrap();
            }

            let rows = sync_history(&library, &mut Vec::new()).unwrap();
            let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
            assert_eq!(ids, [last.id, removed.id, first.id]);
            assert!(live_visit(&library, &first).is_none());
            assert!(live_visit(&library, &last).is_some());
        }
    }

    #[test]
    fn delayed_writes_merge_without_displacing_newer_events() {
        let paper = super::super::tests::paper();
        let earlier = Event::paper(Action::Opened, &paper);
        let mut later = Event::paper(Action::Opened, &paper);
        later.at = earlier.at + time::Duration::MINUTE;
        let mut newest = event();
        newest.at = later.at + time::Duration::MINUTE;

        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        let mut pending = vec![newest.clone(), later.clone(), earlier];
        let events = sync_history(&library, &mut pending).unwrap();

        assert_eq!(events.len(), 2);
        assert_eq!(events[0].id, newest.id);
        assert_eq!(events[1].id, later.id);
        assert_eq!(events[1].at, later.at);
    }

    #[test]
    fn delayed_creation_joins_the_same_edits_in_any_delivery_order() {
        let target = Target::Note(super::super::tests::paper().id);
        let created = Event::new(Action::CreatedNote, target.clone(), "Stars");
        let mut edited = Event::new(Action::EditedNote, target.clone(), "Stars");
        edited.at = created.at + time::Duration::minutes(4);
        let mut latest = Event::new(Action::EditedNote, target, "Stars");
        latest.at = created.at + time::Duration::minutes(6);

        for order in [
            [&created, &edited, &latest],
            [&created, &latest, &edited],
            [&edited, &created, &latest],
            [&edited, &latest, &created],
            [&latest, &created, &edited],
            [&latest, &edited, &created],
        ] {
            let root = tempfile::tempdir().unwrap();
            let library = Library::new(root.path().to_owned());
            for event in order {
                sync_history(&library, &mut vec![event.clone()]).unwrap();
            }

            let events = sync_history(&library, &mut Vec::new()).unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].action, Action::CreatedNote);
            assert_eq!(events[0].at, latest.at);
            assert_eq!(events[0].id, latest.id);
            assert_eq!(events[0].grouped_ids, [created.id, edited.id]);
        }
    }

    #[test]
    fn shutdown_shares_one_lock_wait_across_queued_actions() {
        for release_lock in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let library = Library::new(root.path().to_owned());
            let lock = lock_history(&library).unwrap();
            let (sender, requests) = mpsc::channel();
            let (results, updates) = mpsc::channel();
            let recorder = Recorder(Some(sender.clone()));

            // Queue the full backlog before starting the worker so the test measures
            // the number of writes, independent of scheduling on a busy machine.
            let mut ids = Vec::new();
            for _ in 0..20 {
                let action = event();
                ids.push(action.id);
                recorder.record(action);
                recorder.refresh();
            }
            sender.send(Request::Stop).unwrap();

            if release_lock {
                drop(lock);
            }
            run_worker(Library::new(root.path().to_owned()), requests, results);

            // Stop flushes the batch directly, without any intermediate updates.
            assert_eq!(updates.into_iter().count(), 0);
            let saved = load(&library).unwrap();
            if release_lock {
                let saved_ids: Vec<_> = saved.iter().rev().map(|row| row.id).collect();
                assert_eq!(saved_ids, ids);
            } else {
                assert!(saved.is_empty());
            }
        }
    }

    #[test]
    fn refresh_retries_failed_writes_once_the_lock_is_released() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        let lock = lock_history(&library).unwrap();
        let (recorder, worker) = Worker::start(library).unwrap();
        let action = event();
        let id = action.id;
        recorder.record(action);
        assert_eq!(
            worker.results.recv().unwrap().unwrap_err().kind(),
            ErrorKind::WouldBlock
        );

        drop(lock);
        for _ in 0..2 {
            recorder.refresh();
            let events = worker.results.recv().unwrap().unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].id, id);
        }
    }

    #[test]
    fn sync_prunes_oldest_and_preserves_corrupt_history_until_repaired() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        let path = history_path(&library);
        let mut events: Vec<_> = (0..CAPACITY).map(|_| event()).collect();
        events.reverse();
        workspace_state::save(&path, &events).unwrap();
        let mut pending = vec![event()];
        let updated = sync_history(&library, &mut pending).unwrap();
        assert!(pending.is_empty());
        assert_eq!(updated.len(), CAPACITY);
        assert_eq!(updated[1].id, events[0].id);
        assert_eq!(updated.last().unwrap().id, events[CAPACITY - 2].id);

        fs::write(&path, "damaged").unwrap();
        pending.push(event());
        assert!(sync_history(&library, &mut pending).is_err());
        assert_eq!(pending.len(), 1);
        assert_eq!(fs::read_to_string(&path).unwrap(), "damaged");
        fs::remove_file(&path).unwrap();
        assert_eq!(sync_history(&library, &mut pending).unwrap().len(), 1);
        assert!(pending.is_empty());
    }
}
