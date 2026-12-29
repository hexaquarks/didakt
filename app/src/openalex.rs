mod citations;
pub(crate) use citations::PAGE_SIZE as CITATION_PAGE_SIZE;
mod doaj;
mod europe;
pub(crate) use europe::EuropeAccess;
pub(crate) mod inbox;
mod quota;
mod repository;
pub(crate) use repository::Access as RepositoryAccess;
mod works;

pub use inbox::{ArrivalBatch, ArrivalCompletion, ArrivalRequest};
pub(crate) use inbox::{LOAD_LIMIT, RECENT_DAYS};
pub use quota::OpenAlexQuota;
pub(crate) use quota::retry_after;
use quota::{FILTER_COST, Quota, SEARCH_COST};

use std::{
    cell::RefCell, collections::HashSet, io, num::NonZeroUsize, rc::Rc, sync::mpsc, thread,
    time::Duration,
};

use futures_util::{
    future::{Either, select},
    stream::{FuturesUnordered, StreamExt},
};
use lru::LruCache;
use reqwest::{StatusCode, Url, redirect::Policy, retry};
use tokio::{
    sync::{Mutex, watch},
    time::Instant,
};

use crate::{
    discovery::{Completion, DiscoveryError, FeedResults, Query, Request},
    paper::{Paper, PaperId},
    pdf::PdfCache,
};
use works::{PAGE_SIZE, Page, Work};

const DEBOUNCE: Duration = Duration::from_millis(300);
const MAX_METADATA_PAGES: NonZeroUsize = NonZeroUsize::new(4).unwrap();
const MAX_PARALLEL_PDFS: usize = 4;
const REQUEST_INTERVAL: Duration = Duration::from_secs(1);
const API_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_EDITIONS: NonZeroUsize = NonZeroUsize::new(MAX_METADATA_PAGES.get() * PAGE_SIZE).unwrap();
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_EXTRA_ATTEMPTS: usize = 3;
const SEARCH_LIMIT: usize = 10_000;
const RATE_LIMIT: &str = "Search limit reached. Try again later.";
const UNAVAILABLE: &str = "Could not reach the paper index.";

pub(crate) struct Client {
    pub(crate) citations: citations::Channel,
    arrivals: watch::Sender<Option<ArrivalRequest>>,
    batches: mpsc::Receiver<ArrivalCompletion>,
    quota: Quota,
    updates: watch::Sender<Option<Request>>,
    completions: mpsc::Receiver<Completion>,
}

fn index_client() -> io::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("Didakt/", env!("CARGO_PKG_VERSION")))
        .redirect(Policy::none())
        .retry(retry::never())
        .timeout(API_TIMEOUT)
        .build()
        .map_err(io::Error::other)
}

impl Client {
    pub(crate) fn start(cache: PdfCache) -> io::Result<Self> {
        let (citations, worker) = citations::Channel::new();
        let (updates, incoming) = watch::channel(None);
        let (outgoing, completions) = mpsc::channel();
        let (arrivals, requests) = watch::channel(None);
        let (results, batches) = mpsc::channel();
        let quota = Quota::default();
        let budget = quota.clone();

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let http = index_client()?;

        thread::Builder::new()
            .name("openalex".into())
            .spawn(move || {
                let shared = Rc::new(Shared::new(cache, http, budget));
                let mut browse = Worker::new(shared.clone());
                let mut inbox = Worker::new(shared.clone());

                runtime.block_on(futures_util::future::join3(
                    worker.run(shared),
                    browse.run(incoming, outgoing),
                    inbox.run_arrivals(requests, results),
                ));
                runtime.shutdown_background();
            })?;

        Ok(Self {
            citations,
            updates,
            completions,
            arrivals,
            batches,
            quota,
        })
    }

    pub(crate) fn submit_arrivals(&self, request: ArrivalRequest) -> Result<(), DiscoveryError> {
        self.arrivals
            .send(Some(request))
            .map_err(|_| "Discovery worker stopped".into())
    }

    pub(crate) fn cancel_arrivals(&self) {
        let _ = self.arrivals.send(None);
    }

