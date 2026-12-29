use std::{cmp::Reverse, collections::HashSet, time::Instant};

use super::{Discovery, FeedResults, ListPosition, ListScroll, Paper, Query, Request, Results};
use crate::discovery::{Feed, MAX_RESULTS};

// Bound speculative downloads even on a very tall display.
const MAX_INITIAL_PAPERS: usize = 8;
// Each batch already limits parallel downloads and alternate copies. Cap the
// entire fill too, including pages where every candidate fails verification.
const MAX_FILL_BATCHES: usize = 6;
const VERIFIED_LOOKAHEAD: usize = 2;
const SCROLL_BATCH: usize = 3;
const APPEND_DISTANCE: usize = 5;

#[derive(Clone, Default)]
pub(super) struct Paging {
    pub(super) fetched: Option<Instant>,
    // Count raw entries, including overlaps that are removed from the visible list.
    next: Option<usize>,
    // Only this prefix has been seen since the latest first-page refresh.
    confirmed: usize,
    buffered: Option<Vec<Paper>>,
    approaching: bool,
    pub(super) verified: bool,
    batches: usize,
    added_in_batch: bool,
    // Raw provider positions travel with cached and interrupted batches.
    verified_order: Vec<(Reverse<Option<usize>>, usize)>,
    navigation_end: usize,
    pub(super) failure: Option<String>,
}

impl Paging {
    pub(super) fn first(count: usize, last: bool) -> Self {
        Self {
            fetched: Some(Instant::now()),
            next: next_offset(0, count, last),
            confirmed: count,
            batches: 1,
            ..Self::default()
        }
    }
}

pub(super) enum Fetch {
    Initial,
    Resume,
    Refresh,
    Next,
}

impl Discovery {
    pub(super) fn loading_more_papers(&self) -> bool {
        matches!(self.pending, Some(Fetch::Next)) && !self.rows_ready
    }

    pub(super) fn request(&mut self, fetch: Option<(Fetch, Query)>) {
        self.rows_ready = false;
        self.checking_pdfs.clear();
        self.generation += 1;
        let (pending, query) = fetch.unzip();
        self.pending = pending;
        self.update = Some(Request {
            generation: self.generation,
            query,
        });
    }

    pub(super) fn load_first_page(&mut self, mut papers: Vec<Paper>, last: bool) {
        let raw_count = papers.len();
        papers.retain(|paper| self.include_without_pdf || paper.id.has_pdf());
        if self.active_query.as_ref().is_some_and(Query::is_regular) {
            self.paging = Paging::first(raw_count, last);
            remove_duplicates(&[], &mut papers);
            self.paging.confirmed = papers.len();
        }

        self.results = Results::Loaded {
            papers: papers.into(),
            announcements: false,
        };
        self.save_favorite();
        self.prefetch();
    }

    pub(super) fn finish_verification(&mut self, next: Option<usize>) {
        self.paging.verified = true;
        let start = self.paging.next.unwrap_or_default();
        self.paging.next = next.filter(|&offset| offset > start);

        // An empty page or a batch of duplicates can advance the raw offset
        // without adding a row. Keep scanning only while the fill has budget.
        if self.paging.added_in_batch || self.can_fill_verified() {
            return;
        }

        if self.include_without_pdf {
            if self.selected_paper().is_none() {
                self.results = Results::Failed("No papers in this group of results.".into());
            } else if self.has_more() {
                self.paging.failure = Some("No new papers in this group of results.".into());
            }
        } else if self.selected_paper().is_none() {
            self.results = Results::Failed("No readable PDF in this group of results.".into());
        } else if self.has_more() {
            self.paging.failure = Some("No new readable PDF in this group of results.".into());
        }
    }

    pub(super) fn retry_page(&mut self) {
        self.paging.failure = None;
        self.paging.batches = 0;

        if self.paging.verified && self.selected_paper().is_none() {
            self.results = Results::Loading;
        }

        self.prefetch();
    }

    pub(super) fn has_more(&self) -> bool {
        self.paging.next.is_some()
    }

