use std::{collections::HashSet, fs, path::Path, sync::mpsc::Sender};

use ratatui::{Terminal, backend::TestBackend};

use super::*;
use crate::workspace::{
    discovery::view::{DETAILS_THUMBNAIL_BOUNDS, THUMBNAIL_SIDE_INSET, draw_preview_thumbnail},
    library::PaperPreview,
    pdf_loading::{PdfLoading, Surface},
};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/app/tests/fixtures/pixel-smoke.pdf"
);
const FIXTURE_ROWS: usize = 24;
const FIXTURE_WORK_TIME: Duration = Duration::from_millis(150);
const CLOCK_STEP: Duration = Duration::from_millis(5);
const BASELINE_SETTLE: Duration = Duration::from_millis(220);
const DEFAULT_LIST: ResultList = ResultList::Browse(1);

fn paper(row: usize) -> Paper {
    Paper {
        id: PaperId::new(format!("2501.{row:05}"), NonZeroU32::MIN),
        title: format!("Fixture paper {row}"),
        authors: Vec::new(),
        summary: String::new(),
        categories: Vec::new(),
        pdf_url: "offline fixture".into(),
        pdf_check_failed: false,
        published_at: None,
        publication: None,
    }
}

struct Attempt {
    paper: PaperId,
    download: bool,
    speculative: bool,
}

struct Worker {
    key: Key,
    sender: Sender<io::Result<Outcome>>,
    cancelled: Arc<AtomicBool>,
    access: Access,
    finishes: Instant,
}

struct Fixture {
    preview: Preview,
    papers: Vec<Paper>,
    now: Instant,
    workers: Vec<Worker>,
    attempts: Vec<Attempt>,
    remote: bool,
    reject_downloads: bool,
}

impl Fixture {
    fn new(remote: bool) -> Self {
        Self {
            preview: Preview::default(),
            papers: (0..FIXTURE_ROWS).map(paper).collect(),
            now: Instant::now(),
            workers: Vec::new(),
            attempts: Vec::new(),
            remote,
            reject_downloads: false,
        }
    }

    fn select(&mut self, row: usize, list: ResultList, ahead: Option<usize>) -> bool {
        self.preview.requests.clear();
        let key = self
            .preview
            .select(&self.papers[row], DETAILS_THUMBNAIL_BOUNDS, self.now);
        if let Some(ahead) = ahead {
            self.preview.plan_neighbors(
                list,
                row,
                self.papers[..row].iter().rev(),
                self.papers[row + 1..].iter(),
                ahead,
            );
        }

        let cached = self.preview.cached_key(&key).cloned();
        if let Some(cached) = cached {
            self.preview.cached.get(&cached);
            return true;
        }

        false
    }

    fn schedule(&mut self) {
        let demand = self
            .preview
            .selected
            .as_ref()
            .map(|selection| &selection.key.paper)
            .cloned();
        self.preview.schedule(self.now, |request, access| {
            let key = request.key.clone();
            let (sender, result) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let download = matches!(access, Access::Download);
            let work_time = if self.remote && !download {
                CLOCK_STEP
            } else {
                FIXTURE_WORK_TIME
            };

            self.attempts.push(Attempt {
                paper: key.paper.clone(),
                download,
                speculative: demand.as_ref() != Some(&key.paper),
            });
            self.workers.push(Worker {
                key: key.clone(),
                sender,
                cancelled: Arc::clone(&cancelled),
                access,
                finishes: self.now + work_time,
            });

            Ok(Job {
                initial_revision: None,
                key,
                result,
                cancelled,
                worker: None,
            })
        });
    }

    fn advance(&mut self, duration: Duration, settle: Duration) {
        let until = self.now + duration;
        while self.now < until {
            if self
                .preview
                .selected
                .as_ref()
                .is_none_or(|selection| self.now - selection.since >= settle)
            {
                self.schedule();
            } else {
                for job in &self.preview.jobs {
                    let selected = self.preview.selected.as_ref().unwrap();
                    if job.key.paper != selected.key.paper {
                        job.cancel();
                    }
                }
            }

            self.now += CLOCK_STEP;
            self.finish_workers();
            self.preview.poll(self.now);
        }
    }

