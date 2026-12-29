mod store;
mod view;

use super::{Focus, Workspace, navigation::ReaderOrigin, sidebar::Destination};
use crate::scrollbar::ListScroll;
use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use store::Resolution;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    library::{Library, ReadingPosition},
    paper::{Paper, PaperId},
    projects::ProjectId,
};
pub(super) use store::Recorder;

const MERGE_WINDOW: Duration = Duration::minutes(5);
const MAX_LABEL_CHARS: usize = 240;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum Action {
    Opened,
    Saved,
    Exported,
    Removed,
    CreatedNote,
    EditedNote,
    ClearedNote,
    Queued,
    Dequeued,
    Finished,
    RestoredQueue,
    CreatedProject,
    RenamedProject,
    ArchivedProject,
    RestoredProject,
    AddedToProject,
    RemovedFromProject,
    CreatedNotebook,
    EditedNotebook,
    ClearedNotebook,
    Starred,
    Unstarred,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub(super) enum Target {
    ExportFile,
    Paper(PaperId),
    Note(PaperId),
    Project(ProjectId),
    Notebook(ProjectId),
    Subject { id: String, native: Option<String> },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Event {
    pub(super) id: Uuid,
    at: OffsetDateTime,
    #[serde(skip)]
    grouped_ids: Vec<Uuid>,
    action: Action,
    target: Target,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    visit: Option<Box<Visit>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Visit {
    paper: Paper,
    position: ReadingPosition,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct VisitCursor {
    pub(super) id: Uuid,
    pub(super) position: ReadingPosition,
}

impl Event {
    pub(super) fn new(action: Action, target: Target, label: &str) -> Self {
        // An export path can exceed the title limit, with the filename at the end.
        let printable = label.chars().filter(|c| !c.is_control());
        let label = match action {
            Action::Exported => printable.collect(),
            _ => printable.take(MAX_LABEL_CHARS).collect(),
        };

        Self {
            id: Uuid::new_v4(),
            at: OffsetDateTime::now_utc(),
            grouped_ids: Vec::new(),
            action,
            target,
            label,
            visit: None,
        }
    }

    pub(super) fn paper(action: Action, paper: &Paper) -> Self {
        Self::new(action, Target::Paper(paper.id.clone()), &paper.title)
    }

    pub(super) fn browse_visit(paper: &Paper) -> Self {
        let mut event = Self::paper(Action::Opened, paper);
        let mut paper = paper.clone();
        // Provider URLs can contain temporary credentials.
        paper.pdf_url.clear();
        event.visit = Some(Box::new(Visit {
            paper,
            position: ReadingPosition::default(),
        }));
        event
    }

    fn merge(&mut self, next: &Self) -> bool {
        use Action::*;

        let elapsed = next.at - self.at;
        if self.target != next.target || !(Duration::ZERO..=MERGE_WINDOW).contains(&elapsed) {
            return false;
        }

        let repeated = matches!(
            (self.action, next.action),
            (Opened, Opened)
                | (CreatedNote | EditedNote, EditedNote)
                | (CreatedNotebook | EditedNotebook, EditedNotebook)
        );
        if repeated {
            self.grouped_ids.push(self.id);
            self.id = next.id;
            self.label.clone_from(&next.label);
            self.visit.clone_from(&next.visit);
            self.at = next.at;
        }
        repeated
    }
}

// Read ungrouped history. The Activity view folds subsequent edits into creation rows
// and displays the time of the last edit in each group.
pub(super) fn document_additions(directory: &Path) -> HashMap<Target, OffsetDateTime> {
    let mut dates = HashMap::new();
    let library = Library::new(directory.to_owned());
    let events = store::load(&library).unwrap_or_default();

    for event in events.into_iter().rev() {
        match event.action {
            Action::CreatedNote | Action::CreatedNotebook => {
                dates.insert(event.target, event.at);
            }
            Action::ClearedNote | Action::ClearedNotebook => {
                dates.remove(&event.target);
            }
            _ => {}
        }
    }

    dates
}

impl Recorder {
    pub(super) fn document(&self, target: Target, label: &str, before: Option<&str>, after: &str) {
        use Action::*;
        let before = before.unwrap_or_default();
        let was_empty = before.trim().is_empty();
        let empty = after.trim().is_empty();
        if before == after || (was_empty && empty) {
            return;
        }

        let action = match target {
            Target::Note(_) if empty => ClearedNote,
            Target::Note(_) if was_empty => CreatedNote,
            Target::Note(_) => EditedNote,
            Target::Notebook(_) if empty => ClearedNotebook,
            Target::Notebook(_) if was_empty => CreatedNotebook,
            Target::Notebook(_) => EditedNotebook,
            _ => return,
        };
        self.record(Event::new(action, target, label));
    }
}

#[derive(Default)]
pub(super) struct Activity {
    pub(super) recorder: Recorder,
    worker: Option<store::Worker>,
    events: Vec<Event>,
    loaded: bool,
    selected: usize,
    follow_newest: bool,
    pub(super) project_origin: Option<ProjectId>,
    pending: Option<(Uuid, Receiver<Option<Resolution>>)>,
    scroll: RefCell<ListScroll>,
    body: Cell<Rect>,
    find_paper: bool,
    open_error: Option<&'static str>,
    error: Option<&'static str>,
}

impl Activity {
    pub(super) fn new(directory: &Path) -> Self {
        match store::Worker::start(Library::new(directory.to_owned())) {
            Ok((recorder, worker)) => {
                recorder.refresh();
                Self {
                    recorder,
                    worker: Some(worker),
                    ..Self::default()
                }
            }
            Err(_) => Self {
                error: Some("Activity unavailable"),
                ..Self::default()
            },
        }
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };
        let mut changed = false;
        while let Ok(result) = worker.results.try_recv() {
            changed = true;
            match result {
                Ok(events) => {
                    let current = self.selected_id();
                    self.selected = self.selection_after_refresh(&events);
                    if events.get(self.selected).map(|event| event.id) != current {
                        self.find_paper = false;
                        self.open_error = None;
                    }
                    self.events = events;
                    self.loaded = true;
                    self.error = None;
                }
                Err(_) => self.error = Some("Could not read or save activity"),
            }
        }
        changed
    }

    pub(super) fn confirmed_empty(&self) -> bool {
        self.loaded && self.events.is_empty() && self.error.is_none()
    }

    pub(super) fn recent_papers(&self) -> impl Iterator<Item = (Uuid, &str)> {
        let mut seen = HashSet::new();

        // Events are newest first. A removal hides older visits to that paper.
        self.events.iter().filter_map(move |event| {
            let Target::Paper(id) = &event.target else {
                return None;
            };
            if self.error.is_some() || matches!(id, PaperId::Zotero { .. }) {
                return None;
            }

            match event.action {
                Action::Removed => {
                    seen.insert(id);
                    None
                }
                Action::Opened if seen.insert(id) && !event.label.trim().is_empty() => {
                    Some((event.id, event.label.as_str()))
                }
                _ => None,
            }
        })
    }

    fn selection_after_refresh(&self, events: &[Event]) -> usize {
        if self.follow_newest {
            return 0;
        }
        let Some(current) = self.events.get(self.selected) else {
            return 0;
        };

        // A new edit can replace the visible row while the user is reading it.
        events
            .iter()
            .position(|event| event.id == current.id || event.grouped_ids.contains(&current.id))
            .unwrap_or_default()
    }

    pub(super) fn select_newest(&mut self) {
        self.follow_newest = true;
        self.selected = 0;
        self.scroll.get_mut().reveal_selection();
    }

    pub(super) fn cancel_open(&mut self) {
        self.follow_newest = false;
        self.pending = None;
        self.find_paper = false;
        self.open_error = None;
    }

    fn selected_id(&self) -> Option<Uuid> {
        self.events.get(self.selected).map(|event| event.id)
    }

    pub(super) fn open_label(&self) -> &'static str {
        if self.find_paper {
            "Find in Browse"
        } else {
            "Open"
        }
    }

    pub(super) fn can_open(&self) -> bool {
        self.events.get(self.selected).is_some_and(|event| {
            !matches!(
                event.action,
                Action::Exported
                    | Action::Removed
                    | Action::ArchivedProject
                    | Action::ClearedNote
                    | Action::ClearedNotebook
            )
        })
    }
}

impl Workspace {
    pub(super) fn activity_screen(&self) -> bool {
        self.destination == Destination::Activity && self.reader.is_none() && self.browse.is_none()
    }

    pub(super) fn show_activity(&mut self) {
        if self.show_saved_papers() {
            self.destination = Destination::Activity;
            self.activity.cancel_open();
            self.activity.recorder.refresh();
        }
    }

    fn open_activity(&mut self) {
        let activity = &mut self.activity;
        if !activity.can_open() || activity.pending.is_some() {
            return;
        }

        activity.follow_newest = false;
        let event = &activity.events[activity.selected];
        if activity.find_paper {
            let title = event.label.clone();
            let prefill = self.discovery.can_search_title();
            self.show_discovery();
            if self.browse.is_some() && prefill {
                self.discovery.prefill_title(title);
            }
            return;
        }

        if let Target::Subject { id, native } = &event.target {
            let Some(code) = self.discovery.activity_subject(id, native.as_deref()) else {
                activity.open_error = Some("Target unavailable");
                return;
            };
            self.show_subject_shortcut(code);
            return;
        }

        let path = match &event.target {
            Target::Paper(id) => self
                .pdf_loads
                .as_ref()
                .and_then(|loads| loads.cache().cached_path(id).ok()),
            _ => None,
        };
        let result = activity.recorder.resolve(event.clone(), path);
        activity.pending = Some((event.id, result));
    }

    fn open_activity_paper(&mut self, paper: Paper) {
        if self.prepare_paper_change() {
            self.start_reader(paper, ReaderOrigin::Activity);
        }
    }

    pub(super) fn poll_activity(&mut self) -> bool {
        let changed = self.activity.poll();
        let Some((id, result)) = &self.activity.pending else {
            return changed;
        };
        if !self.activity_screen()
            || self.focus.get() != Focus::Content
            || self.overlay_open()
            || self.activity.selected_id() != Some(*id)
        {
            self.activity.cancel_open();
            return true;
        }

        let target = match result.try_recv() {
            Ok(target) => target,
            Err(TryRecvError::Empty) => return changed,
            Err(_) => None,
        };
        let visit_id = *id;
        self.activity.cancel_open();
        match target {
            Some(Resolution::Paper(paper)) => self.open_activity_paper(paper),
            Some(Resolution::Cached(visit)) => {
                if self.prepare_paper_change() {
                    let mut reader = super::reader::Reader::new(visit.paper.with_exact_pdf_url());
                    reader.position = visit.position;
                    reader.activity_visit = Some(VisitCursor {
                        id: visit_id,
                        position: visit.position,
                    });
                    self.start_reader_instance(reader, ReaderOrigin::Activity);
                }
            }
            Some(Resolution::Missing) => {
                self.activity.open_error = Some("PDF not cached");
                self.activity.find_paper = true;
            }
            Some(Resolution::Browse(id)) => {
                if let Some(paper) = self.discovery.result_by_id(&id).cloned() {
                    self.open_activity_paper(paper);
                } else {
                    self.activity.open_error = Some("Target unavailable");
                }
            }
            Some(Resolution::Note(paper)) => self.edit_paper_note(paper),
            Some(Resolution::Project(id)) => {
                self.show_project_destination(Destination::ProjectPapers(id));
                self.activity.project_origin = Some(id);
            }
            Some(Resolution::Notebook(target)) => {
                self.open_notebook_target(target, true);
                if self.activity_screen() {
                    self.activity.open_error = Some("Target unavailable");
                }
            }
            Some(Resolution::LibraryBusy) => self.activity.open_error = Some("Library busy"),
            None => self.activity.open_error = Some("Target unavailable"),
        }
        true
    }
}

#[cfg(test)]
mod tests;