    pub(crate) fn cancel_disabled(&self, sources: crate::discovery::Sources) {
        self.citations.cancel_disabled(sources);
        self.updates.send_if_modified(|pending| {
            if pending
                .as_ref()
                .and_then(|request| request.query.as_ref())
                .is_some_and(|query| !sources.allows(query.route().provider()))
            {
                *pending = None;
                return true;
            }
            false
        });
        self.arrivals.send_if_modified(|pending| {
            if pending
                .as_ref()
                .is_some_and(|request| !sources.allows(request.filter.provider()))
            {
                *pending = None;
                return true;
            }
            false
        });
    }

    pub(crate) fn try_arrivals(&self) -> Option<ArrivalCompletion> {
        self.batches.try_recv().ok()
    }

    pub(crate) fn quota(&self) -> OpenAlexQuota {
        self.quota.snapshot()
    }

    pub(crate) fn submit(&self, request: Request) -> Result<(), ()> {
        self.updates.send(Some(request)).map_err(|_| ())
    }

    pub(crate) fn cancel(&self) {
        let _ = self.updates.send(None);
    }

    pub(crate) fn try_completion(&self) -> Option<Completion> {
        self.completions.try_recv().ok()
    }
}

type Edition = Rc<Mutex<Option<(PaperId, Url)>>>;

struct Shared {
    cache: PdfCache,
    http: reqwest::Client,
    quota: Quota,
    next_request: Mutex<Instant>,
    europe: europe::Archive,
    doaj: Mutex<doaj::Access>,
    #[cfg(test)]
    repository_responses: RefCell<std::collections::VecDeque<(Url, repository::Response)>>,
    #[cfg(test)]
    page_responses: RefCell<std::collections::VecDeque<(Url, Page)>>,
    #[cfg(test)]
    pdf_responses: RefCell<std::collections::HashMap<Url, tempfile::NamedTempFile>>,
    #[cfg(test)]
    interrupted_copy: RefCell<Option<Url>>,
    editions: RefCell<LruCache<String, Edition>>,
}

#[derive(Clone, Copy)]
struct BrowseProgress<'a> {
    start: usize,
    send: &'a dyn Fn(FeedResults),
}

struct Worker {
    shared: Rc<Shared>,
    pages: LruCache<Url, Page>,
}

impl Page {
    fn next(&self, start: usize, offset: usize) -> Option<usize> {
        let limit = self.meta.count.min(SEARCH_LIMIT);
        let page_start = start - start % PAGE_SIZE;
        // A short page can still have successors when the index changes.
        // Don't resume inside an exhausted page.
        let next = if offset >= page_start + self.results.len() {
            page_start + PAGE_SIZE
        } else {
            offset
        };
        (next < limit && next > start).then_some(next)
    }
}

impl Worker {
    fn new(shared: Rc<Shared>) -> Self {
        Self {
            shared,
            pages: LruCache::new(MAX_METADATA_PAGES),
        }
    }

    async fn run(
        &mut self,
        mut incoming: watch::Receiver<Option<Request>>,
        outgoing: mpsc::Sender<Completion>,
    ) {
        while incoming.changed().await.is_ok() {
            loop {
                let Some(request) = incoming.borrow_and_update().clone() else {
                    break;
                };
                let Some(query) = request.query else {
                    break;
                };

                // Dropping the future also closes a slow response and its partial file.
                let changed = std::pin::pin!(incoming.changed());
                let send = |result| {
                    let _ = outgoing.send(Completion {
                        generation: request.generation,
                        result: Ok(result),
                    });
                };
                let pending = std::pin::pin!(self.discover(query, &send, |rank, paper| {
                    send(FeedResults::Readable {
                        rank,
                        paper: Box::new(paper),
                    });
                }));
                match select(changed, pending).await {
                    Either::Left((Ok(()), _)) => continue,
                    Either::Left((Err(_), _)) => return,
                    Either::Right((result, _)) => {
                        let completion = Completion {
                            generation: request.generation,
                            result,
                        };
                        if outgoing.send(completion).is_err() {
                            return;
                        }
                        break;
                    }
                }
            }
        }
    }

