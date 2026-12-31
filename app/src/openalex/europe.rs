use std::{
    cell::RefCell,
    num::{NonZeroU32, NonZeroUsize},
    sync::{
        Mutex as PauseLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use lru::LruCache;
use reqwest::Url;
use serde::Deserialize;
use time::Date;
use tokio::{
    sync::{Mutex, Semaphore, SemaphorePermit},
    time::Instant,
};

use super::{DiscoveryError, Page, Shared, Work, works};
use crate::{
    catalog::Catalog,
    paper::{Paper, PaperId, Publication},
    provider::{Feed, Route},
    search::Query,
};

pub(super) const SEARCH: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";
const ARCHIVE: &str = "https://pmc-oa-opendata.s3.amazonaws.com/";
// Local pacing limits. Search and article storage are separate services.
const SEARCH_INTERVAL: Duration = Duration::from_secs(3);
const ARCHIVE_INTERVAL: Duration = Duration::from_millis(100);
pub(super) const MAX_TRANSFERS: usize = 2;
const PAUSE: Duration = Duration::from_secs(900);
const MAX_CURSORS: NonZeroUsize = NonZeroUsize::new(512).unwrap();
// Rebuild in bounded steps after restart. Retain each step for the next Load more.
const MAX_RESUME_PAGES: usize = 5;
const PAUSED: &str = "Europe PMC access paused. Try again later.";
const INVALID: &str = "Could not read Europe PMC results.";

pub(super) fn url(query: &Query) -> Option<Url> {
    let Route::EuropePmc(key) = query.route() else {
        return None;
    };
    let from = query
        .window
        .days()
        .map(|days| query.today - time::Duration::days(days - 1));
    let mut url = search(
        key,
        from,
        query.today,
        query.feed,
        &query.terms,
        query.include_without_pdf,
    )?;
    position(&mut url, query.start, works::PAGE_SIZE);
    Some(url)
}

pub(super) fn arrival_url(
    key: &'static str,
    from: Date,
    through: Date,
    start: usize,
    include_without_pdf: bool,
) -> Url {
    let mut url = search(
        Some(key),
        Some(from),
        through,
        Feed::Recent,
        &[],
        include_without_pdf,
    )
    .expect("registered Europe PMC subscription");
    position(&mut url, start, super::inbox::PAGE_SIZE);
    url
}

// Scope and offset identify the cached page only. The wire request uses the
// opaque cursor returned by the previous page and never follows a supplied URL.
fn position(url: &mut Url, start: usize, size: usize) {
    url.query_pairs_mut()
        .append_pair("pageSize", &size.to_string())
        .append_pair("offset", &(start - start % size).to_string());
}

fn search(
    key: Option<&'static str>,
    from: Option<Date>,
    through: Date,
    feed: Feed,
    terms: &[String],
    include_without_pdf: bool,
) -> Option<Url> {
    let mut url = Url::parse(SEARCH).ok()?;
    let mut clauses = Vec::new();
    if let Some(key) = key {
        let subject = Catalog::bundled().by_route(Route::EuropePmc(Some(key)))?;
        let phrases = subject
            .europe_terms
            .iter()
            .map(|term| format!("TITLE_ABS:\"{term}\""))
            .collect::<Vec<_>>();
        clauses.push(format!("({})", phrases.join(" OR ")));
        url.query_pairs_mut().append_pair("scope", key);
    }

    clauses.extend(terms.iter().map(|term| format!("TITLE_ABS:\"{term}\"")));
    if !include_without_pdf {
        clauses.push("OPEN_ACCESS:Y".to_owned());
        clauses.push("HAS_PDF:Y".to_owned());
    }
    let lower = from
        .map(|date| date.to_string())
        .unwrap_or_else(|| "*".to_owned());
    clauses.push(format!("FIRST_PDATE:[{lower} TO {through}]"));

    url.query_pairs_mut()
        .append_pair("query", &clauses.join(" AND "))
        .append_pair("format", "json")
        .append_pair("resultType", "core");
    let sort = match feed {
        Feed::Recent => Some("FIRST_PDATE_D desc"),
        Feed::MostCited => Some("CITED desc"),
        Feed::BestMatch => None,
        _ => return None,
    };
    if let Some(sort) = sort {
        url.query_pairs_mut().append_pair("sort", sort);
    }
    Some(url)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Results {
    hit_count: usize,
    next_cursor_mark: Option<String>,
    result_list: Rows,
}

#[derive(Deserialize)]
struct Rows {
    result: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Article {
    #[serde(default)]
    pmcid: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    id: String,
    title: String,
    first_publication_date: String,
    author_string: Option<String>,
    cited_by_count: Option<usize>,
    abstract_text: Option<String>,
    #[serde(default)]
    is_open_access: String,
    #[serde(default, rename = "hasPDF")]
    has_pdf: String,
    #[serde(skip)]
    scope: Option<String>,
}

impl Article {
    fn parse(value: serde_json::Value, scope: Option<&str>) -> Work {
        let Ok(mut article) = serde_json::from_value::<Self>(value) else {
            return Work::default();
        };
        if article.pmcid.is_empty() && article.source == "MED" {
            article.pmcid = format!("MED{}", article.id);
        } else if !valid_pmcid(&article.pmcid) {
            return Work::default();
        }
        if article.title.trim().is_empty() || PaperId::record(&article.pmcid).is_none() {
            return Work::default();
        }
        article.scope = scope.map(str::to_owned);
        Work::from_article(article)
    }

    pub(super) fn external_only(&self) -> bool {
        self.is_open_access == "N" || self.has_pdf == "N"
    }

    pub(super) fn offers_pdf(&self) -> bool {
        self.is_open_access == "Y" && self.has_pdf == "Y" && valid_pmcid(&self.pmcid)
    }

    pub(super) fn key(&self) -> &str {
        &self.pmcid
    }

    pub(super) fn date(&self) -> &str {
        &self.first_publication_date
    }

    fn publication(&self) -> Option<Box<Publication>> {
        let mut publication = Publication {
            cited_by_count: self.cited_by_count,
            ..Publication::default()
        };

        if self.source == "MED" && valid_pmcid(&self.pmcid) {
            let key = format!("MED{}", self.id);
            if PaperId::record(&key).is_some() {
                publication.medline_id = Some(key);
            }
        }

        publication.into_details()
    }

    pub(super) fn paper(&self, id: PaperId, url: String, date: Option<Date>) -> Paper {
        Paper {
            id,
            title: works::clean(&self.title),
            authors: self
                .author_string
                .iter()
                .flat_map(|authors| authors.split(", "))
                .map(works::clean)
                .collect(),
            summary: works::clean(self.abstract_text.as_deref().unwrap_or_default()),
            categories: self.scope.iter().cloned().collect(),
            pdf_url: url,
            pdf_check_failed: false,
            published_at: date.map(|date| date.midnight().assume_utc()),
            publication: self.publication(),
        }
    }
}

fn valid_pmcid(key: &str) -> bool {
    key.strip_prefix("PMC")
        .and_then(|id| id.parse::<std::num::NonZeroU64>().ok())
        .is_some_and(|number| format!("PMC{number}") == key)
}

pub(super) struct Archive {
    #[cfg(test)]
    pub(super) responses: RefCell<std::collections::VecDeque<(Url, Vec<u8>)>>,
    cursors: RefCell<LruCache<(Url, usize), String>>,
}

impl Default for Archive {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            responses: Default::default(),
            cursors: RefCell::new(LruCache::new(MAX_CURSORS)),
        }
    }
}

// Shared across the discovery runtime and the reader and thumbnail threads.
#[derive(Debug)]
pub(crate) struct EuropeAccess {
    enabled: AtomicBool,
    next_search: Mutex<Instant>,
    next_archive: Mutex<Instant>,
    transfers: Semaphore,
    paused: PauseLock<Option<Instant>>,
}

impl Default for EuropeAccess {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            next_search: Mutex::new(Instant::now()),
            next_archive: Mutex::new(Instant::now()),
            transfers: Semaphore::new(MAX_TRANSFERS),
            paused: PauseLock::default(),
        }
    }
}

