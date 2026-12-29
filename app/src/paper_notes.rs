mod transfer;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
use time::OffsetDateTime;

use crate::markdown::word_count;
use crate::paper::{Paper, PaperId};
use crate::paper_files;

const MAX_EXCERPT_CHARS: usize = 160;
const DRAFT_PREFIX: &str = "draft-";
const RECOVERY_PREFIX: &str = ".didakt-notes-";
const SUFFIX: &str = ".notes.md";

pub(crate) struct NoteSummary {
    pub excerpt: String,
    pub words: usize,
}

#[derive(Clone, Debug)]
pub struct PaperNote {
    pub paper: Paper,
    pub modified_at: OffsetDateTime,
    pub markdown: String,
}

#[derive(Clone)]
pub struct PaperNotes {
    library: PathBuf,
    directory: PathBuf,
    source: Option<PathBuf>,
}

impl PaperNotes {
    pub fn new(library: &Path) -> Self {
        Self {
            library: library.to_owned(),
            directory: library.join("notes"),
            source: None,
        }
    }

    pub fn with_profile(library: &Path, pdf: &Path) -> Self {
        let mut store = Self::new(library);
        store.set_transfer_source(pdf);
        store
    }

    pub(crate) fn set_transfer_source(&mut self, pdf: &Path) {
        self.source = Some(pdf.to_owned());
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn path(&self, id: &PaperId) -> io::Result<PathBuf> {
        Ok(self.directory.join(filename(id)?))
    }

    pub fn read(&self, id: &PaperId) -> io::Result<Option<String>> {
        for (failed_id, error) in self.transfer()? {
            if failed_id == *id {
                return Err(error);
            }
        }

        read_markdown(&self.path(id)?)
    }

    /// Indicators must not trigger a transfer or load the full text of every note.
    pub fn ids(&self) -> io::Result<HashSet<PaperId>> {
        let mut ids = HashSet::new();
        for (id, path) in self.note_paths()? {
            if matches!(has_note_text(&path), Ok(true)) {
                ids.insert(id);
            }
        }

        Ok(ids)
    }

    fn note_paths(&self) -> io::Result<HashMap<PaperId, PathBuf>> {
        let mut paths: HashMap<_, _> = editions(&self.directory)?.into_iter().collect();
        if let Some(source) = self.pending_source()? {
            // A blank library note also takes precedence over an older cached copy.
            for (id, path) in editions(source)? {
                paths.entry(id).or_insert(path);
            }
        }

        Ok(paths)
    }

    pub(crate) fn summaries(&self) -> io::Result<HashMap<PaperId, NoteSummary>> {
        let mut summaries = HashMap::new();
        for (id, path) in self.note_paths()? {
            if let Ok(Some(summary)) = note_summary(&path) {
                summaries.insert(id, summary);
            }
        }

        Ok(summaries)
    }

    pub fn list(&self) -> io::Result<Vec<PaperNote>> {
        self.list_with_warnings().map(|(notes, _)| notes)
    }

    pub fn list_with_warnings(&self) -> io::Result<(Vec<PaperNote>, Vec<String>)> {
        let mut warnings = Vec::new();
        for (id, error) in self.transfer()? {
            warnings.push(format!("Could not transfer {id}. {error}"));
        }
        for id in self.conflicts()? {
            warnings.push(format!("Conflicting copy of {id} kept in notes/conflicts"));
        }

        let mut notes = Vec::new();
        for (id, path) in editions(&self.directory)? {
            let (markdown, modified_at) = match read_entry(&path) {
                Ok(entry) => entry,
                Err(error) => {
                    warnings.push(format!("Could not read notes for {id}. {error}"));
                    continue;
                }
            };
            if markdown.trim().is_empty() {
                continue;
            }

            let paper = match self.metadata(&id) {
                Ok(Some(paper)) => paper,
                Ok(None) => unidentified_paper(id),
                Err(error) => {
                    warnings.push(format!("Could not read metadata for {id}. {error}"));
                    unidentified_paper(id)
                }
            };
            notes.push(PaperNote {
                paper,
                modified_at,
                markdown,
            });
        }

        Ok((notes, warnings))
    }

    pub(crate) fn keep_draft(&self, id: &PaperId, text: &str) -> io::Result<PathBuf> {
        use std::io::Write;

        let stem = paper_files::file_stem(id)?;
        let write_copy = |directory: &Path| -> io::Result<PathBuf> {
            // Only complete, synced copies should appear in another window's catalog.
            let mut staged = tempfile::Builder::new()
                .prefix(DRAFT_PREFIX)
                .tempfile_in(directory)?;
            staged.write_all(text.as_bytes())?;
            staged.as_file().sync_all()?;

            let unique = staged
                .path()
                .file_name()
                .expect("temporary file has a name")
                .to_string_lossy();
            let path = directory.join(format!("{RECOVERY_PREFIX}{stem}.{unique}.md"));
            staged
                .persist_noclobber(&path)
                .map_err(|error| error.error)?;
            Ok(path)
        };

        write_copy(&self.directory)
            .or_else(|_| {
                // The workspace is protected from exports even when notes is unavailable.
                let workspace = self.library.join("workspace");
                fs::create_dir_all(&workspace)?;
                write_copy(&workspace)
            })
            .or_else(|_| write_copy(&std::env::temp_dir()))
    }

    pub(crate) fn draft_in_library(&self, path: &Path) -> bool {
        path.parent().is_some_and(|parent| {
            parent == self.directory || parent == self.library.join("workspace")
        })
    }

    pub(crate) fn recovered_drafts(&self, warnings: &mut Vec<String>) -> Vec<(PathBuf, PaperNote)> {
        let mut drafts = Vec::new();
        for directory in [&self.directory, &self.library.join("workspace")] {
            let Ok(entries) = fs::read_dir(directory) else {
                continue;
            };

            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(id) = name.to_str().and_then(recovered_edition) else {
                    continue;
                };
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    continue;
                }

                let path = entry.path();
                let (markdown, modified_at) = match read_entry(&path) {
                    Ok(contents) => contents,
                    Err(error) => {
                        warnings.push(format!("Could not read draft for {id}. {error}"));
                        continue;
                    }
                };

                let paper = self
                    .metadata(&id)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| unidentified_paper(id));
                drafts.push((
                    path,
                    PaperNote {
                        paper,
                        modified_at,
                        markdown,
                    },
                ));
            }
        }

        drafts
    }

    pub(crate) fn metadata(&self, id: &PaperId) -> io::Result<Option<Paper>> {
        let path = self.path(id)?.with_extension("json");
        if !path.try_exists()? {
            return Ok(None);
        }

        let file = fs::File::open(path)?;
        let paper: Paper = serde_json::from_reader(BufReader::new(file))?;
        if paper.id != *id {
            return Err(io::Error::other("Edition does not match the file name"));
        }

        Ok(Some(paper))
    }

    pub(crate) fn remember(&self, paper: &Paper) -> io::Result<()> {
        let path = self.path(&paper.id)?.with_extension("json");
        if path.try_exists()? {
            return Ok(());
        }

        fs::create_dir_all(&self.directory)?;
        let mut staged = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(&mut staged, paper)?;
        publish(staged, &path)
    }
}

