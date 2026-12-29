use std::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};

use serde::{Deserialize, Serialize};
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    discovery::{ArrivalBatch, ArrivalFilter, ArrivalRequest, Route},
    openalex::inbox::{HISTORY_DAYS, PAGE_SIZE, Sample},
    paper::{Paper, PaperId},
    taxonomy::subscription_route,
};

use super::{InboxEvent, InboxState, ReadState, RefreshStatus};

pub(super) const PENDING_CHECKS: usize = 3;

const MAX_ARRIVALS: usize = 512;
// Keep work IDs beyond the full metadata window. A busy overlapping
// subject must not recycle evicted papers as today's unread arrivals.
const MAX_RETIRED_WORKS: usize = 8192;

fn oldest_day(today: Date) -> Date {
    today.saturating_sub(Duration::days(HISTORY_DAYS - 1))
}

fn first_day(followed: Date, today: Date) -> Date {
    let initial = Duration::days(crate::openalex::RECENT_DAYS as i64 - 1);
    followed
        .min(today)
        .saturating_sub(initial)
        .max(oldest_day(today))
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Cursor {
    from: Date,
    through: Date,
    pub(super) start: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remaining_through: Option<Date>,
}

#[derive(Clone)]
pub(super) struct Check {
    include_without_pdf: bool,
    pub subject: String,
    pub requested_more: bool,
    pub continuation: bool,
    filter: ArrivalFilter,
    follow_id: Uuid,
    checkpoint: Option<OffsetDateTime>,
    previous: Option<Cursor>,
    scoped: bool,
    failed_at: Option<OffsetDateTime>,
    pub(super) page: Cursor,
    checked_at: OffsetDateTime,
}

impl Check {
    pub fn new(state: &InboxState, subject: &str, at: OffsetDateTime, more: bool) -> Option<Self> {
        let filter = match subscription_route(subject)? {
            Route::OpenAlex(Some(filter)) => ArrivalFilter::OpenAlex(filter),
            Route::Doaj(Some(key)) => ArrivalFilter::Doaj(key),
            Route::EuropePmc(Some(key)) => ArrivalFilter::EuropePmc(key),
            Route::Repository(repo, Some(key)) => ArrivalFilter::Repository(repo, key),
            _ => return None,
        };
        let follow = state.follows.get(subject)?;
        if more && follow.include_without_pdf != state.include_without_pdf {
            return None;
        }
        let checkpoint = follow.checkpoint;
        let previous = follow.cursor;

        // Results are newest first. Dropping an expired tail leaves the
        // raw offset unchanged, even when paging across midnight.
        let page = if more {
            previous?.within_week(at.date())?
        } else {
            let since = checkpoint.map_or(at.date(), |_| follow.followed_at.date());
            // A wider history sample owns its cursor, not the next refresh.
            let ordinary = first_day(since, at.date());
            let from = follow
                .sample
                .as_ref()
                .and_then(|sample| sample.from)
                .map_or(ordinary, |day| day.max(ordinary));

            Cursor {
                from,
                through: at.date(),
                start: 0,
                remaining_through: None,
            }
        };

        Some(Self {
            include_without_pdf: state.include_without_pdf,
            subject: subject.to_owned(),
            requested_more: false,
            continuation: more,
            filter,
            follow_id: follow.id,
            checkpoint,
            previous,
            scoped: false,
            failed_at: follow.failed_at,
            page,
            checked_at: at,
        })
    }

    pub fn for_day(
        state: &InboxState,
        subject: &str,
        at: OffsetDateTime,
        date: Date,
    ) -> Option<Self> {
        let mut check = Self::new(state, subject, at, false)?;
        if state.follows[subject].include_without_pdf != state.include_without_pdf {
            return None;
        }
        let start = state.follows[subject].day_offset(date)?;
        if date < oldest_day(at.date()) || date > at.date() {
            return None;
        }

        check.continuation = true;
        check.scoped = true;
        check.page = Cursor {
            from: date,
            through: date,
            start,
            remaining_through: None,
        };
        Some(check)
    }

    pub fn current(&self, state: &InboxState) -> bool {
        state.follows.get(&self.subject).is_some_and(|follow| {
            follow.id == self.follow_id
                && follow.checkpoint == self.checkpoint
                && follow.cursor == self.previous
                && (!self.scoped || follow.day_offset(self.page.from) == Some(self.page.start))
                && follow.failed_at == self.failed_at
        })
    }

    fn request(&self, generation: u64, state: &InboxState) -> ArrivalRequest {
        let known = state
            .events
            .values()
            .filter(|event| event.verified_external() && event.paper.id.has_pdf())
            .map(|event| event.paper.id.work_id().to_owned())
            .chain(state.retired_works.iter().cloned())
            .collect();

        ArrivalRequest {
            include_without_pdf: state.include_without_pdf,
            generation,
            filter: self.filter,
            from: self.page.from,
            through: self.page.through,
            start: self.page.start,
            known,
            continuation: self.continuation,
            previous_sample: if state.follows[&self.subject].include_without_pdf
                == state.include_without_pdf
            {
                state.follows[&self.subject]
                    .sample
                    .clone()
                    .unwrap_or_default()
            } else {
                Default::default()
            },
            checkpoint: self.checkpoint.map(|at| at.date()),
        }
    }
}

impl Cursor {
    pub(super) fn within_week(mut self, today: Date) -> Option<Self> {
        self.from = self.from.max(oldest_day(today));
        (self.from <= self.remaining_through.unwrap_or(self.through)).then_some(self)
    }

    pub(super) fn includes(self, date: Date) -> bool {
        (self.from..=self.remaining_through.unwrap_or(self.through)).contains(&date)
    }
}

impl super::Follow {
    pub(super) fn day_offset(&self, date: Date) -> Option<usize> {
        self.sample
            .as_ref()?
            .day_offsets
            .iter()
            .find(|(day, _)| *day == date)
            .map(|(_, offset)| *offset)
    }

    fn next_cursor(&mut self, check: &Check, batch: &ArrivalBatch) -> Option<Cursor> {
        let mut cursor = batch.next.map(|start| Cursor {
            start,
            remaining_through: batch.remaining_through,
            ..check.page
        });

        if let Some(day) = batch.capped_day
            && cursor.is_none()
        {
            let through = if day < check.page.through {
                // The final page cut through a second day. Retry that day
                // without the newer dates consuming its pagination allowance.
                Some(day)
            } else {
                if let Some(sample) = &mut self.sample {
                    sample.capped_day = Some(day);
                }
                day.previous_day()
            };
            if let Some(through) = through.filter(|date| *date >= check.page.from) {
                cursor = Some(Cursor {
                    through,
                    start: 0,
                    remaining_through: None,
                    ..check.page
                });
            }
        }

        cursor
    }

    // A busy refresh can narrow the range used for daily counts. Keep
    // older actions without treating a range offset as a single-day offset.
    fn keep_older_days(&self, sample: &mut Sample, oldest: Date, from: Date) {
        let Some(previous) = &self.sample else {
            return;
        };

        for age in 0..HISTORY_DAYS {
            let date = oldest.saturating_add(Duration::days(age));
            if date >= from {
                break;
            }

            if let Some(offset) = self.day_offset(date) {
                sample.day_offsets.push((date, offset));
            } else if self.cursor.is_some_and(|cursor| cursor.includes(date)) {
                sample.day_offsets.push((date, 0));
            }

            if previous.unavailable_days.contains(&date) {
                sample.unavailable_days.insert(date);
            }
            if previous.capped_day == Some(date) {
                sample.capped_day = Some(date);
            }
        }
    }

    fn commit_progress(&mut self, check: &Check, batch: &mut ArrivalBatch) {
        self.failed_at = None;
        if !check.continuation {
            self.checkpoint = Some(check.checked_at);
        }

        let mut cursor = self.next_cursor(check, batch);
        if let Some(mut sample) = batch.sample.take() {
            // A refreshed first page cannot validate ordering on later pages.
            // Revisit that metadata on demand. Known IDs skip PDF transfers.
            if batch.next == Some(PAGE_SIZE)
                && check.checkpoint.map(|at| at.date()) == Some(check.page.through)
                && let Some(old) = &self.sample
                && old.from == sample.from
                && old.count == sample.count
                && old.ids == sample.ids
            {
                sample.capped_day = old.capped_day;
                // A refreshed head cannot clear failures on deeper pages.
                // Leave those dates pageable so the failed PDFs can recover.
                for day in old.exhausted_days.difference(&old.unavailable_days) {
                    sample.exhausted_days.insert(*day);
                }
                sample.day_offsets.retain(|(day, _)| {
                    if old.unavailable_days.contains(day) {
                        sample.unavailable_days.insert(*day);
                    }
                    !sample.exhausted_days.contains(day) && old.capped_day != Some(*day)
                });
                if self.cursor.is_none() {
                    cursor = None;
                }
            }

            if !sample.day_offsets.is_empty() {
                // The range cursor must not recheck dates now owned by a
                // single-day action. Only an unseen older tail stays shared.
                let oldest = sample
                    .day_offsets
                    .iter()
                    .map(|(day, _)| *day)
                    .chain(sample.complete_days.iter().copied())
                    .min()
                    .expect("pending day");
                cursor = oldest
                    .previous_day()
                    .filter(|day| *day >= check.page.from)
                    .map(|through| Cursor {
                        through,
                        start: 0,
                        ..check.page
                    });
            }

            let oldest = oldest_day(check.checked_at.date());
            self.keep_older_days(&mut sample, oldest, check.page.from);

            // Pending arrivals may fall outside the next metadata sample.
            // Keep them for the week, bounded like the retained inbox.
            self.pending_unread.retain(|_, date| *date >= oldest);
            self.pending_unread.extend(batch.arrivals.clone());
            if self.pending_unread.len() > MAX_ARRIVALS {
                let mut pending: Vec<_> = self
                    .pending_unread
                    .iter()
                    .map(|(id, date)| (*date, id.clone()))
                    .collect();
                pending.sort_unstable();
                for (_, id) in pending.into_iter().rev().skip(MAX_ARRIVALS) {
                    self.pending_unread.remove(&id);
                }
            }
            self.sample = Some(sample);
        }

        if let Some(sample) = &mut self.sample {
            if check.scoped {
                let date = check.page.from;
                // A scoped scan starts at the first candidate, including
                // previous failures. Replace that day's verdict on retry.
                if check.page.start == 0 {
                    sample.unavailable_days.remove(&date);
                }
                sample.day_offsets.retain(|(day, _)| *day != date);
                if let Some(next) = cursor {
                    sample.day_offsets.push((date, next.start));
                } else if batch.capped_day.is_none() {
                    sample.exhausted_days.insert(date);
                }
                cursor = self.cursor;
            }

            for paper in &batch.papers {
                sample.failed.remove(paper.id.work_id());
            }
            sample
                .unavailable_days
                .extend(batch.failed.values().copied());
            sample.failed.extend(
                batch
                    .failed
                    .keys()
                    .filter(|key| sample.ids.contains(*key))
                    .cloned(),
            );
        }
        self.cursor = cursor;
    }
}

impl InboxEvent {
    pub(super) fn verified_external(&self) -> bool {
        matches!(
            self.paper.id,
            PaperId::Record { .. }
                | PaperId::OpenAlex { .. }
                | PaperId::EuropePmc { .. }
                | PaperId::Repository { .. }
                | PaperId::Doaj { .. }
        )
    }
}

// Europe PMC can add an archive identifier after a MED-only arrival.
// Index the existing event by the archive key, including on later MED-only refreshes.
fn reconcile_arrival_key(events: &mut BTreeMap<String, InboxEvent>, paper: &Paper) -> String {
    let work = paper.id.work_id();
    if let Some(medline) = paper.medline_id()
        && let Some(mut original) = events.remove(medline)
    {
        match events.entry(work.to_owned()) {
            Entry::Vacant(entry) => {
                original.paper = paper.clone();
                entry.insert(original);
            }
            Entry::Occupied(mut entry) => {
                let archive = entry.get_mut();
                archive.subjects.extend(original.subjects);
                archive.observed_at = archive.observed_at.min(original.observed_at);
                archive.seen_in_pdf_view |= original.seen_in_pdf_view;

                // A baseline copy has no read decision of its own.
                if archive.read_state == ReadState::Baseline {
                    archive.read_state = original.read_state;
                }
            }
        }
    }

    super::event_key(events, work)
        .cloned()
        .unwrap_or_else(|| work.to_owned())
}

impl InboxState {
    pub(super) fn visible_at(&self, event: &InboxEvent, today: Date) -> bool {
        if !self.include_without_pdf && !event.paper.id.has_pdf() {
            return false;
        }
        if !event.verified_external() {
            return self.sources.allows(crate::discovery::Provider::Arxiv);
        }

        event.paper.discovery_time().is_some()
            && (oldest_day(today)..=today).contains(&event.feed_date())
            && event
                .subjects
                .iter()
                .any(|key| self.follows.contains_key(key))
    }

    pub(super) fn apply_arrivals(
        &mut self,
        check: &Check,
        result: Result<ArrivalBatch, RefreshStatus>,
        observed_at: OffsetDateTime,
    ) -> RefreshStatus {
        if !check.current(self) {
            return RefreshStatus::Stale;
        }

        let follow = self
            .follows
            .get_mut(&check.subject)
            .expect("current follow");

        // Record failed attempts separately. They rotate behind untouched
        // subjects without advancing the overlap window or the page cursor.
        let mut batch = match result {
            Err(status) => {
                follow.failed_at = Some(observed_at);
                return status;
            }
            Ok(batch) => batch,
        };

        // Partial rows survive a failed supplement. Remember their identities
        // until a complete check can distinguish growth from a reordered day.
        if batch.partial
            && !check.continuation
            && let Some(sample) = &mut follow.sample
        {
            for paper in &batch.papers {
                if sample.unconfirmed.len() < MAX_ARRIVALS {
                    sample
                        .unconfirmed
                        .entry(paper.id.work_id().to_owned())
                        .or_insert(check.checked_at);
                }
            }
        }

        if !batch.partial {
            // Only promote rows streamed by this follow. An explicit read
            // made while a publisher was still responding must win.
            for work in batch.arrivals.keys() {
                if let Some(event) = self.events.get_mut(work)
                    && event.read_state == ReadState::Baseline
                    && follow
                        .sample
                        .as_ref()
                        .is_some_and(|sample| sample.unconfirmed.contains_key(work))
                    && event.subjects.contains(&check.subject)
                {
                    event.read_state = ReadState::Unread;
                }
            }
            if follow.include_without_pdf != check.include_without_pdf {
                follow.include_without_pdf = check.include_without_pdf;
                follow.sample = None;
                follow.cursor = None;
            }

            // A quiet first page may have been replaced by a wider sample.
            // Its offsets are meaningful only in the range actually fetched.
            let mut progress = check.clone();
            if !check.continuation
                && let Some(from) = batch.sample.as_ref().and_then(|sample| sample.from)
            {
                progress.page.from = from;
            }
            follow.commit_progress(&progress, &mut batch);
        }

        for work in batch.matched_known {
            follow.pending_unread.remove(&work);
            if let Some(event) = self.events.get_mut(&work) {
                event.subjects.insert(check.subject.clone());
            }
        }

        for paper in batch.papers {
            // The first verified edition owns this arrival. A second filter
            // must not change its PDF, read flag or first observation.
            if self
                .retired_works
                .iter()
                .any(|key| key == paper.id.work_id() || Some(key.as_str()) == paper.medline_id())
            {
                continue;
            }

            let work = reconcile_arrival_key(&mut self.events, &paper);
            if let Some(medline) = paper.medline_id()
                && self.selected_work.as_deref() == Some(medline)
            {
                self.selected_work = Some(work.clone());
            }

            let pending = follow.pending_unread.remove(&work).is_some();
            let unread = pending || batch.arrivals.contains_key(&work);

            let event = match self.events.entry(work) {
                Entry::Occupied(entry) => {
                    let event = entry.into_mut();
                    if !event.paper.id.has_pdf() {
                        event.paper.pdf_check_failed = paper.pdf_check_failed;
                    }
                    if !event.paper.id.has_pdf() && paper.id.has_pdf() {
                        let mut paper = paper;
                        paper.fill_missing_publication(event.paper.publication.take());
                        event.paper = paper;
                    } else if event.paper.medline_id().is_none() && paper.medline_id().is_some() {
                        event.paper.fill_missing_publication(paper.publication);
                    }
                    event
                }
                Entry::Vacant(entry) => entry.insert(InboxEvent {
                    paper,
                    subjects: BTreeSet::new(),
                    announcement_subjects: BTreeSet::new(),
                    observed_at,
                    history_sample: false,
                    seen_in_pdf_view: false,
                    read_state: if unread {
                        ReadState::Unread
                    } else {
                        ReadState::Baseline
                    },
                }),
            };
            event.subjects.insert(check.subject.clone());
        }

        self.trim_arrivals(observed_at.date());
        RefreshStatus::Complete
    }

    fn trim_arrivals(&mut self, today: Date) {
        let mut arrivals: Vec<_> = self
            .events
            .iter()
            .filter(|(_, event)| event.verified_external() && event.feed_date() != today)
            .map(|(key, event)| (event.observed_at, key.clone()))
            .collect();
        // Keep today intact even when a late historical page fills the cache.
        let total = self
            .events
            .values()
            .filter(|event| event.verified_external())
            .count();
        if total <= MAX_ARRIVALS {
            return;
        }

        arrivals.sort_unstable();
        for (_, key) in arrivals.iter().take(total - MAX_ARRIVALS) {
            self.events.remove(key);
            self.retired_works.push_back(key.clone());
        }
        while self.retired_works.len() > MAX_RETIRED_WORKS {
            self.retired_works.pop_front();
        }
    }
}

#[derive(Default)]
pub(super) struct Checks {
    pub pending: VecDeque<Check>,
    pub active: Option<Check>,
    pub saving: Option<Check>,
    pub committing: bool,
    pub cancel: bool,
    generation: u64,
}

impl Checks {
    pub fn running(&self) -> impl Iterator<Item = &Check> {
        self.pending.iter().chain(&self.active).chain(&self.saving)
    }

    pub fn retain_current(&mut self, state: &InboxState) {
        self.pending.retain(|check| {
            check.include_without_pdf == state.include_without_pdf && check.current(state)
        });
        if self.saving.as_ref().is_some_and(|check| {
            check.include_without_pdf != state.include_without_pdf || !check.current(state)
        }) {
            self.saving = None;
        }

        if self.active.as_ref().is_some_and(|check| {
            check.include_without_pdf != state.include_without_pdf || !check.current(state)
        }) {
            self.active = None;
            self.cancel = true;
        }
    }

    pub fn take(&mut self, state: &InboxState) -> Option<ArrivalRequest> {
        // Wait for the previous commit so overlapping fields skip known PDFs.
        if self.active.is_some() || self.committing {
            return None;
        }

        let check = self.pending.pop_front()?;
        self.generation += 1;
        let request = check.request(self.generation, state);
        self.active = Some(check);
        Some(request)
    }

    pub fn finish(&mut self, generation: u64, partial: bool) -> Option<Check> {
        if generation != self.generation {
            return None;
        }
        if partial {
            self.active.clone()
        } else {
            self.active.take()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::inbox::feed::has_papers;
    use crate::{discovery::Sources, paper::Paper};

    const SUBJECT: &str = "field:17";

    fn paper(number: usize, day: Date) -> Paper {
        let digest = blake3::hash(b"inbox fixture").to_string();
        Paper {
            id: PaperId::openalex(&format!("W{number}"), &digest).unwrap(),
            title: format!("Paper {number}"),
            authors: Vec::new(),
            summary: String::new(),
            categories: Vec::new(),
            pdf_url: "offline".into(),
            pdf_check_failed: false,
            published_at: Some(day.midnight().assume_utc()),
            publication: None,
        }
    }

    fn restart(state: &InboxState) -> InboxState {
        let json = serde_json::to_vec(state).unwrap();
        serde_json::from_slice(&json).unwrap()
    }

    #[test]
    fn repository_arrivals_keep_their_scope_and_read_state_when_a_pdf_appears() {
        use crate::discovery::{Provider, Repository};

        let now = OffsetDateTime::now_utc();
        let subject = "hal:education";
        let related = "psyarxiv:education";
        let mut state = InboxState {
            include_without_pdf: true,
            ..InboxState::default()
        };
        state.follow(subject, now);
        state.follow(related, now);
        let check = Check::new(&state, subject, now, false).unwrap();
        assert_eq!(
            check.request(1, &state).filter,
            ArrivalFilter::Repository(Repository::Hal, subject)
        );

        let work = "HAL-hal-12345678";
        let mut row = paper(1, now.date());
        row.categories = vec![subject.into()];
        row.id = PaperId::record(work).unwrap();
        row.pdf_url.clear();
        row.pdf_check_failed = true;
        let batch = ArrivalBatch {
            papers: vec![row.clone()],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now);
        state.acknowledge_arrivals(
            now,
            Sources::only(Provider::Repository(Repository::PsyArxiv)),
        );
        assert_eq!(state.unseen_edition_count(), 1);

        let mut state = restart(&state);
        assert_eq!(state.unseen_edition_count(), 0);
        state.include_without_pdf = true;
        assert_eq!(state.unseen_edition_count(), 1);
        state.acknowledge_arrivals(now, Sources::only(Provider::Repository(Repository::Hal)));
        assert_eq!(restart(&state).viewed_repositories["hal"], now);

        let check = Check::new(&state, subject, now, false).unwrap();
        let digest = blake3::hash(b"verified content").to_string();
        row.id = PaperId::repository(work, std::num::NonZeroU32::new(1), &digest).unwrap();
        row.pdf_url = "https://hal.science/hal-12345678v1/document".into();
        row.pdf_check_failed = false;
        let batch = ArrivalBatch {
            papers: vec![row.clone(), row.clone()],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now + Duration::minutes(1));
        let mut state = restart(&state);

        assert_eq!(state.events.len(), 1);
        assert_eq!(state.events[work].paper.id, row.id);
        assert_eq!(state.events[work].observed_at, now);
        assert_eq!(state.unseen_edition_count(), 0);
        assert_eq!(state.events[work].feed_date(), now.date());
        assert!(state.visible_at(&state.events[work], now.date()));

        state.unfollow(subject);
        assert!(!state.visible_at(&state.events[work], now.date()));
        assert!(state.follows.contains_key(related));
    }

    #[test]
    fn metadata_arrival_survives_filter_changes_and_gains_a_readable_copy() {
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState {
            include_without_pdf: true,
            ..InboxState::default()
        };
        state.follow(SUBJECT, now);
        let check = Check::new(&state, SUBJECT, now, false).unwrap();
        let edition = paper(1, now.date());
        let mut record = edition.clone();
        record.id = PaperId::record("W1").unwrap();
        record.pdf_url.clear();
        record.pdf_check_failed = true;

        let batch = ArrivalBatch {
            papers: vec![record],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now);
        assert!(has_papers(&state, None, now.date()));
        assert!(has_papers(&state, None, now.date().next_day().unwrap()));
        assert_eq!(state.unseen_edition_count(), 1);
        let mut state = restart(&state);
        assert!(!has_papers(&state, None, now.date()));
        assert_eq!(state.unseen_edition_count(), 0);
        state.include_without_pdf = true;
        assert_eq!(state.unseen_edition_count(), 1);

        let check = Check::new(&state, SUBJECT, now, false).unwrap();
        let batch = ArrivalBatch {
            papers: vec![edition.clone()],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now);
        let state = restart(&state);
        assert_eq!(state.events.len(), 1);
        assert_eq!(state.events["W1"].paper.id, edition.id);
        assert!(!state.events["W1"].paper.pdf_check_failed);
        assert_eq!(state.unseen_edition_count(), 1);
    }

    #[test]
    fn late_medline_link_does_not_flash_a_capped_badge() {
        use super::super::badge::{Badge, Count};
        use std::time::Instant;

        let now = OffsetDateTime::now_utc();
        let subject = "epmc:cardiology";
        let mut state = InboxState {
            include_without_pdf: true,
            ..InboxState::default()
        };
        state.follow(subject, now);
        let check = Check::new(&state, subject, now, false).unwrap();
        let papers = (1..=100)
            .map(|index| {
                let mut row = paper(index, now.date());
                row.id = PaperId::record(&format!("PMC{index}")).unwrap();
                row
            })
            .collect();
        let mut batch = ArrivalBatch {
            papers,
            partial: true,
            ..ArrivalBatch::default()
        };
        let mut med = paper(101, now.date());
        med.id = PaperId::record("MED1234").unwrap();
        batch.papers.push(med);
        state.apply_arrivals(&check, Ok(batch), now);
        assert_eq!(state.events.len(), 101);

        let mut badge = Badge::default();
        let start = Instant::now();
        badge.advance(true, start);
        badge.observe(&state, now.date(), false);
        let later = start + std::time::Duration::from_secs(5);
        badge.advance(true, later);
        assert_eq!(badge.displayed, Count::Loading);

        let mut linked = paper(1, now.date());
        linked.id = PaperId::record("PMC1").unwrap();
        linked.publication = Some(Box::new(crate::paper::Publication {
            medline_id: Some("MED1234".into()),
            ..Default::default()
        }));
        let final_batch = ArrivalBatch {
            papers: vec![linked],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(final_batch), now);
        badge.observe(&state, now.date(), false);
        badge.advance(false, later);
        assert_eq!(badge.displayed, Count::Known(100));
    }

    #[test]
    fn linked_archive_preserves_unread_med_record_and_existing_pdf() {
        let subject = "epmc:cardiology";
        let now = OffsetDateTime::now_utc();
        let mut record = paper(1, now.date());
        record.id = PaperId::record("MED1234").unwrap();
        record.pdf_url.clear();

        let mut linked = record.clone();
        linked.id = PaperId::record("PMC5678").unwrap();
        linked.publication = Some(Box::new(crate::paper::Publication {
            medline_id: Some("MED1234".into()),
            ..Default::default()
        }));

        let mut metadata = linked.clone();
        metadata.publication = None;
        let mut copy = paper(1, now.date());
        copy.id = PaperId::europe_pmc(
            "PMC5678",
            std::num::NonZeroU32::MIN,
            &blake3::hash(b"archive").to_string(),
        )
        .unwrap();

        for archive in [metadata, copy] {
            let mut state = InboxState::default();
            state.follow(subject, now);
            let first = Check::new(&state, subject, now, false).unwrap();
            let initial = ArrivalBatch {
                papers: vec![record.clone(), archive.clone()],
                ..ArrivalBatch::default()
            };
            state.apply_arrivals(&first, Ok(initial), now);
            let med = super::super::EventId::NewPaper("MED1234".into());
            assert!(state.set_read(&med, false));

            let refresh = Check::new(&state, subject, now, false).unwrap();
            let batch = ArrivalBatch {
                papers: vec![linked.clone()],
                ..ArrivalBatch::default()
            };
            state.apply_arrivals(&refresh, Ok(batch), now);

            let state = restart(&state);
            assert_eq!(state.events.len(), 1);
            let event = state.event(&med).unwrap();
            assert!(!event.is_read());
            assert_eq!(event.paper.id, archive.id);
        }
    }

    #[test]
    fn failed_filter_refresh_hides_old_day_and_range_offsets_until_toggle_back() {
        let now = OffsetDateTime::now_utc();
        let today = now.date();
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let first = Check::new(&state, SUBJECT, now, false).unwrap();
        let initial = ArrivalBatch {
            next: Some(PAGE_SIZE),
            sample: Some(Sample {
                count: PAGE_SIZE + 1,
                from: Some(first.page.from),
                day_offsets: vec![(today, 0)],
                ..Sample::default()
            }),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&first, Ok(initial), now);

        let mut view = super::super::view::InboxView::default();
        view.open(&state);
        state.include_without_pdf = true;
        let refresh = Check::new(&state, SUBJECT, now, false).unwrap();
        state.apply_arrivals(&refresh, Err(RefreshStatus::Offline("offline".into())), now);
        assert_eq!(view.fetch_target(&state, Some(today)), None);
        assert_eq!(view.fetch_target(&state, None), None);
        assert_eq!(view.coverage(&state), None);

        state.include_without_pdf = false;
        assert!(view.fetch_target(&state, Some(today)).is_some());
        assert!(view.fetch_target(&state, None).is_some());
        assert_eq!(view.coverage(&state), Some("Partial results"));
    }

    #[test]
    fn med_arrival_gains_an_archive_copy_without_resetting_read_state_or_duplicating() {
        let subject = "epmc:cardiology";
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow(subject, now);
        let mut record = paper(1, now.date());
        record.id = PaperId::record("MED1234").unwrap();
        record.pdf_url.clear();
        let mut distinct = record.clone();
        distinct.id = PaperId::record("MED5678").unwrap();

        let apply = |state: &mut InboxState, papers| {
            let check = Check::new(state, subject, now, false).unwrap();
            let batch = ArrivalBatch {
                papers,
                ..ArrivalBatch::default()
            };
            state.apply_arrivals(&check, Ok(batch), now);
        };
        apply(&mut state, vec![record.clone(), distinct.clone()]);
        let queued = super::super::EventId::NewPaper("MED1234".into());
        assert!(state.set_read(&queued, true));

        state.include_without_pdf = true;
        let mut view = super::super::view::InboxView::default();
        view.open(&state);
        assert_eq!(view.selected(), Some(&queued));
        state.remember("MED1234");

        let mut copy = paper(1, now.date());
        copy.id = PaperId::europe_pmc(
            "PMC5678",
            std::num::NonZeroU32::MIN,
            &blake3::hash(b"edition").to_string(),
        )
        .unwrap();
        copy.publication = Some(Box::new(crate::paper::Publication {
            medline_id: Some("MED1234".into()),
            ..Default::default()
        }));

        apply(&mut state, vec![copy.clone()]);
        view.update(&state);
        let selected = view.selected().unwrap();
        assert_eq!(selected, &super::super::EventId::NewPaper("PMC5678".into()));
        assert!(state.set_read(selected, false));
        assert!(!state.events["PMC5678"].is_read());
        assert!(state.events["MED5678"].is_read());
        assert!(state.set_read(selected, true));

        let mut state = restart(&state);
        apply(&mut state, vec![record, copy.clone()]);
        assert_eq!(state.events.len(), 2);
        assert_eq!(state.events["MED5678"].paper, distinct);
        assert_eq!(state.events["PMC5678"].paper, copy);
        assert!(state.events["PMC5678"].is_read());
        assert_eq!(state.selected_work.as_deref(), Some("PMC5678"));

        // An edit queued before the refresh can reach the store after the upgrade.
        let read = !state.event(&queued).unwrap().is_read();
        assert!(state.set_read(&queued, read));
        state.remember("MED5678");
        assert_eq!(state.selected_work.as_deref(), Some("MED5678"));
        state.remember("MED1234");

        let state = restart(&state);
        assert_eq!(state.selected_work.as_deref(), Some("PMC5678"));
        assert!(!state.events["PMC5678"].is_read());
        assert!(state.events["MED5678"].is_read());
    }

    #[test]
    fn doaj_unread_state_belongs_to_its_own_star() {
        let subject = "doaj:cardiology-and-cardiovascular-medicine";
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow(subject, now);
        let check = Check::new(&state, subject, now, false).unwrap();
        assert_eq!(
            check.request(1, &state).filter,
            ArrivalFilter::Doaj(subject)
        );

        let mut article = paper(1, now.date());
        article.id = PaperId::doaj(
            "0123456789abcdef0123456789abcdef",
            &blake3::hash(b"article").to_string(),
        )
        .unwrap();
        article.published_at = None;
        article.publication = Some(Box::new(crate::paper::Publication {
            indexed_at: Some(now),
            year: Some(2018),
            ..Default::default()
        }));

        let batch = ArrivalBatch {
            papers: vec![article.clone(), article],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now);
        state.acknowledge_arrivals(now, Sources::ARXIV_OPEN_ALEX);
        let mut state = restart(&state);
        assert_eq!(state.unseen_edition_count(), 1);

        state.acknowledge_arrivals(now, Sources::only(crate::discovery::Provider::Doaj));
        assert_eq!(restart(&state).unseen_edition_count(), 0);
    }

    #[test]
    fn europe_pmc_unread_state_belongs_to_its_own_star() {
        let subject = "epmc:cardiology";
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow(subject, now);
        let check = Check::new(&state, subject, now, false).unwrap();
        assert_eq!(
            check.request(1, &state).filter,
            ArrivalFilter::EuropePmc(subject)
        );

        let mut article = paper(1, now.date());
        article.id = PaperId::europe_pmc(
            "PMC42",
            std::num::NonZeroU32::MIN,
            &blake3::hash(b"article").to_string(),
        )
        .unwrap();
        let batch = ArrivalBatch {
            papers: vec![article.clone(), article],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now);
        state.acknowledge_arrivals(now, Sources::ARXIV_OPEN_ALEX);
        let mut state = restart(&state);
        assert_eq!(state.unseen_edition_count(), 1);

        state.acknowledge_arrivals(now, Sources::EUROPE_PMC);
        assert_eq!(restart(&state).unseen_edition_count(), 0);
    }

    #[test]
    fn readable_visit_keeps_hidden_arrivals_unseen_after_restart() {
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let check = Check::new(&state, SUBJECT, now, false).unwrap();

        let mut record = paper(2, now.date());
        record.id = PaperId::record("W2").unwrap();
        record.pdf_url.clear();
        let batch = ArrivalBatch {
            papers: vec![paper(1, now.date()), record],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now);

        state.acknowledge_readable(now, Sources::ARXIV);
        assert_eq!(state.unseen_edition_count(), 1);

        state.acknowledge_readable(now, Sources::ALL);
        let mut state = restart(&state);
        assert_eq!(state.unseen_edition_count(), 0);

        state.include_without_pdf = true;
        assert_eq!(state.unseen_edition_count(), 1);

        state.acknowledge_arrivals(now, Sources::ALL);
        assert_eq!(state.unseen_edition_count(), 0);
    }

    #[test]
    fn viewing_arxiv_preserves_unseen_openalex_arrivals_after_restart() {
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let check = Check::new(&state, SUBJECT, now, false).unwrap();
        let batch = ArrivalBatch {
            papers: vec![paper(1, now.date())],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), now);
        assert_eq!(state.unseen_edition_count(), 1);

        state.acknowledge_arrivals(now, Sources::ARXIV);
        let mut state = restart(&state);
        assert_eq!(state.unseen_edition_count(), 1);

        state.acknowledge_arrivals(now, Sources::OPEN_ALEX);
        assert_eq!(restart(&state).unseen_edition_count(), 0);
    }

    #[test]
    fn a_wider_empty_subject_sample_keeps_its_range_for_paging_and_restart() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let initial = Check::new(&state, SUBJECT, now, false).unwrap();
        let oldest = oldest_day(now.date());
        assert!(initial.page.from > oldest);

        let batch = ArrivalBatch {
            sample: Some(Sample {
                from: Some(oldest),
                complete_days: [oldest].into(),
                ..Sample::default()
            }),
            next: Some(PAGE_SIZE),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&initial, Ok(batch), now);

        let state = restart(&state);
        let more = Check::new(&state, SUBJECT, now, true).unwrap();
        assert_eq!(more.page.from, oldest);
        assert_eq!(more.page.start, PAGE_SIZE);

        let refresh = Check::new(&state, SUBJECT, now, false).unwrap();
        let request = refresh.request(1, &state);
        assert_eq!(request.from, initial.page.from);
        assert_eq!(request.previous_sample.from, Some(oldest));
        assert!(request.previous_sample.complete_days.contains(&oldest));
    }

    #[test]
    fn a_busy_refresh_keeps_older_day_actions_and_pending_arrivals_until_expiry() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let date = now.date() - Duration::days(4);
        let oldest = oldest_day(now.date());
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let initial = Check::new(&state, SUBJECT, now, false).unwrap();
        let history = ArrivalBatch {
            papers: (1..=5).map(|id| paper(id, date)).collect(),
            sample: Some(Sample {
                from: Some(oldest),
                day_offsets: vec![(date, 0)],
                ..Sample::default()
            }),
            arrivals: [("W6".into(), date)].into(),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&initial, Ok(history), now);

        let refresh = Check::new(&state, SUBJECT, now, false).unwrap();
        let busy = ArrivalBatch {
            sample: Some(Sample {
                from: Some(refresh.page.from),
                day_offsets: vec![(now.date(), 0)],
                ..Sample::default()
            }),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&refresh, Ok(busy), now);
        let mut state = restart(&state);
        let mut view = super::super::view::InboxView::default();
        view.open(&state);
        assert!(view.fetch_target(&state, Some(date)).is_some());
        assert!(Check::for_day(&state, SUBJECT, now, oldest).is_some());
        assert!(Check::for_day(&state, SUBJECT, now + Duration::days(3), date).is_none());

        let more = Check::for_day(&state, SUBJECT, now, date).unwrap();
        let final_page = ArrivalBatch {
            papers: vec![paper(6, date)],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&more, Ok(final_page), now);
        assert!(!state.events["W6"].is_read());
        assert!(view.fetch_target(&state, Some(date)).is_none());
        assert!(view.fetch_target(&state, Some(now.date())).is_some());
    }

    #[test]
    fn calendar_window_grows_across_missed_visits_and_expires_without_deleting_history() {
        let start = OffsetDateTime::UNIX_EPOCH;
        let mut state = InboxState::default();
        state.follow(SUBJECT, start);

        for (elapsed, days) in [(0, 3), (1, 4), (4, 7), (5, 7), (12, 7)] {
            let now = start + Duration::days(elapsed);
            let check = Check::new(&state, SUBJECT, now, false).unwrap();
            let request = check.request(1, &state);
            assert_eq!(request.through, now.date());
            assert_eq!(request.from, now.date() - Duration::days(days - 1));

            let papers = (0..days)
                .map(|age| {
                    let day = now.date() - Duration::days(age);
                    paper((elapsed + 3 - age) as usize, day)
                })
                .collect();
            let batch = ArrivalBatch {
                papers,
                next: Some(8),
                ..ArrivalBatch::default()
            };
            state.apply_arrivals(&check, Ok(batch), now);
            state = restart(&state);

            let count = state
                .events
                .values()
                .filter(|event| state.visible_at(event, now.date()))
                .count();
            assert_eq!(count, days as usize);
            assert!(state.events["W1"].is_read());

            let next_day = now + Duration::DAY;
            let more = Check::new(&state, SUBJECT, next_day, true).unwrap();
            assert_eq!(more.page.start, 8);
            assert!(more.page.from >= oldest_day(next_day.date()));
        }

        let expired = start + Duration::days(19);
        assert!(Check::new(&state, SUBJECT, expired, true).is_none());
        assert!(!state.visible_at(&state.events["W1"], expired.date()));
        assert!(!has_papers(&state, None, expired.date()));
    }

    #[test]
    fn partial_success_and_failed_refresh_preserve_the_deep_baseline_and_pending_arrival() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let initial = Check::new(&state, SUBJECT, now, false).unwrap();
        let baseline = ArrivalBatch {
            papers: vec![paper(1, now.date())],
            sample: Some(Sample {
                ids: ["W1".into(), "W2".into()].into(),
                ..Sample::default()
            }),
            next: Some(204),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&initial, Ok(baseline), now);

        let later = now + Duration::MINUTE;
        let refresh = Check::new(&state, SUBJECT, later, false).unwrap();
        let partial = ArrivalBatch {
            partial: true,
            papers: vec![paper(3, now.date())],
            arrivals: [("W3".into(), now.date())].into(),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&refresh, Ok(partial), later);
        state.apply_arrivals(
            &refresh,
            Err(RefreshStatus::Offline("offline".into())),
            later,
        );
        state = restart(&state);

        assert_eq!(state.checkpoint(SUBJECT), Some(now));
        assert_eq!(state.follows[SUBJECT].cursor.unwrap().start, 204);
        assert!(!state.events["W3"].is_read());
        let retry = Check::new(&state, SUBJECT, later, false).unwrap();
        let changed = ArrivalBatch {
            sample: Some(Sample {
                ids: ["W1".into(), "W2".into(), "W3".into()].into(),
                ..Sample::default()
            }),
            next: Some(PAGE_SIZE),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&retry, Ok(changed), later);

        let more = Check::new(&state, SUBJECT, later, true).unwrap();
        // A deletion in the unseen second page could have shifted work
        // 205 to offset 203. Revalidate from page two after successful refresh.
        assert_eq!(more.page.start, PAGE_SIZE);
        let page = ArrivalBatch {
            papers: vec![paper(2, now.date()), paper(205, now.date())],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&more, Ok(page), later);
        assert!(state.events["W2"].is_read());
        assert!(state.events["W205"].is_read());
    }

    #[test]
    fn a_retried_supplement_confirms_only_streamed_arrivals_that_are_still_baseline() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let first = Check::new(&state, SUBJECT, now, false).unwrap();
        let baseline = ArrivalBatch {
            papers: vec![paper(1, now.date())],
            sample: Some(Sample::default()),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&first, Ok(baseline), now);

        let later = now + Duration::MINUTE;
        let refresh = Check::new(&state, SUBJECT, later, false).unwrap();
        let progress = ArrivalBatch {
            partial: true,
            papers: vec![paper(2, now.date()), paper(3, now.date())],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&refresh, Ok(progress), later);
        state.apply_arrivals(
            &refresh,
            Err(RefreshStatus::Offline("offline".into())),
            later,
        );
        state = restart(&state);
        state.events.get_mut("W3").unwrap().read_state = ReadState::Read;

        let retry = Check::new(&state, SUBJECT, later, false).unwrap();
        let confirmed = ArrivalBatch {
            sample: Some(Sample::default()),
            arrivals: (1..=3).map(|id| (format!("W{id}"), now.date())).collect(),
            matched_known: vec!["W1".into(), "W2".into(), "W3".into()],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&retry, Ok(confirmed), later);

        assert!(state.events["W1"].is_read());
        assert!(!state.events["W2"].is_read());
        assert!(state.events["W3"].read_state == ReadState::Read);
        assert!(state.follows[SUBJECT].pending_unread.is_empty());
    }

    #[test]
    fn reaching_the_offset_limit_keeps_earlier_dates_pageable() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let first = Check::new(&state, SUBJECT, now, false).unwrap();
        let batch = ArrivalBatch {
            next: Some(PAGE_SIZE),
            sample: Some(Sample::default()),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&first, Ok(batch), now);

        let page = Check::new(&state, SUBJECT, now, true).unwrap();
        let capped = ArrivalBatch {
            capped_day: Some(now.date()),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&page, Ok(capped), now);
        state = restart(&state);

        let earlier = Check::new(&state, SUBJECT, now, true).unwrap();
        assert_eq!(earlier.page.start, 0);
        assert_eq!(earlier.page.through, now.date().previous_day().unwrap());
        assert_eq!(earlier.page.from, first.page.from);
    }

    #[test]
    fn exhausted_scoped_day_stays_finished_until_the_head_changes() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let today = now.date();
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let first = Check::new(&state, SUBJECT, now, false).unwrap();
        let head = |count| ArrivalBatch {
            next: Some(PAGE_SIZE),
            sample: Some(Sample {
                count,
                from: Some(first.page.from),
                complete_days: [first.page.from, today.previous_day().unwrap()].into(),
                day_offsets: vec![(today, 0)],
                ..Sample::default()
            }),
            ..ArrivalBatch::default()
        };
        let total = PAGE_SIZE + 1;
        let mut initial = head(total);
        initial.failed.insert("W3".into(), today);
        state.apply_arrivals(&first, Ok(initial), now);

        let page = Check::for_day(&state, SUBJECT, now, today).unwrap();
        let recovered = ArrivalBatch {
            papers: vec![paper(3, today)],
            next: Some(PAGE_SIZE),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&page, Ok(recovered), now);
        let last = Check::for_day(&state, SUBJECT, now, today).unwrap();
        assert_eq!(last.page.start, PAGE_SIZE);
        let mut failed = ArrivalBatch::default();
        failed.failed.insert("W101".into(), today);
        state.apply_arrivals(&last, Ok(failed), now);
        state = restart(&state);

        let refresh = Check::new(&state, SUBJECT, now, false).unwrap();
        state.apply_arrivals(&refresh, Ok(head(total)), now);
        let sample = state.follows[SUBJECT].sample.as_ref().unwrap();
        assert!(sample.unavailable_days.contains(&today));
        assert!(!sample.exhausted_days.contains(&today));

        let retry = Check::for_day(&state, SUBJECT, now, today).unwrap();
        state.apply_arrivals(&retry, Ok(ArrivalBatch::default()), now);
        state = restart(&state);
        let sample = state.follows[SUBJECT].sample.as_ref().unwrap();
        assert!(sample.unavailable_days.is_empty());
        assert!(sample.exhausted_days.contains(&today));

        let refresh = Check::new(&state, SUBJECT, now, false).unwrap();
        state.apply_arrivals(&refresh, Ok(head(total)), now);
        assert!(Check::new(&state, SUBJECT, now, true).is_none());
        assert!(Check::for_day(&state, SUBJECT, now, today).is_none());

        let changed = Check::new(&state, SUBJECT, now, false).unwrap();
        state.apply_arrivals(&changed, Ok(head(total + 6)), now);
        assert!(Check::for_day(&state, SUBJECT, now, today).is_some());
    }

    #[test]
    fn unchanged_refresh_after_the_last_page_does_not_offer_that_page_again() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let first = Check::new(&state, SUBJECT, now, false).unwrap();
        let sample = Sample {
            from: Some(first.page.from),
            count: PAGE_SIZE + 1,
            ..Sample::default()
        };
        let head = || ArrivalBatch {
            next: Some(PAGE_SIZE),
            sample: Some(sample.clone()),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&first, Ok(head()), now);

        let last = Check::new(&state, SUBJECT, now, true).unwrap();
        state.apply_arrivals(&last, Ok(ArrivalBatch::default()), now);
        state = restart(&state);

        let refresh = Check::new(&state, SUBJECT, now, false).unwrap();
        state.apply_arrivals(&refresh, Ok(head()), now);
        assert!(Check::new(&state, SUBJECT, now, true).is_none());
    }

    #[test]
    fn older_backfill_cannot_displace_today_from_the_retained_window() {
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow(SUBJECT, now);
        let check = Check::new(&state, SUBJECT, now, false).unwrap();
        let today = ArrivalBatch {
            papers: vec![paper(1, now.date())],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(today), now);

        let next = Check::new(&state, SUBJECT, now, false).unwrap();
        let yesterday = now.date().previous_day().unwrap();
        let history = ArrivalBatch {
            papers: (2..=MAX_ARRIVALS + 1)
                .map(|index| paper(index, yesterday))
                .collect(),
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&next, Ok(history), now);

        let saved = restart(&state);
        assert_eq!(saved.events.len(), MAX_ARRIVALS);
        assert_eq!(saved.events["W1"].feed_date(), now.date());
    }

    #[test]
    fn retired_work_is_not_reintroduced_as_a_new_edition_after_restart() {
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow("field:17", now);
        let check = Check::new(&state, "field:17", now, false).unwrap();
        let digest = blake3::hash(b"first edition").to_string();
        let paper = Paper {
            id: PaperId::openalex("W1", &digest).unwrap(),
            title: "Oldest".into(),
            authors: Vec::new(),
            summary: String::new(),
            categories: Vec::new(),
            pdf_url: "offline".into(),
            pdf_check_failed: false,
            published_at: None,
            publication: None,
        };
        let initial = ArrivalBatch {
            papers: vec![paper.clone()],
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(initial), now);
        state.set_read(&super::super::EventId::NewPaper("W1".into()), true);

        let later = now + Duration::DAY;
        let check = Check::new(&state, "field:17", later, false).unwrap();
        let papers = (2..=MAX_ARRIVALS + 1)
            .map(|number| Paper {
                id: PaperId::openalex(&format!("W{number}"), &digest).unwrap(),
                ..paper.clone()
            })
            .collect();
        let batch = ArrivalBatch {
            papers,
            ..ArrivalBatch::default()
        };
        state.apply_arrivals(&check, Ok(batch), later);
        let json = serde_json::to_vec(&state).unwrap();
        let state: InboxState = serde_json::from_slice(&json).unwrap();

        assert_eq!(state.events.len(), MAX_ARRIVALS);
        let retry = Check::new(&state, "field:17", later, false).unwrap();
        assert!(retry.request(1, &state).known.contains("W1"));
    }
}
