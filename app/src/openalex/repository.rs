mod access;
mod elife;
mod hal;
mod osti;
mod psyarxiv;
mod usgs;
mod world_bank;

pub(crate) use access::Access;

use std::{cell::OnceCell, io, num::NonZeroU32};

use reqwest::Url;
use time::{Date, format_description::well_known::Iso8601};

use super::{DiscoveryError, Page, Shared, Work, works};
use crate::{
    catalog::{Catalog, RepositoryScope},
    paper::{Paper, PaperId},
    pdf::PdfCache,
    provider::{Feed, Repository, Route},
    search::Query,
};

const INVALID: &str = "Could not read repository results.";

pub(super) struct Deposit {
    pub paper: Paper,
    pub version: Option<NonZeroU32>,
    pub file: Option<Url>,
    byline: OnceCell<Vec<String>>,
}

impl Deposit {
    fn new(paper: Paper, version: Option<NonZeroU32>, file: Option<Url>) -> Self {
        Self {
            paper,
            version,
            file,
            byline: OnceCell::new(),
        }
    }

    pub(super) fn details(&self, id: PaperId, pdf_url: String) -> Paper {
        let mut paper = self.paper.clone();
        paper.id = id;
        paper.pdf_url = pdf_url;
        if let Some(names) = self.byline.get() {
            paper.authors.clone_from(names);
        }
        paper
    }
}

struct Search {
    repo: Repository,
    scope: Option<&'static RepositoryScope>,
    from: Option<Date>,
    through: Date,
    offset: usize,
    size: usize,
    include_without_pdf: bool,
    best_match: bool,
    terms: Vec<String>,
}

fn scope(repo: Repository, key: &str) -> Option<&'static RepositoryScope> {
    Catalog::bundled()
        .by_code(key)?
        .repositories
        .iter()
        .find(|scope| scope.repository == repo && scope.key == key)
}

pub(super) fn url(query: &Query) -> Option<Url> {
    let Route::Repository(repo, key) = query.route() else {
        return None;
    };

    let scope = match key {
        Some(key) => Some(scope(repo, key)?),
        None => None,
    };
    let from = query
        .window
        .days()
        .map(|days| query.today - time::Duration::days(days - 1));
    let search = Search {
        repo,
        scope,
        from,
        through: query.today,
        offset: query.start - query.start % works::PAGE_SIZE,
        size: works::PAGE_SIZE,
        include_without_pdf: query.include_without_pdf,
        best_match: query.feed == Feed::BestMatch,
        terms: query.terms.clone(),
    };
    Some(search.cache_key())
}

pub(super) fn arrival_url(
    repo: Repository,
    key: &'static str,
    from: Date,
    through: Date,
    start: usize,
    include_without_pdf: bool,
) -> Url {
    let size = super::inbox::PAGE_SIZE;
    let search = Search {
        repo,
        scope: Some(scope(repo, key).expect("registered repository subscription")),
        from: Some(from),
        through,
        offset: start - start % size,
        size,
        include_without_pdf,
        best_match: false,
        terms: Vec::new(),
    };
    search.cache_key()
}

