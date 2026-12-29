use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::paper::{Paper, PaperId};
use crate::paper_files;

pub(crate) const UNCATEGORIZED: &str = "Uncategorized";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReadingPosition {
    /// Physical PDF page number, starting at one.
    pub page: usize,
    /// Terminal rows skipped from the top of the rendered PDF page.
    #[serde(default)]
    pub pdf_scroll_row: u32,
    /// Total rows at the width where the position was last saved.
    #[serde(default)]
    pub pdf_scroll_page_rows: u32,
}

impl Default for ReadingPosition {
    fn default() -> Self {
        Self {
            page: 1,
            pdf_scroll_row: 0,
            pdf_scroll_page_rows: 0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedPaper {
    // A removed edition can be saved again with identical metadata and position.
    #[serde(default)]
    pub(crate) save_id: uuid::Uuid,
    pub paper: Paper,
    #[serde(default)]
    pub position: ReadingPosition,
    #[serde(default)]
    pub(crate) progress: ReadingProgress,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReadingProgress {
    pub page_count: usize,
    pub viewed: BTreeSet<usize>,
}

#[derive(Default)]
pub struct SavedPapers {
    entries: Vec<SavedPaper>,
    by_edition: HashMap<PaperId, usize>,
    unreadable_records: usize,
}

impl SavedPapers {
    pub fn entries(&self) -> &[SavedPaper] {
        &self.entries
    }

    pub fn unreadable_records(&self) -> usize {
        self.unreadable_records
    }

    pub fn by_subject(&self) -> BTreeMap<&str, Vec<&SavedPaper>> {
        let mut subjects = BTreeMap::<_, Vec<_>>::new();

        for entry in &self.entries {
            if entry.paper.categories.is_empty() {
                subjects.entry(UNCATEGORIZED).or_default().push(entry);
            }

            for category in &entry.paper.categories {
                subjects.entry(category.as_str()).or_default().push(entry);
            }
        }

        subjects
    }

    // A provider record has no pagination of its own. Only offer a shortcut
    // when it identifies one saved copy, without moving notes across editions.
    pub(crate) fn readable_copy(&self, id: &PaperId) -> Option<&Paper> {
        if id.has_pdf() {
            return None;
        }

        let mut matches = self
            .entries
            .iter()
            .map(|entry| &entry.paper)
            .filter(|paper| {
                paper.id.has_pdf()
                    && (paper.id.work_id() == id.work_id()
                        || paper.medline_id() == Some(id.work_id()))
                    && paper.id.version() == id.version()
            });
        let copy = matches.next()?;
        matches.next().is_none().then_some(copy)
    }

    pub(crate) fn record(&self, id: &PaperId) -> Option<&SavedPaper> {
        let index = *self.by_edition.get(id)?;
        self.entries.get(index)
    }

    fn record_mut(&mut self, id: &PaperId) -> Option<&mut SavedPaper> {
        let index = *self.by_edition.get(id)?;
        self.entries.get_mut(index)
    }

    pub fn position(&self, id: &PaperId) -> Option<ReadingPosition> {
        self.record(id).map(|entry| entry.position)
    }

    pub(crate) fn confirm_position(&mut self, id: &PaperId, position: ReadingPosition) {
        if let Some(record) = self.record_mut(id) {
            record.position = position;
        }
    }

    pub(crate) fn progress_mut(&mut self, id: &PaperId) -> Option<&mut ReadingProgress> {
        self.record_mut(id).map(|entry| &mut entry.progress)
    }

    pub(crate) fn insert(&mut self, record: SavedPaper) {
        if let Some(entry) = self.record_mut(&record.paper.id) {
            *entry = record;
        } else {
            self.entries.push(record);
        }

        self.sort_by_title();
    }

    pub(crate) fn remove(&mut self, id: &PaperId) {
        self.entries.retain(|entry| entry.paper.id != *id);
        self.rebuild_edition_index();
    }

    fn sort_by_title(&mut self) {
        self.entries.sort_by(|first, second| {
            first
                .paper
                .title
                .cmp(&second.paper.title)
                .then_with(|| first.paper.id.cmp(&second.paper.id))
        });
        self.rebuild_edition_index();
    }

    fn rebuild_edition_index(&mut self) {
        self.by_edition.clear();
        self.by_edition.reserve(self.entries.len());

        for (index, record) in self.entries.iter().enumerate() {
            self.by_edition
                .entry(record.paper.id.clone())
                .or_insert(index);
        }
    }
}

pub struct Library {
    directory: PathBuf,
}

pub(crate) struct LibraryWriteLock {
    file: fs::File,
}

impl Drop for LibraryWriteLock {
    fn drop(&mut self) {
        // A child starting concurrently can retain the descriptor until exec.
        // Release the lock when the transaction ends even if that copy is still open.
        let _ = self.file.unlock();
    }
}

pub(crate) struct SaveOutcome {
    pub record: SavedPaper,
    /// Whether this write created the versioned record under the library lock.
    pub created: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveMode {
    Update,
    Ensure,
}

impl Library {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn load(&self) -> io::Result<SavedPapers> {
        let mut saved = SavedPapers::default();
        let files = match fs::read_dir(&self.directory) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(saved),
            Err(error) => return Err(error),
        };

        for file in files {
            let path = file?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                match read_record(&path) {
                    Ok(entry) => saved.entries.push(entry),
                    Err(_) => saved.unreadable_records += 1,
                }
            }
        }

        saved.sort_by_title();
        Ok(saved)
    }

    pub fn save(&self, paper: Paper, position: ReadingPosition) -> io::Result<SavedPaper> {
        self.save_with_status(paper, position)
            .map(|outcome| outcome.record)
    }

    pub(crate) fn save_with_status(
        &self,
        paper: Paper,
        position: ReadingPosition,
    ) -> io::Result<SaveOutcome> {
        self.save_record(paper, position, SaveMode::Update)
    }

    /// Save a missing edition at page one, or return the existing record as stored on disk.
    pub fn ensure_saved(&self, paper: Paper) -> io::Result<SavedPaper> {
        self.ensure_saved_at(paper, ReadingPosition::default())
            .map(|outcome| outcome.record)
    }

    pub(crate) fn ensure_saved_at(
        &self,
        paper: Paper,
        initial_position: ReadingPosition,
    ) -> io::Result<SaveOutcome> {
        self.save_record(paper, initial_position, SaveMode::Ensure)
    }

    fn save_record(
        &self,
        paper: Paper,
        position: ReadingPosition,
        mode: SaveMode,
    ) -> io::Result<SaveOutcome> {
        let _lock = self.lock_writes()?;
        self.save_record_locked(paper, position, mode)
    }

    /// Use this when a research-state transaction already holds the library write lock.
    pub(crate) fn ensure_saved_locked(
        &self,
        paper: Paper,
        position: ReadingPosition,
    ) -> io::Result<SaveOutcome> {
        self.save_record_locked(paper, position, SaveMode::Ensure)
    }

    fn save_record_locked(
        &self,
        mut paper: Paper,
        position: ReadingPosition,
        mode: SaveMode,
    ) -> io::Result<SaveOutcome> {
        let path = self.path(&paper.id)?;
        let existing = read_optional_record(&path)?;
        let created = existing.is_none();

        let mut progress = ReadingProgress::default();
        if let Some(existing) = existing {
            if mode == SaveMode::Ensure {
                return Ok(SaveOutcome {
                    record: existing,
                    created,
                });
            }

            progress = existing.progress;
            paper.categories.extend(existing.paper.categories);
            paper.published_at = paper.published_at.or(existing.paper.published_at);
            paper.fill_missing_publication(existing.paper.publication);
        }

        let mut unique = HashSet::new();
        paper
            .categories
            .retain(|category| unique.insert(category.clone()));

        // Pending resume updates compare this record with the copy read from disk.
        if let Some(publication) = &mut paper.publication {
            publication.cited_by_count = None;
        }

        let record = SavedPaper {
            save_id: uuid::Uuid::new_v4(),
            paper,
            position,
            progress,
        };
        self.write_record(&path, &record)?;

        Ok(SaveOutcome { record, created })
    }

    pub fn remove(&self, id: &PaperId) -> io::Result<()> {
        let path = self.path(id)?;
        let _lock = self.lock_writes()?;

        // Another session may have removed this version since the list was loaded.
        if read_optional_record(&path)?.is_none() {
            return Ok(());
        }

        fs::remove_file(path)
    }

    /// The caller holds the library write lock until both the record and its memberships are removed.
    pub(crate) fn prepare_unlink(
        &self,
        id: &PaperId,
        expected_save: Option<uuid::Uuid>,
    ) -> io::Result<Option<(PathBuf, String)>> {
        let path = self.path(id)?;
        let Some(record) = read_optional_record(&path)? else {
            return Ok(None);
        };

        if expected_save.is_some_and(|expected| record.save_id != expected) {
            return Err(io::Error::other(
                "Saved paper changed. Review removal again.",
            ));
        }

        Ok(Some((path, record.paper.title)))
    }

    /// The caller checks Finished under this same library lock.
    pub(crate) fn record_pages_locked(
        &self,
        id: &PaperId,
        save_id: uuid::Uuid,
        pages: &ReadingProgress,
    ) -> io::Result<Option<ReadingProgress>> {
        let path = self.path(id)?;
        let Some(mut record) = read_optional_record(&path)? else {
            return Ok(None);
        };
        if record.save_id != save_id {
            return Ok(None);
        }

        if !pages.viewed.is_subset(&record.progress.viewed) {
            record.progress.viewed.extend(&pages.viewed);
            record.progress.page_count = pages.page_count;
            self.write_record(&path, &record)?;
        }

        Ok(Some(record.progress))
    }

    pub fn update_position(&self, id: &PaperId, position: ReadingPosition) -> io::Result<()> {
        self.update_position_record(id, position, |_| true)
            .map(|_| ())
    }

    pub(crate) fn update_bookmark_position(
        &self,
        id: &PaperId,
        save_id: uuid::Uuid,
        position: ReadingPosition,
    ) -> io::Result<Option<SavedPaper>> {
        self.update_position_record(id, position, |record| record.save_id == save_id)
    }

    /// Advance a saved record only if it still matches, and return the current record.
    pub(crate) fn advance_position_from(
        &self,
        expected: &SavedPaper,
        position: ReadingPosition,
    ) -> io::Result<Option<SavedPaper>> {
        // Pages viewed in another window are independent of a pending resume update.
        self.update_position_record(&expected.paper.id, position, |record| {
            expected.save_id == record.save_id
                && expected.paper == record.paper
                && expected.position == record.position
        })
    }

    fn update_position_record(
        &self,
        id: &PaperId,
        position: ReadingPosition,
        current: impl FnOnce(&SavedPaper) -> bool,
    ) -> io::Result<Option<SavedPaper>> {
        let path = self.path(id)?;
        let _lock = self.lock_writes()?;
        let Some(mut record) = read_optional_record(&path)? else {
            return Ok(None);
        };

        if !current(&record) {
            return Ok(Some(record));
        }

        record.position = position;
        self.write_record(&path, &record)?;
        Ok(Some(record))
    }

    pub(crate) fn saved_record(&self, id: &PaperId) -> io::Result<Option<SavedPaper>> {
        read_optional_record(&self.path(id)?)
    }

    pub(crate) fn saved_paper(&self, id: &PaperId) -> io::Result<Option<Paper>> {
        Ok(self
            .saved_record(id)?
            .map(|entry| entry.paper)
            .filter(|paper| paper.id == *id))
    }

    pub(crate) fn is_saved(&self, id: &PaperId) -> io::Result<bool> {
        Ok(self.saved_record(id)?.is_some())
    }

    fn path(&self, id: &PaperId) -> io::Result<PathBuf> {
        let filename = format!("{}.json", paper_files::file_stem(id)?);

        Ok(self.directory.join(filename))
    }

    pub(crate) fn lock_writes(&self) -> io::Result<LibraryWriteLock> {
        let lock = self.open_write_lock()?;

        // Atomic replacements keep readers safe. This lock also protects a writer's read and merge.
        lock.lock()?;

        Ok(LibraryWriteLock { file: lock })
    }

    pub(crate) fn try_lock_writes(&self) -> io::Result<LibraryWriteLock> {
        let lock = self.open_write_lock()?;
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => {
                io::Error::new(io::ErrorKind::WouldBlock, "Library is busy. Try again.")
            }
            fs::TryLockError::Error(error) => error,
        })?;

        Ok(LibraryWriteLock { file: lock })
    }

    fn open_write_lock(&self) -> io::Result<fs::File> {
        fs::create_dir_all(&self.directory)?;
        fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.directory.join(".lock"))
    }