    pub(super) fn add_checking(&mut self, rank: usize, paper: Paper) -> bool {
        let id = paper.id.clone();
        if !self.add_readable(rank, paper) {
            return false;
        }

        self.checking_pdfs.insert(id);
        true
    }

    pub(super) fn add_readable(&mut self, rank: usize, paper: Paper) -> bool {
        if !self.include_without_pdf && !paper.id.has_pdf() {
            return false;
        }

        // More verified papers can arrive before the final raw page offset.
        self.pending = Some(Fetch::Next);

        let mut papers = match &mut self.results {
            Results::Loaded { papers, .. } => {
                let existing = papers
                    .iter()
                    .position(|old| old.id.work_id() == paper.id.work_id());
                if let Some(index) = existing {
                    // A restored query keeps its provisional row but has no active retry.
                    // Only the same provider result can complete that row.
                    let old = &papers[index];
                    let same_rank = self
                        .paging
                        .verified_order
                        .get(index)
                        .is_some_and(|&(_, previous)| previous == rank);
                    if !same_rank || old.id.has_pdf() || !old.pdf_check_failed {
                        return false;
                    }

                    self.checking_pdfs.remove(&old.id);
                    std::sync::Arc::make_mut(papers)[index] = paper;
                    self.paging.added_in_batch = true;
                    return true;
                }

                papers.to_vec()
            }
            _ => Vec::new(),
        };

        // Only advance the raw offset after the whole batch completes.
        // An interrupted batch can then resume without losing slow copies.
        self.paging.next.get_or_insert(0);
        self.paging.verified = true;
        self.paging.added_in_batch = true;

        // Show fast copies immediately. If a higher result arrives later,
        // keep the selected work and any scrolled viewport anchored to it.
        let most_cited = self
            .active_query
            .as_ref()
            .is_some_and(|query| query.feed == Feed::MostCited);
        let count = if most_cited {
            paper
                .publication
                .as_ref()
                .and_then(|info| info.cited_by_count)
        } else {
            None
        };

        // Known counts descend (including zero before unknown). Provider rank breaks ties.
        let order = (Reverse(count), rank);
        let at = self
            .paging
            .verified_order
            .partition_point(|&old| old <= order);
        self.paging.verified_order.insert(at, order);

        if at < papers.len() && at <= self.result_cursor {
            self.result_cursor += 1;
        }

        self.hits.get_mut().papers.scroll.record_inserted(at);
        papers.insert(at, paper);
        self.paging.confirmed = papers.len();
        self.results = Results::Loaded {
            papers: papers.into(),
            announcements: false,
        };
        true
    }

    pub(super) fn begin_verification(&mut self) -> Option<usize> {
        self.paging.batches += 1;
        self.paging.added_in_batch = false;

        let capacity = self.hits.borrow().paper_capacity;
        if capacity == 0 {
            return None;
        }

        // Estimate the first batch only. Subsequent batches use the rendered list.
        if self.paging.batches == 1 && self.paging.confirmed == 0 {
            Some(capacity.min(MAX_INITIAL_PAPERS))
        } else {
            Some(SCROLL_BATCH)
        }
    }

    fn can_fill_verified(&self) -> bool {
        self.paging.verified
            && self.has_more()
            && self.paging.failure.is_none()
            && self.paging.batches < MAX_FILL_BATCHES
    }

    pub(in crate::workspace) fn fill_verified(&mut self) {
        if !self.can_fill_verified() || self.pending.is_some() || self.update.is_some() {
            return;
        }

        // Hit areas reflect the final width, wrapped titles, preview and footer.
        // A redraw after a resize or a streamed batch can expose the tail again.
        let panel = &self.hits.get_mut().papers;
        let needs_more = match &self.results {
            Results::Loading => true,
            Results::Loaded { .. } => panel
                .choices
                .last()
                .is_some_and(|last| last.index + 1 + VERIFIED_LOOKAHEAD >= self.paging.confirmed),
            _ => false,
        };

        if needs_more {
            self.prefetch();
        }
    }

    pub(super) fn prefetch(&mut self) {
        if self.pending.is_some() || self.paging.buffered.is_some() {
            return;
        }
        if self.paging.failure.is_some() {
            return;
        }

        if let (Some(start), Some(query)) = (self.paging.next, &self.active_query) {
            self.request(Some((Fetch::Next, query.page(start))));
        }
    }

