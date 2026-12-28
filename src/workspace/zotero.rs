//! One-way Zotero RDF import. Review is read-only. Each confirmed write
//! uses the normal Saved papers, notes or Projects store and can be retried.

mod dialog;
mod files;
mod rdf;
#[cfg(test)]
mod tests;

pub(super) use dialog::Dialog;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use super::research::{ResearchStore, same_members};
use crate::library::{Library, ReadingPosition};
use crate::paper::{Paper, PaperId};
use crate::paper_notes::{PaperNotes, read_markdown};
use crate::pdf::PdfCache;

pub(super) struct Job {
    operation: Operation,
    progress: Arc<Progress>,
    reply: mpsc::Sender<io::Result<Outcome>>,
}

enum Operation {
    Review(PathBuf),
    Import(Plan),
}

enum Outcome {
    Reviewed(Plan),
    Finished(Report),
}

#[derive(Default)]
struct Progress {
    stopped: AtomicBool,
    completed: AtomicUsize,
}

impl Progress {
    fn check(&self) -> io::Result<()> {
        if self.stopped.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stopped"));
        }
        Ok(())
    }
}

impl Job {
    pub(super) fn run(
        self,
        library: &Library,
        cache: &PdfCache,
        notes: &PaperNotes,
        research: &ResearchStore,
    ) {
        let stores = Stores {
            library,
            cache,
            notes,
            research,
        };
        let result = match self.operation {
            Operation::Review(path) => stores.review(&path, &self.progress).map(Outcome::Reviewed),
            Operation::Import(plan) => Ok(Outcome::Finished(stores.import(plan, &self.progress))),
        };
        let _ = self.reply.send(result);
    }
}

struct Stores<'a> {
    library: &'a Library,
    cache: &'a PdfCache,
    notes: &'a PaperNotes,
    research: &'a ResearchStore,
}

#[derive(Default)]
struct Notices {
    lines: Vec<String>,
    omitted: usize,
}

impl Notices {
    fn push(&mut self, message: impl AsRef<str>) {
        if self.lines.len() == 500 {
            self.omitted += 1;
            return;
        }
        let message = message.as_ref();
        let mut line: String = message
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        if line.len() < message.len() {
            line.push('…');
        }
        self.lines.push(line);
    }

    fn item(&mut self, title: &str, reason: &str) {
        let title: String = title.chars().take(100).collect();
        self.push(format!("{reason} — {title}"));
    }
}

struct Plan {
    root: PathBuf,
    source: String,
    matching_projects: usize,
    conflicts: usize,
    editions: Vec<Edition>,
    collections: Vec<rdf::Collection>,
    existing: usize,
    items: usize,
    notices: Notices,
}

struct Edition {
    paper: Arc<Paper>,
    id: PaperId,
    attachment: Option<String>,
    notes: Arc<str>,
}

#[derive(Default)]
struct Report {
    saved: usize,
    existing: usize,
    notes: usize,
    projects: usize,
    kept_projects: usize,
    failed: usize,
    stopped: bool,
    notices: Notices,
}

