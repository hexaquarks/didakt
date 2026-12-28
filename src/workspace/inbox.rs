mod arrivals;
mod feed;
pub(super) mod picker;
mod preview;
pub(super) mod routes;
pub(super) mod session;
pub mod store;
pub(super) mod view;

use std::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};

use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use crate::{
    arxiv::{CoverageCompletion, CoverageRequest, CoverageResult},
    discovery::{Provider, Sources},
    paper::Paper,
};

#[derive(Default, Deserialize, Serialize)]
pub struct InboxState {
    // Only the UI projects the store. The worker always edits the complete profile.
    #[serde(skip)]
    include_without_pdf: bool,
    #[serde(skip)]
    sources: crate::discovery::Sources,
    #[serde(skip)]
    paused: BTreeMap<String, Follow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    viewed_arxiv: Option<OffsetDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    viewed_openalex: Option<OffsetDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    viewed_doaj: Option<OffsetDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    viewed_europe_pmc: Option<OffsetDateTime>,
    follows: BTreeMap<String, Follow>,
    events: BTreeMap<String, InboxEvent>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    retired_works: VecDeque<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_viewed_arrival: Option<OffsetDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected_work: Option<String>,
    // None follows future stars. An explicit selection never grows automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject_filter: Option<BTreeSet<String>>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EventId {
    NewPaper(String),
}

#[derive(Deserialize, Serialize)]
struct Follow {
    #[serde(default)]
    include_without_pdf: bool,
    id: Uuid,
    followed_at: OffsetDateTime,
    checkpoint: Option<OffsetDateTime>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    history_checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cursor: Option<arrivals::Cursor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sample: Option<crate::openalex::inbox::Sample>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pending_unread: BTreeMap<String, Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed_at: Option<OffsetDateTime>,
}

#[derive(Deserialize, Serialize)]
pub struct InboxEvent {
    pub paper: Paper,
    pub subjects: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    announcement_subjects: BTreeSet<String>,
    pub observed_at: OffsetDateTime,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    history_sample: bool,
    pub read_state: ReadState,
    // A PDF-only visit can skip older metadata records in the same edition.
    #[serde(default)]
    seen_in_pdf_view: bool,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
pub enum ReadState {
    Baseline,
    Unread,
    Read,
}

impl InboxEvent {
    pub fn is_read(&self) -> bool {
        self.read_state != ReadState::Unread
    }

    pub fn event_time(&self) -> OffsetDateTime {
        self.paper.discovery_time().unwrap_or(self.observed_at)
    }

    fn arrival_date(&self) -> Date {
        self.observed_at.to_offset(UtcOffset::UTC).date()
    }

    fn feed_date(&self) -> Date {
        if self.history_sample || self.verified_external() {
            self.event_time().to_offset(UtcOffset::UTC).date()
        } else {
            self.arrival_date()
        }
    }

    fn provider(&self) -> Provider {
        use crate::paper::PaperId;

        match &self.paper.id {
            PaperId::Record { record_id } if record_id.starts_with('W') => Provider::OpenAlex,
            PaperId::Doaj { .. } => Provider::Doaj,
            PaperId::Record { .. } | PaperId::EuropePmc { .. } => Provider::EuropePmc,
            PaperId::OpenAlex { .. } => Provider::OpenAlex,
            PaperId::ArxivRecord { .. } | PaperId::Arxiv { .. } => Provider::Arxiv,
        }
    }

    fn merge_metadata(&mut self, paper: Paper, complete: bool) {
        // An announcement has no publication date and synthesizes its PDF URL.
        // Only indexed metadata can correct that guess or supply a missing link.
        let announcement_only = self.paper.published_at.is_none() && self.subjects.is_empty();
        if complete
            && self.paper.id.version() == paper.id.version()
            && self.paper.id.has_pdf() != paper.id.has_pdf()
            && (announcement_only || paper.id.has_pdf())
        {
            self.paper = paper;
            return;
        }
        if self.paper.id != paper.id {
            return;
        }

        if self.paper.published_at.is_none() {
            self.paper.published_at = paper.published_at;
        }

        self.paper.fill_missing_publication(paper.publication);

        if complete {
            if self.paper.authors.is_empty() {
                self.paper.authors = paper.authors;
            }
            if self.paper.summary.is_empty() {
                self.paper.summary = paper.summary;
            }
            for category in paper.categories {
                if !self.paper.categories.contains(&category) {
                    self.paper.categories.push(category);
                }
            }
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum RefreshStatus {
    InProgress,
    Complete,
    Limited(String),
    Offline(String),
    Failed(String),
    Stale,
}

// A refresh can assign a PMCID while edits for the MED record are still queued.
fn event_key<'a>(events: &'a BTreeMap<String, InboxEvent>, work: &str) -> Option<&'a String> {
    if let Some((key, _)) = events.get_key_value(work) {
        return Some(key);
    }
    if !work.starts_with("MED") {
        return None;
    }

    events
        .iter()
        .find_map(|(key, event)| (event.paper.medline_id() == Some(work)).then_some(key))
}

impl InboxState {
    pub fn follow(&mut self, subject: &str, followed_at: OffsetDateTime) {
        self.follows
            .entry(subject.to_owned())
            .or_insert_with(|| Follow {
                include_without_pdf: false,
                id: Uuid::new_v4(),
                followed_at,
                checkpoint: None,
                history_checked: false,
                cursor: None,
                sample: None,
                pending_unread: BTreeMap::new(),
                failed_at: None,
            });
    }

