use std::{fs, io, num::NonZeroUsize, path::Path};

use lru::LruCache;
use time::OffsetDateTime;

use crate::{
    library::{Library, ReadingPosition, SaveOutcome},
    paper::{Paper, PaperId},
    pdf::{CachedPdfRevision, PdfCache, check_edition, validate_cached_pdf},
};

use super::research::{
    MoveDirection, QueueCommand, QueueOutcome, QueueUndo, ReadingQueue, ResearchStore,
};

#[derive(Clone)]
pub(super) enum QueueJob {
    Refresh,
    SaveAndAdd {
        paper: Box<Paper>,
        opened_at: Option<OffsetDateTime>,
        initial_position: Option<ReadingPosition>,
    },
    Opened(PaperId, OffsetDateTime),
    Finish(PaperId, Option<OffsetDateTime>),
    Remove(PaperId, OffsetDateTime),
    Move(PaperId, OffsetDateTime, MoveDirection),
    Undo(QueueUndo),
}

pub(super) struct QueueReply {
    pub(super) job: QueueJob,
    pub(super) saved: Option<SaveOutcome>,
    pub(super) result: io::Result<QueueSnapshot>,
}

pub(super) struct QueueSnapshot {
    pub(super) queue: ReadingQueue,
    pub(super) outcome: QueueOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueuePdfStatus {
    Ready,
    Missing,
    Unavailable,
}

// Reuse validation across queue visits and Notebook sources without retaining
// every edition ever seen during a long session.
const RECENT_PDF_CHECKS: NonZeroUsize = NonZeroUsize::new(128).unwrap();

pub(super) struct QueuePdfChecks {
    ready: LruCache<PaperId, CachedPdfRevision>,
}

impl Default for QueuePdfChecks {
    fn default() -> Self {
        Self {
            ready: LruCache::new(RECENT_PDF_CHECKS),
        }
    }
}

impl QueuePdfChecks {
    pub(super) fn cached_status(&mut self, cache: &PdfCache, id: &PaperId) -> QueuePdfStatus {
        match cache.cached_path(id) {
            Ok(path) => self.status(id, &path),
            Err(_) => QueuePdfStatus::Unavailable,
        }
    }

    pub(super) fn status(&mut self, id: &PaperId, path: &Path) -> QueuePdfStatus {
        // Edition checks can read the entire file. Reject special files before opening them.
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) => {
                self.ready.pop(id);
                return if error.kind() == io::ErrorKind::NotFound {
                    QueuePdfStatus::Missing
                } else {
                    QueuePdfStatus::Unavailable
                };
            }
        };

        if !metadata.is_file() {
            self.ready.pop(id);
            return QueuePdfStatus::Unavailable;
        }
        let Ok(revision) = CachedPdfRevision::at_path(path, &metadata) else {
            self.ready.pop(id);
            return QueuePdfStatus::Unavailable;
        };

        if self.ready.get(id) == Some(&revision) {
            return QueuePdfStatus::Ready;
        }

        self.ready.pop(id);
        if check_edition(id, path)
            .and_then(|_| validate_cached_pdf(path))
            .is_err()
        {
            return QueuePdfStatus::Unavailable;
        }

        // An atomic replacement can race with PDF validation. Only report the revision it checked.
        if CachedPdfRevision::read(path).ok() != Some(revision) {
            return QueuePdfStatus::Unavailable;
        }

        // Retry failures on refresh. Only reuse success when file identity is available.
        if cfg!(unix) {
            self.ready.put(id.clone(), revision);
        }

        QueuePdfStatus::Ready
    }
}

