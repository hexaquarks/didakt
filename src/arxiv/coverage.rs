use std::collections::{BTreeMap, BTreeSet};

use reqwest::Url;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::paper::Paper;

use super::{SearchPage, query};

const CHECK_OVERLAP: Duration = Duration::days(3);
const SEARCH_WINDOW: Duration = Duration::days(7);
// arXiv caps results per query. A result set at the cap may have more unseen papers.
const SEARCH_RESULT_CAP: usize = 30_000;

#[derive(Clone, Debug)]
pub struct CoverageRequest {
    pub(crate) check_id: Uuid,
    pub(crate) subject: String,
    pub(crate) follow_id: Uuid,
    pub(crate) followed_at: OffsetDateTime,
    pub(crate) checkpoint: Option<OffsetDateTime>,
    pub(crate) through: OffsetDateTime,
    pub(crate) seed_if_empty: bool,
    pub(crate) include_without_pdf: bool,
}

impl CoverageRequest {
    pub fn subject(&self) -> &str {
        &self.subject
    }

    fn coverage_start(&self) -> OffsetDateTime {
        let previous = self.checkpoint.unwrap_or(self.followed_at);
        utc_minute(previous.saturating_sub(CHECK_OVERLAP))
    }

    pub(crate) fn same_check(&self, other: &Self) -> bool {
        self.subject == other.subject
            && self.follow_id == other.follow_id
            && self.checkpoint == other.checkpoint
    }
}

#[derive(Debug)]
pub struct CoverageCompletion {
    pub request: CoverageRequest,
    pub result: CoverageResult,
}

#[derive(Debug)]
pub enum CoverageResult {
    Progress(Vec<Paper>),
    Complete(Vec<Paper>),
    // Only the normal interval is complete. Keep its hidden metadata
    // separate from the older page so late indexing still counts.
    WithHistory {
        covered: Vec<Paper>,
        history: Vec<Paper>,
    },
    // Daily announcements can supply metadata without proving submitted-date coverage.
    Announcements(Vec<Paper>),
    Limited {
        reason: String,
    },
    Offline(String),
    Failed(String),
}

pub(super) struct CoverageJob {
    pub request: CoverageRequest,
    pub daily_fallback: bool,
    history_before: Option<OffsetDateTime>,
    sent_progress: bool,
    window_start: OffsetDateTime,
    window_end: OffsetDateTime,
    final_minute: OffsetDateTime,
    offset: usize,
    total: Option<usize>,
    overlap_id: Option<String>,
    window_ids: BTreeSet<String>,
    papers: BTreeMap<String, Paper>,
}

impl CoverageJob {
    pub fn new(request: CoverageRequest) -> Self {
        let covered_from = request.coverage_start();
        let final_minute = utc_minute(request.through);
        let oldest = final_minute.saturating_sub(SEARCH_WINDOW);
        let history_before =
            (request.seed_if_empty && covered_from > oldest).then_some(covered_from);
        let window_start = if history_before.is_some() {
            oldest
        } else {
            covered_from
        };
        let window_end = window_start.saturating_add(SEARCH_WINDOW).min(final_minute);

        Self {
            request,
            daily_fallback: false,
            history_before,
            sent_progress: false,
            window_start,
            window_end,
            final_minute,
            offset: 0,
            total: None,
            overlap_id: None,
            window_ids: BTreeSet::new(),
            papers: BTreeMap::new(),
        }
    }

    pub fn url(&self, endpoint: &Url) -> Url {
        query::coverage_page_url(
            endpoint,
            &self.request.subject,
            self.window_start,
            self.window_end,
            self.offset,
        )
    }

    pub fn accept_page(&mut self, mut page: SearchPage) -> Option<CoverageResult> {
        // A very busy week must not prevent checking the ordinary interval.
        if page.total >= SEARCH_RESULT_CAP
            && self.window_end == self.final_minute
            && let Some(start) = self.history_before.take()
        {
            self.window_start = start;
            self.reset_page();
            self.papers.clear();
            return None;
        }

        if let Err(reason) = self.validate_page(&page) {
            return Some(CoverageResult::Limited {
                reason: reason.into(),
            });
        }

        let end_offset = self.offset + page.papers.len();
        if let Some(boundary) = self.history_before {
            // The query is newest first. Once we cross the ordinary interval
            // no later page is needed to finish that interval.
            let recent = page
                .papers
                .iter()
                .take_while(|paper| paper.published_at >= Some(boundary))
                .count();
            if page.papers[recent..]
                .iter()
                .any(|paper| paper.published_at >= Some(boundary))
            {
                return Some(CoverageResult::Limited {
                    reason: "The arXiv response crossed the date boundary out of order".into(),
                });
            }

            if recent < page.papers.len() || end_offset == page.total {
                let history = page.papers.split_off(recent);
                let more = end_offset < page.total;
                return self.finish_seed(page.papers, history, boundary, more);
            }
        }

        self.total = Some(page.total);

        if end_offset < page.total {
            // Ask for the last row again so the next page can verify the boundary.
            self.overlap_id = page
                .papers
                .last()
                .map(|paper| paper.id.work_id().to_owned());
            self.offset = end_offset - 1;
            self.collect_papers(page.papers);
            return None;
        }

        self.collect_papers(page.papers);
        if self.window_ids.len() != page.total {
            return Some(CoverageResult::Limited {
                reason: "The arXiv result set shifted between pages".into(),
            });
        }

        if self.window_end == self.final_minute {
            let papers = std::mem::take(&mut self.papers).into_values().collect();
            return Some(CoverageResult::Complete(papers));
        }

        self.advance_window();

        None
    }