    pub fn unfollow(&mut self, subject: &str) {
        self.follows.remove(subject);
    }

    pub fn checkpoint(&self, subject: &str) -> Option<OffsetDateTime> {
        self.follows.get(subject)?.checkpoint
    }

    pub fn events(&self) -> &BTreeMap<String, InboxEvent> {
        &self.events
    }

    pub fn event(&self, id: &EventId) -> Option<&InboxEvent> {
        let EventId::NewPaper(work) = id;
        let key = event_key(&self.events, work)?;
        self.events.get(key)
    }

    fn remember(&mut self, work: &str) {
        if let Some(key) = event_key(&self.events, work) {
            self.selected_work = Some(key.clone());
        }
    }

    pub(super) fn matching_subjects<'a>(&self, event: &'a InboxEvent) -> BTreeSet<&'a str> {
        // A complete search can verify a cross-listing even while that subject's check
        // is pending. Keep its display reasons separate from per-subject search history.
        let current_matches = event
            .paper
            .categories
            .iter()
            .filter(|category| self.follows.contains_key(*category));

        event
            .subjects
            .iter()
            .chain(&event.announcement_subjects)
            .chain(current_matches)
            .map(String::as_str)
            .collect()
    }

    pub fn set_read(&mut self, id: &EventId, read: bool) -> bool {
        let EventId::NewPaper(base) = id;
        let key = event_key(&self.events, base).cloned();
        let Some(event) = key.and_then(|key| self.events.get_mut(&key)) else {
            return false;
        };

        event.read_state = if read {
            ReadState::Read
        } else {
            ReadState::Unread
        };
        true
    }

    fn project(&mut self, sources: crate::discovery::Sources) {
        self.sources = sources;
        self.follows.append(&mut self.paused);
        if sources != crate::discovery::Sources::All {
            self.paused = self
                .follows
                .extract_if(.., |code, _| !sources.tracks(code))
                .collect();
        }
    }

    fn paper_count_on(&self, today: Date, subjects: Option<&BTreeSet<String>>) -> usize {
        // The event map already has one entry per work, including cross-listings.
        self.events
            .values()
            .filter(|event| event.feed_date() == today && self.visible_at(event, today))
            .filter(|event| {
                self.matching_subjects(event).into_iter().any(|subject| {
                    self.follows.contains_key(subject)
                        && subjects.is_none_or(|keys| keys.contains(subject))
                })
            })
            .count()
    }

    #[cfg(test)]
    fn unseen_edition_count(&self) -> usize {
        let today = OffsetDateTime::now_utc().date();
        self.events
            .values()
            .filter(|event| self.is_unseen(event, today))
            .map(InboxEvent::arrival_date)
            .collect::<BTreeSet<_>>()
            .len()
    }

    fn is_unseen(&self, event: &InboxEvent, today: Date) -> bool {
        let viewed = match event.provider() {
            Provider::Arxiv => self.viewed_arxiv,
            Provider::OpenAlex => self.viewed_openalex,
            Provider::Doaj => self.viewed_doaj,
            Provider::EuropePmc => self.viewed_europe_pmc,
        };
        !event.seen_in_pdf_view
            && self.visible_at(event, today)
            && viewed
                .max(self.last_viewed_arrival)
                .is_none_or(|checkpoint| event.observed_at > checkpoint)
    }

    fn latest_unseen_arrival(&self) -> Option<OffsetDateTime> {
        let today = OffsetDateTime::now_utc().date();
        self.events
            .values()
            .filter(|event| self.is_unseen(event, today))
            .map(|event| event.observed_at)
            .max()
    }

    fn acknowledge_readable(&mut self, through: OffsetDateTime, sources: Sources) {
        for event in self.events.values_mut() {
            if event.observed_at <= through
                && event.paper.id.has_pdf()
                && sources.allows(event.provider())
            {
                event.seen_in_pdf_view = true;
            }
        }
    }

    fn acknowledge_arrivals(
        &mut self,
        through: OffsetDateTime,
        sources: crate::discovery::Sources,
    ) {
        if sources == Sources::All {
            self.last_viewed_arrival = self.last_viewed_arrival.max(Some(through));
            return;
        }

        for (provider, checkpoint) in [
            (Provider::Arxiv, &mut self.viewed_arxiv),
            (Provider::OpenAlex, &mut self.viewed_openalex),
            (Provider::Doaj, &mut self.viewed_doaj),
            (Provider::EuropePmc, &mut self.viewed_europe_pmc),
        ] {
            if sources.allows(provider) {
                *checkpoint = (*checkpoint).max(Some(through));
            }
        }
    }

