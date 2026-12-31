use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Seek, Write};
use std::path::{self, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use reqwest::{Url, blocking::Client, redirect};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::paper::PaperId;
use crate::paper_files;

mod edition;
#[cfg(test)]
mod evidence_tests;
mod external;
mod inbox;
pub(crate) mod outline;
mod preview;
mod recent;
mod revision;
pub(crate) mod search;
pub(crate) use external::{
    ArchiveRestriction, MAX_PDF_BYTES, check_edition, external_url, publisher_url,
};
pub(crate) use preview::{PreviewPdf, retry_after_failure, retry_preview, temporary_failure};
pub(crate) use revision::CachedPdfRevision;

#[derive(Debug)]
pub(crate) enum RepairStatus {
    Available,
    Protected,
    Rejected,
}

#[derive(Debug)]
pub(crate) struct DamagedCopy {
    pub(crate) repair: RepairStatus,
    cause: io::Error,
}

impl std::fmt::Display for DamagedCopy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.cause.fmt(formatter)
    }
}

impl std::error::Error for DamagedCopy {}

pub(crate) fn has_download_url(source: &str) -> bool {
    Url::parse(source).is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

const PDF_USER_AGENT: &str = concat!("Didakt/", env!("CARGO_PKG_VERSION"));
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Debug)]
pub struct PdfCache {
    directory: PathBuf,
    previews: preview::StagedPreviews,
    publishers: Arc<external::Publishers>,
    recent: Arc<recent::RecentPdfs>,
    pub(crate) europe: Arc<crate::provider_access::europe::EuropeAccess>,
    pub(crate) repositories: Arc<crate::provider_access::repository::Access>,
}

impl PdfCache {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            previews: preview::StagedPreviews::default(),
            publishers: Arc::default(),
            recent: Arc::default(),
            europe: Arc::default(),
            repositories: Arc::default(),
        }
    }

    pub fn open(&self, id: &PaperId, url: &str) -> io::Result<PdfDocument> {
        self.open_for_reader(id, url, false, || {})
    }

    /// Read the local PDF, or report that opening it would require a download.
    pub(crate) fn open_cached(
        &self,
        id: &PaperId,
        repair: bool,
    ) -> io::Result<Option<PdfDocument>> {
        let _transfer = self.reserve_pdf(id, None)?;
        match self.plan_open(id, repair)? {
            OpenPlan::Cached(document) => Ok(Some(document)),
            OpenPlan::Download { .. } => Ok(None),
        }
    }

    pub(crate) fn open_for_reader(
        &self,
        id: &PaperId,
        url: &str,
        repair: bool,
        download_started: impl FnOnce(),
    ) -> io::Result<PdfDocument> {
        let _transfer = self.reserve_pdf(id, None)?;
        let (path, repair_target) = match self.plan_open(id, repair)? {
            OpenPlan::Cached(document) => return Ok(document),
            OpenPlan::Download {
                path,
                repair_target,
            } => (path, repair_target),
        };

        download_started();
        let (staged, dimensions) = self.stage_download(id, url).map_err(|error| {
            if repair_target.is_some() && error.kind() == io::ErrorKind::InvalidData {
                return io::Error::new(
                    error.kind(),
                    DamagedCopy {
                        repair: RepairStatus::Rejected,
                        cause: error,
                    },
                );
            }
            error
        })?;

        if let Some(target) = repair_target {
            return replace_corrupt_pdf(id, path, target, staged, dimensions);
        }

        publish_new_pdf(id, path, staged, dimensions)
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    pub(crate) fn cached_path(&self, id: &PaperId) -> io::Result<PathBuf> {
        let filename = format!("{}.pdf", paper_files::file_stem(id)?);
        Ok(self.directory.join(filename))
    }

    /// Only thumbnail workers read the PDF. Replacing a file with the same bytes
    /// should not produce another permanent cover for the same edition.
    pub(crate) fn verified_thumbnail_path(
        &self,
        id: &PaperId,
        pdf: fs::File,
        cancelled: &AtomicBool,
    ) -> io::Result<PathBuf> {
        let source = BufReader::new(pdf);
        let digest = thumbnail_digest(source, || cancelled.load(Ordering::Relaxed))?;
        external::check_edition_digest(id, || Ok(digest.clone()))?;

        let filename = format!("{}-{digest}.png", paper_files::file_stem(id)?);
        Ok(self.directory.join("thumbnails").join(filename))
    }

    fn plan_open(&self, id: &PaperId, repair: bool) -> io::Result<OpenPlan> {
        let path = self.cached_path(id)?;
        if matches!(id, PaperId::Zotero { .. }) {
            return match read_cached_pdf(path, id) {
                Ok(CachedPdf::Ready(document)) => Ok(OpenPlan::Cached(document)),
                Err(error) if MutoolFailure::cause(&error).is_some() => Err(error),
                _ => Err(io::Error::other(
                    "Cannot open local PDF. Check the saved copy or import the file again.",
                )),
            };
        }

        let repair_target = if path.try_exists()? {
            if let Some(document) = self.recent.reopen(id, &path)? {
                return Ok(OpenPlan::Cached(document));
            }

            match read_cached_pdf(path.clone(), id)? {
                CachedPdf::Ready(document) => {
                    // Only this read checks the same revision before and after parsing.
                    // Downloads and previews are parsed before publication changes the revision.
                    self.recent.remember(id, &document);
                    return Ok(OpenPlan::Cached(document));
                }
                CachedPdf::Corrupt { target, .. } if repair && target.can_replace(&path)? => {
                    Some(target)
                }
                CachedPdf::Corrupt { target, error } => {
                    let damage = DamagedCopy {
                        repair: if !repair && target.can_replace(&path).unwrap_or(false) {
                            RepairStatus::Available
                        } else {
                            RepairStatus::Protected
                        },
                        cause: error,
                    };
                    return Err(io::Error::new(io::ErrorKind::InvalidData, damage));
                }
            }
        } else {
            if let Some(staged) = self.previews.take(id)
                && let Some(document) =
                    open_staged_preview(id, path.clone(), PreviewPdf::Staged(staged))?
            {
                return Ok(OpenPlan::Cached(document));
            }

            if let Some(inbox) = self.inbox_pdf(id)?
                && let Some(document) =
                    open_staged_preview(id, path.clone(), PreviewPdf::Cached(inbox))?
            {
                return Ok(OpenPlan::Cached(document));
            }

            None
        };

        Ok(OpenPlan::Download {
            path,
            repair_target,
        })
    }

    fn stage_download(&self, id: &PaperId, url: &str) -> io::Result<(NamedTempFile, PageGeometry)> {
        if id.pdf_digest().is_some() {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let transfer = runtime.block_on(self.stage_edition(id, url));
            runtime.shutdown_background();

            let staged = transfer?;
            external::check_edition(id, staged.path())?;
            let dimensions = read_page_dimensions(staged.path())?;
            staged.as_file().sync_all()?;

            return Ok((staged, dimensions));
        }

        fs::create_dir_all(&self.directory)?;
        let mut staged = NamedTempFile::new_in(&self.directory)?;

        let url = versioned_url(id, url)?;
        download(id, url, &mut staged)?;

        let dimensions = read_page_dimensions(staged.path())?;
        staged.as_file().sync_all()?;

        Ok((staged, dimensions))
    }
}

