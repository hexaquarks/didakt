use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use lru::LruCache;
use reqwest::{Client, Url};
use tempfile::{NamedTempFile, TempPath};

use super::{PDF_USER_AGENT, PdfCache, download_error, pdf_redirects, versioned_url};
use crate::paper::PaperId;

const RETRY_WINDOW: Duration = Duration::from_secs(5);
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(8);
const DOWNLOAD_LIMIT_BYTES: u64 = 32 * 1024 * 1024;
const CANCEL_INTERVAL: Duration = Duration::from_millis(25);
const STAGED_PDF_LIMIT: NonZeroUsize = NonZeroUsize::new(8).unwrap();

#[derive(Clone, Debug)]
pub(super) struct StagedPreviews {
    files: Arc<Mutex<LruCache<PaperId, Arc<TempPath>>>>,
    transfers: Arc<Transfers>,
}

#[derive(Debug, Default)]
struct Transfers {
    active: Mutex<HashSet<PaperId>>,
    finished: Condvar,
}

pub(crate) struct PdfTransfer<'a> {
    transfers: &'a Transfers,
    paper: &'a PaperId,
}

impl Default for StagedPreviews {
    fn default() -> Self {
        Self {
            files: Arc::new(Mutex::new(LruCache::new(STAGED_PDF_LIMIT))),
            transfers: Arc::default(),
        }
    }
}

impl StagedPreviews {
    pub(super) fn take(&self, id: &PaperId) -> Option<Arc<TempPath>> {
        self.files.lock().unwrap().pop(id)
    }

    #[cfg(windows)]
    pub(super) fn shares_file(&self, id: &PaperId, info: &winapi_util::file::Information) -> bool {
        let staged = self.files.lock().unwrap().peek(id).cloned();

        staged.is_some_and(|path| {
            fs::File::open(path.as_ref())
                .and_then(winapi_util::file::information)
                .is_ok_and(|file| {
                    file.volume_serial_number() == info.volume_serial_number()
                        && file.file_index() == info.file_index()
                })
        })
    }

    #[cfg(unix)]
    pub(super) fn shares_file(&self, id: &PaperId, metadata: &fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;

        let staged = self.files.lock().unwrap().peek(id).cloned();
        staged.is_some_and(|path| {
            fs::symlink_metadata(path.as_ref())
                .is_ok_and(|file| file.dev() == metadata.dev() && file.ino() == metadata.ino())
        })
    }
}

impl Drop for PdfTransfer<'_> {
    fn drop(&mut self) {
        self.transfers.active.lock().unwrap().remove(self.paper);
        self.transfers.finished.notify_all();
    }
}

pub(crate) enum PreviewPdf {
    Cached(PathBuf),
    Staged(Arc<TempPath>),
}

pub(crate) fn temporary_failure(error: &io::Error) -> bool {
    if let Some(status) = error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<reqwest::Error>())
        .and_then(reqwest::Error::status)
    {
        return status == reqwest::StatusCode::REQUEST_TIMEOUT || status.is_server_error();
    }

    matches!(
        error.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::TimedOut
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::HostUnreachable
    )
}

pub(crate) async fn retry_preview<T>(
    on_retry: Option<&dyn Fn()>,
    mut fetch: impl AsyncFnMut() -> io::Result<T>,
) -> io::Result<T> {
    let first = fetch().await;
    retry_after_failure(first, on_retry, fetch).await
}