impl Search {
    fn quoted_terms(&self, separator: &str) -> String {
        self.terms
            .iter()
            .map(|term| format!(r#""{term}""#))
            .collect::<Vec<_>>()
            .join(separator)
    }

    // Internal keys preserve the exact native scope and both availability modes.
    // Only the provider's own query parameters go over the wire.
    fn cache_key(&self) -> Url {
        let mut url = Url::parse("didakt://discovery").unwrap();
        let mut pairs = url.query_pairs_mut();
        pairs
            .append_pair("repository", self.repo.key())
            .append_pair("through", &self.through.to_string())
            .append_pair("offset", &self.offset.to_string())
            .append_pair("size", &self.size.to_string());

        if let Some(scope) = self.scope {
            pairs.append_pair("scope", scope.key);
        }
        if let Some(from) = self.from {
            pairs.append_pair("from", &from.to_string());
        }
        if self.include_without_pdf {
            pairs.append_pair("include", "all");
        }
        if self.best_match {
            pairs.append_pair("order", "relevance");
        }
        for term in &self.terms {
            pairs.append_pair("term", term);
        }
        drop(pairs);
        url
    }

    fn from_key(url: &Url) -> Option<Self> {
        let value = |key| {
            url.query_pairs()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value)
        };
        let name = value("repository")?;
        let repo = Repository::ALL
            .into_iter()
            .find(|repo| repo.key() == name)?;
        let scope = match value("scope") {
            Some(key) => Some(scope(repo, &key)?),
            None => None,
        };
        let from = value("from").map(|day| date(&day)).transpose().ok()?;
        let terms = url
            .query_pairs()
            .filter(|(key, _)| key == "term")
            .map(|(_, value)| value.into_owned())
            .collect();
        Some(Self {
            repo,
            scope,
            from,
            through: date(&value("through")?).ok()?,
            offset: value("offset")?.parse().ok()?,
            size: value("size")?.parse().ok()?,
            include_without_pdf: value("include").is_some(),
            best_match: value("order").is_some(),
            terms,
        })
    }

    fn accepts(&self, posted: Date, native: &[String]) -> bool {
        self.from.is_none_or(|from| posted >= from)
            && posted <= self.through
            && self.scope.is_none_or(|scope| intersects(scope, native))
    }

    fn categories(&self, native: &[String]) -> Vec<String> {
        Catalog::bundled()
            .subjects()
            .iter()
            .flat_map(|subject| &subject.repositories)
            .filter(|scope| scope.repository == self.repo && intersects(scope, native))
            .map(|scope| scope.key.to_owned())
            .collect()
    }

    fn page(
        &self,
        count: usize,
        rows: Vec<serde_json::Value>,
        decode: impl Fn(serde_json::Value) -> Option<Deposit>,
    ) -> Result<Page, DiscoveryError> {
        if rows.len() > self.size {
            return Err(INVALID.into());
        }

        // Keep a slot even for invalid or out-of-scope records. The raw page
        // position must be independent of metadata or PDF validation.
        let results = rows
            .into_iter()
            .map(|row| decode(row).map(Work::from_deposit).unwrap_or_default())
            .collect();
        Ok(Page {
            results,
            meta: works::Meta { count },
        })
    }
}

fn plain_text(text: &str) -> String {
    // Titles and abstracts may contain inline emphasis, paragraphs or superscripts.
    let wrapped = format!(
        "<text>{}</text>",
        text.replace("&nbsp;", " ").replace("</p>", "</p> ")
    );
    let Ok(doc) = roxmltree::Document::parse(&wrapped) else {
        return works::clean(text);
    };
    let content: String = doc
        .descendants()
        .filter(|node| node.is_text())
        .filter_map(|node| node.text())
        .collect();
    works::clean(&content)
}

fn given_name_first(name: &str) -> String {
    match name.split_once(", ") {
        Some((family, given)) => works::clean(&format!("{given} {family}")),
        None => works::clean(name),
    }
}

fn intersects(scope: &RepositoryScope, native: &[String]) -> bool {
    native.iter().any(|id| scope.filters.contains(&id.as_str()))
}

fn date(day: &str) -> Result<Date, time::error::Parse> {
    Date::parse(day, &Iso8601::DEFAULT)
}

pub(super) struct Response {
    pub bytes: Vec<u8>,
    pub total: Option<usize>,
}

async fn fetch_metadata(
    cache: &PdfCache,
    http: &reqwest::Client,
    repo: Repository,
    url: Url,
) -> Result<Option<Response>, DiscoveryError> {
    let gate = cache.repositories.gate(repo);
    let _permit = gate.reserve(repo).await?;
    let mut request = http.get(url);
    if repo == Repository::Osti {
        request = request.header(reqwest::header::ACCEPT, "application/json");
    }
    let mut response = request
        .send()
        .await
        .map_err(|error| DiscoveryError::transport(&error, super::UNAVAILABLE.into()))?;

    gate.observe(response.status(), response.headers());
    gate.available(repo)?;
    let status = response.status();
    if matches!(status.as_u16(), 404 | 410) {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(DiscoveryError::http(
            status,
            format!("{} returned HTTP {status}.", repo.name()),
        ));
    }

    // OSTI reports the total only in a header.
    let total = response
        .headers()
        .get("x-total-count")
        .and_then(|value| value.to_str().ok()?.parse().ok());
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| INVALID)? {
        if chunk.len() > super::MAX_RESPONSE_BYTES - bytes.len() {
            return Err("Repository response exceeds the size limit.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(Response { bytes, total }))
}

impl PdfCache {
    // Repairing a missing file must respect the same withdrawal checks as discovery.
    pub(super) async fn restore_repository(
        &self,
        work: &str,
        version: Option<NonZeroU32>,
        source: &str,
    ) -> io::Result<tempfile::NamedTempFile> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid repository edition");
        let (repo, native) = Repository::identify(work).ok_or_else(invalid)?;

        if repo == Repository::PsyArxiv {
            let url = Url::parse(source)
                .ok()
                .filter(|url| repo.permits_file(native, version, url))
                .ok_or_else(invalid)?;
            let version = version.ok_or_else(invalid)?;
            let details = psyarxiv::version_url(native, version);
            let response = fetch_metadata(self, &super::index_client()?, repo, details)
                .await
                .map_err(|error| self.repositories.gate(repo).download_error(error))?;
            if !response.is_some_and(|body| psyarxiv::available(&body.bytes, native, version, &url))
            {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "This PsyArXiv version is unavailable.",
                ));
            }
        }

        self.stage_repository(work, version, source).await
    }
}