enum OpenPlan {
    Cached(PdfDocument),
    Download {
        path: PathBuf,
        repair_target: Option<RepairTarget>,
    },
}

#[derive(Clone, Debug)]
pub struct PdfDocument {
    path: PathBuf,
    geometry: Arc<PageGeometry>,
    revision: CachedPdfRevision,
    #[cfg(windows)]
    original_digest: String,
    evidence: Arc<DocumentText>,
}

#[derive(Debug, Default)]
struct DocumentText {
    pages: OnceLock<Vec<String>>,
    // The extractor owns this lock for the whole attempt. Input only ever tries it.
    failed: Mutex<bool>,
}

pub(crate) enum TextState<'a> {
    Loading,
    Failed,
    Replaced,
    Ready(&'a [String]),
}

impl PdfDocument {
    fn published(path: PathBuf, dimensions: PageGeometry, file: fs::File) -> io::Result<Self> {
        let revision = CachedPdfRevision::from_file(&file)?;
        revision.check_path(&path)?;

        Self::new(path, dimensions, revision)
    }

    fn new(
        path: PathBuf,
        dimensions: impl Into<Arc<PageGeometry>>,
        revision: CachedPdfRevision,
    ) -> io::Result<Self> {
        // Stable Rust exposes no Windows change time. An in-place edit can preserve
        // the file ID, size and modification time while changing the cited pages.
        #[cfg(windows)]
        let original_digest = {
            let digest = pdf_digest(&path)?;
            revision.check_path(&path)?;
            digest
        };

        Ok(Self {
            #[cfg(windows)]
            original_digest,
            path,
            geometry: dimensions.into(),
            revision,
            evidence: Arc::default(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn page_count(&self) -> usize {
        self.geometry.dimensions.len()
    }

    pub(crate) fn dimensions(&self) -> &[PageDimensions] {
        &self.geometry.dimensions
    }

    pub(crate) fn links(&self, page: usize) -> &[InternalLink] {
        self.geometry.links.get(page - 1).map_or(&[], Vec::as_slice)
    }

    /// Assistant evidence in physical page order. Empty pages keep their original index.
    pub fn pages(&self) -> &[String] {
        self.pages_if(|| true).unwrap_or_default()
    }

    pub(crate) fn pages_if(&self, needed: impl FnOnce() -> bool) -> Option<&[String]> {
        let mut failed = self.evidence.failed.lock().unwrap();
        // A request can disappear while another extraction holds the lock.
        if !needed() {
            return None;
        }

        if self.evidence.pages.get().is_none() {
            *failed = false;
            let Ok(pages) = self.load_evidence(extract_text) else {
                *failed = true;
                return Some(&[]);
            };

            self.evidence.pages.set(pages).unwrap();
        }

        Some(self.ready_pages().unwrap_or_default())
    }

    /// Check completed evidence without waiting for or starting extraction.
    pub fn ready_pages(&self) -> Option<&[String]> {
        let pages = self.evidence.pages.get()?;
        if !self.matches_open_pdf().unwrap_or(false) {
            return Some(&[]);
        }

        Some(pages)
    }

    #[cfg(windows)]
    fn check_digest(&self, digest: &str) -> io::Result<()> {
        if digest != self.original_digest {
            return Err(io::Error::other("PDF changed while open"));
        }

        Ok(())
    }

    fn matches_open_pdf(&self) -> io::Result<bool> {
        let matches = CachedPdfRevision::read(&self.path)? == self.revision;
        #[cfg(windows)]
        let matches = matches && pdf_digest(&self.path)? == self.original_digest;

        Ok(matches)
    }

    pub(crate) fn was_replaced(&self) -> bool {
        matches!(self.matches_open_pdf(), Ok(false))
    }

    pub(crate) fn text_state(&self) -> TextState<'_> {
        self.checked_text_state(|| self.matches_open_pdf())
    }

    // Repainting the text fallback must not hash the entire document on every frame.
    pub(crate) fn display_text_state(&self) -> TextState<'_> {
        self.checked_text_state(|| Ok(CachedPdfRevision::read(&self.path)? == self.revision))
    }

    fn checked_text_state(&self, matches: impl FnOnce() -> io::Result<bool>) -> TextState<'_> {
        let Ok(failed) = self.evidence.failed.try_lock() else {
            return TextState::Loading;
        };

        let pages = self.evidence.pages.get();
        if !*failed && pages.is_none() {
            return TextState::Loading;
        }

        match matches() {
            Ok(false) => TextState::Replaced,
            Ok(true) => pages.map_or(TextState::Failed, |pages| TextState::Ready(pages)),
            Err(_) => TextState::Failed,
        }
    }

    pub(crate) fn retry_text(&self) -> bool {
        let Ok(mut failed) = self.evidence.failed.try_lock() else {
            return false;
        };

        if !*failed {
            return false;
        }

        // Reserve this retry before spawning so repeated submissions cannot queue more.
        *failed = false;
        let document = self.clone();
        let worker = std::thread::Builder::new()
            .name("paper-text".into())
            .spawn(move || {
                document.pages();
            });

        *failed = worker.is_err();
        worker.is_ok()
    }

    fn load_evidence(
        &self,
        extract: impl FnOnce(&Path, usize) -> io::Result<Vec<String>>,
    ) -> io::Result<Vec<String>> {
        let file = open_pdf_file(&self.path)?;
        let revision = CachedPdfRevision::from_file(&file)?;
        self.revision.check_revision(revision)?;

        // A valid cache hit needs only a streaming hash, without a scratch copy.
        let mut source = BufReader::new(file);
        if let Some(text) = ExtractedText::read(&self.path)
            && text.pages.len() == self.page_count()
        {
            let mut digest = blake3::Hasher::new();
            digest.update_reader(&mut source)?;
            let actual = digest.finalize().to_hex();
            #[cfg(windows)]
            self.check_digest(actual.as_str())?;

            if text.snapshot_digest == actual.as_str() {
                revision.check_path(&self.path)?;
                return Ok(text.pages);
            }

            source.rewind()?;
        }

        let mut snapshot = NamedTempFile::new()?;
        let snapshot_digest = snapshot_pdf(source, &mut snapshot)?;
        #[cfg(windows)]
        self.check_digest(&snapshot_digest)?;

        revision.check_path(&self.path)?;
        let pages = extract(snapshot.path(), self.page_count())?;
        revision.check_path(&self.path)?;

        let text = ExtractedText {
            snapshot_digest,
            pages,
        };

        // Sidecar failures are harmless, but a stale document must never supply evidence.
        let _ = text.write(&self.path, revision);

        Ok(text.pages)
    }
}

impl PartialEq for PdfDocument {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && self.geometry == other.geometry
    }
}

