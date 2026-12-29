use std::time::{Duration, Instant};

use time::Date;

use super::InboxState;

const COLLECT_FOR: Duration = Duration::from_secs(2);
pub(in crate::workspace) const MAX_EXACT: usize = 100;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::workspace) enum Count {
    #[default]
    Loading,
    Known(usize),
    Unavailable,
}

#[derive(Default)]
pub(super) struct Badge {
    pub displayed: Count,
    confirmed: Option<usize>,
    cap_confirmed: bool,
    started: Option<Instant>,
}

impl Badge {
    // Storage replies can stream individual papers. Recount only when the
    // underlying snapshot changes, never on animation frames or view filters.
    pub fn observe(&mut self, state: &InboxState, today: Date, reset: bool) {
        let mut count = 0;
        let mut stable = 0;
        for event in state.events.values() {
            if event.feed_date() != today || !state.visible_at(event, today) {
                continue;
            }

            if !event.verified_external()
                && !state
                    .matching_subjects(event)
                    .iter()
                    .any(|key| state.follows.contains_key(*key))
            {
                continue;
            }

            count += 1;

            // A MED record can merge into an archive row. An announcement
            // without an indexed subject can still lose its presumed PDF.
            if !event.paper.id.work_id().starts_with("MED") && !event.subjects.is_empty() {
                stable += 1;
            }
        }

        self.cap_confirmed = stable > MAX_EXACT;

        // Only a completed check advances a follow's checkpoint. Empty queues
        // also occur when providers are offline, paused or over quota.
        let importing = state
            .pending_import
            .iter()
            .any(|key| state.sources.tracks(key));
        let covered = !importing
            && state
                .follows
                .values()
                .all(|follow| follow.covers_day(today, state.include_without_pdf));
        self.confirmed = (count > 0 || covered).then_some(count);

        if reset || state.follows.is_empty() {
            self.started = Some(Instant::now());
            self.displayed = self.confirmed.map_or(Count::Loading, Count::Known);
        }
    }

    pub fn advance(&mut self, checking: bool, now: Instant) -> bool {
        let previous = self.displayed;
        if !checking {
            self.displayed = self.confirmed.map_or(Count::Unavailable, Count::Known);
            self.started = None;
        } else if !matches!(previous, Count::Known(_)) {
            let started = self.started.get_or_insert(now);
            self.displayed = Count::Loading;

            if now.duration_since(*started) >= COLLECT_FOR
                && let Some(count @ 1..) = self.confirmed
                && (count <= MAX_EXACT || self.cap_confirmed)
            {
                self.displayed = Count::Known(count);
            }
        }

        previous != self.displayed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;

    #[test]
    fn cold_snapshot_holds_until_settlement_and_warm_refresh_never_crawls() {
        let start = Instant::now();
        let mut badge = Badge {
            started: Some(start),
            ..Badge::default()
        };
        for (millis, count, expected) in [
            (100, 1, Count::Loading),
            (900, 2, Count::Loading),
            (2000, 3, Count::Known(3)),
            (3000, 4, Count::Known(3)),
            (9000, 9, Count::Known(3)),
        ] {
            badge.confirmed = Some(count);
            badge.advance(true, start + Duration::from_millis(millis));
            assert_eq!(badge.displayed, expected);
        }

        let later = start + Duration::from_secs(10);
        badge.advance(false, later);
        assert_eq!(badge.displayed, Count::Known(9));

        badge.confirmed = Some(12);
        badge.advance(true, later);
        assert_eq!(badge.displayed, Count::Known(9));
        badge.advance(false, later);
        assert_eq!(badge.displayed, Count::Known(12));
    }

    #[test]
    fn indexed_papers_can_confirm_the_cap_before_other_requests_finish() {
        use crate::{
            arxiv::{CoverageCompletion, CoverageResult},
            paper::PaperId,
            workspace::dialog_tests::paper,
        };

        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow("cs.AI", now);
        let request = state.refresh_request("cs.AI", now).unwrap();
        let papers = (1..=101)
            .map(|index| {
                let mut row = paper();
                row.id = PaperId::new(format!("2612.{index:05}"), std::num::NonZeroU32::MIN);
                row
            })
            .collect();
        let progress = CoverageCompletion {
            request,
            result: CoverageResult::Progress(papers),
        };
        state.apply(progress, now);

        let mut badge = Badge::default();
        let start = Instant::now();
        badge.advance(true, start);
        badge.observe(&state, now.date(), false);
        badge.advance(true, start + COLLECT_FOR / 2);
        assert_eq!(badge.displayed, Count::Loading);

        badge.advance(true, start + COLLECT_FOR);
        assert_eq!(badge.displayed, Count::Known(101));
    }

    #[test]
    fn late_results_and_reconciled_aliases_do_not_flash_a_cap() {
        let start = Instant::now();
        let mut badge = Badge::default();
        badge.advance(true, start);
        badge.advance(true, start + COLLECT_FOR);
        assert_eq!(badge.displayed, Count::Loading);

        badge.confirmed = Some(101);
        badge.advance(true, start + COLLECT_FOR);
        assert_eq!(badge.displayed, Count::Loading);

        badge.confirmed = Some(100);
        badge.advance(false, start + COLLECT_FOR);
        assert_eq!(badge.displayed, Count::Known(100));
    }

    #[test]
    fn zero_requires_current_success_for_every_eligible_follow_and_pdf_mode() {
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        let mut badge = Badge::default();
        state.follow("cs.AI", now);
        state.follow("field:17", now);
        state.follows.get_mut("cs.AI").unwrap().checkpoint = Some(now);
        state.follows.get_mut("field:17").unwrap().failed_at = Some(now);
        badge.observe(&state, now.date(), true);
        badge.advance(false, Instant::now());
        assert_eq!(badge.displayed, Count::Unavailable);

        let follow = state.follows.get_mut("field:17").unwrap();
        follow.failed_at = None;
        follow.checkpoint = Some(now);
        badge.observe(&state, now.date(), true);
        assert_eq!(badge.displayed, Count::Known(0));

        badge.observe(&state, now.date().next_day().unwrap(), true);
        assert_eq!(badge.displayed, Count::Loading);

        state.include_without_pdf = true;
        badge.observe(&state, now.date(), true);
        assert_eq!(badge.displayed, Count::Loading);
        state.follows.clear();
        badge.observe(&state, now.date(), true);
        assert_eq!(badge.displayed, Count::Known(0));
    }
}
