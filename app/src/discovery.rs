use std::io;

use crate::{arxiv, openalex, pdf::PdfCache};

pub use crate::citation_index::{
    CitationAvailability, CitationCompletion, CitationDirection, CitationPage, CitationRequest,
    CitationRow,
};
pub use crate::openalex::inbox::ArrivalFilter;
pub use crate::openalex::{ArrivalBatch, ArrivalCompletion, ArrivalRequest, OpenAlexQuota};
pub use crate::provider::{Feed, OpenAlexFilter, Provider, Repository, Route};
pub use crate::search::{
    Completion, DiscoveryError, FeedResults, PublicationWindow, Query, Request,
};
pub(crate) use crate::search::{MAX_RESULTS, Sources};

pub struct Client {
    sources: std::cell::Cell<Sources>,
    arxiv: arxiv::Client,
    openalex: Option<openalex::Client>,
}

impl Client {
    pub(crate) fn start(cache: Option<PdfCache>) -> io::Result<Self> {
        Ok(Self {
            sources: std::cell::Cell::default(),
            arxiv: arxiv::Client::start()?,
            openalex: cache.map(openalex::Client::start).transpose()?,
        })
    }

    pub(crate) fn set_sources(&self, sources: Sources) {
        let previous = self.sources.replace(sources);
        self.arxiv.set_enabled(sources.allows(Provider::Arxiv));

        if Provider::ALL
            .into_iter()
            .filter(|source| source.verifies_pdfs())
            .any(|source| previous.allows(source) && !sources.allows(source))
            && let Some(client) = &self.openalex
        {
            client.cancel_disabled(sources);
        }
    }

    // Inbox coverage shares the arXiv request queue and its rate limit.
    pub fn arxiv(&self) -> &arxiv::Client {
        &self.arxiv
    }

    pub fn submit_arrivals(&self, request: ArrivalRequest) -> Result<(), DiscoveryError> {
        if !self.sources.get().allows(request.filter.provider()) {
            let name = request.filter.provider().name();
            return Err(DiscoveryError::Failed(format!("{name} is disabled")));
        }

        self.openalex
            .as_ref()
            .ok_or("Discovery requires a PDF cache")?
            .submit_arrivals(request)
    }

    pub fn cancel_arrivals(&self) {
        if let Some(client) = &self.openalex {
            client.cancel_arrivals();
        }
    }

    pub fn try_arrivals(&self) -> Option<ArrivalCompletion> {
        self.openalex.as_ref()?.try_arrivals()
    }

    pub fn openalex_quota(&self) -> OpenAlexQuota {
        self.openalex
            .as_ref()
            .map(openalex::Client::quota)
            .unwrap_or_default()
    }

    pub fn submit(&self, request: Request) -> Result<(), Completion> {
        let generation = request.generation;
        let stopped = |_| Completion {
            generation,
            result: Err(DiscoveryError::Unavailable(
                "Discovery worker stopped".into(),
            )),
        };

        let provider = request.query.as_ref().map(|query| query.route().provider());
        if provider.is_some_and(|provider| !self.sources.get().allows(provider)) {
            return Err(Completion {
                generation,
                result: Err("Paper source is disabled".into()),
            });
        }

        if provider.is_some_and(Provider::verifies_pdfs) {
            // Cancel queued work without waiting for the legacy API rate limit.
            let _ = self.arxiv.submit(Request {
                generation,
                query: None,
            });

            let Some(client) = &self.openalex else {
                return Err(Completion {
                    generation,
                    result: Err(DiscoveryError::Unavailable(
                        "Discovery requires a PDF cache".into(),
                    )),
                });
            };

            return client.submit(request).map_err(stopped);
        }

        if let Some(client) = &self.openalex {
            client.cancel();
        }

        self.arxiv.submit(request).map_err(stopped)
    }

    pub fn try_completion(&self) -> Option<Completion> {
        self.arxiv
            .try_completion()
            .or_else(|| self.openalex.as_ref()?.try_completion())
    }
}

impl Client {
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

#[cfg(test)]
mod tests;