impl Eq for PdfDocument {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PageDimensions {
    pub(crate) height_over_width: f64,
}

#[derive(Debug, PartialEq)]
struct PageGeometry {
    dimensions: Vec<PageDimensions>,
    links: Vec<Vec<InternalLink>>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub(crate) struct InternalLink {
    pub source: search::Region,
    pub target: Destination,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub(crate) struct Destination {
    pub page: usize,
    pub x: f32,
    pub y: f32,
}

/// Check reader compatibility without downloading, publishing previews, or repairing files.
pub(crate) fn validate_cached_pdf(path: &Path) -> io::Result<()> {
    read_page_dimensions(path).map(|_| ())
}

fn page_bounds_script() -> io::Result<NamedTempFile> {
    // mutool run needs a seekable script. Keep the script embedded in the binary
    // and pass the PDF path separately, including for extensionless staged files.
    let mut script = NamedTempFile::new()?;
    script.write_all(include_bytes!("pdf/page_bounds.js"))?;

    Ok(script)
}

fn read_page_dimensions(path: &Path) -> io::Result<PageGeometry> {
    read_open_geometry(open_pdf_file(path)?, path)
}

fn read_open_geometry(file: fs::File, path: &Path) -> io::Result<PageGeometry> {
    let mut script = page_bounds_script()?;
    script.write_all(include_bytes!("pdf/links.js"))?;
    let mut command = Command::new("mutool");
    command.arg("run").arg(script.path());

    // Reopening a temporarily redirected path could cache another PDF's bounds.
    // Unix exposes the inherited, seekable file as the child's standard input.
    if cfg!(unix) {
        command.stdin(file).arg("/dev/fd/0");
    } else {
        command.arg(path::absolute(path)?);
    }

    let output = command.output().map_err(mutool_error)?;
    parse_page_dimensions(output)
}

#[derive(Debug)]
pub(crate) struct MutoolFailure(io::Error);

impl MutoolFailure {
    pub(crate) const MISSING_BUNDLED_READER: &str = "PDF reader missing. Reinstall Didakt.";

    pub(crate) fn cause(error: &io::Error) -> Option<io::ErrorKind> {
        let failure = error.get_ref()?.downcast_ref::<Self>()?;
        Some(failure.0.kind())
    }
}

impl std::fmt::Display for MutoolFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if cfg!(windows) && self.0.kind() == io::ErrorKind::NotFound {
            return formatter.write_str(Self::MISSING_BUNDLED_READER);
        }
        write!(formatter, "Could not run MuPDF (mutool run): {}", self.0)
    }
}

impl std::error::Error for MutoolFailure {}

pub(crate) fn mutool_error(error: io::Error) -> io::Error {
    let kind = if cfg!(windows) && error.kind() == io::ErrorKind::NotFound {
        io::ErrorKind::Unsupported
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, MutoolFailure(error))
}

fn parse_page_dimensions(output: std::process::Output) -> io::Result<PageGeometry> {
    if !output.status.success() {
        return Err(page_bounds_error(&String::from_utf8_lossy(&output.stderr)));
    }

    let mut lines = output.stdout.split(|byte| *byte == b'\n');
    let bounds: Vec<[f64; 4]> = serde_json::from_slice(lines.next().unwrap_or_default())
        .map_err(|error| io::Error::other(format!("Unexpected MuPDF page bounds: {error}")))?;
    if bounds.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "PDF contains no pages",
        ));
    }

    let dimensions = bounds
        .into_iter()
        .map(page_dimensions)
        .collect::<io::Result<_>>()?;
    // Discovery validation runs only the bounds script.
    let links = lines
        .next()
        .and_then(|line| serde_json::from_slice(line).ok())
        .unwrap_or_default();

    Ok(PageGeometry { dimensions, links })
}