    fn finish_workers(&mut self) {
        self.workers.retain(|worker| {
            if worker.cancelled.load(Ordering::Relaxed) {
                return false;
            }
            if worker.finishes > self.now {
                return true;
            }

            let output = if !self.remote {
                Ok(Outcome::Ready(render_fixture(worker.key.bounds)))
            } else if matches!(worker.access, Access::LocalOnly) {
                Ok(Outcome::NeedsDownload)
            } else if self.reject_downloads {
                Err(io::Error::other("fixture request failed"))
            } else {
                Ok(Outcome::Ready(render_fixture(worker.key.bounds)))
            };

            worker.sender.send(output).unwrap();
            false
        });
    }

    fn downloads(&self) -> impl Iterator<Item = &Attempt> {
        self.attempts.iter().filter(|attempt| attempt.download)
    }
}

fn render_fixture(bounds: Size) -> PreparedCover {
    let thumbnails = ThumbnailRenderer::default()
        .render_sizes(
            Path::new(FIXTURE),
            None,
            [bounds, COMPACT_THUMBNAIL_BOUNDS, DETAILS_THUMBNAIL_BOUNDS],
            &AtomicBool::new(false),
        )
        .unwrap();

    PreparedCover {
        revision: CoverRevision::Missing,
        thumbnails,
    }
}

#[test]
fn missing_pdf_dialog_keeps_the_inline_icon_uploaded_across_redraws() {
    let mut record = paper(0);
    record.id = PaperId::record("W42").unwrap();
    record.pdf_url.clear();

    let mut terminal = Terminal::new(TestBackend::new(92, 8)).unwrap();
    let mut preview = Preview::default();
    preview.set_renderer(crate::page_graphics::PageGraphics::for_test().thumbnail_renderer());

    let inline = Rect::new(0, 0, 27, 8);
    let dialog = Rect::new(28, 0, 64, 8);
    for first_frame in [true, false] {
        preview.begin_frame();
        terminal
            .draw(|frame| {
                for (bounds, dimmed) in [(inline, true), (dialog, false)] {
                    let status = preview.draw(frame, bounds, &record, dimmed);
                    assert!(matches!(status, Status::Ready));
                }
            })
            .unwrap();
        preview.end_frame();

        // The dialog uploads inline. Only the dimmed image travels separately.
        let inline_uploads = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .filter(|cell| cell.symbol().starts_with('\x1b'))
            .count();
        assert_eq!(inline_uploads, usize::from(first_frame));
        assert_eq!(preview.uploads.len(), usize::from(first_frame));
        assert!(preview.retired.is_empty());

        let mut output = Vec::new();
        preview.flush_retired(&mut output).unwrap();
        assert_eq!(!output.is_empty(), first_frame);
    }
}