impl EuropeAccess {
    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    pub(super) fn available(&self) -> Result<(), DiscoveryError> {
        if !self.enabled.load(Ordering::Acquire) {
            return Err("Europe PMC is disabled.".into());
        }

        if self
            .paused
            .lock()
            .unwrap()
            .is_some_and(|until| until > Instant::now())
        {
            return Err(PAUSED.into());
        }
        Ok(())
    }

    fn pause(&self, retry: Option<Duration>) -> DiscoveryError {
        let now = Instant::now();
        let delay = retry.unwrap_or(PAUSE).max(PAUSE);
        let until = now.checked_add(delay).unwrap_or(now + PAUSE);
        let mut paused = self.paused.lock().unwrap();
        *paused = Some(paused.map_or(until, |existing| existing.max(until)));

        PAUSED.into()
    }

    async fn reserve(&self, url: &str) -> Result<SemaphorePermit<'_>, DiscoveryError> {
        let (schedule, interval) = if url.starts_with(ARCHIVE) {
            (&self.next_archive, ARCHIVE_INTERVAL)
        } else {
            (&self.next_search, SEARCH_INTERVAL)
        };

        // Wait for the host before claiming a shared transfer slot. A queued
        // search must not delay downloads for the current results.
        self.available()?;
        let mut next = schedule.lock().await;
        tokio::time::sleep_until(*next).await;
        let permit = self
            .transfers
            .acquire()
            .await
            .expect("open Europe PMC queue");
        self.available()?;
        *next = Instant::now() + interval;