fn page_bounds_error(details: &str) -> io::Error {
    let reason = details
        .lines()
        .find_map(|line| line.strip_prefix("Error: "))
        .unwrap_or("mutool run failed");

    // Only confirmed damage permits replacement of a cached PDF on retry.
    // A missing tool, password prompt or filesystem failure must preserve it.
    let missing_page = reason.starts_with("cannot find page ") && reason.ends_with(" in page tree");
    let kind = if missing_page || matches!(reason, "Invalid PDF page box" | "no objects found") {
        io::ErrorKind::InvalidData
    } else {
        io::ErrorKind::Other
    };

    io::Error::new(kind, format!("Could not open PDF: {reason}"))
}

fn page_dimensions([left, top, right, bottom]: [f64; 4]) -> io::Result<PageDimensions> {
    let width = right - left;
    let height = bottom - top;
    let height_over_width = height / width;
    if width <= 0.0 || height <= 0.0 || !height_over_width.is_finite() || height_over_width <= 0.0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid PDF page dimensions",
        ));
    }

    Ok(PageDimensions { height_over_width })
}

enum CachedPdf {
    Ready(PdfDocument),
    Corrupt {
        target: RepairTarget,
        error: io::Error,
    },
}

struct RepairTarget {
    revision: CachedPdfRevision,
    digest: String,
}

impl RepairTarget {
    fn can_replace(&self, path: &Path) -> io::Result<bool> {
        // A retry may replace an ordinary cache entry, but must never detach a local link.
        let metadata = fs::symlink_metadata(path)?;
        if !is_unshared_file(path, &metadata) {
            return Ok(false);
        }

        Ok(CachedPdfRevision::at_path(path, &metadata)? == self.revision)
    }
}

fn is_unshared_file(_path: &Path, metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        return metadata.is_file()
            && fs::File::open(_path)
                .and_then(winapi_util::file::information)
                .is_ok_and(|info| info.number_of_links() == 1);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return false;
        }
    }

    #[cfg(not(windows))]
    metadata.is_file()
}

