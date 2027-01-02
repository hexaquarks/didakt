mod queue;

use super::activity::{Action, Event, Recorder, Target};
use super::projects::ProjectGuard;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tempfile::NamedTempFile;
use time::OffsetDateTime;

use crate::library::{Library, ReadingPosition, ReadingProgress, SaveOutcome, SavedPaper};
use crate::paper::{Paper, PaperId};
use crate::projects::{Project, ProjectCommand, ProjectId, ProjectMemberships, Projects};

pub use queue::{
    MoveDirection, QueueCommand, QueueOutcome, QueueUndo, QueuedPaper, ReadingQueue, StartedPaper,
};

const STATE_FILE: &str = "research.json";
const UNLINK_JOURNAL: &str = "pending-library-unlink.json";

// Attachment order may change when a fileless export reuses saved PDFs.
pub(super) fn same_members(existing: &[PaperId], incoming: &[PaperId]) -> bool {
    existing.len() == incoming.len()
        && existing.iter().collect::<HashSet<_>>() == incoming.iter().collect()
}

pub struct ResearchStore {
    pub(super) activity: Recorder,
    library: Library,
    directory: PathBuf,
}

#[derive(Debug)]
pub struct QueueUpdate {
    pub queue: ReadingQueue,
    pub outcome: QueueOutcome,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ProgressUpdate {
    Recorded(ReadingProgress),
    Finished,
    BookmarkChanged,
}

#[derive(Debug)]
pub struct ProjectUpdate {
    pub id: ProjectId,
    pub projects: Projects,
}

pub(super) struct ProjectWriteOutcome {
    pub update: ProjectUpdate,
    pub already_added: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedMemberships {
    pub projects: ProjectMemberships,
    pub queued_since: Option<OffsetDateTime>,
    pub finished: bool,
}

#[derive(Clone, Debug)]
pub struct RemovalConsent {
    save_id: uuid::Uuid,
    memberships: SavedMemberships,
}

impl RemovalConsent {
    pub fn new(record: &SavedPaper, memberships: SavedMemberships) -> Self {
        Self {
            save_id: record.save_id,
            memberships,
        }
    }
}

impl SavedMemberships {
    fn snapshot(id: &PaperId, projects: &Projects, queue: &ReadingQueue) -> Self {
        Self {
            projects: projects.memberships(id),
            queued_since: queue.active_since(id),
            finished: queue.is_finished(id),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
struct ResearchState {
    queue: ReadingQueue,
    #[serde(default)]
    projects: Projects,
}

impl ResearchState {
    fn unlink(&mut self, id: &PaperId, removing_record: bool) -> bool {
        let queue_changed = self.queue.unlink(id, removing_record);
        let projects_changed = self.projects.remove_saved_edition(id);
        queue_changed || projects_changed
    }
}

struct ProjectChange {
    action: Action,
    previous_name: Option<String>,
    previous_count: usize,
    was_archived: bool,
    removed: Option<PaperId>,
}

impl ProjectChange {
    fn before(projects: &Projects, command: &ProjectCommand) -> Self {
        let (action, existing) = match command {
            ProjectCommand::Create { .. } => (Action::CreatedProject, None),
            ProjectCommand::Rename { id, .. } => (Action::RenamedProject, projects.get(*id)),
            ProjectCommand::Archive(id) => (Action::ArchivedProject, projects.get(*id)),
            ProjectCommand::Restore(id) => (Action::RestoredProject, projects.get(*id)),
            ProjectCommand::Add { id, .. } => (Action::AddedToProject, projects.get(*id)),
            ProjectCommand::Remove { id, .. } => (Action::RemovedFromProject, projects.get(*id)),
        };
        let removed = match command {
            ProjectCommand::Remove { paper, .. } => Some(paper.clone()),
            _ => None,
        };

        Self {
            action,
            previous_name: existing.map(|project| project.name().to_owned()),
            previous_count: existing.map_or(0, |project| project.papers().len()),
            was_archived: existing.is_some_and(|project| project.is_archived()),
            removed,
        }
    }

    fn record(self, store: &ResearchStore, id: ProjectId, project: &crate::projects::Project) {
        let count = self.previous_count.abs_diff(project.papers().len());
        if count == 0
            && self.previous_name.as_deref() == Some(project.name())
            && self.was_archived == project.is_archived()
        {
            return;
        }

        let mut label = project.name().to_owned();
        if count > 1 {
            label = format!("{label} ({count} papers)");
        } else if count == 1 && self.action != Action::CreatedProject {
            // New members are appended, even when a bulk selection includes duplicates.
            if let Some(paper) = self.removed.as_ref().or_else(|| project.papers().last()) {
                label = format!("{label} — {}", store.paper_label(paper));
            }
        }

        store
            .activity
            .record(Event::new(self.action, Target::Project(id), &label));
    }
}

impl ResearchStore {
    pub fn new(library_directory: PathBuf) -> Self {
        let directory = library_directory.join("workspace");

        Self {
            activity: Recorder::default(),
            library: Library::new(library_directory),
            directory,
        }
    }

    pub(super) fn record_save(&self, result: &io::Result<SaveOutcome>) {
        if let Ok(saved) = result
            && saved.created
        {
            self.activity
                .record(Event::paper(Action::Saved, &saved.record.paper));
        }
    }

    fn paper_label(&self, id: &PaperId) -> String {
        self.library
            .saved_paper(id)
            .ok()
            .flatten()
            .map_or_else(|| id.label(), |paper| paper.title)
    }

    pub(super) fn record_pages(
        &self,
        id: &PaperId,
        save_id: uuid::Uuid,
        pages: &ReadingProgress,
    ) -> io::Result<ProgressUpdate> {
        // Another window can finish or requeue the edition after the reader opened it.
        let _lock = self.library.lock_writes()?;
        if self.read_and_recover()?.queue.is_finished(id) {
            return Ok(ProgressUpdate::Finished);
        }

        let progress = self.library.record_pages_locked(id, save_id, pages)?;
        Ok(match progress {
            Some(progress) => ProgressUpdate::Recorded(progress),
            None => ProgressUpdate::BookmarkChanged,
        })
    }

    pub fn load_queue(&self) -> io::Result<ReadingQueue> {
        // An untouched profile has no state to recover and needs no lock file.
        if !self.directory.try_exists()? {
            return Ok(ReadingQueue::default());
        }

        let _lock = self.library.lock_writes()?;

        Ok(self.read_and_recover()?.queue)
    }

    pub fn apply_queue(&self, command: QueueCommand) -> io::Result<QueueUpdate> {
        if matches!(command, QueueCommand::Opened { .. }) && !self.directory.try_exists()? {
            return Ok(QueueUpdate {
                queue: ReadingQueue::default(),
                outcome: QueueOutcome::Unchanged,
            });
        }

        self.apply_queue_with(None, || command)
    }

    pub(super) fn apply_queue_with(
        &self,
        expected_entry: Option<(&PaperId, Option<OffsetDateTime>)>,
        make_command: impl FnOnce() -> QueueCommand,
    ) -> io::Result<QueueUpdate> {
        let _lock = self.library.lock_writes()?;
        let mut state = self.read_and_recover()?;

        // A Saved action can also expect no entry. Don't finish a paper that
        // was queued in another window after the menu opened.
        if let Some((id, since)) = expected_entry
            && state.queue.active_since(id) != since
        {
            return Ok(QueueUpdate {
                queue: state.queue,
                outcome: QueueOutcome::Conflict,
            });
        }

        let command = make_command();

        if let QueueCommand::Add { id, .. } | QueueCommand::Finish(id) = &command {
            if !id.has_pdf() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "A readable PDF is required to queue a paper",
                ));
            }
            self.require_saved(id)?;
        }

        let change = match &command {
            QueueCommand::Add { id, .. } => Some((Action::Queued, id.clone())),
            QueueCommand::Finish(id) => Some((Action::Finished, id.clone())),
            QueueCommand::Remove(id) => Some((Action::Dequeued, id.clone())),
            QueueCommand::Undo { token, .. } => Some((Action::RestoredQueue, token.id.clone())),
            _ => None,
        };
        let outcome = state.queue.apply(command);
        if matches!(
            outcome,
            QueueOutcome::Changed | QueueOutcome::UndoAvailable(_)
        ) {
            self.write_state(&state)?;
            if let Some((action, id)) = change {
                let label = self.paper_label(&id);
                self.activity
                    .record(Event::new(action, Target::Paper(id), &label));
            }
        }

        Ok(QueueUpdate {
            queue: state.queue,
            outcome,
        })
    }