    fn write_record(&self, path: &Path, record: &SavedPaper) -> io::Result<()> {
        let data = if record.paper.id.has_pdf() {
            serde_json::to_vec(record)?
        } else {
            serde_json::to_vec(&serde_json::json!({
                "save_id": record.save_id,
                "paper": record.paper,
            }))?
        };
        let mut staged = NamedTempFile::new_in(&self.directory)?;

        staged.write_all(&data)?;
        staged.as_file().sync_all()?;
        staged.persist(path).map_err(|error| error.error)?;

        Ok(())
    }
}

fn read_optional_record(path: &Path) -> io::Result<Option<SavedPaper>> {
    match read_record(path) {
        Ok(record) => Ok(Some(record)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_record(path: &Path) -> io::Result<SavedPaper> {
    const BUFFER_SIZE: usize = 8192;

    let file = fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(BUFFER_SIZE);
    (&file).take(BUFFER_SIZE as u64).read_to_end(&mut bytes)?;

    // Parse ordinary records directly from memory. Stream larger ones from the
    // same open file so the input buffer stays bounded across large abstracts.
    let record: SavedPaper = if bytes.len() < BUFFER_SIZE {
        serde_json::from_slice(&bytes)?
    } else {
        let reader = bytes.as_slice().chain(BufReader::new(file));
        serde_json::from_reader(reader)?
    };

    // A misplaced record cannot represent membership for the version named by its file.
    let expected_stem = paper_files::file_stem(&record.paper.id)?;
    if path.file_stem() != Some(expected_stem.as_ref()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Saved record belongs to a different paper version",
        ));
    }

    Ok(record)
}

#[cfg(test)]
mod lookup_tests {
    use super::*;
    use std::num::NonZeroU32;

    fn saved(id: PaperId, title: &str, page: usize) -> SavedPaper {
        let feed = include_str!("../tests/fixtures/arxiv/papers.xml");
        let mut paper = crate::arxiv::parse_feed(feed).unwrap().remove(0);
        paper.id = id;
        paper.title = title.into();

        SavedPaper {
            paper,
            position: ReadingPosition {
                page,
                ..ReadingPosition::default()
            },
            save_id: uuid::Uuid::new_v4(),
            progress: ReadingProgress::default(),
        }
    }

    #[test]
    fn refresh_recognizes_an_identical_resave_and_rejects_a_stale_position() {
        let directory = tempfile::tempdir().unwrap();
        let reader = Library::new(directory.path().to_owned());
        let other_window = Library::new(directory.path().to_owned());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let original = saved(id.clone(), "Same title", 3);

        reader
            .save(original.paper.clone(), original.position)
            .unwrap();
        let snapshot = reader.load().unwrap();
        let stale = snapshot.record(&id).unwrap();

        other_window.remove(&id).unwrap();
        let replacement = other_window
            .save(original.paper, original.position)
            .unwrap();
        assert_ne!(stale.save_id, replacement.save_id);

        let refreshed = reader.load().unwrap();
        assert_eq!(refreshed.record(&id), Some(&replacement));

        let pending = ReadingPosition {
            page: 9,
            ..original.position
        };
        let current = reader.advance_position_from(stale, pending).unwrap();
        assert_eq!(current.as_ref(), Some(&replacement));
        assert_eq!(
            reader.load().unwrap().position(&id),
            Some(original.position)
        );
    }

    #[test]
    fn lookup_tracks_edition_identity_across_resort_removal_and_reinsertion() {
        let first = PaperId::new("2501.01234", NonZeroU32::MIN);
        let second = PaperId::new("2501.01234", NonZeroU32::new(2).unwrap());
        let other = PaperId::new("2501.05678", NonZeroU32::MIN);
        let mut papers = SavedPapers::default();

        papers.insert(saved(first.clone(), "C", 1));
        papers.insert(saved(second.clone(), "B", 2));
        papers.insert(saved(other.clone(), "B", 3));
        assert_eq!(papers.position(&first).unwrap().page, 1);

        papers.insert(saved(first.clone(), "A", 4));
        assert_eq!(papers.entries()[0].paper.id, first);
        assert_eq!(papers.position(&first).unwrap().page, 4);
        assert_eq!(papers.position(&second).unwrap().page, 2);

        papers.remove(&first);
        assert!(papers.position(&first).is_none());
        assert_eq!(papers.position(&other).unwrap().page, 3);

        let resume = ReadingPosition {
            page: 9,
            ..ReadingPosition::default()
        };
        papers.confirm_position(&second, resume);
        papers.progress_mut(&other).unwrap().viewed.insert(1);

        papers.insert(saved(first.clone(), "D", 5));
        assert_eq!(papers.position(&second), Some(resume));
        assert_eq!(papers.position(&first).unwrap().page, 5);
        assert!(papers.record(&other).unwrap().progress.viewed.contains(&1));
        assert!(papers.record(&second).unwrap().progress.viewed.is_empty());
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn blocking_write_lock_releases_with_an_inherited_descriptor_open() {
        assert_write_lock_releases(Library::lock_writes);
    }

    #[test]
    fn nonblocking_write_lock_releases_with_an_inherited_descriptor_open() {
        assert_write_lock_releases(Library::try_lock_writes);
    }

    fn assert_write_lock_releases(acquire: fn(&Library) -> io::Result<LibraryWriteLock>) {
        let profile = tempfile::tempdir().unwrap();
        let library_path = profile.path().join("library");
        let owner = Library::new(library_path.clone());
        let contender = Library::new(library_path);

        let lock = acquire(&owner).unwrap();
        // A child paused before exec shares the same open file description.
        let inherited_descriptor = lock.file.try_clone().unwrap();

        let busy = contender
            .try_lock_writes()
            .err()
            .expect("owner holds the lock");
        assert_eq!(busy.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(busy.to_string(), "Library is busy. Try again.");

        drop(lock);
        let _next_lock = contender
            .try_lock_writes()
            .expect("the owner finished while the inherited descriptor is still open");
        drop(inherited_descriptor);
    }
}