pub(crate) fn can_refresh_sidecar(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(is_unshared_file(path, &metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

impl CachedPdf {
    fn into_result(self) -> io::Result<PdfDocument> {
        match self {
            Self::Ready(document) => Ok(document),
            Self::Corrupt { error, .. } => Err(error),
        }
    }
}

fn read_cached_pdf(path: PathBuf, id: &PaperId) -> io::Result<CachedPdf> {
    read_cached_pdf_with(path, id, read_open_geometry)
}

fn read_cached_pdf_with(
    path: PathBuf,
    id: &PaperId,
    parse: impl FnOnce(fs::File, &Path) -> io::Result<PageGeometry>,
) -> io::Result<CachedPdf> {
    let mut file = open_pdf_file(&path)?;
    let revision = CachedPdfRevision::from_file(&file)?;

    // Windows MuPDF reopens the path. Bind the edition to the handle before parsing.
    #[cfg(windows)]
    let original_digest = {
        let digest = digest_file(&file)?;
        file.rewind()?;
        external::check_edition_digest(id, || Ok(digest.clone()))?;
        digest
    };
    #[cfg(not(windows))]
    check_open_edition(id, &mut file)?;

    let dimensions = parse(file, &path);
    revision.check_path(&path)?;

    match dimensions {
        Ok(dimensions) => {
            let document = PdfDocument::new(path, dimensions, revision)?;
            #[cfg(windows)]
            document.check_digest(&original_digest)?;

            Ok(CachedPdf::Ready(document))
        }
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            let digest = pdf_digest(&path)?;
            revision.check_path(&path)?;
            #[cfg(windows)]
            if digest != original_digest {
                return Err(io::Error::other("PDF changed while open"));
            }

            let target = RepairTarget { revision, digest };
            Ok(CachedPdf::Corrupt { target, error })
        }
        Err(error) => Err(error),
    }
}

fn publish_new_pdf(
    id: &PaperId,
    path: PathBuf,
    staged: NamedTempFile,
    dimensions: PageGeometry,
) -> io::Result<PdfDocument> {
    let publication = staged.persist_noclobber(&path).map_err(|error| error.error);

    resolve_publication(id, path, dimensions, publication)
}

fn open_staged_preview(
    id: &PaperId,
    path: PathBuf,
    preview: PreviewPdf,
) -> io::Result<Option<PdfDocument>> {
    let file = match open_pdf_file(preview.path()) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // Windows reports a missing path even if a file replaced the staging directory.
            #[cfg(windows)]
            if let Some(parent) = preview.path().parent()
                && fs::metadata(parent).is_ok_and(|entry| !entry.is_dir())
            {
                return Err(io::ErrorKind::NotADirectory.into());
            }

            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let revision = CachedPdfRevision::from_file(&file)?;

    // An exclusive arXiv preview has no inbox link and can be promoted directly.
    // Other sources can lose links during raster cleanup or inbox eviction.
    // Give the reader its own file while checking the edition in the same pass.
    // Windows cannot flush a read-only handle, so publish a writable snapshot there.
    let exclusive = !cfg!(windows)
        && matches!(&preview, PreviewPdf::Staged(staged) if Arc::strong_count(staged) == 1)
        && matches!(id, PaperId::Arxiv { .. });
    let mut copy = None;
    if !exclusive {
        let directory = path
            .parent()
            .ok_or_else(|| io::Error::other("PDF has no cache directory"))?;
        let mut snapshot = NamedTempFile::new_in(directory)?;
        let digest = snapshot_pdf(BufReader::new(&file), &mut snapshot)?;
        revision.check_path(preview.path())?;
        external::check_edition_digest(id, || Ok(digest))?;
        copy = Some(snapshot);
    }

    let staged = copy
        .as_ref()
        .map_or_else(|| preview.path(), |file| file.path());
    let dimensions = match read_page_dimensions(staged) {
        Ok(dimensions) => dimensions,
        // The first page can draw even when later pages are invalid. Fetch a fresh copy.
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(None),
        Err(error) => return Err(error),
    };

    if let Some(copy) = copy {
        copy.as_file().sync_all()?;
        return publish_new_pdf(id, path, copy, dimensions).map(Some);
    }

    revision.check_path(staged)?;
    file.sync_all()?;
    let publication = fs::hard_link(staged, &path).map(|()| file);
    drop(preview);

    resolve_publication(id, path, dimensions, publication).map(Some)
}

fn resolve_publication(
    id: &PaperId,
    path: PathBuf,
    dimensions: PageGeometry,
    publication: io::Result<fs::File>,
) -> io::Result<PdfDocument> {
    match publication {
        Ok(file) => PdfDocument::published(path, dimensions, file),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            read_cached_pdf(path, id)?.into_result()
        }
        Err(error) => Err(error),
    }
}

fn replace_corrupt_pdf(
    id: &PaperId,
    path: PathBuf,
    target: RepairTarget,
    staged: NamedTempFile,
    dimensions: PageGeometry,
) -> io::Result<PdfDocument> {
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.lock()?;

    // Another process may have repaired this version while the replacement downloaded.
    match pdf_digest(&path) {
        Ok(digest) if digest == target.digest && target.can_replace(&path)? => {
            let file = staged.persist(&path).map_err(|error| error.error)?;
            PdfDocument::published(path, dimensions, file)
        }
        Ok(_) => read_cached_pdf(path, id)?.into_result(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            publish_new_pdf(id, path, staged, dimensions)
        }
        Err(error) => Err(error),
    }
}

fn snapshot_pdf(mut source: impl BufRead, snapshot: &mut NamedTempFile) -> io::Result<String> {
    let mut digest = blake3::Hasher::new();

    loop {
        let bytes = source.fill_buf()?;
        if bytes.is_empty() {
            break;
        }

        digest.update(bytes);
        snapshot.write_all(bytes)?;
        let count = bytes.len();
        source.consume(count);
    }

    Ok(digest.finalize().to_string())
}

#[derive(Deserialize, Serialize)]
struct ExtractedText {
    // Old pdf_digest entries could describe a different file than the extracted pages.
    snapshot_digest: String,
    pages: Vec<String>,
}

impl ExtractedText {
    fn read(pdf_path: &Path) -> Option<Self> {
        let cached = open_pdf_file(&pdf_path.with_extension("text.json")).ok()?;

        serde_json::from_reader(BufReader::new(cached)).ok()
    }

    fn write(&self, pdf_path: &Path, revision: CachedPdfRevision) -> io::Result<()> {
        let directory = pdf_path
            .parent()
            .ok_or_else(|| io::Error::other("PDF has no cache directory"))?;
        let mut staged = NamedTempFile::new_in(directory)?;
        let mut output = BufWriter::new(staged.as_file_mut());

        serde_json::to_writer(&mut output, self)?;
        output.flush()?;
        drop(output);

        let path = pdf_path.with_extension("text.json");
        if can_refresh_sidecar(&path)? {
            revision.check_path(pdf_path)?;
            staged.persist(path).map_err(|error| error.error)?;
        }

        Ok(())
    }
}

pub(crate) fn regular_file_metadata(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Not a PDF file"));
    }

    Ok(metadata)
}