    pub(super) fn approach_end(&mut self, end: usize) {
        if self.paging.confirmed == 0 {
            return;
        }

        if self.paging.verified {
            // Repeated events at the same edge must not renew a failed scan.
            if end <= self.paging.navigation_end || self.paging.failure.is_some() {
                return;
            }

            self.paging.navigation_end = end;
            self.paging.batches = 0;

            if end + VERIFIED_LOOKAHEAD >= self.paging.confirmed {
                self.prefetch();
            }
            return;
        }

        self.paging.approaching = end >= self.paging.confirmed.saturating_sub(APPEND_DISTANCE);
        // A failed page leaves the offset intact. Retry only on another navigation.
        if self.paging.approaching && !self.append_buffer() {
            self.prefetch();
        }
    }

    pub(super) fn finish_page(&mut self, result: Result<FeedResults, String>) -> bool {
        if self.paging.verified {
            match result {
                Ok(FeedResults::CheckingPdf { rank, paper }) => {
                    return self.add_checking(rank, *paper);
                }
                Ok(FeedResults::Readable { rank, paper }) => {
                    return self.add_readable(rank, *paper);
                }
                Ok(FeedResults::Verified { next } | FeedResults::Skipped { next }) => {
                    self.finish_verification(next);
                }
                Err(reason) if self.selected_paper().is_some() => {
                    self.paging.failure = Some(reason)
                }
                Err(reason) => self.results = Results::Failed(reason),
                _ => return false,
            }
            return true;
        }

        let (Some(start), Results::Loaded { papers, .. }) = (self.paging.next, &self.results)
        else {
            return false;
        };
        let (mut incoming, last) = match result {
            Ok(FeedResults::Papers(page)) => (page, false),
            Ok(FeedResults::LastPage(page)) => (page, true),
            Err(reason) if self.paging.confirmed == 0 => {
                self.paging.failure = Some(reason);
                return true;
            }
            _ => return false,
        };

        self.paging.next = next_offset(start, incoming.len(), last);
        incoming.retain(|paper| self.include_without_pdf || paper.id.has_pdf());
        remove_duplicates(&papers[..self.paging.confirmed], &mut incoming);
        if incoming.is_empty() {
            if self.paging.next.is_none() && self.paging.confirmed < papers.len() {
                // The server reached the end before the retained papers reappeared.
                self.insert_page(self.paging.confirmed, incoming);
                return true;
            }

            // With no confirmed rows there is no navigation event to request another page.
            if self.paging.confirmed == 0 && self.has_more() {
                self.paging.batches += 1;
                if self.paging.batches >= MAX_FILL_BATCHES {
                    self.paging.failure = Some("No readable PDF in this group of results.".into());
                } else {
                    self.prefetch();
                }

                return true;
            }

            // A full overlap advances the offset, but wait for input before trying again.
            return false;
        }

        self.paging.buffered = Some(incoming);
        (self.paging.confirmed == 0 || self.paging.approaching) && self.append_buffer()
    }

    fn append_buffer(&mut self) -> bool {
        let Some(incoming) = self.paging.buffered.take() else {
            return false;
        };

        self.insert_page(self.paging.confirmed, incoming);
        self.paging.approaching = false;
        self.prefetch();
        true
    }

    pub(super) fn refresh_page(&mut self, mut fresh: Vec<Paper>, last: bool) {
        let count = fresh.len();
        let approaching = self.paging.approaching;
        self.paging = Paging::first(count, last);
        self.paging.approaching = approaching;
        fresh.retain(|paper| self.include_without_pdf || paper.id.has_pdf());
        remove_duplicates(&[], &mut fresh);
        self.insert_page(0, fresh);
        self.save_favorite();
        self.prefetch();
    }

