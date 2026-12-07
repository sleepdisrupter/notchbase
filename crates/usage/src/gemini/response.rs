//! Gemini's quota reply, as the Gemini CLI reads it: buckets with a remaining fraction and a reset time per model.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::claude::rfc3339;
use crate::source::{Amount, Window};

/// One window per model: when a model has several buckets, the one closest to its limit.
pub(super) fn windows(body: &str) -> Option<Vec<Window>> {
    let root: Value = serde_json::from_str(body).ok()?;
    let root = root.as_object()?;
    if root.contains_key("error") {
        return None;
    }
    let mut models: BTreeMap<&str, Window> = BTreeMap::new();
    for bucket in root.get("buckets").and_then(Value::as_array).into_iter().flatten() {
        let (Some(model), Some(fraction)) =
            (bucket.get("modelId").and_then(Value::as_str), bucket.get("remainingFraction").and_then(Value::as_f64))
        else {
            continue;
        };
        if !fraction.is_finite() {
            continue;
        }
        let used = (1.0 - fraction).clamp(0.0, 1.0) as f32;
        if models.get(model).is_some_and(|seen| seen.used.is_some_and(|seen| seen >= used)) {
            continue;
        }
        let left: Option<f64> =
            bucket.get("remainingAmount").and_then(Value::as_str).and_then(|text| text.parse().ok());
        let amount = left.filter(|_| fraction > 0.0).map(|left| {
            let limit = (left / fraction).round();
            Amount { used: (limit - left).max(0.0), limit }
        });
        models.insert(
            model,
            Window {
                label: model.to_owned(),
                used: Some(used),
                amount,
                resets_at: bucket.get("resetTime").and_then(Value::as_str).and_then(rfc3339::parse),
                minutes: None,
                estimated: false,
            },
        );
    }
    Some(models.into_values().collect())
}

/// The project Code Assist put this login in.
pub(super) fn project(body: &str) -> Option<String> {
    let root: Value = serde_json::from_str(body).ok()?;
    let project = root.get("cloudaicompanionProject")?.as_str()?.trim();
    (!project.is_empty()).then(|| project.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUOTA: &str = include_str!("../../fixtures/gemini-quota.json");
    const LOAD: &str = include_str!("../../fixtures/gemini-load-code-assist.json");

    #[test]
    fn one_window_per_model_the_fullest_bucket_wins() {
        let windows = windows(QUOTA).unwrap();
        let labels: Vec<_> = windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["gemini-2.5-flash", "gemini-2.5-pro"], "a bucket without a fraction is dropped");
        let flash = &windows[0];
        assert_eq!(flash.used, Some(0.88), "the 12 % bucket is the one that limits the model");
        assert_eq!(flash.resets_at, rfc3339::parse("2026-12-08T09:45:00Z"));
        assert_eq!(flash.amount, Some(Amount { used: 880.0, limit: 1000.0 }));
        let pro = &windows[1];
        assert_eq!(
            (pro.used.map(|u| (u * 100.0).round()), pro.amount),
            (Some(15.0), Some(Amount { used: 150.0, limit: 1000.0 }))
        );
    }

    #[test]
    fn errors_and_nonsense_are_not_numbers() {
        assert_eq!(windows(r#"{"error": {"code": 403}}"#), None);
        assert_eq!(windows("<html>"), None);
        assert_eq!(windows("[]"), None);
        assert_eq!(windows("{}"), Some(Vec::new()), "no buckets: a plan without limits");
    }

    #[test]
    fn the_project_comes_from_load_code_assist() {
        assert_eq!(project(LOAD).as_deref(), Some("tidy-grove-4f2a1"));
        assert_eq!(project(r#"{"cloudaicompanionProject": " "}"#), None);
        assert_eq!(project("{}"), None);
    }
}