pub(crate) fn open_pdf_file(path: &Path) -> io::Result<fs::File> {
    regular_file_metadata(path)?;

    let mut options = fs::File::options();
    options.read(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        // A link can switch to a pipe between the check and open. Never wait for a writer.
        options.custom_flags(nix::libc::O_NONBLOCK);
    }

    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Not a PDF file"));
    }

    Ok(file)
}

fn thumbnail_digest(
    mut source: impl BufRead,
    mut cancelled: impl FnMut() -> bool,
) -> io::Result<String> {
    let mut digest = blake3::Hasher::new();
    while !cancelled() {
        let bytes = source.fill_buf()?;
        if bytes.is_empty() {
            return Ok(digest.finalize().to_string());
        }

        digest.update(bytes);
        let count = bytes.len();
        source.consume(count);
    }

    Err(io::Error::new(
        io::ErrorKind::Interrupted,
        "PDF preview cancelled",
    ))
}

fn pdf_digest(path: &Path) -> io::Result<String> {
    digest_file(&open_pdf_file(path)?)
}

fn check_open_edition(id: &PaperId, file: &mut fs::File) -> io::Result<()> {
    external::check_edition_digest(id, || {
        let digest = digest_file(file)?;
        file.rewind()?;
        Ok(digest)
    })
}

fn digest_file(file: &fs::File) -> io::Result<String> {
    let mut digest = blake3::Hasher::new();
    digest.update_reader(file)?;

    Ok(digest.finalize().to_hex().to_string())
}

fn versioned_url(id: &PaperId, source: &str) -> io::Result<Url> {
    let url =
        Url::parse(source).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;

    Ok(id.pin_arxiv_pdf_url(url))
}

fn pdf_redirects(id: &PaperId, url: &Url) -> redirect::Policy {
    let redirects = redirect::Policy::default();
    if !id.matches_pdf_url(url) {
        return redirects;
    }

    let id = id.clone();
    redirect::Policy::custom(move |attempt| {
        // A redirected PDF would otherwise be stored under the original edition's cache key.
        if id.matches_pdf_url(attempt.url()) && attempt.url().query().is_none() {
            return redirects.redirect(attempt);
        }

        attempt.error(format!("PDF redirect does not match {id}"))
    })
}

fn download(id: &PaperId, url: Url, staged: &mut NamedTempFile) -> io::Result<()> {
    let client = Client::builder()
        .user_agent(PDF_USER_AGENT)
        .timeout(DOWNLOAD_TIMEOUT)
        .redirect(pdf_redirects(id, &url))
        .build()
        .map_err(download_error)?;

    let mut response = client
        .get(url)
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(download_error)?;
    response.copy_to(staged).map_err(download_error)?;

    Ok(())
}

fn download_error(error: reqwest::Error) -> io::Error {
    let kind = if error.is_builder()
        || error.is_redirect()
        || error.status().is_some_and(permanent_status)
    {
        io::ErrorKind::InvalidInput
    } else {
        io::ErrorKind::ConnectionAborted
    };
    io::Error::new(kind, error.without_url())
}

fn permanent_status(status: reqwest::StatusCode) -> bool {
    use reqwest::StatusCode;

    status.is_client_error()
        && !matches!(
            status,
            StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
        )
}

fn extract_text(pdf: &Path, page_count: usize) -> io::Result<Vec<String>> {
    // One draw writes a numbered file even for blank pages. A missing file
    // must fail extraction rather than shift later citations or cache partial text.
    let output = tempfile::tempdir()?;

    // Keep line-end hyphens. Automatic joining alters model names and citation URLs.
    let result = Command::new("mutool")
        .current_dir(output.path())
        .args(["draw", "-q", "-F", "txt"])
        .args(["-o", "page-%d.txt"])
        .arg(path::absolute(pdf)?)
        .output()?;

    if !result.status.success() {
        return Err(io::Error::other("Could not extract PDF text"));
    }

    let mut pages = Vec::with_capacity(page_count);
    for page in 1..=page_count {
        let text = fs::read_to_string(output.path().join(format!("page-{page}.txt")))?;
        pages.push(text.trim().to_owned());
    }

    Ok(pages)
}