    // Cached papers keep the reader's place, but never count towards an API offset.
    // Insert each page ahead of the unverified tail and move both anchors by ID.
    fn insert_page(&mut self, at: usize, page: Vec<Paper>) {
        let Results::Loaded { papers, .. } = &self.results else {
            return;
        };

        let mut combined = papers[..at].to_vec();
        combined.extend(page);
        self.paging.confirmed = combined.len();
        if self.paging.next.is_some() && at < papers.len() {
            let mut tail = papers[at..].to_vec();
            remove_duplicates(&combined, &mut tail);
            combined.extend(tail);
        }

        let locate = |paper: &Paper| combined.iter().position(|item| item.id == paper.id);
        let selected = papers.get(self.result_cursor).and_then(locate);
        let top = self.hits.get_mut().papers.scroll.position();
        let record = papers.get(top.record).and_then(locate);

        self.result_cursor =
            selected.unwrap_or_else(|| self.result_cursor.min(combined.len().saturating_sub(1)));
        let scroll = &mut self.hits.get_mut().papers.scroll;
        if let Some(record) = record {
            if record != top.record {
                *scroll = ListScroll::at(ListPosition { record, ..top });
            }
        } else {
            *scroll = ListScroll::default();
        }

        self.results = Results::Loaded {
            papers: combined.into(),
            announcements: false,
        };
        if selected.is_none() {
            self.close_details();
        }
    }
}

fn next_offset(start: usize, count: usize, last: bool) -> Option<usize> {
    (!last && count == MAX_RESULTS).then_some(start + count)
}

