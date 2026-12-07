//! The documented Claude Code status-line payload, independent of the ordinary hook payloads.

use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::{PlanUsage, UsageWindow};

pub(super) fn parse(input: &Value, observed_at: SystemTime) -> Option<PlanUsage> {
    let limits = input.get("rate_limits")?;
    let window = |key: &str, minutes| {
        let window = limits.get(key)?;
        let used = window.get("used_percentage")?.as_f64()?;
        let resets_at = window
            .get("resets_at")
            .and_then(Value::as_u64)
            .and_then(|secs| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(secs)));
        if resets_at.is_some_and(|at| at <= observed_at) {
            return None;
        }
        Some(UsageWindow {
            used: (used / 100.0).clamp(0.0, 1.0) as f32,
            resets_at,
            estimated: false,
            minutes: Some(minutes),
        })
    };
    let five_hour = window("five_hour", 300);
    let weekly = window("seven_day", 10_080);
    (five_hour.is_some() || weekly.is_some()).then_some(PlanUsage::Ready { five_hour, weekly, fetched_at: observed_at })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The rate_limits object from https://code.claude.com/docs/en/statusline#available-data
    const DOCS: &str = include_str!("../../fixtures/claude-statusline.json");

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn documented_subscription_windows() {
        let payload = serde_json::from_str(DOCS).unwrap();
        let Some(PlanUsage::Ready { five_hour: Some(five), weekly: Some(week), fetched_at }) =
            parse(&payload, at(1_738_425_599))
        else {
            panic!("expected both subscription windows");
        };
        assert_eq!((five.used, five.resets_at, five.minutes), (0.235, Some(at(1_738_425_600)), Some(300)));
        assert_eq!((week.used, week.resets_at, week.minutes), (0.412, Some(at(1_738_857_600)), Some(10_080)));
        assert_eq!(fetched_at, at(1_738_425_599));
        assert!(matches!(parse(&payload, at(1_738_425_601)), Some(PlanUsage::Ready { five_hour: None, .. })));
        assert_eq!(parse(&payload, at(1_738_857_601)), None);
        assert_eq!(parse(&serde_json::json!({"hook_event_name": "Stop"}), at(1)), None);
    }
}
