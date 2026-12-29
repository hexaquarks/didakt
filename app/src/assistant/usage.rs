use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

const FIVE_HOURS_MINUTES: u64 = 5 * 60;
const WEEK_MINUTES: u64 = 7 * 24 * 60;
const MAX_LIMIT_AGE: Duration = Duration::from_mins(15);

/// One provider call. Never included in prompts or stored conversation turns.
#[derive(Clone, Copy, Default)]
pub(super) struct Usage {
    pub tokens: Option<u64>,
    weekly: Option<Window>,
    five_hour: Option<Window>,
}

#[derive(Clone, Copy)]
struct Window {
    remaining: u64,
    expires: SystemTime,
}

impl Usage {
    pub fn from_login_limits(response: &Value, now: SystemTime) -> Self {
        let mut usage = Self::default();
        if let Some(codex) = response["rateLimitsByLimitId"].get("codex") {
            // A named bucket can omit the redundant ID inside its snapshot.
            if codex["limitId"].is_null() || codex["limitId"] == "codex" {
                usage.update_windows(codex, now);
            }
        } else {
            usage.update_limits(&response["rateLimits"], now);
        }

        usage
    }

    pub fn update_limits(&mut self, limits: &Value, now: SystemTime) {
        if limits["limitId"] == "codex" {
            self.update_windows(limits, now);
        }
    }

    fn update_windows(&mut self, limits: &Value, now: SystemTime) {
        for window in [&limits["primary"], &limits["secondary"]] {
            let slot = match window["windowDurationMins"].as_u64() {
                Some(WEEK_MINUTES) => &mut self.weekly,
                Some(FIVE_HOURS_MINUTES) => &mut self.five_hour,
                _ => continue,
            };

            *slot = Window::read(window, now, *slot);
        }
    }

    pub fn expire(&mut self, now: SystemTime) -> bool {
        let mut changed = false;
        for slot in [&mut self.weekly, &mut self.five_hour] {
            if slot.is_some_and(|window| window.expires <= now) {
                *slot = None;
                changed = true;
            }
        }

        changed
    }

    pub fn label(&self, now: SystemTime) -> Option<UsageLabel> {
        for (name, window) in [("weekly", self.weekly), ("5h", self.five_hour)] {
            if let Some(window) = window.filter(|window| window.expires > now) {
                let remaining = window.remaining;
                return Some(UsageLabel::Limit(format!("{name} {remaining}% left")));
            }
        }

        self.tokens
            .filter(|count| *count > 0)
            .map(|count| UsageLabel::Tokens(compact(count)))
    }
}

impl Window {
    fn read(value: &Value, now: SystemTime, previous: Option<Self>) -> Option<Self> {
        let used = value["usedPercent"].as_u64().filter(|used| *used <= 100)?;
        let mut expires = now + MAX_LIMIT_AGE;

        if !value["resetsAt"].is_null() {
            let reset = UNIX_EPOCH.checked_add(Duration::from_secs(value["resetsAt"].as_u64()?))?;
            expires = expires.min(reset);
        } else if let Some(previous) = previous.filter(|window| window.expires > now) {
            // A sparse update must not extend a known deadline.
            expires = expires.min(previous.expires);
        }

        (expires > now).then_some(Self {
            remaining: 100 - used,
            expires,
        })
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum UsageLabel {
    Limit(String),
    Tokens(String),
}

fn compact(count: u64) -> String {
    const THOUSAND: u64 = 1_000;
    const MILLION: u64 = 1_000_000;

    if count < THOUSAND {
        return count.to_string();
    }

    // Switch units when rounding to tenths would produce 1000.0K.
    let (unit, suffix) = if count >= MILLION - THOUSAND / 20 {
        (MILLION, "M")
    } else {
        (THOUSAND, "K")
    };

    let step = unit / 10;
    let tenths = count / step + u64::from(count % step >= step / 2);
    format!("{}.{}{suffix}", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sparse_updates_preserve_reset_and_idle_expiry_falls_back_to_tokens() {
        let mut usage = Usage {
            tokens: Some(12400),
            ..Usage::default()
        };
        let now = UNIX_EPOCH + Duration::from_secs(100);
        usage.update_limits(
            &json!({
                "limitId": "codex",
                "primary": {"windowDurationMins": WEEK_MINUTES, "usedPercent": 30, "resetsAt": 120},
                "secondary": {"windowDurationMins": FIVE_HOURS_MINUTES, "usedPercent": 45}
            }),
            now,
        );
        usage.update_limits(
            &json!({
                "limitId": "codex",
                "primary": {"windowDurationMins": WEEK_MINUTES, "usedPercent": 40}
            }),
            now,
        );
        assert_eq!(
            usage.label(now),
            Some(UsageLabel::Limit("weekly 60% left".into()))
        );

        let reset = UNIX_EPOCH + Duration::from_secs(120);
        assert!(usage.expire(reset));
        assert_eq!(
            usage.label(reset),
            Some(UsageLabel::Limit("5h 55% left".into()))
        );

        assert!(usage.expire(now + MAX_LIMIT_AGE));
        assert_eq!(
            usage.label(now + MAX_LIMIT_AGE),
            Some(UsageLabel::Tokens("12.4K".into()))
        );
    }

    #[test]
    fn invalid_or_unidentified_windows_never_imply_a_refill() {
        for invalid in [
            json!({"usedPercent": 30}),
            json!({"windowDurationMins": 60, "usedPercent": 30}),
            json!({"windowDurationMins": WEEK_MINUTES, "usedPercent": 101}),
            json!({"windowDurationMins": WEEK_MINUTES, "usedPercent": -1}),
            json!({"windowDurationMins": WEEK_MINUTES, "usedPercent": 0, "resetsAt": 0}),
        ] {
            let mut usage = Usage::default();
            usage.update_limits(&json!({"limitId":"codex", "primary":invalid}), UNIX_EPOCH);
            assert_eq!(usage.label(UNIX_EPOCH), None);
        }
    }

    #[test]
    fn login_ignores_ambiguous_or_unrelated_limits() {
        let window = json!({"windowDurationMins": WEEK_MINUTES, "usedPercent": 30});
        let unrelated = json!({"limitId": "other", "primary": window});

        for response in [
            json!({}),
            json!({"rateLimits": {"primary": window}}),
            json!({"rateLimits": unrelated}),
            json!({"rateLimitsByLimitId": {"codex": unrelated}}),
            json!({"rateLimitsByLimitId": {"codex": {"primary": "invalid"}}}),
        ] {
            let usage = Usage::from_login_limits(&response, UNIX_EPOCH);
            assert_eq!(usage.label(UNIX_EPOCH), None);
        }
    }

    #[test]
    fn counts_round_to_tenths_before_switching_units() {
        assert_eq!(compact(999), "999");
        assert_eq!(compact(1000), "1.0K");
        assert_eq!(compact(12450), "12.5K");
        assert_eq!(compact(999949), "999.9K");
        assert_eq!(compact(999950), "1.0M");
    }
}