fn read_entry(path: &Path) -> io::Result<(String, OffsetDateTime)> {
    let mut file = fs::File::open(path)?;
    let mut markdown = String::new();
    file.read_to_string(&mut markdown)?;
    let modified = file.metadata()?.modified()?;

    Ok((markdown, modified.into()))
}

// An unbookmarked sidecar may be the only surviving record of this edition.
fn unidentified_paper(id: PaperId) -> Paper {
    Paper {
        title: id.to_string(),
        pdf_url: id.fallback_url(),
        pdf_check_failed: false,
        id,
        authors: Vec::new(),
        categories: Vec::new(),
        summary: String::new(),
        published_at: None,
        publication: None,
    }
}

pub(crate) fn read_markdown(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn filename(id: &PaperId) -> io::Result<String> {
    Ok(format!("{}{SUFFIX}", paper_files::file_stem(id)?))
}

fn recovered_edition(name: &str) -> Option<PaperId> {
    let draft = name.strip_prefix(RECOVERY_PREFIX)?.strip_suffix(".md")?;
    let (stem, unique) = draft.rsplit_once('.')?;
    if !unique.starts_with(DRAFT_PREFIX) {
        return None;
    }

    edition(&format!("{stem}{SUFFIX}"))
}

fn edition(name: &str) -> Option<PaperId> {
    let stem = name.strip_suffix(SUFFIX)?;
    if let Some(id) = paper_files::external_edition(stem) {
        return Some(id);
    }

    let (archive, version) = stem.rsplit_once('v')?;
    let id = PaperId::new(archive.replace('_', "/"), version.parse().ok()?);

    // Only accept a reversible filename produced by Didakt, including archive IDs.
    (filename(&id).ok()? == name).then_some(id)
}

fn editions(directory: &Path) -> io::Result<Vec<(PaperId, PathBuf)>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };

    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        if let Some(id) = entry.file_name().to_str().and_then(edition)
            && entry.file_type()?.is_file()
        {
            files.push((id, entry.path()));
        }
    }

    Ok(files)
}

fn has_note_text(path: &Path) -> io::Result<bool> {
    let mut present = false;
    for line in BufReader::new(fs::File::open(path)?).lines() {
        present |= !line?.trim().is_empty();
    }

    Ok(present)
}

fn note_summary(path: &Path) -> io::Result<Option<NoteSummary>> {
    // Reference links can be defined later in the same note. Parse one document at a time.
    let markdown = fs::read_to_string(path)?;
    let Some(first) = markdown
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    else {
        return Ok(None);
    };

    let mut chars = first.chars().filter(|ch| !ch.is_control());
    let mut excerpt: String = chars.by_ref().take(MAX_EXCERPT_CHARS).collect();
    if chars.next().is_some() {
        excerpt.push('…');
    }

    Ok(Some(NoteSummary {
        excerpt,
        words: word_count(&markdown),
    }))
}

fn publish(staged: NamedTempFile, path: &Path) -> io::Result<()> {
    staged.as_file().sync_all()?;
    match staged.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.error),
    }
}

#[test]
fn europe_pmc_notes_recover_each_copy_without_a_bookmark() {
    let directory = tempfile::tempdir().unwrap();
    let mut expected = Vec::new();
    for text in ["original", "replacement"] {
        let digest = blake3::hash(text.as_bytes()).to_string();
        let id = PaperId::europe_pmc("PMC42", std::num::NonZeroU32::MIN, &digest).unwrap();
        let path = directory.path().join(filename(&id).unwrap());
        fs::write(&path, text).unwrap();
        expected.push((id, path));
    }

    let found = editions(directory.path()).unwrap();
    assert_eq!(found.len(), 2);
    assert!(expected.iter().all(|entry| found.contains(entry)));
}