fn remove_duplicates(existing: &[Paper], incoming: &mut Vec<Paper>) {
    let mut seen: HashSet<_> = existing.iter().map(|paper| paper.id.clone()).collect();
    incoming.retain(|paper| seen.insert(paper.id.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arxiv::parse_feed;
    use crate::discovery::{Completion, OpenAlexFilter, Route};
    use crate::paper::PaperId;
    use crate::workspace::discovery::mouse::ChoiceHit;

    fn filtered_page() -> FeedResults {
        let mut record = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);
        record.id = PaperId::ArxivRecord {
            submission: record.id.work_id().to_owned(),
            version: record.id.version().unwrap(),
        };
        record.pdf_url.clear();
        FeedResults::Papers(vec![record; MAX_RESULTS])
    }

    #[test]
    fn filtered_arxiv_pages_reach_the_first_readable_result_without_navigation() {
        for skipped in [1, 2] {
            let mut browse = Discovery::default();
            browse.open_recent_subject("cs.AI");
            for page in 0..skipped {
                let request = browse.take_update().unwrap();
                assert_eq!(request.query.unwrap().start, page * MAX_RESULTS);
                browse.finish(Completion {
                    generation: request.generation,
                    result: Ok(filtered_page()),
                });
                assert!(browse.selected_paper().is_none());
            }

            let request = browse.take_update().unwrap();
            assert_eq!(request.query.unwrap().start, skipped * MAX_RESULTS);
            let papers =
                parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml")).unwrap();
            let first = papers[0].clone();
            assert!(browse.finish(Completion {
                generation: request.generation,
                result: Ok(FeedResults::LastPage(papers)),
            }));
            assert_eq!(browse.selected_paper(), Some(&first));
            assert!(!browse.has_more());
            assert!(browse.take_update().is_none());
        }
    }

    #[test]
    fn empty_arxiv_scan_is_bounded_and_retries_the_same_offset_after_failure() {
        let mut browse = Discovery::default();
        browse.open_recent_subject("cs.AI");
        for _ in 0..MAX_FILL_BATCHES {
            let request = browse.take_update().unwrap();
            browse.finish(Completion {
                generation: request.generation,
                result: Ok(filtered_page()),
            });
        }
        assert!(browse.can_retry());
        assert!(browse.take_update().is_none());

        browse.retry_page();
        let request = browse.take_update().unwrap();
        assert_eq!(
            request.query.as_ref().unwrap().start,
            MAX_FILL_BATCHES * MAX_RESULTS
        );
        browse.finish(Completion {
            generation: request.generation,
            result: Err("Offline".into()),
        });
        assert_eq!(browse.page_error(), Some("Offline"));

        browse.retry_page();
        let retry = browse.take_update().unwrap();
        assert_eq!(retry.query, request.query);
        browse.finish(Completion {
            generation: retry.generation,
            result: Ok(FeedResults::LastPage(Vec::new())),
        });
        assert!(!browse.can_retry());
        assert!(!browse.has_more());
        assert!(browse.take_update().is_none());
    }

    #[test]
    fn retry_finishes_in_place_and_a_late_reply_cannot_change_a_new_query() {
        let mut browse = Discovery {
            include_without_pdf: true,
            ..Discovery::default()
        };
        let query = Query::new(Route::OpenAlex(None), "birds").unwrap();
        browse.request(Some((Fetch::Initial, query)));
        let generation = browse.take_update().unwrap().generation;

        let mut paper = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);
        paper.id = PaperId::record("W123").unwrap();
        paper.pdf_check_failed = true;
        paper.pdf_url.clear();
        let checking = |paper| Completion {
            generation,
            result: Ok(FeedResults::CheckingPdf {
                rank: 0,
                paper: Box::new(paper),
            }),
        };
        assert!(browse.finish(checking(paper.clone())));
        assert!(browse.checking_pdf(&paper));

        let mut readable = paper.clone();
        readable.id = PaperId::openalex("W123", &blake3::hash(b"copy").to_hex()).unwrap();
        readable.pdf_check_failed = false;
        let result = || Completion {
            generation,
            result: Ok(FeedResults::Readable {
                rank: 0,
                paper: Box::new(readable.clone()),
            }),
        };
        assert!(browse.finish(result()));
        assert_eq!(browse.selected_paper(), Some(&readable));
        assert_eq!(browse.paging.verified_order.len(), 1);
        assert!(!browse.checking_pdf(&paper));

        assert!(browse.finish(Completion {
            generation,
            result: Ok(FeedResults::Verified { next: None }),
        }));
        assert!(browse.pending.is_none());
        assert!(!browse.has_more());

        browse.request(None);
        assert!(!browse.finish(checking(paper)));
        assert!(!browse.finish(result()));
    }

    #[test]
    fn returning_to_an_interrupted_query_promotes_the_recovered_pdf_in_place() {
        for retry_again in [false, true] {
            check_resumed_pdf(retry_again);
        }
    }

    fn check_resumed_pdf(retry_again: bool) {
        let mut query = Query::new(Route::OpenAlex(None), "birds").unwrap();
        query.include_without_pdf = true;
        let mut browse = Discovery {
            active_query: Some(query.clone()),
            include_without_pdf: true,
            ..Discovery::default()
        };
        browse.request(Some((Fetch::Initial, query.clone())));
        let initial = browse.take_update().unwrap();
        let mut paper = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);
        paper.id = PaperId::record("W42").unwrap();
        paper.pdf_check_failed = true;
        paper.pdf_url.clear();
        let checking = |generation| Completion {
            generation,
            result: Ok(FeedResults::CheckingPdf {
                rank: 0,
                paper: Box::new(paper.clone()),
            }),
        };
        assert!(browse.finish(checking(initial.generation)));

        browse.remember_query();
        browse.request(None);
        browse.take_update();
        browse.results = Results::Idle;
        assert!(browse.restore_query(&query));
        browse.prefetch();
        let resumed = browse.take_update().unwrap();
        assert!(!browse.finish(checking(initial.generation)));
        if retry_again {
            assert!(browse.finish(checking(resumed.generation)));
            assert!(browse.checking_pdf(&paper));
        }

        let mut recovered = paper.clone();
        recovered.id = PaperId::openalex("W42", &blake3::hash(b"restored").to_hex()).unwrap();
        recovered.pdf_check_failed = false;
        assert!(browse.finish(Completion {
            generation: resumed.generation,
            result: Ok(FeedResults::Readable {
                rank: 0,
                paper: Box::new(recovered.clone())
            }),
        }));
        assert_eq!(browse.selected_paper(), Some(&recovered));
        assert_eq!(browse.paging.verified_order.len(), 1);
        assert!(!browse.checking_pdf(&paper));
    }

    #[test]
    fn verified_results_stream_in_place_and_ignore_stale_completions() {
        let mut browse = Discovery::default();
        let query = Query::new(Route::OpenAlex(Some(OpenAlexFilter::Domain("1"))), "").unwrap();
        browse.active_query = Some(query.clone());
        browse.hits.get_mut().paper_capacity = 50;
        browse.request(Some((Fetch::Initial, query)));

        let request = browse.take_update().unwrap();
        let target = request.query.unwrap().verification_target;
        assert_eq!(target, Some(MAX_INITIAL_PAPERS));

        let mut paper = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);
        let digest = blake3::hash(b"edition").to_hex();
        paper.id = PaperId::openalex("W123", &digest).unwrap();
        let first = paper.clone();
        let readable = |rank, paper| Completion {
            generation: request.generation,
            result: Ok(FeedResults::Readable {
                rank,
                paper: Box::new(paper),
            }),
        };

        assert!(browse.finish(readable(MAX_RESULTS - 1, first.clone())));
        assert!(!browse.finish(readable(MAX_RESULTS - 1, first.clone())));
        browse.approach_end(1);
        assert!(browse.take_update().is_none());

        paper.id = PaperId::openalex("W456", &digest).unwrap();
        assert!(browse.finish(readable(0, paper.clone())));
        assert_eq!(browse.selected_paper(), Some(&first));
        assert_eq!(browse.result_cursor, 1);
        assert_eq!(
            browse.paging.verified_order,
            [(Reverse(None), 0), (Reverse(None), MAX_RESULTS - 1)]
        );
        assert_eq!(browse.paging.confirmed, 2);
        assert!(browse.finish(Completion {
            generation: request.generation,
            result: Ok(FeedResults::Verified {
                next: Some(MAX_RESULTS)
            }),
        }));
        browse.resume_query();
        assert!(browse.take_update().is_none());

        browse.approach_end(2);
        let pending = browse.take_update().unwrap();
        let next = pending.query.unwrap();
        assert_eq!(
            next.route(),
            Route::OpenAlex(Some(OpenAlexFilter::Domain("1")))
        );
        assert_eq!(next.start, MAX_RESULTS);
        assert_eq!(next.verification_target, Some(SCROLL_BATCH));

        // The middle copy fails, and the last copy finishes first.
        for (rank, work) in [(MAX_RESULTS + 2, "W789"), (MAX_RESULTS, "W567")] {
            let mut next_paper = paper.clone();
            next_paper.id = PaperId::openalex(work, &digest).unwrap();
            assert!(browse.finish(Completion {
                generation: pending.generation,
                result: Ok(FeedResults::Readable {
                    rank,
                    paper: Box::new(next_paper),
                }),
            }));
        }

        let Results::Loaded { papers, .. } = &browse.results else {
            panic!("expected verified papers");
        };
        let ids: Vec<_> = papers.iter().map(|paper| paper.id.work_id()).collect();
        assert_eq!(ids, ["W456", "W123", "W567", "W789"]);
        assert_eq!(browse.selected_paper(), Some(&first));

        browse.request(None);
        assert!(!browse.finish(Completion {
            generation: pending.generation,
            result: Ok(FeedResults::Readable {
                rank: 0,
                paper: Box::new(paper)
            }),
        }));
        assert_eq!(browse.selected_paper(), Some(&first));
        assert!(browse.pending.is_none());
    }

    #[test]
    fn an_empty_last_page_after_skips_leaves_loading_and_allows_retry() {
        let mut browse = Discovery::default();
        browse.open_recent_subject("dec.GDS");
        let first = browse.take_update().unwrap();

        browse.finish(Completion {
            generation: first.generation,
            result: Ok(FeedResults::Skipped { next: Some(25) }),
        });
        browse.fill_verified();
        let last = browse.take_update().unwrap();

        browse.finish(Completion {
            generation: last.generation,
            result: Ok(FeedResults::Verified { next: None }),
        });
        browse.fill_verified();
        assert!(browse.can_retry());
        assert!(!browse.has_more());
        assert!(browse.take_update().is_none());
    }

    #[test]
    fn duplicate_only_batches_leave_a_continuation_after_the_automatic_limit() {
        let mut browse = Discovery::default();
        browse.open_recent_subject("dec.GDS");
        let first = browse.take_update().unwrap();
        let paper = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);

        browse.finish(Completion {
            generation: first.generation,
            result: Ok(FeedResults::Readable {
                rank: 0,
                paper: Box::new(paper.clone()),
            }),
        });
        browse.finish(Completion {
            generation: first.generation,
            result: Ok(FeedResults::Verified { next: Some(1) }),
        });

        browse.hits.get_mut().papers.choices.push(ChoiceHit {
            area: ratatui::layout::Rect::new(0, 0, 20, 2),
            index: 0,
            first_line_visible: true,
        });
        browse.approach_end(1);

        for offset in 1..=MAX_FILL_BATCHES {
            let request = browse.take_update().unwrap();
            assert!(!browse.finish(Completion {
                generation: request.generation,
                result: Ok(FeedResults::Readable {
                    rank: 0,
                    paper: Box::new(paper.clone())
                }),
            }));

            browse.finish(Completion {
                generation: request.generation,
                result: Ok(FeedResults::Verified {
                    next: Some(offset + 1),
                }),
            });
            browse.approach_end(1);
            browse.fill_verified();
        }

        assert!(browse.can_retry());
        assert!(browse.take_update().is_none());

        browse.retry_page();
        let retry = browse.take_update().unwrap();
        assert_eq!(retry.query.unwrap().start, MAX_FILL_BATCHES + 1);
    }

    #[test]
    fn dead_links_advance_and_quota_errors_keep_the_last_readable_selection() {
        let mut browse = Discovery::default();
        let query = Query::new(Route::OpenAlex(Some(OpenAlexFilter::Topic("T11958"))), "").unwrap();
        browse.active_query = Some(query.clone());
        browse.results = Results::Loading;
        browse.request(Some((Fetch::Initial, query.clone())));

        for offset in 1..=MAX_FILL_BATCHES {
            let request = browse.take_update().unwrap();
            assert_eq!(request.query.unwrap().start, offset - 1);

            browse.finish(Completion {
                generation: request.generation,
                result: Ok(FeedResults::Skipped { next: Some(offset) }),
            });
            browse.fill_verified();
        }

        let skipped = MAX_FILL_BATCHES;
        assert!(browse.can_retry());
        assert!(browse.take_update().is_none());

        browse.retry_page();
        let request = browse.take_update().unwrap();
        assert_eq!(request.query, Some(query.page(skipped)));

        let mut paper = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);
        let digest = blake3::hash(b"edition").to_hex();
        paper.id = PaperId::openalex("W123", &digest).unwrap();
        let next = skipped + 1;
        browse.finish(Completion {
            generation: request.generation,
            result: Ok(FeedResults::Readable {
                rank: 0,
                paper: Box::new(paper.clone()),
            }),
        });
        assert_eq!(browse.selected_paper(), Some(&paper));
        assert!(browse.take_update().is_none());

        browse.finish(Completion {
            generation: request.generation,
            result: Ok(FeedResults::Verified { next: Some(next) }),
        });

        browse.approach_end(1);
        let request = browse.take_update().unwrap();
        assert_eq!(request.query, Some(query.page(next)));
        browse.finish(Completion {
            generation: request.generation,
            result: Err("Search limit reached".into()),
        });
        assert_eq!(browse.selected_paper(), Some(&paper));
        assert_eq!(browse.page_error(), Some("Search limit reached"));

        browse.fill_verified();
        assert!(browse.take_update().is_none());

        browse.approach_end(1);
        assert!(browse.take_update().is_none());

        browse.retry_page();
        let retry = browse.take_update().unwrap();
        assert_eq!(retry.query, Some(query.page(next)));

        // A repeated raw offset must not enqueue the same verification again.
        browse.finish(Completion {
            generation: retry.generation,
            result: Ok(FeedResults::Skipped { next: Some(next) }),
        });
        assert!(!browse.has_more());
        assert_eq!(browse.selected_paper(), Some(&paper));
    }
}