#[test]
fn records_center_no_pdf_in_browse_and_inbox_without_graphics() {
    let mut record = paper(0);
    record.id = PaperId::record("W42").unwrap();
    record.pdf_url.clear();

    for (width, height, surface, failed, label) in [
        (32, 16, Surface::Discover, false, "No PDF found"),
        (16, 6, Surface::Inbox, false, "No PDF found"),
        (32, 16, Surface::Discover, true, "PDF access unknown"),
        (16, 6, Surface::Inbox, true, "PDF access"),
    ] {
        record.pdf_check_failed = failed;
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut preview = Preview::default();
        terminal
            .draw(|frame| {
                draw_preview_thumbnail(
                    frame,
                    frame.area(),
                    PaperPreview::new(&record, &Default::default()),
                    &mut preview,
                    &PdfLoading::default(),
                    surface,
                    false,
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let middle = height / 2;
        let row: String = (0..width).map(|x| buffer[(x, middle)].symbol()).collect();
        assert_eq!(row, format!("{label:^width$}", width = width as usize));
        if label == "PDF access" {
            let next: String = (0..width)
                .map(|x| buffer[(x, middle + 1)].symbol())
                .collect();
            assert_eq!(next.trim(), "unknown");
        }
        assert!(!preview.is_pending());
    }
}

#[test]
fn selection_promotes_a_running_preload_and_reversing_prefers_the_new_direction() {
    let mut fixture = Fixture::new(false);
    fixture.select(5, DEFAULT_LIST, Some(LOOKAHEAD));
    fixture.schedule();

    let into_view = fixture.papers[6].id.clone();
    fixture.select(6, DEFAULT_LIST, Some(LOOKAHEAD));
    fixture.schedule();
    let promoted = fixture
        .preview
        .jobs
        .iter()
        .find(|job| job.key.paper == into_view)
        .unwrap();
    assert!(!promoted.is_cancelled());
    assert_eq!(
        fixture
            .attempts
            .iter()
            .filter(|attempt| attempt.paper == into_view)
            .count(),
        1
    );

    fixture.select(5, DEFAULT_LIST, Some(LOOKAHEAD));
    let request_order: Vec<_> = fixture
        .preview
        .requests
        .iter()
        .map(|request| &request.key.paper)
        .collect();
    assert_eq!(
        request_order,
        [5, 4, 3, 6].map(|row| &fixture.papers[row].id)
    );

    fixture.select(4, ResultList::Inbox(1), Some(LOOKAHEAD));
    let first_neighbor = &fixture.preview.requests[1].key.paper;
    assert_eq!(first_neighbor, &fixture.papers[5].id);
}

#[test]
fn changing_scope_cancels_old_work_and_hidden_frames_start_nothing() {
    let mut fixture = Fixture::new(false);
    fixture.select(0, DEFAULT_LIST, Some(LOOKAHEAD));
    fixture.schedule();
    assert_eq!(fixture.workers.len(), MAX_JOBS);

    fixture.select(10, ResultList::Browse(2), Some(LOOKAHEAD));
    fixture.schedule();
    assert!(fixture.preview.jobs.iter().all(Job::is_cancelled));
    assert_eq!(fixture.workers.len(), MAX_JOBS);

    let stale = &fixture.workers[0];
    stale
        .sender
        .send(Ok(Outcome::Ready(render_fixture(stale.key.bounds))))
        .unwrap();
    let stale_key = stale.key.clone();
    fixture.preview.poll(fixture.now);
    assert!(fixture.preview.cached_key(&stale_key).is_none());

    fixture.advance(CLOCK_STEP, Duration::ZERO);
    assert_eq!(fixture.attempts[MAX_JOBS].paper, fixture.papers[10].id);
    assert!(!fixture.attempts[MAX_JOBS].speculative);

    fixture.preview.requests.clear();
    let started = fixture.attempts.len();
    fixture.advance(FIXTURE_WORK_TIME, Duration::ZERO);
    assert_eq!(fixture.attempts.len(), started);
    assert!(fixture.preview.jobs.is_empty());

    fixture.select(10, ResultList::Inbox(1), None);
    fixture.advance(FIXTURE_WORK_TIME, Duration::ZERO);
    assert_eq!(fixture.attempts.len(), started + 1);
    assert!(fixture.select(10, ResultList::Inbox(1), None));
}

#[test]
fn shutdown_cancels_all_workers_and_waits_for_their_temporary_files_to_close() {
    const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
    const CLEANUP_TIME: Duration = Duration::from_millis(50);

    let directory = tempfile::tempdir().unwrap();
    let mut preview = Preview::default();
    let first = Arc::new(AtomicBool::new(false));
    let second = Arc::new(AtomicBool::new(false));
    let cleanup_completed = Arc::new(AtomicBool::new(true));
    let mut paths = Vec::new();

    for (row, cancelled) in [&first, &second].into_iter().enumerate() {
        let file = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
        paths.push(file.path().to_owned());

        let first = Arc::clone(&first);
        let second = Arc::clone(&second);
        let cleanup_completed = Arc::clone(&cleanup_completed);
        let (sender, result) = mpsc::channel();
        let worker = thread::spawn(move || {
            let deadline = Instant::now() + CLEANUP_TIMEOUT;
            while !first.load(Ordering::Relaxed) || !second.load(Ordering::Relaxed) {
                if Instant::now() >= deadline {
                    cleanup_completed.store(false, Ordering::Relaxed);
                    break;
                }
                thread::park_timeout(CLOCK_STEP);
            }

            thread::park_timeout(CLEANUP_TIME);
            drop(file);
            drop(sender);
        });

        preview.jobs.push(Job {
            initial_revision: None,
            key: Request::new(&paper(row), DETAILS_THUMBNAIL_BOUNDS).key,
            result,
            cancelled: Arc::clone(cancelled),
            worker: Some(worker),
        });
    }

    preview.shutdown(&mut io::sink()).unwrap();

    assert!(cleanup_completed.load(Ordering::Relaxed));
    assert!(paths.iter().all(|path| !path.exists()));
}

#[test]
fn widening_inbox_behind_a_preview_dialog_does_not_delay_its_download() {
    let directory = tempfile::tempdir().unwrap();
    let mut fixture = Fixture::new(true);
    fixture.preview = Preview::with_cache(PdfCache::new(directory.path().to_owned()));
    let inline = COMPACT_THUMBNAIL_BOUNDS;
    let mut terminal = Terminal::new(TestBackend::new(inline.width, inline.height)).unwrap();

    fixture.select(0, ResultList::Inbox(1), None);
    fixture.advance(CLOCK_STEP, Duration::ZERO);
    let paper = fixture.papers[0].clone();
    assert!(fixture.preview.needs_download.contains(&paper.id));

    // After widening, the inline panel paints before the open dialog on every frame.
    let deadline = fixture.now + REMOTE_DEMAND_DELAY;
    while fixture.now <= deadline {
        fixture.preview.begin_frame();
        terminal
            .draw(|frame| {
                fixture.preview.draw(frame, frame.area(), &paper, true);
            })
            .unwrap();
        fixture
            .preview
            .select(&paper, DETAILS_THUMBNAIL_BOUNDS, fixture.now);
        fixture.advance(CLOCK_STEP, Duration::ZERO);
    }

    assert_eq!(fixture.downloads().count(), 1);
    assert_eq!(fixture.workers[0].key.bounds, DETAILS_THUMBNAIL_BOUNDS);
}

#[test]
fn restored_lists_check_local_previews_without_downloading_neighbors() {
    let mut fixture = Fixture::new(true);
    fixture.preview.local_only = true;
    fixture.select(4, DEFAULT_LIST, Some(LOOKAHEAD));
    fixture.advance(REMOTE_PRELOAD_DELAY + REMOTE_DEMAND_DELAY, Duration::ZERO);

    assert!(!fixture.attempts.is_empty());
    assert_eq!(fixture.downloads().count(), 0);

    fixture.preview.local_only = false;
    fixture.advance(REMOTE_PRELOAD_DELAY, Duration::ZERO);
    assert!(fixture.downloads().next().is_some());
}

#[test]
fn a_fast_remote_skim_starts_no_downloads_until_selection_settles() {
    let mut fixture = Fixture::new(true);
    for row in (0..12).chain((3..=10).rev()) {
        fixture.select(row, DEFAULT_LIST, Some(LOOKAHEAD));
        fixture.advance(Duration::from_millis(45), Duration::ZERO);
    }

    assert_eq!(fixture.downloads().count(), 0);
    fixture.advance(REMOTE_DEMAND_DELAY, Duration::ZERO);
    let demand: Vec<_> = fixture.downloads().collect();
    assert_eq!(demand.len(), 1);
    assert_eq!(demand[0].paper, fixture.papers[3].id);
    assert!(!demand[0].speculative);

    fixture.advance(REMOTE_PRELOAD_DELAY, Duration::ZERO);
    let speculative: Vec<_> = fixture
        .downloads()
        .filter(|attempt| attempt.speculative)
        .collect();
    assert_eq!(speculative.len(), SPECULATIVE_JOBS);
    assert_eq!(speculative[0].paper, fixture.papers[2].id);
    assert_eq!(speculative[1].paper, fixture.papers[1].id);

    let mut fixture = Fixture::new(true);
    for row in 0..12 {
        fixture.select(row, DEFAULT_LIST, Some(LOOKAHEAD));
        fixture.advance(Duration::from_millis(100), Duration::ZERO);
    }

    assert!(fixture.downloads().next().is_some());
    assert!(fixture.downloads().all(|attempt| !attempt.speculative));
}

#[test]
fn failed_preloads_back_off_across_lists_and_allow_a_demand_retry() {
    let mut fixture = Fixture::new(true);
    fixture.reject_downloads = true;
    let dwell = REMOTE_PRELOAD_DELAY + FIXTURE_WORK_TIME + CLOCK_STEP;
    fixture.select(0, DEFAULT_LIST, Some(LOOKAHEAD));
    fixture.advance(dwell, Duration::ZERO);

    fixture.preview.requests.clear();
    fixture.advance(CLOCK_STEP, Duration::ZERO);
    fixture.select(0, ResultList::Inbox(1), Some(LOOKAHEAD));
    fixture.advance(dwell, Duration::ZERO);
    let neighbor = fixture.papers[1].id.clone();
    assert_eq!(
        fixture
            .downloads()
            .filter(|attempt| attempt.paper == neighbor)
            .count(),
        1
    );

    fixture.reject_downloads = false;
    fixture.select(1, ResultList::Inbox(1), Some(LOOKAHEAD));
    fixture.advance(dwell, Duration::ZERO);
    assert!(fixture.select(1, ResultList::Inbox(1), Some(LOOKAHEAD)));
    assert_eq!(
        fixture
            .downloads()
            .filter(|attempt| attempt.paper == neighbor)
            .count(),
        2
    );
}

#[test]
fn local_workers_render_both_sizes_for_the_exact_edition() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let original = paper(1);
    let mut revision = original.clone();
    let second_edition = NonZeroU32::MIN.saturating_add(1);
    revision.id = PaperId::new(original.id.work_id(), second_edition);

    fs::copy(FIXTURE, cache.cached_path(&original.id).unwrap()).unwrap();
    let renderer = ThumbnailRenderer::default();
    let cancelled = AtomicBool::new(false);
    let load = |paper: &Paper| {
        load_thumbnail(
            &cache,
            &renderer,
            Request::new(paper, COMPACT_THUMBNAIL_BOUNDS).key,
            &paper.pdf_url,
            Access::LocalOnly,
            &cancelled,
        )
        .unwrap()
    };

    assert!(matches!(load(&revision), Outcome::NeedsDownload));
    let Outcome::Ready(cover) = load(&original) else {
        panic!("the local fixture must produce a rendered cover");
    };
    let mut preview = Preview::default();
    preview.cache(Request::new(&original, COMPACT_THUMBNAIL_BOUNDS).key, cover);
    assert!(
        preview
            .cached_key(&Request::new(&original, DETAILS_THUMBNAIL_BOUNDS).key)
            .is_some()
    );
    assert!(
        preview
            .cached_key(&Request::new(&revision, DETAILS_THUMBNAIL_BOUNDS).key)
            .is_none()
    );

    let smaller = Size::new(2, 2);
    assert!(
        preview
            .cached_key(&Request::new(&original, smaller).key)
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_a_pipe_cannot_block_the_thumbnail_worker() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(root.path().to_owned());
    let selected = paper(1);
    let link = cache.cached_path(&selected.id).unwrap();
    let worker_cache = cache.clone();

    crate::pdf::check_linked_pipe(link, move || {
        let result = load_thumbnail(
            &worker_cache,
            &ThumbnailRenderer::default(),
            Request::new(&selected, COMPACT_THUMBNAIL_BOUNDS).key,
            &selected.pdf_url,
            Access::LocalOnly,
            &AtomicBool::new(false),
        );
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidData));
    });

    let neighbor = paper(2);
    symlink(FIXTURE, cache.cached_path(&neighbor.id).unwrap()).unwrap();
    let cover = load_thumbnail(
        &cache,
        &ThumbnailRenderer::default(),
        Request::new(&neighbor, COMPACT_THUMBNAIL_BOUNDS).key,
        &neighbor.pdf_url,
        Access::LocalOnly,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(matches!(cover, Outcome::Ready(_)));
}

#[test]
fn warmed_preview_rechecks_the_pdf_for_both_layouts() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let selected = paper(1);
    let path = cache.cached_path(&selected.id).unwrap();
    fs::copy(FIXTURE, &path).unwrap();
    let original = fs::metadata(&path).unwrap();

    let compact = Request::new(&selected, COMPACT_THUMBNAIL_BOUNDS).key;
    let wide = Request::new(&selected, DETAILS_THUMBNAIL_BOUNDS).key;
    let mut preview = Preview::with_cache(cache.clone());
    let result = load_thumbnail(
        &cache,
        &ThumbnailRenderer::default(),
        compact.clone(),
        &selected.pdf_url,
        Access::LocalOnly,
        &AtomicBool::new(false),
    )
    .unwrap();
    let Outcome::Ready(cover) = result else {
        panic!("expected a local preview");
    };
    preview.cache(compact.clone(), cover);
    assert!(preview.cached_key(&compact).is_some());
    assert!(preview.cached_key(&wide).is_some());

    let replacement = directory.path().join("updated.pdf");
    let mut bytes = include_bytes!("../../../../tests/fixtures/graphics-pages.pdf").to_vec();
    bytes.resize(original.len() as usize, b' ');
    fs::write(&replacement, bytes).unwrap();
    #[cfg(unix)]
    fs::File::open(&replacement)
        .unwrap()
        .set_modified(original.modified().unwrap())
        .unwrap();
    fs::rename(replacement, &path).unwrap();

    assert!(preview.cached_key(&compact).is_none());
    assert!(preview.cached_key(&wide).is_none());
}

#[test]
fn a_late_failure_does_not_block_a_repaired_pdf_while_selected() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let selected = paper(1);
    let path = cache.cached_path(&selected.id).unwrap();
    fs::write(&path, b"broken PDF").unwrap();

    let mut preview = Preview::with_cache(cache.clone());
    let now = Instant::now();
    let key = preview.select(&selected, COMPACT_THUMBNAIL_BOUNDS, now);
    let request = &preview.requests[0];
    let mut job = Job::spawn(
        cache,
        ThumbnailRenderer::default(),
        request,
        Access::LocalOnly,
    )
    .unwrap();
    job.wait();
    preview.jobs.push(job);

    fs::copy(FIXTURE, &path).unwrap();
    assert!(preview.poll(now));
    assert!(preview.failed.contains_key(&key));
    assert!(preview.needs_job(&preview.requests[0]));

    preview.end_frame();
    preview.jobs[0].wait();
    assert!(preview.poll(now));
    assert!(preview.cached_key(&key).is_some());
}