    pub fn load_projects(&self) -> io::Result<Projects> {
        if !self.directory.try_exists()? {
            return Ok(Projects::default());
        }

        let _lock = self.library.lock_writes()?;

        Ok(self.read_and_recover()?.projects)
    }

    pub(super) fn with_active_project<T>(
        &self,
        project: ProjectId,
        operation: impl FnOnce(&Project) -> io::Result<T>,
    ) -> io::Result<T> {
        let _lock = self.library.try_lock_writes()?;
        let state = self.read_and_recover()?;
        let Some(active) = state
            .projects
            .get(project)
            .filter(|record| !record.is_archived())
        else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "This project is no longer available",
            ));
        };

        operation(active)
    }

    pub(super) fn projects_for_review(&self) -> io::Result<Projects> {
        let state: ResearchState =
            read_optional_json(&self.directory.join(STATE_FILE))?.unwrap_or_default();
        Ok(state.projects)
    }

    pub(super) fn import_collection(&self, name: &str, papers: Vec<PaperId>) -> io::Result<bool> {
        let _lock = self.library.try_lock_writes()?;
        let state = self.read_and_recover()?;
        let key = name.to_lowercase();

        // Never extend a namesake, even an archived project. An exact repeat is harmless.
        if let Some(existing) = state
            .projects
            .records()
            .iter()
            .filter(|p| p.name().to_lowercase() == key)
            .min_by_key(|p| p.is_archived())
        {
            if !existing.is_archived() && same_members(existing.papers(), &papers) {
                return Ok(false);
            }
            return Err(io::Error::other(
                "Project name already in use. Rename the collection and retry",
            ));
        }

        let command = ProjectCommand::Create {
            name: name.to_owned(),
            papers,
        };
        self.update_project(state, command, None, |_| {})?;
        Ok(true)
    }

    pub fn apply_project(&self, command: ProjectCommand) -> io::Result<ProjectUpdate> {
        let _lock = self.library.lock_writes()?;

        self.apply_project_locked(command, None, None, |_| {})
            .map(|outcome| outcome.update)
    }

    pub(super) fn try_apply_project_with_source(
        &self,
        command: ProjectCommand,
        source: Option<(Paper, ReadingPosition)>,
        expected: Option<ProjectGuard>,
        on_saved: impl FnOnce(SaveOutcome),
    ) -> io::Result<ProjectWriteOutcome> {
        // A busy library leaves the form available for an explicit retry.
        let _lock = self.library.try_lock_writes()?;

        self.apply_project_locked(command, source, expected, on_saved)
    }

    fn apply_project_locked(
        &self,
        command: ProjectCommand,
        source: Option<(Paper, ReadingPosition)>,
        expected: Option<ProjectGuard>,
        on_saved: impl FnOnce(SaveOutcome),
    ) -> io::Result<ProjectWriteOutcome> {
        let state = self.read_and_recover()?;
        if let Some(expected) = expected {
            expected.check(&command, &state.projects)?;
        }

        self.update_project(state, command, source, on_saved)
    }

    fn update_project(
        &self,
        mut state: ResearchState,
        command: ProjectCommand,
        source: Option<(Paper, ReadingPosition)>,
        on_saved: impl FnOnce(SaveOutcome),
    ) -> io::Result<ProjectWriteOutcome> {
        let source_id = source.as_ref().map(|(paper, _)| &paper.id);
        if source_id.is_some_and(|id| !command.saved_editions().contains(id)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Source edition is not selected",
            ));
        }
        for id in command.saved_editions() {
            if Some(id) != source_id && !self.library.is_saved(id)? {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{id} is no longer saved. Refresh and select an edition."),
                ));
            }
        }

        // Validate against the latest project state before saving unsaved source metadata.
        let change = ProjectChange::before(&state.projects, &command);
        let id = state.projects.apply(command).map_err(io::Error::other)?;
        if let Some((paper, position)) = source {
            on_saved(self.library.ensure_saved_locked(paper, position)?);
        }
        self.write_state(&state)?;

        // The picker may have been open while another window changed the membership.
        let project = state.projects.get(id).expect("updated project");
        let already_added = change.action == Action::AddedToProject
            && change.previous_count == project.papers().len();
        change.record(self, id, project);

        let update = ProjectUpdate {
            id,
            projects: state.projects,
        };
        Ok(ProjectWriteOutcome {
            update,
            already_added,
        })
    }

    pub fn unlink_saved(&self, id: &PaperId) -> io::Result<ReadingQueue> {
        self.unlink_saved_with_consent(id, None)
    }

    pub fn unlink_saved_if_current(
        &self,
        id: &PaperId,
        expected: RemovalConsent,
    ) -> io::Result<ReadingQueue> {
        self.unlink_saved_with_consent(id, Some(expected))
    }

    fn unlink_saved_with_consent(
        &self,
        id: &PaperId,
        expected: Option<RemovalConsent>,
    ) -> io::Result<ReadingQueue> {
        let _lock = self.library.lock_writes()?;
        let mut state = self.read_and_recover()?;
        if let Some(expected) = &expected
            && expected.memberships != SavedMemberships::snapshot(id, &state.projects, &state.queue)
        {
            return Err(io::Error::other(
                "Memberships changed. Review removal again.",
            ));
        }

        let expected_save = expected.map(|consent| consent.save_id);
        let record = self.library.prepare_unlink(id, expected_save)?;
        let changed = state.unlink(id, record.is_some());
        if let Some((path, label)) = record {
            self.commit_unlink(&path, &state)?;
            self.activity.record(Event::new(
                Action::Removed,
                Target::Paper(id.clone()),
                &label,
            ));
        } else if changed {
            self.write_state(&state)?;
        }

        Ok(state.queue)
    }

    fn require_saved(&self, id: &PaperId) -> io::Result<()> {
        if self.library.is_saved(id)? {
            return Ok(());
        }

        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Bookmark {id} before adding it to the reading queue"),
        ))
    }

    // Hold the library lock through recovery, membership checks and replacement.
    fn read_and_recover(&self) -> io::Result<ResearchState> {
        let mut state: ResearchState =
            read_optional_json(&self.directory.join(STATE_FILE))?.unwrap_or_default();
        state
            .projects
            .validate()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        state.queue.validate()?;

        let journal = self.directory.join(UNLINK_JOURNAL);
        if let Some(record) = read_optional_json::<SavedPaper>(&journal)? {
            // An interrupted rename cannot leave the same bookmark at both paths.
            // A distinct save of the same edition is valid and must survive recovery.
            if self
                .library
                .saved_record(&record.paper.id)?
                .is_some_and(|live| live.save_id == record.save_id)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Removal journal matches a live bookmark",
                ));
            }

            state.unlink(&record.paper.id, true);
            self.write_state(&state)?;
            fs::remove_file(journal)?;
        }

        Ok(state)
    }

    fn commit_unlink(&self, record: &Path, state: &ResearchState) -> io::Result<()> {
        // A partial write must not leave a journal that commits the removal on restart.
        let staged = self.stage_state(state)?;
        let journal = self.directory.join(UNLINK_JOURNAL);
        fs::rename(record, &journal)?;

        if let Err(error) = staged.persist(self.directory.join(STATE_FILE)) {
            // Still under the library lock. Restore the bookmark if publication failed.
            if !record.try_exists()? {
                fs::rename(&journal, record)?;
            }
            return Err(error.error);
        }

        fs::remove_file(journal)
    }

    fn write_state(&self, state: &ResearchState) -> io::Result<()> {
        self.stage_state(state)?
            .persist(self.directory.join(STATE_FILE))?;
        Ok(())
    }

    fn stage_state(&self, state: &ResearchState) -> io::Result<NamedTempFile> {
        fs::create_dir_all(&self.directory)?;
        let staged = NamedTempFile::new_in(&self.directory)?;
        {
            let mut writer = BufWriter::new(staged.as_file());
            serde_json::to_writer(&mut writer, state)?;
            writer.flush()?;
        }

        staged.as_file().sync_all()?;
        Ok(staged)
    }
}