#[cfg(test)]
mod most_cited_tests {
    use super::super::{Action, Discovery, Fetch, Pane, Results};
    use crate::arxiv::parse_feed;
    use crate::discovery::{Completion, Feed, FeedResults, PublicationWindow, Query, Route};
    use crate::paper::{Paper, PaperId, Publication};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn edition(route: Route, number: usize, bytes: &[u8]) -> PaperId {
        let digest = blake3::hash(bytes).to_hex();
        match route {
            Route::OpenAlex(_) => PaperId::openalex(&format!("W{number}"), &digest).unwrap(),
            Route::EuropePmc(_) => {
                PaperId::europe_pmc(&format!("PMC{number}"), std::num::NonZeroU32::MIN, &digest)
                    .unwrap()
            }
            _ => unreachable!(),
        }
    }

    fn row(route: Route, number: usize, count: Option<usize>) -> Paper {
        let mut paper = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
            .unwrap()
            .remove(0);
        paper.id = edition(route, number, b"first");
        paper.publication = Some(Box::new(Publication {
            cited_by_count: count,
            ..Publication::default()
        }));
        paper.published_at = None;
        paper
    }

    fn reply(browse: &mut Discovery, generation: u64, rank: usize, paper: Paper) {
        let result = FeedResults::Readable {
            rank,
            paper: Box::new(paper),
        };
        browse.finish(Completion {
            generation,
            result: Ok(result),
        });
    }