#[test]
fn republishing_the_same_pdf_reuses_one_cover_file() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let selected = paper(1);
    let path = cache.cached_path(&selected.id).unwrap();
    let renderer = ThumbnailRenderer::default();

    for _ in 0..3 {
        let replacement = directory.path().join("replacement.pdf");
        fs::copy(FIXTURE, &replacement).unwrap();
        fs::rename(replacement, &path).unwrap();

        let cover = load_thumbnail(
            &cache,
            &renderer,
            Request::new(&selected, COMPACT_THUMBNAIL_BOUNDS).key,
            &selected.pdf_url,
            Access::LocalOnly,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(matches!(cover, Outcome::Ready(_)));
    }

    let covers = fs::read_dir(directory.path().join("thumbnails")).unwrap();
    assert_eq!(covers.count(), 1);
}

#[test]
fn a_warm_cover_draws_immediately_and_a_miss_clears_it_before_showing_feedback() {
    let directory = tempfile::tempdir().unwrap();
    let mut preview = Preview::with_cache(PdfCache::new(directory.path().to_owned()));
    let warm = paper(0);
    let cold = paper(1);
    let loading = PdfLoading::default();
    let bounds = DETAILS_THUMBNAIL_BOUNDS;
    let width = bounds.width + 2 * THUMBNAIL_SIDE_INSET;
    let mut terminal = Terminal::new(TestBackend::new(width, bounds.height)).unwrap();

    preview.cache(Request::new(&warm, bounds).key, render_fixture(bounds));

    let mut render = |paper, now| {
        preview.begin_frame();
        loading.begin_frame(now);
        terminal
            .draw(|frame| {
                let area = frame.area();
                draw_preview_thumbnail(
                    frame,
                    area,
                    PaperPreview::new(paper, &Default::default()),
                    &mut preview,
                    &loading,
                    Surface::Discover,
                    false,
                );
            })
            .unwrap();
        loading.end_frame();
        terminal.backend().to_string()
    };

    let now = Instant::now();
    let ready = render(&warm, now);
    assert!(!ready.contains("PDF page"));
    assert!(ready.contains(['▀', '▄']));

    let pending = render(&cold, now);
    assert!(!pending.contains("Loading preview"));
    assert!(!pending.contains("PDF page 1"));
    assert!(!pending.contains(['▀', '▄']));

    let after_feedback_delay = now + Duration::from_millis(250);
    let slow = render(&cold, after_feedback_delay);
    assert!(slow.contains("Loading preview"));
    assert!(!slow.contains(['▀', '▄']));
}