impl Shared {
    async fn repository_bytes(
        &self,
        repo: Repository,
        url: Url,
    ) -> Result<Option<Response>, DiscoveryError> {
        #[cfg(test)]
        {
            self.cache.repositories.gate(repo).available(repo)?;
            let (expected, bytes) = self
                .repository_responses
                .borrow_mut()
                .pop_front()
                .expect("unexpected repository request");
            assert_eq!(url, expected);
            Ok(Some(bytes))
        }

        #[cfg(not(test))]
        fetch_metadata(&self.cache, &self.http, repo, url).await
    }

    pub(super) async fn repository_page(&self, key: &Url) -> Result<Page, DiscoveryError> {
        let search = Search::from_key(key).ok_or(INVALID)?;
        let url = match search.repo {
            Repository::Usgs => usgs::url(&search),
            Repository::Elife => elife::url(&search),
            Repository::Hal => hal::url(&search),
            Repository::PsyArxiv => psyarxiv::url(&search),
            Repository::Osti => osti::url(&search),
            Repository::WorldBank => world_bank::url(&search),
        };
        let response = self
            .repository_bytes(search.repo, url)
            .await?
            .ok_or(INVALID)?;
        match search.repo {
            Repository::Usgs => usgs::page(&search, &response.bytes),
            Repository::Elife => elife::page(&search, &response.bytes),
            Repository::Hal => hal::page(&search, &response.bytes),
            Repository::PsyArxiv => psyarxiv::page(&search, &response.bytes),
            Repository::Osti => osti::page(&search, &response),
            Repository::WorldBank => world_bank::page(&search, &response.bytes),
        }
    }

    pub(super) async fn prepare_byline(&self, deposit: &Deposit) -> Result<bool, DiscoveryError> {
        let key = deposit.paper.id.work_id();
        let Some((Repository::Elife, native)) = Repository::identify(key) else {
            return Ok(true);
        };
        if deposit.byline.get().is_some() {
            return Ok(true);
        }

        let version = deposit.version.ok_or(INVALID)?;
        let url = deposit.file.as_ref().ok_or(INVALID)?;
        let details = elife::version_url(native, version);
        let response = self.repository_bytes(Repository::Elife, details).await?;
        let Some(names) =
            response.and_then(|body| elife::byline(&body.bytes, native, version, url))
        else {
            return Ok(false);
        };

        deposit.byline.set(names).map_err(|_| INVALID)?;
        Ok(true)
    }

    pub(super) async fn verify_deposit(
        &self,
        deposit: &Deposit,
        url: &Url,
        retry: Option<&dyn Fn()>,
    ) -> Result<Option<PaperId>, DiscoveryError> {
        let work = deposit.paper.id.work_id();
        let (repo, native) = Repository::identify(work).ok_or(INVALID)?;
        let gate = self.cache.repositories.gate(repo);
        gate.available(repo)?;

        if repo == Repository::PsyArxiv {
            let version = deposit.version.ok_or(INVALID)?;
            let details = psyarxiv::version_url(native, version);
            let result = self.repository_bytes(repo, details).await?;
            if !result
                .is_some_and(|response| psyarxiv::available(&response.bytes, native, version, url))
            {
                return Ok(None);
            }
        }

        let staged = crate::pdf::retry_preview(retry, async || {
            #[cfg(test)]
            return self
                .pdf_responses
                .borrow_mut()
                .remove(url)
                .ok_or_else(|| std::io::Error::other(INVALID));

            #[cfg(not(test))]
            self.cache
                .stage_repository(work, deposit.version, url.as_str())
                .await
        })
        .await;

        gate.available(repo)?;
        let Ok(file) = staged else {
            return Ok(None);
        };
        Ok(self
            .cache
            .accept_copy(work, deposit.version, file)
            .await
            .ok())
    }
}

#[cfg(test)]
mod tests;