        Ok(permit)
    }
}

impl crate::pdf::PdfCache {
    pub(crate) async fn stage_edition(
        &self,
        id: &PaperId,
        url: &str,
    ) -> std::io::Result<tempfile::NamedTempFile> {
        if let PaperId::Repository {
            repository_id,
            version,
            ..
        } = id
        {
            return self.restore_repository(repository_id, *version, url).await;
        }

        if matches!(id, PaperId::EuropePmc { .. }) {
            if id.archive_url().as_deref() != Some(url) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Wrong PMC article edition",
                ));
            }

            return self.stage_article(url).await.map_err(|error| {
                // The archive gate rejects either a disabled source or a temporary pause.
                let kind = if self.europe.enabled.load(Ordering::Acquire) {
                    std::io::ErrorKind::WouldBlock
                } else {
                    std::io::ErrorKind::PermissionDenied
                };
                std::io::Error::new(kind, error.into_message())
            })?;
        }

        if matches!(id, PaperId::Doaj { .. }) {
            return self.stage_publisher(url).await;
        }
        self.stage_external(url).await
    }

    async fn stage_article(
        &self,
        url: &str,
    ) -> Result<std::io::Result<tempfile::NamedTempFile>, DiscoveryError> {
        let reservation = self.europe.reserve(url).await?;
        let transfer = self.stage_reserved_article(url).await;
        if let Err(error) = &transfer
            && let Some(restriction) = error
                .get_ref()
                .and_then(|cause| cause.downcast_ref::<crate::pdf::ArchiveRestriction>())
        {
            return Err(self.europe.pause(restriction.0));
        }
        drop(reservation);

        Ok(transfer)
    }
}

impl Shared {
    pub(super) async fn europe_bytes(&self, url: Url) -> Result<Vec<u8>, DiscoveryError> {
        #[cfg(test)]
        {
            let (expected, response) = self
                .europe
                .responses
                .borrow_mut()
                .pop_front()
                .expect("unexpected Europe PMC request");
            assert_eq!(url, expected);
            Ok(response)
        }
        #[cfg(not(test))]
        self.fetch_europe_bytes(url).await
    }