fn skim_fixture(ahead: Option<usize>) -> (usize, usize, usize) {
    // A pause to read, quick j/k bursts, a jump to a different result and a return.
    let trace = [
        (0, 500),
        (1, 110),
        (2, 110),
        (3, 110),
        (4, 110),
        (5, 320),
        (4, 90),
        (3, 90),
        (4, 90),
        (5, 460),
        (6, 100),
        (7, 100),
        (16, 450),
        (17, 90),
        (18, 90),
        (17, 90),
        (2, 480),
        (3, 100),
        (4, 100),
        (5, 100),
    ];
    let mut fixture = Fixture::new(false);
    let mut ready = 0;
    let mut selected = HashSet::new();
    let settle = if ahead.is_some() {
        Duration::ZERO
    } else {
        BASELINE_SETTLE
    };

    for (row, milliseconds) in trace {
        ready += usize::from(fixture.select(row, DEFAULT_LIST, ahead));
        fixture.advance(Duration::from_millis(milliseconds), settle);
        selected.insert(fixture.papers[row].id.clone());
    }

    let wasted = fixture
        .attempts
        .iter()
        .filter(|attempt| !selected.contains(&attempt.paper))
        .count();
    (ready, wasted, fixture.attempts.len())
}

#[test]
fn directional_lookahead_improves_ready_on_selection_on_a_local_fixture() {
    let baseline = skim_fixture(None);
    let one = skim_fixture(Some(1));
    let tuned = skim_fixture(Some(LOOKAHEAD));
    let three = skim_fixture(Some(3));
    eprintln!("local fixture (ready / 20, unused attempts, total attempts)");
    eprintln!(
        "baseline {baseline:?}; ahead 1 {one:?}; ahead {LOOKAHEAD} {tuned:?}; ahead 3 {three:?}"
    );

    assert!(tuned.0 > baseline.0);
    assert!(tuned.0 > one.0);
    assert_eq!(tuned.0, three.0);
    assert!(tuned.1 < three.1);
}
