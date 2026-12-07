//! The Copilot user reply: one snapshot per allowance, with what's left of it and the day it renews.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::claude::rfc3339;
use crate::days_from_civil;
use crate::source::{Amount, Window};

const ALLOWANCES: [(&str, &str); 3] =
    [("premium_interactions", "Premium requests"), ("chat", "Chat"), ("completions", "Completions")];

pub(super) fn windows(body: &str) -> Option<Vec<Window>> {
    let root: Value = serde_json::from_str(body).ok()?;
    let snapshots = root.get("quota_snapshots")?.as_object()?;
    let resets_at = root.get("quota_reset_date").and_then(Value::as_str).and_then(reset);
    let windows = ALLOWANCES
        .iter()
        .filter_map(|(key, label)| {
            let snapshot = snapshots.get(*key)?;
            if snapshot.get("unlimited").and_then(Value::as_bool).unwrap_or(false) {
                return None;
            }
            let number = |name: &str| snapshot.get(name).and_then(Value::as_f64).filter(|n| n.is_finite());
            let (entitlement, remaining) = (number("entitlement"), number("remaining"));
            let percent_left =
                number("percent_remaining").or_else(|| Some(remaining? / entitlement.filter(|e| *e > 0.0)? * 100.0))?;
            // An allowance that reports nothing of its own (no entitlement, none left) isn't a limit.
            if entitlement == Some(0.0) && remaining == Some(0.0) {
                return None;
            }
            let amount = entitlement
                .zip(remaining)
                .filter(|(entitlement, _)| *entitlement > 0.0)
                .map(|(limit, left)| Amount { used: (limit - left).max(0.0), limit });
            Some(Window {
                label: (*label).to_owned(),
                used: Some(((100.0 - percent_left) / 100.0).clamp(0.0, 1.0) as f32),
                amount,
                resets_at,
                minutes: None,
                estimated: false,
            })
        })
        .collect();
    Some(windows)
}

/// `2026-12-31` (midnight UTC, as GitHub renews) or a full timestamp.
fn reset(text: &str) -> Option<SystemTime> {
    let text = text.trim();
    let mut parts = text.splitn(3, '-');
    if let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next())
        && text.len() == 10
    {
        let (year, month, day) = (year.parse::<i64>().ok()?, month.parse::<i64>().ok()?, day.parse::<i64>().ok()?);
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let secs = u64::try_from(days_from_civil(year, month, day) * 86_400).ok()?;
        return UNIX_EPOCH.checked_add(Duration::from_secs(secs));
    }
    rfc3339::parse(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = include_str!("../../fixtures/copilot-user.json");

    #[test]
    fn the_premium_allowance_is_the_only_limit_on_a_pro_plan() {
        let windows = windows(USER).unwrap();
        assert_eq!(windows.len(), 1, "unlimited chat and completions are not limits");
        let premium = &windows[0];
        assert_eq!(premium.label, "Premium requests");
        assert_eq!(premium.used.map(|u| (u * 1000.0).round()), Some(300.0));
        assert_eq!(premium.amount, Some(Amount { used: 90.0, limit: 300.0 }));
        assert_eq!(premium.resets_at, rfc3339::parse("2026-12-31T00:00:00Z"));
    }

    #[test]
    fn over_quota_stays_at_the_end_of_the_bar_and_a_missing_percent_is_derived() {
        let over = r#"{"quota_snapshots": {"premium_interactions": {"entitlement": 300, "remaining": -20, "percent_remaining": -6.7}}}"#;
        let window = &windows(over).unwrap()[0];
        assert_eq!((window.used, window.amount), (Some(1.0), Some(Amount { used: 320.0, limit: 300.0 })));
        let derived = r#"{"quota_snapshots": {"chat": {"entitlement": 100, "remaining": 25}}}"#;
        assert_eq!(windows(derived).unwrap()[0].used, Some(0.75));
        assert_eq!(windows(derived).unwrap()[0].resets_at, None);
    }

    #[test]
    fn placeholders_and_nonsense_are_not_numbers() {
        let placeholder = r#"{"quota_snapshots": {"premium_interactions": {"entitlement": 0, "remaining": 0, "percent_remaining": 100}}}"#;
        assert_eq!(windows(placeholder), Some(Vec::new()), "token-billed seats report no allowance");
        assert_eq!(windows(r#"{"quota_snapshots": {"chat": {}}}"#), Some(Vec::new()));
        assert_eq!(windows("<html>"), None);
        assert_eq!(windows("{}"), None, "a reply without snapshots isn't a reading");
    }

    #[test]
    fn reset_dates_come_as_days_or_timestamps() {
        assert_eq!(reset("2026-12-31"), rfc3339::parse("2026-12-31T00:00:00Z"));
        assert_eq!(reset("2026-12-31T08:00:00Z"), rfc3339::parse("2026-12-31T08:00:00Z"));
        assert_eq!(reset("2026-13-01"), None);
        assert_eq!(reset("soon"), None);
    }
}
