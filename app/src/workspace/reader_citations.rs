mod controls;
mod series;
mod view;

use std::{cell::RefCell, collections::HashMap, time::Duration};

use crate::{
    discovery::{
        CitationAvailability, CitationCompletion, CitationDirection, CitationPage, CitationRequest,
        CitationRow, DiscoveryError, Provider, Sources,
    },
    paper::Paper,
    scrollbar::ListScroll,
};

use super::Workspace;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) visible: bool,
    sources: Option<Sources>,
    readable_only: Option<bool>,
    incoming: bool,
    references: Results,
    cited_by: Results,
    hits: RefCell<Vec<view::Hit>>,
    notice: Option<&'static str>,
}

#[derive(Default)]
struct Results {
    rows: Vec<CitationRow>,
    filtered: Vec<usize>,
    selected: usize,
    scroll: RefCell<ListScroll>,
    provider: Option<Provider>,
    total: Option<usize>,
    cached_age: Option<Duration>,
    next: Option<usize>,
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Initial,
    Deferred,
    Pending(u64),
    Loaded,
    Unsupported(String),
    Failed(String),
}

fn readable(row: &CitationRow) -> bool {
    row.availability == CitationAvailability::Readable && row.paper.id.has_pdf()
}

impl Results {
    fn filter(&mut self, only: bool) {
        let before = self.filtered.get(self.selected).copied();
        self.filtered = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| (!only || readable(row)).then_some(index))
            .collect();
        self.selected = before
            .and_then(|old| self.filtered.iter().position(|index| *index == old))
            .unwrap_or_else(|| self.selected.min(self.filtered.len().saturating_sub(1)));
        self.scroll.get_mut().reveal_selection();
    }

    fn append(&mut self, page: CitationPage, only: bool) {
        let mut positions: HashMap<_, _> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.paper.id.work_id().to_owned(), index))
            .collect();

        for row in page.rows {
            let work = row.paper.id.work_id();
            if let Some(&index) = positions.get(work) {
                if readable(&row) && !readable(&self.rows[index]) {
                    self.rows[index] = row;
                }
            } else {
                positions.insert(work.to_owned(), self.rows.len());
                self.rows.push(row);
            }
        }

        self.provider = Some(page.provider);
        self.total = page.total.or(self.total);
        self.cached_age = self.cached_age.max(page.cached_age);
        self.next = page.next;
        self.state = State::Loaded;
        let first_new = self.filtered.len();
        let follow_tail = self.selected >= first_new;
        self.filter(only);
        if follow_tail {
            self.selected = first_new.min(self.count().saturating_sub(1));
        }
    }

    fn tail_action(&self) -> Option<&'static str> {
        match self.state {
            State::Deferred => Some("Load citations"),
            State::Failed(_) => Some("Retry"),
            State::Loaded if self.next.is_some() => Some("Load more"),
            _ => None,
        }
    }

    fn count(&self) -> usize {
        self.filtered.len() + usize::from(self.tail_action().is_some())
    }

    fn selected_row(&self) -> Option<&CitationRow> {
        self.filtered
            .get(self.selected)
            .map(|index| &self.rows[*index])
    }
}

impl Panel {
    pub(super) fn incoming(&self) -> bool {
        self.incoming
    }

    pub(super) fn restored(sources: Sources, incoming: bool) -> Self {
        let mut panel = Self {
            visible: true,
            sources: Some(sources),
            incoming,
            ..Self::default()
        };
        // Selecting Citations normally submits a provider request on the next poll.
        panel.current_mut().state = State::Deferred;
        panel
    }

    fn current(&self) -> &Results {
        if self.incoming {
            &self.cited_by
        } else {
            &self.references
        }
    }

    fn current_mut(&mut self) -> &mut Results {
        if self.incoming {
            &mut self.cited_by
        } else {
            &mut self.references
        }
    }

    pub(super) fn selected(&self) -> Option<&Paper> {
        self.current().selected_row().map(|row| &row.paper)
    }

    pub(super) fn can_read(&self) -> bool {
        self.current().selected_row().is_some_and(readable)
    }

    fn only(&self) -> bool {
        self.readable_only.unwrap_or(true)
    }

    fn complete(&mut self, completion: CitationCompletion) -> bool {
        if !matches!(self.current().state, State::Pending(id) if id == completion.generation) {
            return false;
        }

        let only = self.only();
        let results = self.current_mut();
        match completion.result {
            Ok(page) => results.append(page, only),
            Err(error) => {
                results.state = State::Failed(match error {
                    DiscoveryError::Unavailable(message) => {
                        format!("Offline or unavailable. {message}")
                    }
                    DiscoveryError::Failed(message) => message,
                });
            }
        }
        self.hits.get_mut().clear();
        true
    }
}

impl Workspace {
    pub(super) fn cancel_reader_citations(&mut self) {
        let results = self.citations.current_mut();
        if matches!(results.state, State::Pending(_)) {
            if let Some(client) = &self.client {
                client.cancel_citations();
            }
            results.state = if results.provider.is_some() {
                State::Loaded
            } else {
                State::Initial
            };
        }
        self.citations.cancel_drag();
        self.citations.hits.get_mut().clear();
    }

    pub(super) fn poll_reader_citations(&mut self) -> bool {
        if !self.showing_citations() || self.browse.is_some() || self.active_document().is_none() {
            self.cancel_reader_citations();
            return false;
        }

        let sources = self.editor_settings.sources;
        if self.citations.sources != Some(sources) {
            self.cancel_reader_citations();
            self.citations.references = Results::default();
            self.citations.cited_by = Results::default();
            self.citations.sources = Some(sources);
        }
        self.citations
            .readable_only
            .get_or_insert(!self.editor_settings.include_without_pdf);

        if self.reader_sidebar_visible() && matches!(self.citations.current().state, State::Initial)
        {
            self.request_citations();
            return true;
        }

        let mut changed = false;
        if let Some(client) = &self.client {
            while let Some(reply) = client.try_citations() {
                changed |= self.citations.complete(reply);
            }
        }
        changed
    }

    fn request_citations(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };
        self.citation_generation += 1;
        let generation = self.citation_generation;
        let request = CitationRequest {
            generation,
            paper: reader.paper.clone(),
            direction: if self.citations.incoming {
                CitationDirection::CitedBy
            } else {
                CitationDirection::References
            },
            page: self.citations.current().next.unwrap_or(1),
        };

        let provider = match request.provider() {
            Ok(provider) => provider,
            Err(_) => {
                self.citations.current_mut().state =
                    State::Unsupported("Citations unavailable for this paper.".into());
                return;
            }
        };
        if !self.editor_settings.sources.allows(provider) {
            let name = provider.name();
            self.citations.current_mut().state =
                State::Unsupported(format!("{name} is disabled in Settings."));
            return;
        }

        self.citations.hits.get_mut().clear();
        self.citations.current_mut().state = State::Pending(generation);
        let result = self
            .discovery_client()
            .map_err(|_| DiscoveryError::from("Could not start citation lookup"))
            .and_then(|client| client.submit_citations(request));
        if let Err(error) = result {
            self.citations.complete(CitationCompletion {
                generation,
                result: Err(error),
            });
        }
    }
}

#[cfg(test)]
mod tests;
