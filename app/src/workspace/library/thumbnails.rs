use std::{
    collections::HashMap,
    io,
    num::{NonZeroU32, NonZeroUsize},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
};

use lru::LruCache;
use ratatui::{
    Frame,
    layout::{Alignment, Rect, Size},
    text::Line,
};

use crate::{
    page_graphics::{PdfRevision, Thumbnail, ThumbnailRenderer, UploadCheck},
    paper::{Paper, PaperId},
    pdf::{PdfCache, PreviewPdf},
    theme,
    workspace::pdf_loading::{PdfLoading, Surface},
};

pub(in crate::workspace) const WIDTH: u16 = 12;
pub(in crate::workspace) const HEIGHT: u16 = 5;

const RETAINED_THUMBNAILS: NonZeroUsize = NonZeroUsize::new(32).unwrap();

const SAVED_ICON_ROWS: u16 = 3;

pub(in crate::workspace) fn draw_thumbnail(
    frame: &mut Frame,
    area: Rect,
    rows: Range<u16>,
    preview: super::PaperPreview<'_>,
    thumbnails: &mut Thumbnails,
    loading: &PdfLoading,
) {
    let bounds = Rect {
        height: HEIGHT,
        ..area
    };
    let paper = preview.paper;
    let status = if preview.notice().is_some() {
        Status::NoPdf
    } else {
        thumbnails.draw(frame, bounds, rows.clone(), paper)
    };
    let center = HEIGHT / 2;
    if !rows.contains(&center) {
        return;
    }
    let middle = Rect::new(area.x, area.y + center - rows.start, area.width, 1);
    let label = match status {
        Status::Ready => return,
        Status::Loading { active: true } => {
            loading.draw(frame, middle, Surface::Library, &paper.id, None);
            return;
        }
        Status::Loading { active: false } => return,
        Status::NoPdf => {
            preview.draw_record_label(frame, area, middle.y);
            return;
        }
        Status::Unavailable => "No preview",
    };

    frame.render_widget(
        Line::styled(label, theme::muted()).alignment(Alignment::Center),
        middle,
    );
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct Key {
    id: PaperId,
    source: Source,
    bounds: Size,
}

#[derive(Clone, Eq, Hash, PartialEq)]
enum Source {
    Cover(Cover),
    Page {
        path: PathBuf,
        revision: PdfRevision,
        page: NonZeroUsize,
    },
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct Cover {
    url: String,
    revision: Revision,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(in crate::workspace) enum Revision {
    Missing,
    Staged(PdfRevision),
    Cached(PdfRevision),
}

enum Status {
    NoPdf,
    Ready,
    Loading { active: bool },
    Unavailable,
}

pub(in crate::workspace) struct Thumbnails {
    pdfs: Option<PdfCache>,
    renderer: ThumbnailRenderer,
    missing_pdf: Option<Thumbnail>,
    visible: Vec<Key>,
    cache: LruCache<Key, Thumbnail>,
    unavailable: HashMap<PaperId, Cover>,
    failed_pages: Vec<Key>,
    active: Option<Job>,
    staged: Option<(Key, Thumbnail)>,
    retired: Vec<NonZeroU32>,
    dimmed: bool,
    uploads: Vec<String>,
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self {
            pdfs: None,
            renderer: ThumbnailRenderer::default(),
            missing_pdf: None,
            visible: Vec::new(),
            cache: LruCache::new(RETAINED_THUMBNAILS),
            unavailable: HashMap::new(),
            failed_pages: Vec::new(),
            active: None,
            staged: None,
            retired: Vec::new(),
            dimmed: false,
            uploads: Vec::new(),
        }
    }
}

impl Thumbnails {
    pub(super) fn with_cache(pdfs: PdfCache) -> Self {
        Self {
            pdfs: Some(pdfs),
            ..Self::default()
        }
    }

    pub(in crate::workspace) fn set_renderer(&mut self, renderer: ThumbnailRenderer) {
        self.missing_pdf = None;
        self.renderer = renderer;
    }

    pub(super) fn begin_frame(&mut self, dimmed: bool) {
        self.dimmed = dimmed;
        self.visible.clear();
    }

    fn draw(&mut self, frame: &mut Frame, bounds: Rect, rows: Range<u16>, paper: &Paper) -> Status {
        if !paper.id.has_pdf() {
            if self.missing_pdf.is_none() {
                self.missing_pdf = self
                    .renderer
                    .missing_pdf_icon(SAVED_ICON_ROWS, bounds.width);
            }

            let Some(icon) = self
                .missing_pdf
                .as_mut()
                .filter(|icon| icon.fits(bounds.as_size()))
            else {
                return Status::NoPdf;
            };

            if let Some(upload) = icon.draw_rows(frame, bounds, rows, self.dimmed) {
                self.uploads.push(upload);
            }
            return Status::Ready;
        }

        let Some(pdfs) = &self.pdfs else {
            return Status::Unavailable;
        };
        let Ok(revision) = Revision::probe(pdfs, &paper.id) else {
            return Status::Unavailable;
        };

        let ready = self
            .cache
            .iter()
            .find(|(key, thumbnail)| {
                key.id == paper.id
                    && matches!(&key.source, Source::Cover(cover) if cover.matches(paper, revision))
                    && thumbnail.matches_bounds(bounds.as_size())
            })
            .map(|(key, _)| key.clone());
        let key = ready.unwrap_or_else(|| Key {
            id: paper.id.clone(),
            source: Source::Cover(Cover {
                url: paper.pdf_url.clone(),
                revision,
            }),
            bounds: bounds.as_size(),
        });

        self.draw_key(frame, bounds, rows, key, 0)
    }

    pub(in crate::workspace) fn draw_page(
        &mut self,
        frame: &mut Frame,
        bounds: Rect,
        paper: &Paper,
        document: &crate::pdf::PdfDocument,
        (revision, page): (PdfRevision, NonZeroUsize),
        drawer_right: u16,
    ) {
        let key = Key {
            id: paper.id.clone(),
            source: Source::Page {
                path: document.path().to_owned(),
                revision,
                page,
            },
            bounds: bounds.as_size(),
        };

        self.draw_key(frame, bounds, 0..bounds.height, key, drawer_right);
    }

    fn draw_key(
        &mut self,
        frame: &mut Frame,
        bounds: Rect,
        rows: Range<u16>,
        key: Key,
        drawer_right: u16,
    ) -> Status {
        if let Some(thumbnail) = self.cache.get_mut(&key) {
            // Align even short landscape thumbnails with the top of the PDF.
            let upload = if matches!(key.source, Source::Page { .. }) {
                let mut bounds = bounds;
                bounds.height = thumbnail.height();
                thumbnail.draw_rows_from(frame, bounds, rows, self.dimmed, drawer_right)
            } else {
                thumbnail.draw_rows(frame, bounds, rows, self.dimmed)
            };

            if let Some(upload) = upload {
                self.uploads.push(upload);
            }

            self.visible.push(key);

            return Status::Ready;
        }

        let failed = self.failed(&key);
        self.visible.push(key.clone());

        if failed {
            return Status::Unavailable;
        }

        let active = self.active.as_ref().is_some_and(|job| job.key.id == key.id);
        Status::Loading { active }
    }

    pub(in crate::workspace) fn retry_pages(&mut self) {
        self.failed_pages.clear();

        // A failure from before Retry may still be waiting for the next poll.
        if let Some(job) = &self.active
            && matches!(job.key.source, Source::Page { .. })
        {
            job.cancel();
        }
    }

    pub(in crate::workspace) fn is_pending(&self) -> bool {
        self.active.is_some() || self.staged.is_some() || self.next_key().is_some()
    }

    fn next_key(&self) -> Option<&Key> {
        self.visible
            .iter()
            .find(|key| !self.cache.contains(key) && !self.failed(key))
    }

    fn failed(&self, key: &Key) -> bool {
        match &key.source {
            Source::Cover(cover) => self.unavailable.get(&key.id) == Some(cover),
            Source::Page { .. } => self.failed_pages.contains(key),
        }
    }

    fn record_failure(&mut self, key: Key) {
        match key.source {
            Source::Cover(cover) => {
                self.unavailable.insert(key.id, cover);
            }
            Source::Page { .. } => self.failed_pages.push(key),
        }
    }

    pub(in crate::workspace) fn poll(&mut self) -> bool {
        if let Some((key, _)) = &self.staged {
            if self.visible.contains(key) {
                return false;
            }
            self.cancel_upload();
            return true;
        }

        // Retry failed pages when revisited. Never queue a whole document or
        // wait for an obsolete raster on the input thread.
        self.failed_pages.retain(|key| self.visible.contains(key));

        // A Saved papers download can outlast the switch to the reader.
        let reader_waiting = self
            .next_key()
            .is_some_and(|key| matches!(key.source, Source::Page { .. }));

        if let Some(job) = &self.active
            && !self.visible.contains(&job.key)
            && (reader_waiting || matches!(job.key.source, Source::Page { .. }))
        {
            job.cancel();
        }

        if self.finish_job() {
            // Draw again using the resolved source before picking more work from the frame.
            return true;
        }

        if self.active.is_none()
            && let Some(key) = self.next_key().cloned()
            && let Some(pdfs) = &self.pdfs
        {
            match Job::start(key.clone(), pdfs.clone(), self.renderer.clone()) {
                Ok(job) => self.active = Some(job),
                Err(_) => {
                    self.record_failure(key);
                }
            }

            return true;
        }

        false
    }

    fn finish_job(&mut self) -> bool {
        let Some(job) = &self.active else {
            return false;
        };

        let result = match job.result.try_recv() {
            Ok(result) => result.ok(),
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => return false,
        };

        let job = self.active.take().unwrap();
        let mut key = job.key.clone();
        if job.cancelled.load(Ordering::Relaxed) {
            return true;
        }

        if let Some((revision, thumbnail)) = result {
            if let Source::Cover(cover) = &mut key.source {
                self.unavailable.remove(&key.id);
                cover.revision = revision;
            }
            if thumbnail.needs_staged_upload() {
                self.staged = Some((key, thumbnail));
            } else {
                self.keep(key, thumbnail);
            }
        } else {
            self.record_failure(key);
        }

        true
    }

    fn cancel_upload(&mut self) {
        if let Some((_, thumbnail)) = self.staged.take() {
            self.retired.extend(thumbnail.uploaded_ids());
        }
    }

    // The page strip changes at every seam. Send the next thumbnail outside
    // the synchronized draw so it cannot hold back motion in the reader.
    pub(in crate::workspace) fn recover_upload(
        &mut self,
        writer: &mut impl io::Write,
    ) -> io::Result<bool> {
        let Some((_, thumbnail)) = &mut self.staged else {
            return Ok(false);
        };

        match thumbnail.stage_upload(writer)? {
            UploadCheck::Waiting => return Ok(false),
            UploadCheck::Replayed => writer.flush()?,
            UploadCheck::Settled => {
                let (key, thumbnail) = self.staged.take().unwrap();
                self.keep(key, thumbnail);
            }
            UploadCheck::Failed => {
                let (key, thumbnail) = self.staged.take().unwrap();
                self.retired.extend(thumbnail.uploaded_ids());
                self.record_failure(key);
            }
        }

        Ok(true)
    }

    fn keep(&mut self, key: Key, thumbnail: Thumbnail) {
        // Keep all thumbnails that fit on screen, even in an unusually tall terminal.
        let capacity = RETAINED_THUMBNAILS.get().max(self.visible.len());
        while self.cache.len() >= capacity {
            if let Some((_, thumbnail)) = self.cache.pop_lru() {
                self.retired.extend(thumbnail.uploaded_ids());
            }
        }
        self.cache.resize(NonZeroUsize::new(capacity).unwrap());
        self.cache.put(key, thumbnail);
    }

    pub(in crate::workspace) fn flush(&mut self, writer: &mut impl io::Write) -> io::Result<()> {
        for upload in self.uploads.drain(..) {
            writer.write_all(upload.as_bytes())?;
        }

        for id in self.retired.drain(..) {
            self.renderer.delete(writer, id)?;
        }

        Ok(())
    }

    pub(in crate::workspace) fn shutdown(&mut self, writer: &mut impl io::Write) -> io::Result<()> {
        self.active = None;
        self.cancel_upload();
        if let Some(icon) = self.missing_pdf.take() {
            self.retired.extend(icon.uploaded_ids());
        }

        self.retired.extend(
            self.cache
                .iter()
                .flat_map(|(_, thumbnail)| thumbnail.uploaded_ids()),
        );
        self.cache.clear();

        self.flush(writer)
    }
}

impl Cover {
    fn matches(&self, paper: &Paper, revision: Revision) -> bool {
        if let Revision::Cached(_) = revision {
            return self.revision == revision;
        }

        self.url == paper.pdf_url && self.revision.matches(revision)
    }
}

impl Revision {
    pub(in crate::workspace) fn matches(self, current: Self) -> bool {
        // A prepared cover can outlive its temporary PDF in the preview LRU.
        self == current || matches!(self, Self::Staged(_)) && current == Self::Missing
    }

    pub(in crate::workspace) fn probe(pdfs: &PdfCache, id: &PaperId) -> io::Result<Self> {
        match pdfs.local_preview_pdf(id)? {
            Some(pdf) => Self::read(&pdf),
            None => Ok(Self::Missing),
        }
    }

    pub(in crate::workspace) fn read(pdf: &PreviewPdf) -> io::Result<Self> {
        let revision = PdfRevision::read(pdf.path())?;

        Ok(match pdf {
            PreviewPdf::Cached(_) => Self::Cached(revision),
            PreviewPdf::Staged(_) => Self::Staged(revision),
        })
    }
}

struct Job {
    key: Key,
    cancelled: Arc<AtomicBool>,
    result: Receiver<io::Result<(Revision, Thumbnail)>>,
    worker: Option<JoinHandle<()>>,
}

impl Job {
    fn start(key: Key, pdfs: PdfCache, renderer: ThumbnailRenderer) -> io::Result<Self> {
        let (sender, result) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let source = key.clone();
        let worker = thread::Builder::new()
            .name("pdf-thumbnail".into())
            .spawn(move || {
                let result = load_thumbnail(&source, &pdfs, &renderer, &worker_cancelled);
                let _ = sender.send(result);
            })?;

        Ok(Self {
            key,
            cancelled,
            result,
            worker: Some(worker),
        })
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn load_thumbnail(
    key: &Key,
    pdfs: &PdfCache,
    renderer: &ThumbnailRenderer,
    cancelled: &AtomicBool,
) -> io::Result<(Revision, Thumbnail)> {
    let cover = match &key.source {
        Source::Page {
            path,
            revision,
            page,
        } => {
            let thumbnail = renderer.render_page(path, *revision, *page, key.bounds, cancelled)?;
            return Ok((Revision::Cached(*revision), thumbnail));
        }
        Source::Cover(cover) => cover,
    };

    let _transfer = pdfs.reserve_pdf(&key.id, Some(cancelled))?;
    let pdf = match pdfs.local_preview_pdf(&key.id)? {
        Some(pdf) => pdf,
        None => pdfs.download_preview_pdf(&key.id, &cover.url, cancelled)?,
    };
    let revision = Revision::read(&pdf)?;

    let thumbnail = match revision {
        Revision::Cached(revision) => {
            let image =
                pdfs.verified_thumbnail_path(&key.id, revision.open(pdf.path())?, cancelled)?;
            renderer.render_cached(pdf.path(), &image, revision, key.bounds, cancelled)?
        }
        _ => renderer.render(pdf.path(), key.bounds, cancelled)?,
    };
    pdfs.keep_preview(key.id.clone(), pdf);

    Ok((revision, thumbnail))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::page_graphics::PageGraphics;

    #[cfg(unix)]
    #[test]
    fn tmux_thumbnail_retires_cancelled_uploads_and_recovers_after_viewer_loss() {
        use crate::page_graphics::tmux_tests;

        tmux_tests::with_viewer(|root| {
            let path = root.join("pages.pdf");
            std::fs::write(
                &path,
                include_bytes!("../../../tests/fixtures/graphics-pages.pdf"),
            )
            .unwrap();
            let key = Key {
                id: PaperId::new("2501.05678", NonZeroU32::MIN),
                source: Source::Page {
                    revision: PdfRevision::read(&path).unwrap(),
                    path,
                    page: NonZeroUsize::MIN,
                },
                bounds: Size::new(WIDTH, HEIGHT),
            };
            let mut thumbnails = Thumbnails::with_cache(PdfCache::new(root.join("pdf")));
            thumbnails.set_renderer(tmux_tests::thumbnail_renderer());
            let mut bytes = Vec::new();
            assert!(!thumbnails.recover_upload(&mut bytes).unwrap());

            // Leave the drawer after the file command, before verification.
            thumbnails.visible.push(key.clone());
            advance_until(&mut thumbnails, &mut bytes, |_, output| !output.is_empty());
            assert!(!thumbnails.poll());
            thumbnails.begin_frame(false);
            assert!(thumbnails.poll());
            assert!(!thumbnails.is_pending());
            assert_eq!(thumbnails.retired.len(), 1);
            assert!(!thumbnails.cache.contains(&key));

            // The fake terminal leaves files unread, forcing an inline replay.
            thumbnails.visible.push(key.clone());
            bytes.clear();
            advance_until(&mut thumbnails, &mut bytes, |_, output| !output.is_empty());
            let file_length = bytes.len();
            std::fs::remove_file(root.join("viewer")).unwrap();
            advance_until(&mut thumbnails, &mut bytes, |state, _| state.failed(&key));
            assert!(bytes.len() > file_length);
            assert!(!thumbnails.cache.contains(&key));
            assert!(!thumbnails.is_pending());

            tmux_tests::report_viewer(root, 1, 0);
            thumbnails.retry_pages();
            advance_until(&mut thumbnails, &mut bytes, |state, _| {
                state.cache.contains(&key)
            });
            assert!(!thumbnails.is_pending());
            thumbnails.shutdown(&mut bytes).unwrap();
            assert!(thumbnails.retired.is_empty());
        });
    }

    #[cfg(unix)]
    fn advance_until(
        thumbnails: &mut Thumbnails,
        bytes: &mut Vec<u8>,
        done: impl Fn(&Thumbnails, &[u8]) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(thumbnails, bytes) {
            assert!(Instant::now() < deadline, "thumbnail upload stalled");
            thumbnails.poll();
            thumbnails.recover_upload(bytes).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn reader_page_preempts_a_stalled_library_cover() {
        let profile = tempfile::tempdir().unwrap();
        let pdfs = PdfCache::new(profile.path().join("pdf"));
        let cover_id = PaperId::new("2501.01234", NonZeroU32::MIN);
        let transfer = pdfs.reserve_pdf(&cover_id, None).unwrap();

        // Hold the same transfer lock as an in-flight download. The cover
        // cannot finish until it is cancelled or we release the lock.
        let mut thumbnails = Thumbnails::with_cache(pdfs.clone());
        thumbnails.set_renderer(PageGraphics::for_test().thumbnail_renderer());
        let bounds = Size::new(WIDTH, HEIGHT);
        thumbnails.visible.push(Key {
            id: cover_id.clone(),
            source: Source::Cover(Cover {
                url: String::new(),
                revision: Revision::Missing,
            }),
            bounds,
        });
        assert!(thumbnails.poll());
        assert!(thumbnails.active.is_some());

        let path = profile.path().join("pdf/2501.05678v1.pdf");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            include_bytes!("../../../tests/fixtures/graphics-pages.pdf"),
        )
        .unwrap();
        let page = Key {
            id: PaperId::new("2501.05678", NonZeroU32::MIN),
            source: Source::Page {
                revision: PdfRevision::read(&path).unwrap(),
                path,
                page: NonZeroUsize::MIN,
            },
            bounds,
        };
        thumbnails.begin_frame(false);
        thumbnails.visible.push(page.clone());

        let deadline = Instant::now() + Duration::from_secs(5);
        while !thumbnails.cache.contains(&page) {
            thumbnails.poll();
            assert!(Instant::now() < deadline, "Reader page blocked by cover");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!thumbnails.unavailable.contains_key(&cover_id));
        drop(transfer);
    }
}