#[cfg(all(test, unix))]
pub(crate) fn check_linked_pipe(path: PathBuf, check: impl FnOnce() + Send + 'static) {
    use std::os::unix::fs::{OpenOptionsExt, symlink};
    use std::sync::mpsc;

    let pipe = path.with_extension("fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    symlink(&pipe, &path).unwrap();

    let (done, result) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        check();
        let _ = done.send(());
    });

    // Release a blocked reader on regression so the test can finish.
    if let Err(mpsc::RecvTimeoutError::Timeout) = result.recv_timeout(Duration::from_secs(3)) {
        let _ = fs::File::options()
            .write(true)
            .custom_flags(nix::libc::O_NONBLOCK)
            .open(&pipe);
        panic!("reading a linked pipe blocked");
    }

    worker.join().unwrap();
    assert_eq!(fs::read_link(path).unwrap(), pipe);
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;

    #[test]
    fn missing_mutool_reports_the_required_pdf_tool() {
        let error = mutool_error(io::ErrorKind::NotFound.into());

        if cfg!(windows) {
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            assert_eq!(error.to_string(), "PDF reader missing. Reinstall Didakt.");
        } else {
            assert_eq!(error.kind(), io::ErrorKind::Other);
            assert!(error.to_string().contains("mutool run"));
        }
    }

    #[test]
    fn mutool_permission_errors_preserve_the_cause() {
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "execution denied");
        let error = mutool_error(denied);

        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(error.to_string().contains("execution denied"));
    }

    #[test]
    fn cancelling_a_cover_stops_between_hash_chunks() {
        let pdf = include_bytes!("../tests/fixtures/pixel-smoke.pdf");
        let mut source = BufReader::with_capacity(pdf.len() / 2, pdf.as_slice());
        let mut cancellation = [false, true].into_iter();

        let error = thumbnail_digest(&mut source, || cancellation.next().unwrap()).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(source.get_ref().len(), pdf.len() / 2);
    }

    #[test]
    fn inherited_crop_and_rotation_match_the_rotated_sheet() {
        // The same boxes and rotation as rotated-crop.pdf, stored on the parent Pages node.
        let path = Path::new("app/tests/fixtures/inherited-geometry.pdf");
        let dimensions = read_page_dimensions(path).unwrap().dimensions;

        assert_eq!(dimensions.len(), 1);
        assert_eq!(dimensions[0].height_over_width, 2.0 / 3.0);
    }

    #[test]
    fn invalid_page_bounds_are_rejected() {
        for bounds in [
            [0.0, 0.0, 0.0, 100.0],
            [0.0, 0.0, 100.0, -1.0],
            [0.0, 0.0, f64::NAN, 100.0],
        ] {
            assert_eq!(
                page_dimensions(bounds).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[test]
    fn a_broken_page_tree_or_crop_allows_cache_repair() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().into());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let path = cache.cached_path(&id).unwrap();

        let missing_page = ("/Count 1", "/Count 2");
        let invalid_crop = ("40 40 200 280", "40 40 null 90");
        for (original, broken) in [missing_page, invalid_crop] {
            // Preserve object offsets so each case isolates a single broken field.
            let mut pdf = include_bytes!("../tests/fixtures/rotated-crop.pdf").to_vec();
            let start = pdf
                .windows(original.len())
                .position(|bytes| bytes == original.as_bytes())
                .unwrap();
            pdf[start..start + original.len()].copy_from_slice(broken.as_bytes());
            fs::write(&path, &pdf).unwrap();

            assert!(cache.open_cached(&id, true).unwrap().is_none());
            assert_eq!(fs::read(&path).unwrap(), pdf);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cached_pdf_and_text_reads_skip_linked_pipes() {
        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().to_owned());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let path = cache.cached_path(&id).unwrap();

        check_linked_pipe(path, move || {
            let error = cache.open_cached(&id, true).err().unwrap();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        });

        let pdf = root.path().join("other.pdf");
        check_linked_pipe(pdf.with_extension("text.json"), move || {
            assert!(ExtractedText::read(&pdf).is_none());
        });
    }

    #[cfg(unix)]
    #[test]
    fn retries_do_not_detach_linked_local_pdfs() {
        use std::os::unix::fs::{MetadataExt, symlink};

        let root = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(root.path().join("pdf"));
        fs::create_dir(cache.directory()).unwrap();

        let original = root.path().join("local.pdf");
        fs::write(&original, b"not a readable PDF").unwrap();

        let symbolic = PaperId::new("2501.01234", NonZeroU32::MIN);
        let hard = PaperId::new("2501.01235", NonZeroU32::MIN);
        let link = cache.cached_path(&symbolic).unwrap();
        let alias = cache.cached_path(&hard).unwrap();
        symlink(&original, &link).unwrap();
        fs::hard_link(&original, &alias).unwrap();

        for id in [&symbolic, &hard] {
            assert!(cache.open_cached(id, true).is_err());
        }
        assert_eq!(fs::read_link(&link).unwrap(), original);
        assert_eq!(fs::metadata(&alias).unwrap().nlink(), 2);
        assert_eq!(fs::read(&original).unwrap(), b"not a readable PDF");
    }

    #[cfg(unix)]
    #[test]
    fn repair_rechecks_the_file_after_a_download() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let path = cache.cached_path(&id).unwrap();
        fs::write(&path, b"not a readable PDF").unwrap();

        let OpenPlan::Download {
            repair_target: Some(target),
            ..
        } = cache.plan_open(&id, true).unwrap()
        else {
            panic!("a damaged regular cache entry should allow repair");
        };

        let mut download = NamedTempFile::new_in(directory.path()).unwrap();
        download
            .write_all(include_bytes!("../tests/fixtures/graphics-pages.pdf"))
            .unwrap();
        let geometry = read_page_dimensions(download.path()).unwrap();

        // The original bytes still match, but this entry now belongs to another file.
        let local = directory.path().join("local.pdf");
        fs::write(&local, b"not a readable PDF").unwrap();
        fs::rename(local, &path).unwrap();

        assert!(replace_corrupt_pdf(&id, path.clone(), target, download, geometry).is_err());
        assert_eq!(fs::read(path).unwrap(), b"not a readable PDF");
    }

    #[test]
    fn password_protected_cache_is_never_replaced_on_retry() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().into());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let path = cache.cached_path(&id).unwrap();

        let status = Command::new("mutool")
            .args(["clean", "-E", "aes-256", "-U", "fixture-password"])
            .arg("app/tests/fixtures/continuous-pages.pdf")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());

        let error = cache.open_cached(&id, true).unwrap_err();
        assert!(error.to_string().contains("password"));
        assert!(path.exists());
    }

    #[test]
    fn a_missing_pdf_is_not_repairable_corruption() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.pdf");

        let error = read_page_dimensions(&missing).unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_staged_preview_with_invalid_later_pages_can_be_downloaded_again() {
        use crate::pdf::preview::PreviewPdf;

        let mut pdf = include_bytes!("../tests/fixtures/continuous-pages.pdf").to_vec();
        let page_box = b"/MediaBox [0 0 320 160]";
        let page_box_start = pdf
            .windows(page_box.len())
            .position(|bytes| bytes == page_box)
            .expect("fixture second page MediaBox");
        // Keep PDF object offsets intact while making the second page invalid.
        pdf[page_box_start..page_box_start + page_box.len()]
            .copy_from_slice(b"/MediaBox [0 0   0 160]");

        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().into());
        let id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
        staged.write_all(&pdf).unwrap();
        let staged = PreviewPdf::Staged(Arc::new(staged.into_temp_path()));
        let staged_path = staged.path().to_owned();
        cache.keep_preview(id.clone(), staged);

        assert!(cache.open_cached(&id, false).unwrap().is_none());
        assert!(!cache.cached_path(&id).unwrap().exists());
        assert!(!staged_path.exists());
    }

    #[test]
    fn official_pdf_urls_are_pinned_to_the_selected_version() {
        let id = PaperId::new("astro-ph/9901234", NonZeroU32::new(2).unwrap());

        for source in [
            "https://arxiv.org/pdf/astro-ph/9901234",
            "http://export.arxiv.org/pdf/astro-ph/9901234v1?download=1",
        ] {
            let url = versioned_url(&id, source).unwrap();
            assert_eq!(url.path(), "/pdf/astro-ph/9901234v2");
            assert_eq!(url.scheme(), "https");
            assert!(url.query().is_none());
        }
    }
}