    async fn discover(
        &mut self,
        query: Query,
        progress: &dyn Fn(FeedResults),
        mut publish: impl FnMut(usize, Paper),
    ) -> Result<FeedResults, DiscoveryError> {
        let url = works::url(&query)
            .or_else(|| europe::url(&query))
            .or_else(|| repository::url(&query))
            .or_else(|| doaj::url(&query))
            .ok_or("Unsupported discovery route")?;
        if !self.pages.contains(&url) {
            if query.start == 0 {
                tokio::time::sleep(DEBOUNCE).await;
            }
            let page = self.shared.load_page(url.clone()).await?;
            self.pages.put(url.clone(), page);
        }

        let page = self.pages.get(&url).expect("loaded metadata");
        let target = query.verification_target.unwrap_or(MAX_PARALLEL_PDFS);
        let mut found = false;
        let candidates = page
            .results
            .iter()
            .take(PAGE_SIZE)
            .skip(query.start % PAGE_SIZE);
        let checked = self
            .shared
            .verify_batch(
                candidates,
                target,
                query.include_without_pdf,
                None,
                Some(BrowseProgress {
                    start: query.start,
                    send: progress,
                }),
                |index, paper| {
                    found = true;
                    publish(query.start + index, paper);
                },
            )
            .await?;

        if let crate::discovery::Route::Repository(repo, _) = query.route() {
            self.shared.cache.repositories.gate(repo).available(repo)?;
        }
        if matches!(query.route(), crate::discovery::Route::EuropePmc(_)) {
            self.shared.cache.europe.available()?;
        }
        let offset = query.start + checked;
        let next = page.next(query.start, offset);
        if !found && (offset > query.start || next.is_some()) {
            return Ok(FeedResults::Skipped { next });
        }

        Ok(FeedResults::Verified { next })
    }
}

impl Shared {
    fn new(cache: PdfCache, http: reqwest::Client, quota: Quota) -> Self {
        Self {
            cache,
            http,
            quota,
            next_request: Mutex::new(Instant::now()),
            europe: europe::Archive::default(),
            doaj: Mutex::default(),
            #[cfg(test)]
            repository_responses: Default::default(),
            #[cfg(test)]
            page_responses: RefCell::default(),
            #[cfg(test)]
            pdf_responses: RefCell::default(),
            #[cfg(test)]
            interrupted_copy: RefCell::default(),
            editions: RefCell::new(LruCache::new(MAX_EDITIONS)),
        }
    }