impl ProjectGuard {
    fn check(self, command: &ProjectCommand, projects: &Projects) -> io::Result<()> {
        match (self, command) {
            (Self::Name(before), ProjectCommand::Rename { id, name }) => {
                if let Some(project) = projects.get(*id)
                    && project.name() != before
                    && project.name() != name.trim()
                {
                    return Err(io::Error::other("Project name changed. Reopen Rename."));
                }
            }
            (Self::LastRemoval(revision), ProjectCommand::Remove { id, .. }) => {
                if let Some(project) = projects.get(*id)
                    && project.last_paper_removal() != revision
                {
                    return Err(io::Error::other(
                        "Memberships changed. Review removal again.",
                    ));
                }
            }
            _ => return Err(io::Error::other("Unexpected project operation")),
        }

        Ok(())
    }
}

fn read_optional_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match File::open(path) {
        Ok(file) => Ok(Some(serde_json::from_reader(BufReader::new(file))?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_publication_after_staging_restores_the_exact_bookmark() {
        let profile = tempfile::tempdir().unwrap();
        let library = profile.path().join("library");
        let store = ResearchStore::new(library.clone());
        let paper = crate::arxiv::parse_feed(include_str!("../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);
        let saved = store.library.ensure_saved(paper).unwrap();
        let lock = store.library.lock_writes().unwrap();
        let (path, _) = store
            .library
            .prepare_unlink(&saved.paper.id, None)
            .unwrap()
            .unwrap();
        let before = fs::read(&path).unwrap();

        // A directory at the destination rejects the final rename after staging succeeds.
        fs::create_dir_all(store.directory.join(STATE_FILE)).unwrap();
        let result = store.commit_unlink(&path, &ResearchState::default());
        drop(lock);

        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!store.directory.join(UNLINK_JOURNAL).exists());
        assert_eq!(Library::new(library).load().unwrap().entries(), &[saved]);
    }
}