impl QueueJob {
    pub(super) fn run(self, library: &Library, store: &ResearchStore) -> QueueReply {
        let saved = match &self {
            Self::SaveAndAdd {
                paper,
                initial_position,
                ..
            } => {
                let paper = (**paper).clone();
                let position = initial_position.unwrap_or_default();
                let result = library.ensure_saved_at(paper, position);
                match result {
                    Ok(record) => Some(record),
                    Err(error) => {
                        return QueueReply {
                            job: self,
                            saved: None,
                            result: Err(error),
                        };
                    }
                }
            }
            _ => None,
        };
        let result = self
            .apply(store)
            .map(|(queue, outcome)| QueueSnapshot { queue, outcome });

        // A competing unlink can win after ensure_saved releases the library lock.
        let saved = if result
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        {
            None
        } else {
            saved
        };
        QueueReply {
            job: self,
            saved,
            result,
        }
    }

    pub(super) fn add_target(&self) -> Option<&PaperId> {
        match self {
            Self::SaveAndAdd { paper, .. } => Some(&paper.id),
            _ => None,
        }
    }

    fn apply(&self, store: &ResearchStore) -> io::Result<(ReadingQueue, QueueOutcome)> {
        if self.add_target().is_some_and(|id| !id.has_pdf()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "No readable PDF",
            ));
        }
        if matches!(self, Self::Refresh) {
            return store
                .load_queue()
                .map(|queue| (queue, QueueOutcome::Unchanged));
        }

        // Assign Add and Undo activation time after acquiring the library lock.
        let update = if matches!(self, Self::Opened(..)) {
            store.apply_queue(self.command())?
        } else {
            let expected = match self {
                Self::Move(id, since, _) | Self::Remove(id, since) => Some((id, Some(*since))),
                Self::Finish(id, since) => Some((id, *since)),
                _ => None,
            };
            store.apply_queue_with(expected, || self.command())?
        };
        Ok((update.queue, update.outcome))
    }

    fn command(&self) -> QueueCommand {
        match self {
            Self::Refresh => unreachable!("Refresh reads the queue without a command"),
            Self::SaveAndAdd {
                paper, opened_at, ..
            } => QueueCommand::Add {
                id: paper.id.clone(),
                queued_at: OffsetDateTime::now_utc(),
                opened_at: *opened_at,
            },
            Self::Opened(id, at) => QueueCommand::Opened {
                id: id.clone(),
                at: *at,
            },
            Self::Finish(id, _) => QueueCommand::Finish(id.clone()),
            Self::Remove(id, _) => QueueCommand::Remove(id.clone()),
            Self::Move(id, _, direction) => QueueCommand::Move {
                id: id.clone(),
                direction: *direction,
            },
            Self::Undo(token) => QueueCommand::Undo {
                token: token.clone(),
                at: OffsetDateTime::now_utc(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, num::NonZeroU32};

    use super::*;

    #[cfg(unix)]
    #[test]
    fn queue_reuses_only_recent_successful_checks() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("paper.pdf");
        fs::write(
            &path,
            include_bytes!("../../tests/fixtures/physical-pages.pdf"),
        )
        .unwrap();

        let mut checks = QueuePdfChecks {
            ready: LruCache::new(NonZeroUsize::MIN),
        };
        let first = PaperId::new("2601.12345", NonZeroU32::MIN);
        let second = PaperId::new("2601.12346", NonZeroU32::MIN);
        assert_eq!(checks.status(&first, &path), QueuePdfStatus::Ready);
        assert!(checks.ready.contains(&first));

        assert_eq!(checks.status(&second, &path), QueuePdfStatus::Ready);
        assert!(!checks.ready.contains(&first));
        assert!(checks.ready.contains(&second));

        fs::write(&path, b"damaged").unwrap();
        assert_eq!(checks.status(&second, &path), QueuePdfStatus::Unavailable);
        assert!(checks.ready.is_empty());
    }

    #[test]
    fn queue_rejects_a_readable_but_different_openalex_copy() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("paper.pdf");
        let original = include_bytes!("../../tests/fixtures/physical-pages.pdf");
        let digest = blake3::hash(original).to_hex();
        let id = PaperId::openalex("W123", &digest).unwrap();
        let mut checks = QueuePdfChecks::default();

        fs::write(&path, original).unwrap();
        assert_eq!(checks.status(&id, &path), QueuePdfStatus::Ready);

        let replacement = include_bytes!("../../tests/fixtures/raster-retention.pdf");
        fs::write(&path, replacement).unwrap();
        assert_eq!(checks.status(&id, &path), QueuePdfStatus::Unavailable);
    }

    #[test]
    fn cached_pdf_status_revalidates_same_size_and_timestamp_replacements() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("paper.pdf");
        let id = PaperId::new("2601.12345", NonZeroU32::MIN);
        let valid = include_bytes!("../../tests/fixtures/physical-pages.pdf").as_slice();
        let header = b"%PDF-1.7\n";
        let mut corrupt = vec![b' '; valid.len()];
        corrupt[..header.len()].copy_from_slice(header);

        let transitions = [
            (valid, QueuePdfStatus::Ready, corrupt.as_slice()),
            (corrupt.as_slice(), QueuePdfStatus::Unavailable, valid),
        ];
        let results = transitions.map(|(original, initial_status, replacement)| {
            fs::write(&path, original).unwrap();
            let before = fs::metadata(&path).unwrap();
            let modified = before.modified().unwrap();
            let mut checks = QueuePdfChecks::default();
            assert_eq!(checks.status(&id, &path), initial_status);

            let staged = tempfile::NamedTempFile::new_in(profile.path()).unwrap();
            fs::write(staged.path(), replacement).unwrap();
            staged.as_file().set_modified(modified).unwrap();
            staged.persist(&path).unwrap();
            let after = fs::metadata(&path).unwrap();
            assert_eq!(after.len(), before.len());
            assert_eq!(after.modified().unwrap(), modified);

            checks.status(&id, &path)
        });

        assert_eq!(
            results,
            [QueuePdfStatus::Unavailable, QueuePdfStatus::Ready]
        );
    }

    #[test]
    fn queue_refresh_reports_a_corrupt_pdf_and_detects_a_replacement() {
        let profile = tempfile::tempdir().unwrap();
        let library_directory = profile.path().join("library");
        let library = Library::new(library_directory.clone());
        let store = ResearchStore::new(library_directory);
        let cache = PdfCache::new(profile.path().join("pdfs"));
        let mut checks = QueuePdfChecks::default();
        let paper = Paper {
            id: PaperId::new("2601.12345", NonZeroU32::MIN),
            title: "Queue cache fixture".into(),
            authors: Vec::new(),
            summary: String::new(),
            categories: Vec::new(),
            pdf_url: String::new(),
            pdf_check_failed: false,
            published_at: None,
            publication: None,
        };
        let path = cache.cached_path(&paper.id).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let queued = QueueJob::SaveAndAdd {
            paper: Box::new(paper.clone()),
            opened_at: None,
            initial_position: None,
        }
        .run(&library, &store)
        .result
        .unwrap();
        assert_eq!(
            checks.cached_status(&cache, &queued.queue.up_next()[0].id),
            QueuePdfStatus::Missing
        );
        assert_eq!(queued.queue.up_next()[0].id, paper.id);

        fs::write(&path, b"%PDF-1.7\nAn incomplete PDF").unwrap();
        let damaged = QueueJob::Refresh.run(&library, &store).result.unwrap();
        assert_eq!(
            checks.cached_status(&cache, &damaged.queue.up_next()[0].id),
            QueuePdfStatus::Unavailable
        );

        let replacement = path.with_extension("staged");
        fs::write(
            &replacement,
            include_bytes!("../../tests/fixtures/physical-pages.pdf"),
        )
        .unwrap();
        fs::rename(replacement, &path).unwrap();
        let repaired = QueueJob::Refresh.run(&library, &store).result.unwrap();
        assert_eq!(
            checks.cached_status(&cache, &repaired.queue.up_next()[0].id),
            QueuePdfStatus::Ready
        );
        assert_eq!(repaired.queue.up_next()[0].id, paper.id);
    }
}
