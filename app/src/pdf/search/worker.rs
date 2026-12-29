use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::{PageMatches, text::PageText};

// Structured text includes several attributes per glyph. Limit the XML
// before building its DOM, even for a corrupt or unusually dense page.
const MAX_XML_BYTES: u64 = 12 * 1024 * 1024;
const EXTRACTION_TIMEOUT: Duration = Duration::from_secs(12);
const CANCEL_INTERVAL: Duration = Duration::from_millis(10);

pub(super) enum Output {
    Text(PageText),
    Matches(PageMatches),
}

pub(crate) struct Batch<T> {
    pub pages: Vec<usize>,
    stop: Arc<AtomicBool>,
    receiver: Receiver<io::Result<Vec<T>>>,
    handle: Option<JoinHandle<()>>,
}

impl Batch<Output> {
    pub fn start(path: PathBuf, pages: Vec<usize>, query: Option<String>) -> io::Result<Self> {
        Self::read(path, pages, move |xml| {
            let text = PageText::parse(xml)?;

            Ok(match &query {
                Some(query) => Output::Matches(text.matches(query)),
                None => Output::Text(text),
            })
        })
    }
}

impl<T: Send + 'static> Batch<T> {
    pub fn read(
        path: PathBuf,
        pages: Vec<usize>,
        parse: impl Fn(&str) -> io::Result<T> + Send + 'static,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&stop);
        let (send, receiver) = mpsc::channel();
        let requested = pages.clone();

        let handle = thread::Builder::new()
            .name("pdf-search".into())
            .spawn(move || {
                let result = extract(&path, &requested, parse, &cancelled);
                let _ = send.send(result);
            })?;

        Ok(Self {
            pages,
            stop,
            receiver,
            handle: Some(handle),
        })
    }

    pub fn poll(&self) -> Option<io::Result<Vec<T>>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(io::Error::other("PDF search worker stopped")))
            }
        }
    }
}

impl<T> Drop for Batch<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

fn extract<T>(
    path: &Path,
    pages: &[usize],
    parse: impl Fn(&str) -> io::Result<T>,
    cancelled: &AtomicBool,
) -> io::Result<Vec<T>> {
    let directory = tempfile::tempdir()?;
    let paths: Vec<_> = pages
        .iter()
        .map(|page| directory.path().join(format!("text-{page}.xml")))
        .collect();
    let range = pages
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut child = Command::new("mutool")
        .current_dir(directory.path())
        .args([
            "draw",
            "-q",
            "-F",
            "stext",
            "-b",
            "CropBox",
            "-o",
            "text-%d.xml",
        ])
        .arg(std::path::absolute(path)?)
        .arg(range)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    let deadline = Instant::now() + EXTRACTION_TIMEOUT;
    loop {
        let oversized = paths
            .iter()
            .any(|path| path.metadata().is_ok_and(|file| file.len() > MAX_XML_BYTES));
        if cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline || oversized {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(
                "PDF search interrupted or exceeded its limits",
            ));
        }

        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) => thread::park_timeout(CANCEL_INTERVAL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other("PDF text extraction failed"));
            }
        }
    }

    let mut results = Vec::new();
    for path in paths {
        if cancelled.load(Ordering::Relaxed) || path.metadata()?.len() > MAX_XML_BYTES {
            return Err(io::Error::other(
                "PDF search interrupted or exceeded its limits",
            ));
        }

        let xml = fs::read_to_string(path)?;
        results.push(parse(&xml)?);
    }
    Ok(results)
}
