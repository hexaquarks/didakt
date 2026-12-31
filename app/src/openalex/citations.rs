use std::{collections::HashSet, rc::Rc, sync::mpsc, time::Duration};

use futures_util::future::{Either, select};
use lru::LruCache;
use reqwest::Url;
use tokio::{sync::watch, time::Instant};

use super::{DiscoveryError, MAX_METADATA_PAGES, Page, SEARCH_LIMIT, Shared, Work, europe, works};
use crate::citation_index::{
    CitationAvailability, CitationCompletion, CitationDirection, CitationPage, CitationRequest,
    CitationRow,
};
use crate::paper::{Paper, PaperId};
use crate::provider::Provider;
use crate::search::Sources;

pub(crate) const PAGE_SIZE: usize = 5;
const READABLE_TARGET: usize = 2;
const FRESH_FOR: Duration = Duration::from_secs(300);
const INVALID: &str = "Could not read citation results.";

pub(crate) struct Channel {
    requests: watch::Sender<Option<CitationRequest>>,
    results: mpsc::Receiver<CitationCompletion>,
}

pub(super) struct Worker {
    incoming: watch::Receiver<Option<CitationRequest>>,
    outgoing: mpsc::Sender<CitationCompletion>,
    pages: LruCache<Url, (Instant, Page)>,
}

impl Channel {
    pub(super) fn new() -> (Self, Worker) {
        let (requests, incoming) = watch::channel(None);
        let (outgoing, results) = mpsc::channel();
        let pages = LruCache::new(MAX_METADATA_PAGES);

        (
            Self { requests, results },
            Worker {
                incoming,
                outgoing,
                pages,
            },
        )
    }

    pub(crate) fn submit(&self, request: CitationRequest) -> Result<(), DiscoveryError> {
        self.requests
            .send(Some(request))
            .map_err(|_| "Citation worker stopped.".into())
    }

    pub(crate) fn cancel(&self) {
        let _ = self.requests.send(None);
    }

    pub(super) fn cancel_disabled(&self, sources: Sources) {
        self.requests.send_if_modified(|current| {
            let provider = current.as_ref().and_then(|request| request.provider().ok());
            if provider.is_some_and(|provider| !sources.allows(provider)) {
                *current = None;
                return true;
            }

            false
        });
    }

    pub(crate) fn poll(&self) -> Option<CitationCompletion> {
        let pending = self.requests.borrow();
        let generation = pending.as_ref().map(|request| request.generation);
        self.results
            .try_iter()
            .find(|completion| Some(completion.generation) == generation)
    }
}

impl Worker {
    pub(super) async fn run(mut self, shared: Rc<Shared>) {
        while self.incoming.changed().await.is_ok() {
            loop {
                let Some(request) = self.incoming.borrow_and_update().clone() else {
                    break;
                };

                let changed = std::pin::pin!(self.incoming.changed());
                let lookup = std::pin::pin!(lookup(&shared, &mut self.pages, &request));
                match select(changed, lookup).await {
                    Either::Left((Ok(()), _)) => continue,
                    Either::Left((Err(_), _)) => return,
                    Either::Right((result, _)) => {
                        let _ = self.outgoing.send(CitationCompletion {
                            generation: request.generation,
                            result,
                        });
                        break;
                    }
                }
            }
        }
    }
}

fn validate_page(request: &CitationRequest) -> Result<(), DiscoveryError> {
    if !(1..=SEARCH_LIMIT / PAGE_SIZE).contains(&request.page) {
        return Err("Citation page out of range.".into());
    }

    Ok(())
}