pub(crate) async fn retry_after_failure<T>(
    first: io::Result<T>,
    on_retry: Option<&dyn Fn()>,
    mut fetch: impl AsyncFnMut() -> io::Result<T>,
) -> io::Result<T> {
    let mut error = match first {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    let Some(started) = on_retry.filter(|_| temporary_failure(&error)) else {
        return Err(error);
    };

    started();
    let deadline = tokio::time::Instant::now() + RETRY_WINDOW;
    loop {
        let next = tokio::time::Instant::now() + RETRY_INTERVAL;
        tokio::time::sleep_until(next.min(deadline)).await;
        if tokio::time::Instant::now() >= deadline {
            return Err(error);
        }

        match tokio::time::timeout_at(deadline, fetch()).await {
            Ok(Err(next)) if temporary_failure(&next) => error = next,
            Ok(result) => return result,
            Err(_) => return Err(error),
        }
    }
}

impl PdfCache {
    /// Let workers reuse bytes acquired by another surface before fetching the same edition.
    pub(crate) fn reserve_pdf<'a>(
        &'a self,
        paper: &'a PaperId,
        cancelled: Option<&AtomicBool>,
    ) -> io::Result<PdfTransfer<'a>> {
        if !paper.has_pdf() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "No readable PDF",
            ));
        }
        let transfers = &self.previews.transfers;
        let mut active = transfers.active.lock().unwrap();

        loop {
            if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "PDF preview cancelled",
                ));
            }
            if active.insert(paper.clone()) {
                return Ok(PdfTransfer { transfers, paper });
            }

            active = if cancelled.is_some() {
                transfers
                    .finished
                    .wait_timeout(active, CANCEL_INTERVAL)
                    .unwrap()
                    .0
            } else {
                transfers.finished.wait(active).unwrap()
            };
        }
    }

    pub(crate) fn local_preview_pdf(&self, paper: &PaperId) -> io::Result<Option<PreviewPdf>> {
        let path = self.cached_path(paper)?;
        if path.try_exists()? {
            return Ok(Some(PreviewPdf::Cached(path)));
        }

        let staged = self.previews.files.lock().unwrap().get(paper).cloned();
        if let Some(staged) = staged.filter(|path| path.is_file()) {
            return Ok(Some(PreviewPdf::Staged(staged)));
        }

        Ok(self.inbox_pdf(paper)?.map(PreviewPdf::Cached))
    }

    // Called by thumbnail workers only. The per-frame Saved papers probe must
    // stay metadata-only, even when a cached document is very large.
    pub(crate) fn verified_preview(&self, id: &PaperId) -> io::Result<Option<PreviewPdf>> {
        let preview = self.local_preview_pdf(id)?;
        if let Some(PreviewPdf::Cached(path)) = &preview {
            super::external::check_edition(id, path)?;
        }

        Ok(preview)
    }

    pub(crate) fn download_preview_pdf(
        &self,
        paper: &PaperId,
        url: &str,
        cancelled: &AtomicBool,
    ) -> io::Result<PreviewPdf> {
        if paper.pdf_digest().is_some() {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let transfer = runtime.block_on(fetch_cancellable(
                retry_preview(Some(&|| {}), async || self.stage_edition(paper, url).await),
                cancelled,
            ));
            runtime.shutdown_background();

            let staged = transfer?;
            super::external::check_edition(paper, staged.path())?;

            return Ok(PreviewPdf::Staged(Arc::new(staged.into_temp_path())));
        }

        let url = versioned_url(paper, url)?;
        if !paper.matches_pdf_url(&url) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PDF preview URL does not match the paper edition",
            ));
        }

        fs::create_dir_all(&self.directory)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        let download = retry_preview(Some(&|| {}), async || {
            let mut staged = NamedTempFile::new_in(&self.directory)?;
            fetch(paper, url.clone(), &mut staged).await?;
            Ok(staged)
        });
        let transfer = runtime.block_on(fetch_cancellable(download, cancelled));
        runtime.shutdown_background();
        let staged = transfer?;

        Ok(PreviewPdf::Staged(Arc::new(staged.into_temp_path())))
    }

    pub(crate) fn keep_preview(&self, paper: PaperId, pdf: PreviewPdf) {
        if let PreviewPdf::Staged(staged) = pdf {
            let replaced = self.previews.files.lock().unwrap().push(paper, staged);
            drop(replaced);
        }
    }
}

impl PreviewPdf {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Cached(path) => path,
            Self::Staged(path) => path.as_ref(),
        }
    }
}

async fn fetch_cancellable<T>(
    transfer: impl Future<Output = io::Result<T>>,
    cancelled: &AtomicBool,
) -> io::Result<T> {
    let mut pending = std::pin::pin!(transfer);
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PDF preview cancelled",
            ));
        }

        if let Ok(result) = tokio::time::timeout(CANCEL_INTERVAL, &mut pending).await {
            return result;
        }
    }
}

