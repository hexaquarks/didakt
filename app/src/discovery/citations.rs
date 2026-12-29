use std::time::Duration;

use super::{DiscoveryError, Provider};
use crate::paper::{Paper, PaperId};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CitationDirection {
    References,
    CitedBy,
}

#[derive(Clone, Debug)]
pub struct CitationRequest {
    pub generation: u64,
    pub paper: Paper,
    pub direction: CitationDirection,
    /// Pages start at one. Continue with the value returned in CitationPage.
    pub page: usize,
}

#[derive(Debug)]
pub struct CitationCompletion {
    pub generation: u64,
    pub result: Result<CitationPage, DiscoveryError>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CitationPage {
    pub provider: Provider,
    /// Indexed relationships, before availability filtering and deduplication.
    pub total: Option<usize>,
    pub rows: Vec<CitationRow>,
    pub next: Option<usize>,
    pub cached_age: Option<Duration>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CitationRow {
    pub paper: Paper,
    pub availability: CitationAvailability,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CitationAvailability {
    Readable,
    External,
    Unchecked,
}

impl CitationRequest {
    pub(crate) fn repository_doi(&self) -> Option<String> {
        if !matches!(self.paper.id.provider(), Some(Provider::Repository(_))) {
            return None;
        }

        let value = self.paper.publication.as_ref()?.doi.as_deref()?;
        let doi = crate::citation::doi_identifier(value.trim())?;
        // A provider-supplied DOI must remain one literal OpenAlex filter.
        let (prefix, suffix) = doi.split_once('/')?;
        if !(7..=12).contains(&prefix.len())
            || !suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-._()/".contains(&byte))
        {
            return None;
        }
        Some(doi)
    }

    /// OpenAlex reports paper-level relationships for arXiv, shared across versions.
    pub fn provider(&self) -> Result<Provider, DiscoveryError> {
        let key = self.paper.id.work_id();
        if self.paper.id.version().is_some() {
            return crate::arxiv::valid_arxiv_id(key)
                .then_some(Provider::OpenAlex)
                .ok_or_else(|| "Invalid arXiv identifier.".into());
        }

        if PaperId::record(key).is_none() {
            return Err("No citation index for this edition.".into());
        }
        if matches!(self.paper.id.provider(), Some(Provider::Repository(_))) {
            return self
                .repository_doi()
                .map(|_| Provider::OpenAlex)
                .ok_or_else(|| "No citation index for this edition.".into());
        }

        self.paper
            .id
            .provider()
            .ok_or_else(|| "No citation index for this edition.".into())
    }
}

impl super::Client {
    pub fn submit_citations(&self, request: CitationRequest) -> Result<(), DiscoveryError> {
        self.cancel_citations();
        let provider = request.provider()?;
        if !self.sources.get().allows(provider) {
            return Err("Citation source is disabled.".into());
        }

        self.openalex
            .as_ref()
            .ok_or("Discovery requires a PDF cache")?
            .citations
            .submit(request)
    }

    pub fn cancel_citations(&self) {
        if let Some(client) = &self.openalex {
            client.citations.cancel();
        }
    }

    pub fn try_citations(&self) -> Option<CitationCompletion> {
        self.openalex.as_ref()?.citations.poll()
    }
}