#[cfg(test)]
pub(crate) fn internal_link_fixture() -> Vec<u8> {
    link_fixture("app/tests/fixtures/internal-links.js")
}

#[cfg(test)]
pub(crate) fn link_fixture(script: &str) -> Vec<u8> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("links.pdf");
    let output = Command::new("mutool")
        .args(["run", script])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    fs::read(path).unwrap()
}

#[test]
fn internal_links_resolve_named_and_direct_destinations_only() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("links.pdf");
    fs::write(&path, internal_link_fixture()).unwrap();

    let id = PaperId::new("2501.01234", std::num::NonZeroU32::MIN);
    let document = read_cached_pdf(path, &id).unwrap().into_result().unwrap();

    let links = document.links(1);
    assert_eq!(links.len(), 2, "{links:?}");
    assert_eq!(links[0].target.page, 2);
    assert_eq!(links[0].source.top, 10.0 / 320.0);
    assert_eq!(links[1].target.y, 260.0 / 320.0);
    assert_eq!(document.links(2)[0].target.page, 1);

    let rotated = document.links(3)[0];
    assert_eq!(rotated.source.left, 0.25);
    assert_eq!(rotated.source.top, 0.1);
    assert_eq!(rotated.target.x, 0.5);
    assert_eq!(rotated.target.y, 0.0);
}