    fn finish_seed(
        &mut self,
        recent: Vec<Paper>,
        history: Vec<Paper>,
        boundary: OffsetDateTime,
        more: bool,
    ) -> Option<CoverageResult> {
        let expected = self.offset + recent.len();
        self.collect_papers(recent);
        if self.window_ids.len() != expected {
            return Some(CoverageResult::Limited {
                reason: "The arXiv result set shifted between pages".into(),
            });
        }

        if self.has_readable_paper() {
            let papers = std::mem::take(&mut self.papers).into_values().collect();
            return Some(CoverageResult::Complete(papers));
        }

        // Hidden recent records can crowd the first readable older paper
        // off a mixed page. Allow the same one-page history budget as before.
        if more
            && !history.is_empty()
            && history.len() < query::MAX_RESULTS
            && !self.request.include_without_pdf
            && !history.iter().any(|paper| paper.id.has_pdf())
        {
            self.window_end = boundary - Duration::MINUTE;
            self.reset_page();
            return None;
        }

        Some(CoverageResult::WithHistory {
            covered: std::mem::take(&mut self.papers).into_values().collect(),
            history,
        })
    }

    fn has_readable_paper(&self) -> bool {
        self.papers
            .values()
            .any(|paper| self.request.include_without_pdf || paper.id.has_pdf())
    }

    pub(super) fn first_results(&mut self) -> Option<CoverageResult> {
        if !self.request.seed_if_empty || self.sent_progress || !self.has_readable_paper() {
            return None;
        }

        // One early write per empty subject. The final result still certifies
        // all pages and applies any papers collected since the first display.
        self.sent_progress = true;
        Some(CoverageResult::Progress(
            self.papers.values().cloned().collect(),
        ))
    }

    fn validate_page(&self, page: &SearchPage) -> Result<(), &'static str> {
        if page.total >= SEARCH_RESULT_CAP {
            return Err("The arXiv search reached its result limit");
        }

        let expected_size = page
            .total
            .saturating_sub(self.offset)
            .min(query::MAX_RESULTS);
        if page.start != self.offset
            || self.total.is_some_and(|total| total != page.total)
            || page.papers.len() != expected_size
        {
            return Err("The arXiv response did not cover the requested page");
        }

        let first_id = page.papers.first().map(|paper| paper.id.work_id());
        if let Some(overlap_id) = self.overlap_id.as_deref()
            && first_id != Some(overlap_id)
        {
            return Err("The arXiv result set shifted between pages");
        }

        for paper in &page.papers {
            let in_subject = paper.categories.contains(&self.request.subject);
            let in_window = paper
                .published_at
                .map(utc_minute)
                .is_some_and(|minute| (self.window_start..=self.window_end).contains(&minute));

            if !in_subject || !in_window {
                return Err("The arXiv response included a paper outside the requested coverage");
            }
        }

        Ok(())
    }

    fn collect_papers(&mut self, papers: Vec<Paper>) {
        for paper in papers {
            let base_id = paper.id.work_id().to_owned();
            self.window_ids.insert(base_id.clone());

            // The upper query minute can include later seconds than this check covers.
            if paper
                .published_at
                .is_some_and(|date| date <= self.request.through)
            {
                self.papers.entry(base_id).or_insert(paper);
            }
        }
    }

    fn advance_window(&mut self) {
        // Search bounds are inclusive. Keep the shared minute on both sides of the seam.
        self.window_start = self.window_end;
        self.window_end = self
            .window_start
            .saturating_add(SEARCH_WINDOW)
            .min(self.final_minute);
        self.reset_page();
    }

    fn reset_page(&mut self) {
        self.offset = 0;
        self.total = None;
        self.overlap_id = None;
        self.window_ids.clear();
    }
}

fn utc_minute(timestamp: OffsetDateTime) -> OffsetDateTime {
    // Unix timestamps use UTC. Euclidean division also rounds pre-epoch times down.
    let seconds_per_minute = Duration::MINUTE.whole_seconds();
    let seconds = timestamp.unix_timestamp().div_euclid(seconds_per_minute) * seconds_per_minute;

    OffsetDateTime::from_unix_timestamp(seconds).expect("minute of a valid UTC timestamp")
}