    async fn verify_batch<'a>(
        &self,
        candidates: impl Iterator<Item = &'a Work>,
        target: usize,
        include_without_pdf: bool,
        slots: Option<&tokio::sync::Semaphore>,
        progress: Option<BrowseProgress<'_>>,
        mut publish: impl FnMut(usize, Paper),
    ) -> Result<usize, DiscoveryError> {
        let mut remaining = target + MAX_EXTRA_ATTEMPTS;
        let mut batch: Vec<_> = candidates.enumerate().collect();
        doaj::prioritize_publishers(&mut batch, target, remaining);
        let mut candidates = batch.into_iter().peekable();
        let mut offset = 0;
        let mut found = 0;
        let retrying = RefCell::new(HashSet::new());
        let mut rows_ready = false;
        let mut active = FuturesUnordered::new();
        // A slow publication day must leave room for other days in the
        // shared inbox queue. Browse has no competing day groups.
        let parallel = if slots.is_some() {
            MAX_PARALLEL_PDFS.div_ceil(2)
        } else {
            MAX_PARALLEL_PDFS
        };

        loop {
            let mut budget_exhausted = false;
            // Leave slots for all pending successes. Never download the whole
            // metadata page merely because the provider returned it.
            while active.len() < parallel && found + active.len() < target {
                let Some(&(index, work)) = candidates.peek() else {
                    break;
                };

                // Overlap two articles without queueing a full page of listings
                // ahead of the first article's license and PDF.
                if work.article.is_some() && active.len() >= europe::MAX_TRANSFERS {
                    break;
                }

                // Paging counts whole works. Don't split an alternate copy
                // across batches or let a slow host hold up a faster one.
                let copies = work.copies();
                let attempts = if let Some(article) = &work.article {
                    usize::from(article.offers_pdf())
                } else {
                    copies.len()
                };
                if attempts > remaining {
                    budget_exhausted = true;
                    break;
                }

                candidates.next();
                // A promoted publisher may precede malformed records. Resume
                // after the last original rank, even if the viewport filled.
                offset = offset.max(index + 1);
                if attempts == 0 || work.key().is_none() {
                    if include_without_pdf && let Some(paper) = work.metadata() {
                        publish(index, paper);
                        found += 1;
                    }
                    continue;
                }

                remaining -= attempts;
                let retrying = &retrying;
                active.push(async move {
                    // Concurrent day samples share the same inbox transfer limit.
                    let _permit = match slots {
                        Some(slots) => Some(slots.acquire().await.expect("open PDF queue")),
                        None => None,
                    };
                    let notify = || {
                        if let Some(progress) = progress
                            && let Some(paper) = work.failed_check(include_without_pdf)
                        {
                            retrying.borrow_mut().insert(index);
                            (progress.send)(FeedResults::CheckingPdf {
                                rank: progress.start + index,
                                paper: Box::new(paper),
                            });
                        }
                    };
                    let retry = progress.map(|_| &notify as &dyn Fn());
                    let result = self.verify(work, copies, include_without_pdf, retry).await;
                    (index, result)
                });
            }

            // A retry announces its row while the transfer future is still pending.
            // Keep the list busy if any other candidate can still add a row.
            let batch_full =
                found + active.len() == target || candidates.peek().is_none() || budget_exhausted;
            let next = std::future::poll_fn(|cx| {
                let result = active.poll_next_unpin(cx);
                if result.is_pending()
                    && batch_full
                    && !rows_ready
                    && retrying.borrow().len() == active.len()
                    && let Some(progress) = progress
                {
                    (progress.send)(FeedResults::RowsReady);
                    rows_ready = true;
                }
                result
            })
            .await;
            let Some((index, outcome)) = next else {
                break;
            };

            retrying.borrow_mut().remove(&index);

            // A working first copy releases its alternate's reservation now,
            // even if another publisher is still responding.
            let (result, unused) = outcome?;
            remaining += unused;
            if let Some(paper) = result {
                found += 1;
                publish(index, paper);
            }
        }

        Ok(offset)
    }

    async fn load_page(&self, url: Url) -> Result<Page, DiscoveryError> {
        if url.host_str() == Some("doaj.org") {
            return self.doaj_page(url).await;
        }
        if url.scheme() == "didakt" {
            return self.repository_page(&url).await;
        }
        if url.host_str() == Some("www.ebi.ac.uk") {
            return self.europe_page(url).await;
        }

        let cost = if url.query_pairs().any(|(key, _)| key == "search") {
            SEARCH_COST
        } else {
            FILTER_COST
        };

        // Serialize only through the headers so the next reservation sees
        // the network's balance. Body reads and PDF checks run independently.
        let mut next = self.next_request.lock().await;
        tokio::time::sleep_until(*next).await;
        self.quota.reserve(cost)?;
        *next = Instant::now() + REQUEST_INTERVAL;

        #[cfg(test)]
        if url.host_str() == Some("api.openalex.org") {
            let (expected, page) = self
                .page_responses
                .borrow_mut()
                .pop_front()
                .expect("unexpected OpenAlex request");
            assert_eq!(url, expected);
            return Ok(page);
        }

        let mut response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|error| DiscoveryError::transport(&error, UNAVAILABLE.into()))?;
        self.quota
            .observe(response.status(), response.headers(), cost);
        drop(next);

        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            return Err(RATE_LIMIT.into());
        }

        if !response.status().is_success() {
            let status = response.status();
            let message = format!("Search failed (HTTP {}).", status.as_u16());
            return Err(DiscoveryError::http(status, message));
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| DiscoveryError::transport(&error, UNAVAILABLE.into()))?
        {
            if chunk.len() > MAX_RESPONSE_BYTES - bytes.len() {
                return Err("Search response exceeds the size limit.".into());
            }
            bytes.extend_from_slice(&chunk);
        }

        serde_json::from_slice(&bytes).map_err(|_| "Could not read search results.".into())
    }

    fn edition(&self, key: &str) -> Edition {
        self.editions
            .borrow_mut()
            .get_or_insert_ref(key, Edition::default)
            .clone()
    }

    async fn stage_copy(&self, url: &Url, doaj: bool) -> io::Result<tempfile::NamedTempFile> {
        #[cfg(test)]
        if self
            .interrupted_copy
            .borrow_mut()
            .take_if(|source| source == url)
            .is_some()
        {
            return Err(io::ErrorKind::ConnectionReset.into());
        }

        #[cfg(test)]
        if let Some(file) = self.pdf_responses.borrow_mut().remove(url) {
            return Ok(file);
        }

        if doaj {
            return self.cache.stage_publisher(url.as_str()).await;
        }

        self.cache.stage_external(url.as_str()).await
    }

    async fn verify(
        &self,
        work: &Work,
        copies: Vec<Url>,
        include_without_pdf: bool,
        retry: Option<&dyn Fn()>,
    ) -> Result<(Option<Paper>, usize), DiscoveryError> {
        let key = work.key().expect("checked work identifier");

        // Browse and arrivals can race for the same work. Wait only for that
        // work, then recheck its edition. Dropping either future releases its lock.
        let edition = self.edition(key);
        let mut verified = edition.lock().await;
        if work.article.is_some() {
            let paper = self
                .verify_article(work, key, &mut verified, include_without_pdf, retry)
                .await?;
            return Ok((paper, 0));
        }

        if let Some(deposit) = &work.deposit
            && !self.prepare_byline(deposit).await?
        {
            return Ok((work.failed_check(include_without_pdf), 0));
        }

        if let Some((id, url)) = verified.as_ref()
            && copies.contains(url)
            && matches!(self.cache.verified_preview(id), Ok(Some(_)))
        {
            return Ok((Some(work.paper(id.clone(), url.clone())), copies.len()));
        }

        if let Some(deposit) = &work.deposit {
            if let Some(url) = &deposit.file
                && let Some(id) = self.verify_deposit(deposit, url, retry).await?
            {
                *verified = Some((id.clone(), url.clone()));
                return Ok((Some(work.paper(id, url.clone())), 0));
            }
            return Ok((work.failed_check(include_without_pdf), 0));
        }

        let mut copies = copies.into_iter();
        let mut interrupted = None;
        while let Some(url) = copies.next() {
            let transfer = self.stage_copy(&url, work.doaj.is_some()).await;
            if let Err(error) = &transfer
                && crate::pdf::temporary_failure(error)
            {
                interrupted = Some((url, transfer));
                continue;
            }
            if let Ok(file) = transfer
                && let Ok(id) = self.cache.accept_external(key, file).await
            {
                *verified = Some((id.clone(), url.clone()));
                let paper = work.paper(id, url);
                return Ok((Some(paper), copies.len()));
            }
        }

        // Exhaust alternate copies before spending a single retry window on this work.
        if let Some((url, first)) = interrupted {
            let transfer = crate::pdf::retry_after_failure(first, retry, async || {
                self.stage_copy(&url, work.doaj.is_some()).await
            })
            .await;
            if let Ok(file) = transfer
                && let Ok(id) = self.cache.accept_external(key, file).await
            {
                *verified = Some((id.clone(), url.clone()));
                return Ok((Some(work.paper(id, url)), 0));
            }
        }
        Ok((work.failed_check(include_without_pdf), 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::Route;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn a_short_page_advances_to_the_next_numbered_page() {
        let page: Page = serde_json::from_value(json!({
            "meta": {"count": PAGE_SIZE + 1},
            "results": [{"id": "https://openalex.org/W1"}]
        }))
        .unwrap();
        assert_eq!(page.next(0, 1), Some(PAGE_SIZE));
        assert_eq!(page.next(PAGE_SIZE, PAGE_SIZE + 1), None);
    }

    #[test]
    fn cancelling_a_transfer_releases_the_waiting_verifier() {
        let blocked = tempfile::NamedTempFile::new().unwrap();
        let cache = PdfCache::new(blocked.path().to_owned());
        let shared = Shared::new(cache, reqwest::Client::new(), Quota::default());
        let work: Work = serde_json::from_value(json!({
            "id": "https://openalex.org/W1",
            "language": "en",
            "has_content": {"pdf": true},
            "locations": [{"is_oa": true, "pdf_url": "https://example.org/copy"}]
        }))
        .unwrap();

        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let edition = shared.edition("W1");
            let pending = edition.lock().await;
            let waiting = std::pin::pin!(shared.verify(&work, work.copies(), false, None));
            let ready = std::pin::pin!(std::future::ready(()));
            let Either::Right(((), waiting)) = select(waiting, ready).await else {
                panic!("A second verifier bypassed the active transfer");
            };

            drop(pending);
            // The file in place of a cache directory stops the new attempt before DNS.
            let (paper, unused) = waiting.await.unwrap();
            assert!(paper.is_none());
            assert_eq!(unused, 0);
        });
    }

    #[test]
    fn a_loopback_429_blocks_other_queries_without_retry_or_provider_fallback() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = Url::parse(&format!("http://{}/works", listener.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(API_TIMEOUT)).unwrap();
            for line in BufReader::new(&stream).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }

            stream
                .write_all(
                    concat!(
                        "HTTP/1.1 429 Too Many Requests\r\n",
                        "Retry-After: 120\r\n",
                        "X-RateLimit-Remaining: 32\r\n",
                        "Content-Length: 0\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .unwrap();
        });

        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(API_TIMEOUT)
            .build()
            .unwrap();
        let shared = Shared::new(cache, http, Quota::default());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let first = runtime.block_on(shared.load_page(url.clone()));
        server.join().unwrap();
        assert!(matches!(first, Err(DiscoveryError::Failed(message)) if message == RATE_LIMIT));

        let snapshot = shared.quota.snapshot();
        assert_eq!(snapshot.remaining, 32);
        assert_eq!(snapshot.cost, None);
        assert!(!snapshot.estimated);
        assert!(snapshot.retry_in.unwrap() > Duration::from_secs(60));

        let mut search = url;
        search.set_query(Some("search=example"));
        let blocked = runtime.block_on(shared.load_page(search));
        assert!(matches!(blocked, Err(DiscoveryError::Failed(message)) if message == RATE_LIMIT));
        assert_eq!(shared.quota.snapshot().remaining, 32);
    }

    impl Client {
        pub(crate) fn capture_arrivals(&self) -> watch::Receiver<Option<ArrivalRequest>> {
            self.arrivals.subscribe()
        }

        pub(crate) fn capture_requests() -> (Self, watch::Receiver<Option<Request>>) {
            let (updates, incoming) = watch::channel(None);

            let client = Self {
                citations: citations::Channel::new().0,
                updates,
                completions: mpsc::channel().1,
                arrivals: watch::channel(None).0,
                batches: mpsc::channel().1,
                quota: Quota::default(),
            };

            (client, incoming)
        }
    }

    #[test]
    fn broad_search_returns_metadata_without_a_pdf_request() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()));
        let mut worker = Worker::new(shared);
        let mut query = Query::new(Route::OpenAlex(None), "botany").unwrap();
        assert!(works::url(&query).unwrap().as_str().contains("has_pdf_url"));

        query.include_without_pdf = true;
        let url = works::url(&query).unwrap();
        assert!(!url.as_str().contains("has_pdf_url"));
        let page = serde_json::from_value(json!({
            "meta": {"count": 2},
            "results": [
                {"id": "invalid", "language": "en", "title": "Bad ID"},
                {"id": "https://openalex.org/W42", "language": "en", "title": "Botany"}
            ]
        }))
        .unwrap();
        worker.pages.put(url, page);

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let (updates, incoming) = watch::channel(None);
        let (outgoing, completions) = mpsc::channel();
        updates
            .send(Some(Request {
                generation: 7,
                query: Some(query),
            }))
            .unwrap();

        runtime.block_on(async {
            // The cached page should publish its row and final offset before waiting for more input.
            let mut running = std::pin::pin!(worker.run(incoming, outgoing));
            assert!(futures_util::poll!(&mut running).is_pending());
            drop(updates);
            running.await;
        });

        let row = completions.try_recv().unwrap();
        assert_eq!(row.generation, 7);
        let FeedResults::Readable { rank, paper } = row.result.unwrap() else {
            panic!("expected a metadata row");
        };
        assert_eq!(rank, 1);
        assert_eq!(paper.id, crate::paper::PaperId::record("W42").unwrap());
        assert!(paper.pdf_url.is_empty());

        let end = completions.try_recv().unwrap();
        assert_eq!(end.generation, 7);
        assert!(matches!(
            end.result,
            Ok(FeedResults::Verified { next: None })
        ));
        assert!(completions.try_recv().is_err());
    }

    #[test]
    fn revisits_reuse_metadata_and_verified_editions_during_cooldown() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let bytes = include_bytes!("../tests/fixtures/pixel-smoke.pdf");
        let digest = blake3::hash(bytes).to_hex();
        let id = crate::paper::PaperId::openalex("W123", &digest).unwrap();
        std::fs::write(cache.cached_path(&id).unwrap(), bytes).unwrap();

        let page: Page = serde_json::from_value(json!({
            "meta": {"count": 1},
            "results": [{
                "id": "https://openalex.org/W123",
                "language": "en",
                "has_content": {"pdf": true},
                "locations": [{"is_oa": true, "pdf_url": "https://example.org/first"}]
            }]
        }))
        .unwrap();
        let mut query = Query::new(Route::OpenAlex(None), "botany").unwrap();
        let quota = Quota::default();
        quota.observe(StatusCode::TOO_MANY_REQUESTS, &Default::default(), 0);
        let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), quota));
        let url = page.results[0].copies().remove(0);
        *shared.edition("W123").blocking_lock() = Some((id.clone(), url));

        let mut worker = Worker::new(shared);
        worker.pages.put(works::url(&query).unwrap(), page);
        query.verification_target = Some(2);

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let mut published = Vec::new();
        let result = runtime
            .block_on(worker.discover(query.clone(), &|_| {}, |rank, paper| {
                published.push((rank, paper.id))
            }))
            .unwrap();
        assert_eq!(published, vec![(0, id)]);
        assert!(matches!(result, FeedResults::Verified { next: None }));

        let error = runtime
            .block_on(worker.discover(query.page(PAGE_SIZE), &|_| {}, |_, _| {
                panic!("unexpected paper")
            }))
            .unwrap_err();
        assert_eq!(error, DiscoveryError::Failed(RATE_LIMIT.into()));
    }

    #[test]
    fn browse_finishes_listing_after_the_last_new_row_before_a_retry_returns() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()));
        let works = ["W41", "W42"].map(|key| {
            json!({
                "id": format!("https://openalex.org/{key}"),
                "title": key,
                "language": "en",
                "has_content": {"pdf": true},
                "locations": [{"is_oa": true, "pdf_url": format!("https://example.org/{key}.pdf")}]
            })
        });
        let page: Page = serde_json::from_value(json!({
            "meta": {"count": 2},
            "results": works,
        }))
        .unwrap();
        let first = page.results[0].copies().remove(0);
        shared.interrupted_copy.replace(Some(first));
        for work in &page.results {
            let url = work.copies().remove(0);
            let mut file = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
            file.write_all(include_bytes!("../tests/fixtures/pixel-smoke.pdf"))
                .unwrap();
            shared.pdf_responses.borrow_mut().insert(url, file);
        }

        let mut query = Query::new(Route::OpenAlex(None), "birds").unwrap();
        query.include_without_pdf = true;
        let mut worker = Worker::new(shared.clone());
        worker.pages.put(works::url(&query).unwrap(), page);
        let events = RefCell::new(Vec::new());
        let progress = |event| {
            let label = match event {
                FeedResults::CheckingPdf { rank: 0, .. } => "checking",
                FeedResults::RowsReady => "listed",
                _ => panic!("unexpected progress event"),
            };
            events.borrow_mut().push(label);
        };

        // Delay the second row independently of the first paper's retry.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let edition = shared.edition("W42");
            let hold = edition.lock().await;
            let mut pending = std::pin::pin!(worker.discover(query, &progress, |rank, paper| {
                assert!(paper.id.has_pdf());
                events
                    .borrow_mut()
                    .push(if rank == 0 { "recovered" } else { "second" });
            }));
            assert!(futures_util::poll!(&mut pending).is_pending());
            assert_eq!(*events.borrow(), ["checking"]);
            drop(hold);
            pending.await.unwrap();
        });

        assert_eq!(
            *events.borrow(),
            ["checking", "second", "listed", "recovered"]
        );
    }

    #[test]
    fn second_page_keeps_raw_ranks_when_a_copy_is_missing_and_the_first_finishes_last() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()));
        let bytes = include_bytes!("../tests/fixtures/pixel-smoke.pdf");
        let digest = blake3::hash(bytes).to_hex();

        let cached_work = |key: &str| {
            let id = crate::paper::PaperId::openalex(key, &digest).unwrap();
            std::fs::write(shared.cache.cached_path(&id).unwrap(), bytes).unwrap();
            let url = Url::parse(&format!("https://example.org/{key}.pdf")).unwrap();
            *shared.edition(key).blocking_lock() = Some((id, url.clone()));

            json!({
                "id": format!("https://openalex.org/{key}"),
                "language": "en",
                "has_content": {"pdf": true},
                "locations": [{"is_oa": true, "pdf_url": url.as_str()}]
            })
        };

        let page: Page = serde_json::from_value(json!({
            "meta": {"count": PAGE_SIZE + 3},
            "results": [
                cached_work("W26"),
                {"id": "https://openalex.org/W27"},
                cached_work("W28")
            ]
        }))
        .unwrap();
        let query = Query::new(Route::OpenAlex(None), "botany")
            .unwrap()
            .page(PAGE_SIZE);
        let mut worker = Worker::new(shared.clone());
        worker.pages.put(works::url(&query).unwrap(), page);

        // Simulate another verifier holding the first edition until W28 is published.
        let edition = shared.edition("W26");
        let mut hold = Some(edition.blocking_lock());
        let mut published = Vec::new();
        let discovery = worker.discover(query, &|_| {}, |rank, paper| {
            published.push((rank, paper.id.work_id().to_owned()));
            hold.take();
        });

        // All copies are local. A stalled first edition must fail the test without hanging it.
        let result = futures_util::FutureExt::now_or_never(discovery)
            .expect("the later copy must publish without waiting for the first")
            .unwrap();

        assert_eq!(
            published,
            [
                (PAGE_SIZE + 2, "W28".to_owned()),
                (PAGE_SIZE, "W26".to_owned())
            ]
        );
        assert!(matches!(result, FeedResults::Verified { next: None }));
    }

    #[test]
    fn the_attempt_limit_keeps_both_copies_of_the_next_work_together() {
        let first = json!({"is_oa": true, "pdf_url": "https://example.org/first"});
        let second = json!({"is_oa": true, "pdf_url": "https://example.org/second"});
        let work = json!({
            "id": "https://openalex.org/W123",
            "language": "en",
            "has_content": {"pdf": true},
            "locations": [first]
        });

        const MAX_ATTEMPTS: usize = MAX_PARALLEL_PDFS + MAX_EXTRA_ATTEMPTS;
        let mut results = vec![work; MAX_ATTEMPTS + 1];
        results.last_mut().unwrap()["locations"] = json!([first, second]);
        let page = serde_json::from_value(json!({
            "meta": {"count": results.len()},
            "results": results
        }))
        .unwrap();

        // Start one work into a cached page. Using a file for the cache
        // directory makes every location fail before any network access.
        let query = Query::new(Route::OpenAlex(None), "botany").unwrap().page(1);
        let blocked = tempfile::NamedTempFile::new().unwrap();
        let cache = PdfCache::new(blocked.path().to_owned());
        let shared = Shared::new(cache, reqwest::Client::new(), Quota::default());
        let mut worker = Worker::new(Rc::new(shared));

        worker.pages.put(works::url(&query).unwrap(), page);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let result = runtime
            .block_on(worker.discover(query, &|_| {}, |_, _| panic!("unreachable copy")))
            .unwrap();
        assert!(matches!(
            result,
            FeedResults::Skipped {
                next: Some(MAX_ATTEMPTS)
            }
        ));
    }
}