    fn is_current(&self, request: &CoverageRequest) -> bool {
        self.follows.get(&request.subject).is_some_and(|follow| {
            follow.id == request.follow_id && follow.checkpoint == request.checkpoint
        })
    }

    pub fn refresh_request(
        &self,
        subject: &str,
        through: OffsetDateTime,
    ) -> Option<CoverageRequest> {
        // Only arXiv categories have announcement coverage checkpoints.
        let crate::discovery::Route::Arxiv(Some(_)) = crate::taxonomy::subscription_route(subject)?
        else {
            return None;
        };

        let follow = self.follows.get(subject)?;
        let previous = follow.checkpoint.unwrap_or(follow.followed_at);
        if through < previous || follow.checkpoint == Some(through) {
            return None;
        }

        // Older empty profiles have a checkpoint but have never sampled history.
        let seed_if_empty = !follow.history_checked
            && !self.events.values().any(|event| {
                event.subjects.contains(subject)
                    && (self.include_without_pdf || event.paper.id.has_pdf())
            });

        Some(CoverageRequest {
            check_id: Uuid::new_v4(),
            subject: subject.to_owned(),
            follow_id: follow.id,
            followed_at: follow.followed_at,
            checkpoint: follow.checkpoint,
            seed_if_empty,
            include_without_pdf: self.include_without_pdf,
            through,
        })
    }

    pub fn apply(
        &mut self,
        completion: CoverageCompletion,
        observed_at: OffsetDateTime,
    ) -> RefreshStatus {
        let CoverageCompletion { request, result } = completion;
        let Some(follow) = self.follows.get_mut(&request.subject) else {
            return RefreshStatus::Stale;
        };

        // A refollow creates a new identity even if both actions share a clock tick.
        if follow.id != request.follow_id || follow.checkpoint != request.checkpoint {
            return RefreshStatus::Stale;
        }

        let partial = matches!(result, CoverageResult::Progress(_));
        let (papers, history, submitted) = match result {
            CoverageResult::Progress(papers) => (papers, None, true),
            CoverageResult::Complete(papers) => (papers, None, true),
            CoverageResult::WithHistory { covered, history } => (covered, Some(history), true),
            CoverageResult::Announcements(papers) => (papers, None, false),
            CoverageResult::Limited { reason } => return RefreshStatus::Limited(reason),
            CoverageResult::Offline(reason) => return RefreshStatus::Offline(reason),
            CoverageResult::Failed(reason) => return RefreshStatus::Failed(reason),
        };

        let sampled = history.is_some();
        let covered = papers.into_iter().map(|paper| (paper, false));
        let older = history.into_iter().flatten().map(|paper| (paper, true));

        for (paper, history_sample) in covered.chain(older) {
            if !submitted && !paper.categories.contains(&request.subject) {
                continue;
            }

            let published_at = paper.published_at;
            let submitted_after_follow = published_at.is_some_and(|date| date > follow.followed_at);
            let event = match self.events.entry(paper.id.work_id().to_owned()) {
                Entry::Vacant(entry) => entry.insert(InboxEvent {
                    paper,
                    subjects: BTreeSet::new(),
                    announcement_subjects: BTreeSet::new(),
                    observed_at,
                    history_sample,
                    seen_in_pdf_view: false,
                    read_state: ReadState::Baseline,
                }),
                Entry::Occupied(entry) => {
                    let event = entry.into_mut();
                    event.merge_metadata(paper, submitted);
                    event
                }
            };

            if !submitted {
                if !event.subjects.contains(&request.subject) {
                    event.announcement_subjects.insert(request.subject.clone());
                }
                continue;
            }

            // An announcement tells us the paper exists, even before search indexes it.
            event.announcement_subjects.remove(&request.subject);
            let new_match = event.subjects.insert(request.subject.clone());
            // The API can index an older submission after a complete baseline.
            let appeared_after_baseline = follow.checkpoint.is_some() && new_match;
            let is_new = !history_sample && (submitted_after_follow || appeared_after_baseline);

            if is_new && event.read_state == ReadState::Baseline {
                event.read_state = ReadState::Unread;
            }
        }

        if partial {
            return RefreshStatus::InProgress;
        }
        if !submitted {
            // Daily announcements include replacements and cannot certify the submitted-date range.
            return RefreshStatus::Limited("Only daily announcements are available".into());
        }

        // A metadata-only result in the inclusive view must still allow
        // a first readable sample if the user later switches to PDFs.
        follow.history_checked |= sampled || !request.include_without_pdf;
        follow.checkpoint = Some(request.through);
        RefreshStatus::Complete
    }
}