fn page_url(request: &CitationRequest) -> Result<Url, DiscoveryError> {
    validate_page(request)?;
    let paper = &request.paper;
    let key = paper.id.work_id();
    let mut url = match request.provider()? {
        Provider::OpenAlex => {
            if paper.id.provider() != Some(Provider::OpenAlex) {
                return Err(INVALID.into());
            }

            // OpenAlex filters describe the returned work's relation to the selected one.
            let relation = match request.direction {
                CitationDirection::References => "cited_by",
                CitationDirection::CitedBy => "cites",
            };
            let mut url = Url::parse(works::WORKS).unwrap();
            url.query_pairs_mut()
                .append_pair("filter", &format!("{relation}:{key}"))
                .append_pair("select", works::COLUMNS)
                .append_pair("per_page", &PAGE_SIZE.to_string());
            url
        }
        Provider::EuropePmc => {
            let id = paper.medline_id().unwrap_or(key);
            PaperId::record(id).ok_or(INVALID)?;
            let (source, id) = match id.strip_prefix("MED") {
                Some(number) => ("MED", number),
                None => ("PMC", id),
            };
            let relation = match request.direction {
                CitationDirection::References => "references",
                CitationDirection::CitedBy => "citations",
            };
            let mut url = Url::parse(europe::SEARCH).unwrap();
            url.path_segments_mut()
                .unwrap()
                .pop()
                .extend([source, id, relation]);
            url.query_pairs_mut()
                .append_pair("format", "json")
                .append_pair("pageSize", &PAGE_SIZE.to_string());
            url
        }
        Provider::Doaj => return Err("DOAJ does not provide citation lists.".into()),
        Provider::Arxiv => return Err("arXiv does not provide citation lists.".into()),
        Provider::Repository(_) => return Err("No citation index for this edition.".into()),
    };

    url.query_pairs_mut()
        .append_pair("page", &request.page.to_string());
    Ok(url)
}

fn valid_page_size(page: usize, total: usize, rows: usize) -> bool {
    let offset = (page - 1) * PAGE_SIZE;
    rows <= PAGE_SIZE && rows <= total.saturating_sub(offset)
}

async fn resolve_doi(
    shared: &Shared,
    pages: &mut LruCache<Url, (Instant, Page)>,
    doi: &str,
) -> Result<PaperId, DiscoveryError> {
    let mut url = Url::parse(works::WORKS).unwrap();
    url.query_pairs_mut()
        .append_pair("filter", &format!("doi:{doi}"))
        .append_pair("select", "id,doi");

    // Keep the resolved identity stable across directions and continuation pages.
    if let Some((_, page)) = pages.get(&url) {
        return matching_record(page, doi);
    }

    let page = shared.load_page(url.clone()).await?;
    let record = matching_record(&page, doi)?;
    pages.put(url, (Instant::now(), page));
    Ok(record)
}

fn matching_record(page: &Page, doi: &str) -> Result<PaperId, DiscoveryError> {
    if page.meta.count == 0 && page.results.is_empty() {
        return Err("OpenAlex has no record for this paper.".into());
    }

    let [work] = page.results.as_slice() else {
        return Err(INVALID.into());
    };
    if page.meta.count != 1 || !work.matches_doi(doi) {
        return Err(INVALID.into());
    }

    work.key()
        .and_then(PaperId::record)
        .ok_or_else(|| INVALID.into())
}

async fn lookup(
    shared: &Shared,
    pages: &mut LruCache<Url, (Instant, Page)>,
    request: &CitationRequest,
) -> Result<CitationPage, DiscoveryError> {
    let provider = request.provider()?;
    validate_page(request)?;
    // arXiv's journal DOI may describe a different publication. Its own
    // DOI covers all revisions. Other repositories must supply a DOI.
    let doi = if request.paper.id.version().is_some() {
        Some(format!("10.48550/arXiv.{}", request.paper.id.work_id()))
    } else {
        request.repository_doi()
    };
    let url = if let Some(doi) = doi {
        let mut resolved = request.clone();
        resolved.paper.id = resolve_doi(shared, pages, &doi).await?;
        page_url(&resolved)?
    } else {
        page_url(request)?
    };
    let cached = pages.get(&url).map(|(time, _)| time.elapsed());
    let mut age = cached;
    let mut fresh = None;

    if cached.is_none_or(|age| age >= FRESH_FOR) {
        let result = match provider {
            Provider::EuropePmc => europe_links(shared, url.clone(), request).await,
            _ => shared.load_page(url.clone()).await,
        };
        match result {
            Ok(page) => {
                if !valid_page_size(request.page, page.meta.count, page.results.len()) {
                    return Err(INVALID.into());
                }
                fresh = Some(page);
                age = None;
            }
            Err(error) if cached.is_none() => return Err(error),
            Err(_) => {}
        }
    }

    // Cancellation during PDF checks must not leave an unchecked page marked fresh.
    let page = fresh
        .as_ref()
        .unwrap_or_else(|| &pages.get(&url).expect("cached page").1);
    let mut seen = HashSet::new();
    let works = page
        .results
        .iter()
        .filter(|work| work.key().is_some_and(|key| seen.insert(key)))
        .collect::<Vec<_>>();

    // A fresh metadata hit can retry an unresolved PDF. Stale fallback stays offline.
    let verify = age.is_none_or(|age| age < FRESH_FOR);
    let rows = availability(shared, &works, verify).await;
    let total = page.meta.count;
    let more = request.page * PAGE_SIZE < total.min(SEARCH_LIMIT);

    if let Some(page) = fresh {
        pages.put(url, (Instant::now(), page));
    }

    Ok(CitationPage {
        provider,
        total: Some(total),
        rows,
        next: more.then_some(request.page + 1),
        cached_age: age,
    })
}