async fn fetch(paper: &PaperId, url: Url, staged: &mut NamedTempFile) -> io::Result<()> {
    let client = Client::builder()
        .user_agent(PDF_USER_AGENT)
        .timeout(DOWNLOAD_TIMEOUT)
        .redirect(pdf_redirects(paper, &url))
        .build()
        .map_err(download_error)?;
    let mut response = client.get(url).send().await.map_err(download_error)?;
    if !response.status().is_success() && response.headers().contains_key("retry-after") {
        return Err(io::Error::from(io::ErrorKind::WouldBlock));
    }
    response = response.error_for_status().map_err(download_error)?;

    if response
        .content_length()
        .is_some_and(|size| size > DOWNLOAD_LIMIT_BYTES)
    {
        return Err(download_limit_error());
    }

    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(download_error)? {
        received += chunk.len() as u64;
        if received > DOWNLOAD_LIMIT_BYTES {
            return Err(download_limit_error());
        }

        staged.write_all(&chunk)?;
    }

    Ok(())
}

fn download_limit_error() -> io::Error {
    io::Error::other("PDF exceeds the preview download limit")
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn preview_retries_stop_after_five_seconds_even_if_a_transfer_hangs() {
        let mut attempts = 0;
        let started = std::time::Instant::now();
        let result: io::Result<()> = runtime().block_on(retry_preview(Some(&|| {}), async || {
            attempts += 1;
            if attempts == 3 {
                std::future::pending::<()>().await;
            }
            Err(io::ErrorKind::ConnectionReset.into())
        }));

        assert_eq!(attempts, 3);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
        assert!(started.elapsed() >= RETRY_WINDOW);
    }

    #[test]
    fn preview_retries_skip_permanent_failures_and_provider_pauses() {
        for kind in [
            io::ErrorKind::InvalidInput,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::WouldBlock,
        ] {
            let result: io::Result<()> = runtime().block_on(retry_preview(
                Some(&|| panic!("unexpected retry")),
                async || Err(kind.into()),
            ));
            assert_eq!(result.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn cancelling_a_preview_during_backoff_stops_the_next_request() {
        let cancelled = AtomicBool::new(false);
        let mut attempts = 0;
        let stop = || cancelled.store(true, Ordering::Relaxed);
        let download = retry_preview(Some(&stop), async || {
            attempts += 1;
            Err(io::ErrorKind::ConnectionAborted.into())
        });

        let result: io::Result<()> = runtime().block_on(fetch_cancellable(download, &cancelled));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(attempts, 1);
    }

    #[test]
    fn recovered_preview_discards_partial_bytes_from_the_first_attempt() {
        use std::io::Read;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/pdf/2501.01234v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for body in ["bad", "complete"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 1024];
                assert!(stream.read(&mut request).unwrap() > 0);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\n{body}"
                )
                .unwrap();
            }
        });

        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let paper = PaperId::new("2501.01234", NonZeroU32::MIN);
        let preview = cache
            .download_preview_pdf(&paper, &url, &AtomicBool::new(false))
            .unwrap();
        server.join().unwrap();

        assert_eq!(fs::read(preview.path()).unwrap(), b"complete");
        assert!(!cache.cached_path(&paper).unwrap().exists());
    }

    #[test]
    fn preview_eviction_unlinks_only_the_oldest_staged_pdf() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().into());
        let paths: Vec<_> = (1..=STAGED_PDF_LIMIT.get() + 1)
            .map(|number| {
                let id = PaperId::new(format!("2501.{number:05}"), NonZeroU32::MIN);
                let staged = NamedTempFile::new_in(directory.path()).unwrap();
                let path = staged.path().to_owned();
                cache.keep_preview(id, PreviewPdf::Staged(Arc::new(staged.into_temp_path())));

                path
            })
            .collect();

        assert!(!paths[0].exists());
        assert!(paths[1..].iter().all(|path| path.exists()));

        drop(cache);
        assert!(paths.iter().all(|path| !path.exists()));
    }
}
