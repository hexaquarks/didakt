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
    started: Option<Instant>,
}

impl Badge {
    // Storage replies can stream individual papers. Recount only when the
    // underlying snapshot changes, never on animation frames or view filters.
    pub fn observe(&mut self, state: &InboxState, today: Date, reset: bool) {
        let count = state
            .events
            .values()
            .filter(|event| {
                event.feed_date() == today
                    && state.visible_at(event, today)
                    && (event.verified_external()
                        || state
                            .matching_subjects(event)
                            .iter()
                            .any(|key| state.follows.contains_key(*key)))
            })
            .count();

        // Only a completed check advances a follow's checkpoint. Empty queues
        // also occur when providers are offline, paused or over quota.
        let importing = state
            .pending_import
            .iter()
            .any(|key| state.sources.tracks(key));
        let covered = !importing
            && state.follows.values().all(|follow| {
                follow.include_without_pdf == state.include_without_pdf
                    && follow.checkpoint.is_some_and(|at| at.date() == today)
            });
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

            // A later archive identifier can still merge two Europe PMC rows.
            // Wait for reconciliation before publishing a capped cold count.
            if now.duration_since(*started) >= COLLECT_FOR
                && let Some(count @ 1..=MAX_EXACT) = self.confirmed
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