async fn availability(shared: &Shared, works: &[&Work], verify: bool) -> Vec<CitationRow> {
    let mut rows = Vec::new();
    let mut candidates = Vec::new();
    let mut needed = READABLE_TARGET;

    for &work in works {
        let Some(paper) = work.citation_record() else {
            continue;
        };
        if let Some(paper) = cached_edition(shared, work) {
            needed = needed.saturating_sub(1);
            rows.push(CitationRow {
                paper,
                availability: CitationAvailability::Readable,
            });
            continue;
        }

        let offered = work
            .article
            .as_ref()
            .map_or_else(|| !work.copies().is_empty(), |article| article.offers_pdf());
        let availability = if offered {
            candidates.push((rows.len(), work));
            CitationAvailability::Unchecked
        } else if work.external_only() {
            CitationAvailability::External
        } else {
            CitationAvailability::Unchecked
        };
        rows.push(CitationRow {
            paper,
            availability,
        });
    }

    if verify && needed > 0 && !candidates.is_empty() {
        // Keep metadata usable even when an archive pauses during verification.
        let pending = candidates.iter().map(|(_, work)| *work);
        let _ = shared
            .verify_batch(pending, needed, false, None, None, |rank, paper| {
                let index = candidates[rank].0;
                rows[index] = CitationRow {
                    paper,
                    availability: CitationAvailability::Readable,
                };
            })
            .await;
    }

    rows
}

fn cached_edition(shared: &Shared, work: &Work) -> Option<Paper> {
    let key = work.key()?;
    let edition = shared.editions.borrow_mut().get(key)?.clone();
    let (id, mut url) = edition.try_lock().ok()?.clone()?;
    if id.work_id() != key || shared.cache.verified_preview(&id).ok()?.is_none() {
        return None;
    }

    url.set_fragment(None);
    Some(work.paper(id, url))
}

// Europe PMC relation lists lack archive rights and edition data. Hydrate one
// small page of indexed identifiers together, never one request per title.
async fn europe_links(
    shared: &Shared,
    url: Url,
    request: &CitationRequest,
) -> Result<Page, DiscoveryError> {
    let bytes = shared.europe_bytes(url).await?;
    let links: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let count = links["hitCount"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(INVALID)?;
    let items = match request.direction {
        CitationDirection::References => &links["referenceList"]["reference"],
        CitationDirection::CitedBy => &links["citationList"]["citation"],
    };
    let mut page = Page {
        meta: works::Meta { count },
        results: Vec::new(),
    };
    if count == 0 && items.is_null() {
        return Ok(page);
    }

    let items = items.as_array().ok_or(INVALID)?;
    if !valid_page_size(request.page, count, items.len()) {
        return Err(INVALID.into());
    }

    let mut ids = Vec::new();
    for item in items {
        let Some(id) = item["id"].as_str() else {
            continue;
        };
        let key = match item["source"].as_str() {
            Some("MED") => format!("MED{id}"),
            Some("PMC") if id.starts_with("PMC") => id.to_owned(),
            _ => continue,
        };
        if PaperId::record(&key).is_some() && !ids.contains(&key) {
            ids.push(key);
        }
    }
    if ids.is_empty() {
        return Ok(page);
    }

    let query = ids
        .iter()
        .map(|key| {
            if let Some(id) = key.strip_prefix("MED") {
                format!("(SRC:MED AND EXT_ID:{id})")
            } else {
                format!("PMCID:{key}")
            }
        })
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut url = Url::parse(europe::SEARCH).unwrap();
    url.query_pairs_mut()
        .append_pair("query", &query)
        .append_pair("format", "json")
        .append_pair("resultType", "core")
        .append_pair("pageSize", &PAGE_SIZE.to_string());

    let mut records = shared.europe_page(url).await?.results;
    for id in ids {
        let position = records.iter().position(|work| {
            work.key() == Some(&id)
                || work
                    .citation_record()
                    .is_some_and(|paper| paper.medline_id() == Some(&id))
        });
        if let Some(index) = position {
            page.results.push(records.swap_remove(index));
        }
    }
    Ok(page)
}

#[cfg(test)]
mod tests;