    #[cfg(not(test))]
    async fn fetch_europe_bytes(&self, url: Url) -> Result<Vec<u8>, DiscoveryError> {
        let _reservation = self.cache.europe.reserve(url.as_str()).await?;
        let mut response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|error| DiscoveryError::transport(&error, super::UNAVAILABLE.into()))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND && response.url().path().ends_with(".json") {
            // A missing rights record rules out only this article.
            return Ok(Vec::new());
        }
        if matches!(status.as_u16(), 401 | 403 | 429 | 503) || status.is_redirection() {
            return Err(self
                .cache
                .europe
                .pause(super::retry_after(response.headers())));
        }
        if !status.is_success() {
            return Err(DiscoveryError::http(
                status,
                format!("Europe PMC returned HTTP {status}."),
            ));
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| INVALID)? {
            if chunk.len() > super::MAX_RESPONSE_BYTES - bytes.len() {
                return Err(INVALID.into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    pub(super) async fn europe_page(&self, url: Url) -> Result<Page, DiscoveryError> {
        let mut base = Url::parse(SEARCH).unwrap();
        let mut scope = None;
        let mut size = 0;
        let mut offset = 0;
        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "scope" => {
                    scope = Some(value.into_owned());
                    continue;
                }
                "offset" => {
                    offset = value.parse::<usize>().map_err(|_| INVALID)?;
                    continue;
                }
                "pageSize" => size = value.parse::<usize>().map_err(|_| INVALID)?,
                _ => {}
            }
            base.query_pairs_mut().append_pair(&key, &value);
        }
        if size == 0 || offset >= super::SEARCH_LIMIT {
            return Err(INVALID.into());
        }

        let mut start = offset;
        let mut cursor = loop {
            if start == 0 {
                break "*".to_owned();
            }
            if let Some(token) = self.europe.cursors.borrow_mut().get(&(base.clone(), start)) {
                break token.clone();
            }
            start = start.saturating_sub(size);
        };

        let resume_from = start;
        loop {
            if start - resume_from >= size * MAX_RESUME_PAGES && start < offset {
                return Err(
                    "Europe PMC restored part of this search. Load more to continue.".into(),
                );
            }

            let mut wire = base.clone();
            wire.query_pairs_mut().append_pair("cursorMark", &cursor);
            let bytes = self.europe_bytes(wire).await?;
            let response: Results = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            let next = start + size;
            let token = response
                .next_cursor_mark
                .filter(|token| !token.is_empty() && token != &cursor);
            if let Some(token) = &token {
                self.europe
                    .cursors
                    .borrow_mut()
                    .put((base.clone(), next), token.clone());
            }
            if start == offset {
                let results = response
                    .result_list
                    .result
                    .into_iter()
                    .take(size)
                    .map(|value| Article::parse(value, scope.as_deref()))
                    .collect::<Vec<_>>();
                let count = if token.is_none() {
                    response.hit_count.min(start + results.len())
                } else {
                    response.hit_count
                };
                return Ok(Page {
                    results,
                    meta: works::Meta { count },
                });
            }
            let Some(next_cursor) = token else {
                // The refreshed index can end before a previously saved offset.
                return Ok(Page {
                    results: Vec::new(),
                    meta: works::Meta {
                        count: start + response.result_list.result.len(),
                    },
                });
            };
            start = next;
            cursor = next_cursor;
        }
    }
}

#[derive(Debug, PartialEq)]
struct Object {
    version: NonZeroU32,
    etag: Option<String>,
}

fn latest_pdf(list: &[u8], pmcid: &str) -> Result<Option<Object>, DiscoveryError> {
    let text = std::str::from_utf8(list).map_err(|_| INVALID)?;
    let xml = roxmltree::Document::parse(text).map_err(|_| INVALID)?;
    let root = xml.root_element();
    let truncated = root
        .children()
        .find(|node| node.tag_name().name() == "IsTruncated");
    if truncated.and_then(|node| node.text()) != Some("false") {
        return Err(INVALID.into());
    }

    let objects = root.children().filter(|node| node.has_tag_name("Contents"));
    Ok(objects
        .filter_map(|object| {
            let field = |name: &str| {
                object
                    .children()
                    .find(|node| node.tag_name().name() == name)?
                    .text()
            };
            let (directory, file) = field("Key")?.split_once('/')?;
            let version = directory
                .strip_prefix(pmcid)?
                .strip_prefix('.')?
                .parse::<NonZeroU32>()
                .ok()?;
            if directory != format!("{pmcid}.{version}") || file != format!("{directory}.pdf") {
                return None;
            }

            Some(Object {
                version,
                etag: field("ETag")
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_owned),
            })
        })
        .max_by_key(|object| object.version))
}

fn licensed(bytes: &[u8], pmcid: &str, version: NonZeroU32) -> Result<bool, DiscoveryError> {
    let record: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let number = version.to_string();
    if record["pmcid"] != pmcid
        || (record["version"] != version.get() && record["version"] != number)
    {
        return Err(INVALID.into());
    }

    let Some(code) = record["license_code"].as_str() else {
        return Ok(false);
    };
    let license = code.to_ascii_lowercase().replace(' ', "-");
    let open = &record["is_pmc_openaccess"];
    let retracted = &record["is_retracted"];
    Ok((open == "yes" || open == true)
        && (retracted == "no" || retracted == false)
        && matches!(
            license.as_str(),
            "cc0" | "cc-by" | "cc-by-sa" | "cc-by-nd" | "cc-by-nc" | "cc-by-nc-sa" | "cc-by-nc-nd"
        ))
}