impl Stores<'_> {
    fn review(&self, path: &Path, progress: &Progress) -> io::Result<Plan> {
        progress.check()?;
        let (root, xml) = files::export(path)?;
        let mut notices = Notices::default();
        let export = rdf::parse(&xml, &mut notices)?;
        drop(xml);
        progress.check()?;

        let saved = self.library.load()?;
        let mut existing = HashMap::new();
        let mut saved_pdfs: HashMap<&str, Vec<PaperId>> = HashMap::new();
        let mut dois = HashMap::new();
        for entry in saved.entries() {
            let paper = &entry.paper;
            existing.insert(&paper.id, paper);
            if matches!(
                paper.id,
                PaperId::Zotero {
                    pdf_digest: Some(_),
                    ..
                }
            ) {
                saved_pdfs
                    .entry(paper.id.work_id())
                    .or_default()
                    .push(paper.id.clone());
            }
            if let Some(doi) = paper.publication.as_ref().and_then(|p| p.doi.as_ref()) {
                dois.insert(doi.to_lowercase(), paper.id.work_id().to_owned());
            }
        }

        let source = path.file_name().unwrap_or_default().to_string_lossy();
        let mut plan = Plan {
            root,
            source: source.chars().filter(|c| !c.is_control()).collect(),
            matching_projects: 0,
            conflicts: 0,
            editions: Vec::new(),
            collections: export.collections,
            existing: 0,
            items: export.items.len(),
            notices,
        };
        let mut seen = HashMap::new();
        let mut memberships = Vec::new();
        for item in export.items {
            progress.check()?;
            let paper = Arc::new(item.paper);
            let notes: Arc<str> = item.notes.into();
            let work = paper.id.work_id();
            if let Some(doi) = paper.publication.as_ref().and_then(|p| p.doi.as_ref())
                && let Some(other) = dois.insert(doi.to_lowercase(), work.to_owned())
                && other != work
            {
                plan.notices
                    .item(&paper.title, "Same DOI as another work. Kept separate");
            }

            let mut missing_copy = false;
            let mut copies = plan.copies(&paper, item.attachments, progress)?;
            if copies.is_empty() {
                if let Some(ids) = saved_pdfs.get(work)
                    && !existing.contains_key(&paper.id)
                {
                    for id in ids {
                        progress.check()?;
                        if files::verify_saved(self.cache, id).is_ok() {
                            copies.push((id.clone(), None));
                        } else {
                            missing_copy = true;
                            plan.notices.item(
                                &paper.title,
                                "Saved PDF unavailable. Restore the original file and retry",
                            );
                        }
                    }
                    if !copies.is_empty() {
                        plan.notices.item(&paper.title, "Using saved PDF copies");
                    }
                } else {
                    copies.push((paper.id.clone(), None));
                }
            }

            let mut members = Vec::new();
            for (id, attachment) in copies {
                if let Some(index) = seen.get(&id) {
                    members.push(*index);
                    plan.notices
                        .item(&paper.title, "Duplicate. Using first metadata and notes");
                    continue;
                }

                if id.has_pdf() && !existing.contains_key(&id) && existing.contains_key(&paper.id) {
                    plan.notices.item(
                        &paper.title,
                        "New PDF edition. Existing metadata-only paper and notes stay separate",
                    );
                }

                if let Some(stored) = existing.get(&id) {
                    plan.existing += 1;
                    if stored.title != paper.title
                        || stored.summary != paper.summary
                        || stored.publication != paper.publication
                    {
                        plan.notices.item(&paper.title, "Keeping saved metadata");
                    }
                }

                let index = plan.editions.len();
                seen.insert(id.clone(), index);
                members.push(index);
                plan.editions.push(Edition {
                    id,
                    attachment,
                    paper: paper.clone(),
                    notes: notes.clone(),
                });
            }

            // A partial Project would conflict with its own retry after restoring the file.
            if missing_copy {
                members.clear();
            }
            memberships.push(members);
            progress.completed.fetch_add(1, Ordering::Relaxed);
        }

        plan.expand_collections(&memberships, self.research)?;
        progress.check()?;
        Ok(plan)
    }

    fn import(&self, plan: Plan, progress: &Progress) -> Report {
        let mut report = Report::default();
        self.apply(&plan, progress, &mut report);
        for line in plan.notices.lines {
            report.notices.push(line);
        }
        report.notices.omitted += plan.notices.omitted;
        report
    }

    fn apply(&self, plan: &Plan, progress: &Progress, report: &mut Report) {
        if progress.check().is_err() {
            report.stopped = true;
            return;
        }

        // Refuse a busy library before copying any attachments. Recheck
        // under a short write lock for each individual commit.
        if let Err(error) = self.library.try_lock_writes() {
            report.failed += 1;
            report.notices.push(error.to_string());
            return;
        }

        let mut saved = Vec::new();
        for edition in &plan.editions {
            if progress.check().is_err() {
                report.stopped = true;
                return;
            }

            match self.save(&plan.root, edition, progress) {
                Ok(created) => {
                    saved.push(true);
                    if created {
                        report.saved += 1;
                    } else {
                        report.existing += 1;
                    }
                    self.save_notes(edition, report);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    report.stopped = true;
                    return;
                }
                Err(error) => {
                    saved.push(false);
                    report.failed += 1;
                    report
                        .notices
                        .item(&edition.paper.title, &format!("Paper failed ({error})"));
                }
            }
            progress.completed.fetch_add(1, Ordering::Relaxed);
        }

        for collection in &plan.collections {
            if progress.check().is_err() {
                report.stopped = true;
                return;
            }

            if collection.members.iter().any(|&index| !saved[index]) {
                report.failed += 1;
                report
                    .notices
                    .item(&collection.name, "Skipped Project with unsaved papers");
                continue;
            }
            let ids = collection
                .members
                .iter()
                .map(|&i| plan.editions[i].id.clone())
                .collect();
            match self.research.import_collection(&collection.name, ids) {
                Ok(true) => report.projects += 1,
                Ok(false) => report.kept_projects += 1,
                Err(error) => {
                    report.failed += 1;
                    report
                        .notices
                        .item(&collection.name, &format!("Project skipped ({error})"));
                }
            }
            progress.completed.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn save(&self, root: &Path, edition: &Edition, progress: &Progress) -> io::Result<bool> {
        let copied = if let Some(reference) = &edition.attachment {
            files::install(self.cache, &edition.id, root, reference, progress)?
        } else {
            false
        };

        let reuse = edition.attachment.is_none() && edition.id.has_pdf();
        if reuse {
            files::verify_saved(self.cache, &edition.id).map_err(|_| {
                io::Error::other("Saved PDF unavailable. Restore the original file and retry")
            })?;
        }

        let lock = self.library.try_lock_writes()?;
        progress.check()?;
        if reuse {
            // A fileless export can reuse an edition, never recreate a removed PDF.
            if self.library.saved_paper(&edition.id)?.is_none() {
                return Err(io::Error::other("Saved copy removed. Review again"));
            }
            return Ok(false);
        }

        let mut paper = (*edition.paper).clone();
        paper.id = edition.id.clone();
        let result = self
            .library
            .ensure_saved_locked(paper, ReadingPosition::default());
        drop(lock);
        self.research.record_save(&result);
        match result {
            Ok(saved) => Ok(saved.created),
            // A concurrent save may already rely on the same cache entry.
            Err(error) if copied => {
                Err(io::Error::other(format!("PDF copied, retry save. {error}")))
            }
            Err(error) => Err(error),
        }
    }

    fn save_notes(&self, edition: &Edition, report: &mut Report) {
        if edition.notes.is_empty() {
            return;
        }

        let mut paper = (*edition.paper).clone();
        paper.id = edition.id.clone();
        let current = self
            .notes
            .path(&paper.id)
            .and_then(|path| read_markdown(&path));
        match current {
            Ok(Some(text)) => {
                if text != *edition.notes {
                    report.notices.item(
                        &paper.title,
                        "Kept existing notes. Skipped incoming notes and tags",
                    );
                }
            }
            Ok(None) => match super::notes::write_note(self.notes, &paper, &edition.notes, None) {
                Ok(()) => report.notes += 1,
                Err(error) => {
                    report.failed += 1;
                    report
                        .notices
                        .item(&paper.title, &format!("Notes failed ({error})"));
                }
            },
            Err(error) => {
                report.failed += 1;
                report.notices.item(
                    &paper.title,
                    &format!("Cannot read existing notes ({error})"),
                );
            }
        }
    }
}

impl Plan {
    fn copies(
        &mut self,
        paper: &Paper,
        attachments: Vec<String>,
        progress: &Progress,
    ) -> io::Result<Vec<(PaperId, Option<String>)>> {
        let work = paper.id.work_id();
        let mut copies = Vec::new();
        for reference in attachments {
            progress.check()?;
            match files::inspect(&self.root, &reference, progress) {
                Ok(digest) => {
                    let id = PaperId::Zotero {
                        zotero_id: work.to_owned(),
                        pdf_digest: Some(digest),
                    };
                    copies.push((id, Some(reference)));
                }
                Err(error) => self
                    .notices
                    .item(&paper.title, &format!("Skipped PDF ({error})")),
            }
        }

        Ok(copies)
    }

    fn expand_collections(
        &mut self,
        memberships: &[Vec<usize>],
        research: &ResearchStore,
    ) -> io::Result<()> {
        if self.collections.is_empty() {
            return Ok(());
        }

        let projects = research.projects_for_review()?;
        let mut names = HashMap::new();
        for project in projects.records() {
            let key = project.name().to_lowercase();
            if project.is_archived() {
                names.entry(key).or_insert(None);
            } else {
                names.insert(key, Some(project.papers().to_vec()));
            }
        }

        let mut remaining = 500_000usize;
        let mut complete = Vec::new();
        for mut collection in self.collections.drain(..) {
            if collection
                .members
                .iter()
                .any(|&i| memberships[i].is_empty())
            {
                self.notices
                    .item(&collection.name, "Skipped collection with missing papers");
                continue;
            }

            let mut members = Vec::new();
            let mut seen = HashSet::new();
            for index in collection.members {
                remaining = remaining
                    .checked_sub(memberships[index].len())
                    .ok_or_else(|| {
                        io::Error::other("Too many memberships. Export a smaller collection")
                    })?;
                for &member in &memberships[index] {
                    if seen.insert(member) {
                        members.push(member);
                    }
                }
            }

            let key = collection.name.to_lowercase();
            let ids: Vec<_> = members
                .iter()
                .map(|&index| self.editions[index].id.clone())
                .collect();
            if let Some(existing) = names.get(&key) {
                if existing
                    .as_ref()
                    .is_some_and(|papers| same_members(papers, &ids))
                {
                    self.matching_projects += 1;
                } else {
                    self.conflicts += 1;
                    self.notices.item(
                        &collection.name,
                        "Project name in use. Rename the collection to import it",
                    );
                }
            } else {
                names.insert(key, Some(ids));
            }
            collection.members = members;
            complete.push(collection);
        }
        self.collections = complete;
        Ok(())
    }
}