    fn check_pages(route: Route, split: bool) {
        let query = Query::for_feed(
            route,
            "",
            Feed::MostCited,
            PublicationWindow::Any,
            time::Date::from_ordinal_date(2026, 1).unwrap(),
        )
        .unwrap();

        let mut browse = Discovery {
            feed: Feed::MostCited,
            pane: Pane::Papers,
            active_query: Some(query.clone()),
            ..Discovery::default()
        };
        browse.request(Some((Fetch::Initial, query)));

        let first = browse.take_update().unwrap().generation;
        let selected = row(route, 102, Some(2));
        reply(&mut browse, first, 0, row(route, 101, Some(10)));
        reply(&mut browse, first, 1, selected.clone());

        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
        if split {
            assert!(browse.finish(Completion {
                generation: first,
                result: Ok(FeedResults::Verified { next: Some(25) }),
            }));
        }
        assert!(browse.handle_key(press(KeyCode::Down)).is_none());
        assert_eq!(browse.selected_paper(), Some(&selected));

        let (generation, start) = if split {
            let next = browse.take_update().unwrap();
            let query = next.query.unwrap();
            assert_eq!(query.route(), route);
            assert_eq!(query.feed, Feed::MostCited);
            assert_eq!(query.start, 25);
            (next.generation, query.start)
        } else {
            (first, 2)
        };

        reply(&mut browse, generation, start, row(route, 103, Some(30)));
        reply(&mut browse, generation, start + 1, row(route, 104, None));
        reply(&mut browse, generation, start + 2, row(route, 105, Some(0)));

        let mut duplicate = selected.clone();
        duplicate.publication.as_mut().unwrap().cited_by_count = Some(40);
        reply(&mut browse, generation, start + 3, duplicate.clone());

        duplicate.id = edition(route, 102, b"other edition");
        reply(&mut browse, generation, start + 4, duplicate);
        assert!(browse.finish(Completion {
            generation,
            result: Ok(FeedResults::Verified { next: None }),
        }));

        let Results::Loaded { papers, .. } = &browse.results else {
            panic!("expected loaded results");
        };
        let counts: Vec<_> = papers
            .iter()
            .map(|paper| paper.publication.as_ref().unwrap().cited_by_count)
            .collect();
        assert_eq!(counts, [Some(30), Some(10), Some(2), Some(0), None]);
        assert_eq!(browse.selected_paper(), Some(&selected));

        let Some(Action::OpenPaper(opened)) = browse.handle_key(press(KeyCode::Enter)) else {
            panic!("expected Enter to open the selected edition");
        };
        assert_eq!(opened.id, selected.id);
    }

    #[test]
    fn most_cited_orders_loaded_editions_without_moving_selection() {
        for route in [Route::OpenAlex(None), Route::EuropePmc(None)] {
            check_pages(route, false);
            check_pages(route, true);
        }
    }
}