impl Shared {
    async fn resolve_article(&self, pmcid: &str) -> Result<Option<(Object, Url)>, DiscoveryError> {
        let mut listing = Url::parse(ARCHIVE).expect("archive URL");
        listing
            .query_pairs_mut()
            .append_pair("list-type", "2")
            .append_pair("prefix", &format!("{pmcid}."));
        let objects = self.europe_bytes(listing).await?;
        let Ok(Some(object)) = latest_pdf(&objects, pmcid) else {
            return Ok(None);
        };

        let edition = format!("{pmcid}.{}", object.version);
        let prefix = format!("{ARCHIVE}{edition}/{edition}");
        let metadata = Url::parse(&format!("{prefix}.json")).map_err(|_| INVALID)?;
        let rights = self.europe_bytes(metadata).await?;
        if !licensed(&rights, pmcid, object.version).unwrap_or(false) {
            return Ok(None);
        }

        let pdf = Url::parse(&format!("{prefix}.pdf")).map_err(|_| INVALID)?;
        Ok(Some((object, pdf)))
    }

    pub(super) async fn verify_article(
        &self,
        work: &Work,
        key: &str,
        verified: &mut Option<(PaperId, Url)>,
        include_without_pdf: bool,
        retry: Option<&dyn Fn()>,
    ) -> Result<Option<Paper>, DiscoveryError> {
        let Some((object, url)) = self.resolve_article(key).await? else {
            return Ok(if include_without_pdf {
                work.metadata()
            } else {
                None
            });
        };

        // PMC may update the PDF without changing its version. The fragment
        // belongs only to the cache key and is never sent or saved in a paper.
        let mut cache_key = url.clone();
        cache_key.set_fragment(object.etag.as_deref());
        if let Some((id, cached)) = verified
            && object.etag.is_some()
            && cached == &cache_key
            && matches!(self.cache.verified_preview(id), Ok(Some(_)))
        {
            return Ok(Some(work.paper(id.clone(), url)));
        }

        // Keep archive pauses separate from transient transfer errors.
        let transfer = crate::pdf::retry_preview(retry, async || {
            match self.cache.stage_article(url.as_str()).await {
                Ok(download) => download.map(Ok),
                Err(pause) => Ok(Err(pause)),
            }
        })
        .await;
        let file = match transfer {
            Ok(result) => result?,
            Err(_) => return Ok(work.failed_check(include_without_pdf)),
        };
        let Ok(id) = self
            .cache
            .accept_copy(key, Some(object.version), file)
            .await
        else {
            return Ok(work.failed_check(include_without_pdf));
        };
        *verified = Some((id.clone(), cache_key));
        Ok(Some(work.paper(id, url)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::{PublicationWindow, Sources};
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn medline_counts_survive_linking_to_the_exact_archive_record() {
        let work = Article::parse(
            json!({
                "source": "MED",
                "id": "1234",
                "pmcid": "PMC2345",
                "title": "Neuroscience",
                "firstPublicationDate": "2026-01-01",
                "citedByCount": 27
            }),
            None,
        );
        let paper = work.metadata().unwrap();
        assert_eq!(paper.medline_id(), Some("MED1234"));
        assert_eq!(paper.publication.unwrap().cited_by_count, Some(27));
    }

    #[test]
    fn med_record_keeps_notes_and_finds_only_its_own_later_archive_copy() {
        use crate::{library::Library, paper_notes::PaperNotes};

        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().join("library"));
        let notes =
            PaperNotes::with_profile(&root.path().join("library"), &root.path().join("pdf"));
        let mut row = json!({
            "source": "MED",
            "id": "1234",
            "title": "Neuroscience",
            "firstPublicationDate": "2026-01-01"
        });
        let record = Article::parse(row.clone(), None).metadata().unwrap();
        library.ensure_saved(record.clone()).unwrap();
        notes.remember(&record).unwrap();
        std::fs::write(notes.path(&record.id).unwrap(), "Keep this note").unwrap();

        row["pmcid"] = json!("PMC5678");
        let work = Article::parse(row, None);
        let digest = blake3::hash(b"edition").to_string();
        let id = PaperId::europe_pmc("PMC5678", NonZeroU32::MIN, &digest).unwrap();
        let url = Url::parse(&id.archive_url().unwrap()).unwrap();
        let copy = work.paper(id, url);
        library.ensure_saved(copy.clone()).unwrap();

        let saved = library.load().unwrap();
        assert_eq!(saved.readable_copy(&record.id), Some(&copy));
        assert!(
            saved
                .readable_copy(&PaperId::record("MED5678").unwrap())
                .is_none()
        );
        assert!(
            saved
                .readable_copy(&PaperId::record("PMC1234").unwrap())
                .is_none()
        );
        assert!(saved.position(&record.id).is_some());
        assert_eq!(
            notes.read(&record.id).unwrap().as_deref(),
            Some("Keep this note")
        );
        assert!(notes.read(&copy.id).unwrap().is_none());
    }

    #[test]
    fn broad_search_accepts_med_records_without_a_pmc_copy() {
        let work = Article::parse(
            json!({
                "source": "MED",
                "id": "1234",
                "title": "Neuroscience",
                "firstPublicationDate": "2026-01-01"
            }),
            None,
        );
        assert!(!work.article.as_ref().unwrap().offers_pdf());
        assert_eq!(
            work.metadata().unwrap().id,
            PaperId::record("MED1234").unwrap()
        );

        let mut query = Query::new(Route::EuropePmc(None), "brain").unwrap();
        query.include_without_pdf = true;
        let request = url(&query).unwrap();
        assert!(!request.as_str().contains("HAS_PDF"));
        assert!(!request.as_str().contains("OPEN_ACCESS"));
    }

    #[test]
    fn scoped_search_preserves_dates_filters_and_native_keys() {
        let day = Date::from_ordinal_date(2026, 7).unwrap();
        for (id, key, phrase) in [
            ("d033", "epmc:cardiology", "cardiac"),
            ("d062", "epmc:public-health", "public health"),
            ("d091", "epmc:aging", "ageing"),
            ("d100", "epmc:molecular-biology", "gene expression"),
            ("d110", "epmc:neuroscience", "neuronal"),
            ("d401", "epmc:genomics", "genome sequencing"),
        ] {
            let route = Route::EuropePmc(Some(key));
            let subject = Catalog::bundled().by_route(route).unwrap();
            let primary = subject.route(Feed::Recent).unwrap();
            assert_eq!(Sources::EUROPE_PMC.resolve(primary), Some(route));
            assert_eq!(crate::taxonomy::subscription_route(key), Some(route));
            assert_eq!(subject.id, id);

            let mut query = Query::for_feed(
                route,
                "brain",
                Feed::MostCited,
                PublicationWindow::Week,
                day,
            )
            .unwrap();
            assert!(!query.recover(Sources::ALL));
            let request = url(&query).unwrap();
            let pairs: HashMap<_, _> = request.query_pairs().collect();
            assert!(pairs["query"].contains(&format!("TITLE_ABS:\"{phrase}\"")));
            assert!(pairs["query"].contains("OPEN_ACCESS:Y AND HAS_PDF:Y"));
            assert!(pairs["query"].contains("FIRST_PDATE:[2026-01-01 TO 2026-01-07]"));
            assert_eq!(pairs["sort"], "CITED desc");
        }
    }

    #[test]
    fn select_only_the_latest_exact_article_and_its_own_license() {
        let listing = br#"<ListBucketResult>
            <IsTruncated>false</IsTruncated>
            <Contents><Key>PMC42.9/PMC42.9.pdf</Key></Contents>
            <Contents><Key>PMC42.10/PMC42.10.pdf</Key><ETag>revision</ETag></Contents>
            <Contents><Key>PMC42.11/appendix.pdf</Key></Contents>
            <Contents><Key>PMC420.12/PMC420.12.pdf</Key></Contents>
        </ListBucketResult>"#;
        let article = latest_pdf(listing, "PMC42").unwrap().unwrap();
        assert_eq!(article.version.get(), 10);
        assert_eq!(article.etag.as_deref(), Some("revision"));
        assert!(latest_pdf(listing, "PMC43").unwrap().is_none());
        assert!(latest_pdf(b"<ListBucketResult/>", "PMC42").is_err());

        let mut rights = json!({
            "pmcid": "PMC42",
            "version": "10",
            "is_pmc_openaccess": "yes",
            "is_retracted": "no", "license_code": "CC BY-NC-SA"
        });
        let allowed = |value: &serde_json::Value| {
            licensed(
                &serde_json::to_vec(value).unwrap(),
                "PMC42",
                article.version,
            )
        };
        assert!(allowed(&rights).unwrap());
        for (field, replacement) in [
            ("is_retracted", "yes"),
            ("license_code", "TDM"),
            ("is_pmc_openaccess", "no"),
        ] {
            let mut denied = rights.clone();
            denied[field] = json!(replacement);
            assert!(!allowed(&denied).unwrap());
        }
        rights["version"] = json!(9);
        assert!(allowed(&rights).is_err());
    }

    #[test]
    fn opaque_cursor_survives_a_page_of_invalid_records() {
        let directory = tempfile::tempdir().unwrap();
        let shared = Shared::new(
            crate::pdf::PdfCache::new(directory.path().to_owned()),
            reqwest::Client::new(),
            super::super::Quota::default(),
        );
        let day = Date::from_ordinal_date(2026, 7).unwrap();
        let query = Query::for_feed(
            Route::EuropePmc(None),
            "heart",
            Feed::BestMatch,
            PublicationWindow::Any,
            day,
        )
        .unwrap();
        let mut first = Url::parse(SEARCH).unwrap();
        first.query_pairs_mut()
            .append_pair("query", r#"TITLE_ABS:"heart" AND OPEN_ACCESS:Y AND HAS_PDF:Y AND FIRST_PDATE:[* TO 2026-01-07]"#)
            .append_pair("format", "json")
            .append_pair("resultType", "core")
            .append_pair("pageSize", "25");
        let mut second = first.clone();
        first.query_pairs_mut().append_pair("cursorMark", "*");
        second
            .query_pairs_mut()
            .append_pair("cursorMark", "opaque+&=");

        let invalid = json!({
            "hitCount": 26,
            "resultList": {"result": vec![json!({"pmcid":"../bad"}); works::PAGE_SIZE]},
            "nextCursorMark": "opaque+&=",
            "nextPageUrl": "https://example.invalid"
        });
        let valid = json!({
            "hitCount": 26,
            "resultList": {"result": [{
                "pmcid":"PMC123", "title":"Heart study", "firstPublicationDate":"2026-01-06",
                "hasPDF":"Y", "isOpenAccess":"Y"
            }]},
            "nextCursorMark": "opaque+&="
        });
        shared.europe.responses.borrow_mut().extend([
            (first, serde_json::to_vec(&invalid).unwrap()),
            (second, serde_json::to_vec(&valid).unwrap()),
        ]);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let page = shared.europe_page(url(&query).unwrap()).await.unwrap();
            assert!(page.results.iter().all(|work| work.key().is_none()));
            let next = page.next(0, page.results.len()).unwrap();
            assert_eq!(next, works::PAGE_SIZE);
            let page = shared
                .europe_page(url(&query.page(next)).unwrap())
                .await
                .unwrap();
            assert_eq!(page.results[0].key(), Some("PMC123"));
            assert_eq!(page.next(next, next + 1), None);
        });
        assert!(shared.europe.responses.borrow().is_empty());
    }

    #[test]
    fn deep_inbox_offsets_rebuild_in_bounded_steps_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let shared = Shared::new(
            crate::pdf::PdfCache::new(directory.path().to_owned()),
            reqwest::Client::new(),
            super::super::Quota::default(),
        );
        let day = Date::from_ordinal_date(2026, 7).unwrap();
        let request = |offset| arrival_url("epmc:cardiology", day, day, offset, false);
        let mut base = Url::parse(SEARCH).unwrap();
        for (field, value) in request(0).query_pairs() {
            if !matches!(field.as_ref(), "scope" | "offset") {
                base.query_pairs_mut().append_pair(&field, &value);
            }
        }

        let mut cursor = "*".to_owned();
        for index in 0..=6 {
            let mut wire = base.clone();
            wire.query_pairs_mut().append_pair("cursorMark", &cursor);
            cursor = format!("next-{index}");
            let response = json!({
                "hitCount": 700,
                "nextCursorMark": cursor,
                "resultList": {"result": [{
                    "pmcid": format!("PMC1{index}"),
                    "title": "Cardiology",
                    "firstPublicationDate": "2026-01-07",
                    "hasPDF": "Y",
                    "isOpenAccess": "Y"
                }]}
            });
            shared
                .europe
                .responses
                .borrow_mut()
                .push_back((wire, serde_json::to_vec(&response).unwrap()));
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            assert!(shared.europe_page(request(600)).await.is_err());
            assert_eq!(shared.europe.responses.borrow().len(), 2);

            let restored = shared.europe_page(request(500)).await.unwrap();
            assert_eq!(restored.results[0].key(), Some("PMC15"));
            let next = shared.europe_page(request(600)).await.unwrap();
            assert_eq!(next.results[0].key(), Some("PMC16"));
        });
        assert!(shared.europe.responses.borrow().is_empty());
    }

    #[test]
    fn missing_previews_and_reader_copies_respect_the_shared_stop() {
        let directory = tempfile::tempdir().unwrap();
        let cache = crate::pdf::PdfCache::new(directory.path().join("unused"));
        let id = PaperId::europe_pmc("PMC42", NonZeroU32::MIN, &"a".repeat(64)).unwrap();
        let url = id.archive_url().unwrap();
        let worker = cache.clone();
        let cancelled = AtomicBool::new(false);

        let check_blocked = |expected| {
            let preview = worker.download_preview_pdf(&id, &url, &cancelled);
            let reader = worker.open(&id, &url);
            for error in [preview.err().unwrap(), reader.err().unwrap()] {
                assert_eq!(error.kind(), expected);
            }
        };

        cache.europe.set_enabled(false);
        check_blocked(std::io::ErrorKind::PermissionDenied);
        cache.europe.set_enabled(true);
        cache.europe.pause(None);
        check_blocked(std::io::ErrorKind::WouldBlock);
    }

    #[test]
    fn incomplete_listing_and_bad_rights_skip_only_their_articles() {
        let directory = tempfile::tempdir().unwrap();
        let shared = Shared::new(
            crate::pdf::PdfCache::new(directory.path().to_owned()),
            reqwest::Client::new(),
            super::super::Quota::default(),
        );
        let listing = |id| Url::parse(&format!("{ARCHIVE}?list-type=2&prefix=PMC{id}.")).unwrap();
        let rights = |id| Url::parse(&format!("{ARCHIVE}PMC{id}.1/PMC{id}.1.json")).unwrap();
        let article = |id| {
            format!(
                "<ListBucketResult>
                    <IsTruncated>false</IsTruncated>
                    <Contents><Key>PMC{id}.1/PMC{id}.1.pdf</Key></Contents>
                 </ListBucketResult>"
            )
            .into_bytes()
        };

        let valid = json!({
            "pmcid": "PMC3",
            "version": 1,
            "is_pmc_openaccess": true,
            "is_retracted": false,
            "license_code": "CC BY"
        });
        shared.europe.responses.borrow_mut().extend([
            (
                listing(1),
                b"<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>".to_vec(),
            ),
            (listing(2), article(2)),
            (rights(2), b"invalid".to_vec()),
            (listing(3), article(3)),
            (rights(3), serde_json::to_vec(&valid).unwrap()),
        ]);

        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            for id in ["PMC1", "PMC2"] {
                assert!(shared.resolve_article(id).await.unwrap().is_none());
            }
            let (_, pdf) = shared.resolve_article("PMC3").await.unwrap().unwrap();
            assert_eq!(pdf.path(), "/PMC3.1/PMC3.1.pdf");

            // A pause after metadata arrives must stop the PDF transfer, even in broad search.
            shared.europe.responses.borrow_mut().extend([
                (listing(3), article(3)),
                (rights(3), serde_json::to_vec(&valid).unwrap()),
            ]);
            let work = Article::parse(
                json!({
                    "pmcid": "PMC3",
                    "title": "Archive article",
                    "firstPublicationDate": "2026-01-01",
                    "isOpenAccess": "Y",
                    "hasPDF": "Y"
                }),
                None,
            );
            let pause = shared.cache.europe.pause(None);
            let retries = std::cell::Cell::new(0);
            let retry = || retries.set(retries.get() + 1);
            let result = shared
                .verify(&work, work.copies(), true, Some(&retry))
                .await;
            assert_eq!(result.unwrap_err(), pause);
            assert_eq!(retries.get(), 0);
        });
    }

    #[test]
    fn archive_transfers_overlap_without_consuming_the_search_interval() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();

        runtime.block_on(async {
            let access = EuropeAccess::default();
            drop(access.reserve(SEARCH).await.unwrap());
            let next_search = *access.next_search.lock().await;

            let first = access.reserve(ARCHIVE).await.unwrap();
            let next_archive = *access.next_archive.lock().await;
            let second = access.reserve(ARCHIVE).await.unwrap();
            assert!(Instant::now() >= next_archive);
            assert_eq!(access.transfers.available_permits(), 0);

            drop((first, second));
            drop(access.reserve(ARCHIVE).await.unwrap());
            assert_eq!(*access.next_search.lock().await, next_search);
            assert!(Instant::now() < next_search);
        });
    }

    #[test]
    fn restrictions_stop_queued_work_until_retry_after() {
        let archive = EuropeAccess::default();
        archive.pause(Some(Duration::from_secs(3600)));
        archive.pause(None);
        assert!(archive.available().is_err());
        assert!(archive.paused.lock().unwrap().unwrap() > Instant::now() + PAUSE);
        *archive.paused.lock().unwrap() = Some(Instant::now());
        assert!(archive.available().is_ok());
    }
}
