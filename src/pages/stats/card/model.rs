//! What each provider's card says: its limits as labelled shares with a caption, or one plain sentence when there are
//! no numbers. Everything the words depend on is decided here, so the painting only has to place them.

use std::time::SystemTime;

use notchbase_usage::{FIVE_HOURS, State, UsageSource, WEEK, Window};

use crate::stats::USAGE_STALE_AFTER;

use super::super::format::{Wall, count_label, format_ago, resets_text, window_label};

/// The most limits one card lists. A provider with more shows the fullest ones and says how many it left out.
pub(super) const MAX_LINES: usize = 4;
/// At or above this share a limit has been reached.
const FULL: f32 = 0.995;
const PLAN_WINDOWS: usize = 2;
const SEPARATOR: &str = " \u{B7} ";
const UNOFFICIAL: &str = "Read from an unofficial service, which can change without notice";
const NO_LIMITS: &str = "No usage limits on this plan";

/// The shape a card takes, which is all its height depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    /// Numbers are on their way: one shimmering row for each limit the provider usually has.
    Placeholder(usize),
    Lines {
        shown: usize,
        more: usize,
    },
    Message {
        note: bool,
    },
}

pub(super) fn shape(source: &UsageSource) -> Shape {
    match &source.state {
        State::Loading => Shape::Placeholder(if is_plan(source) { PLAN_WINDOWS } else { 1 }),
        State::Ready if source.windows.is_empty() => Shape::Message { note: false },
        State::Ready => {
            let (shown, more) = chosen(&source.windows);
            Shape::Lines { shown: shown.len(), more }
        }
        State::SignedOut | State::Expired => Shape::Message { note: false },
        State::Error(_) => Shape::Message { note: source.fragile },
    }
}

/// Claude and ChatGPT have a 5-hour and a weekly limit.
fn is_plan(source: &UsageSource) -> bool {
    matches!(source.id, "claude" | "codex")
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    /// What keeps the line's bar in place from one frame to the next.
    pub(super) key: String,
    pub(super) label: String,
    /// How full the limit is, 0 to 1.
    pub(super) share: f32,
    pub(super) caption: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Body {
    Placeholder(usize),
    Lines { lines: Vec<Line>, more: usize },
    Message { text: String, note: Option<&'static str> },
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct View {
    pub(super) title: &'static str,
    /// "Updated 12m ago", only when the numbers are old enough to doubt.
    pub(super) stale: Option<String>,
    pub(super) body: Body,
}

pub(super) fn view(source: &UsageSource, now: SystemTime, wall: Wall) -> View {
    let body = match &source.state {
        State::Loading => Body::Placeholder(match shape(source) {
            Shape::Placeholder(rows) => rows,
            _ => 1,
        }),
        State::Ready if source.windows.is_empty() => Body::Message { text: NO_LIMITS.to_owned(), note: None },
        State::Ready => {
            let (windows, more) = chosen(&source.windows);
            Body::Lines { lines: windows.into_iter().map(|window| line(window, now, wall)).collect(), more }
        }
        State::SignedOut => Body::Message { text: signed_out(source), note: None },
        State::Expired => Body::Message { text: expired(source), note: None },
        State::Error(message) => Body::Message { text: message.clone(), note: source.fragile.then_some(UNOFFICIAL) },
    };
    View { title: source.title, stale: stale(source, now), body }
}

/// The limits to list, in the provider's order: all of them, or the fullest few and how many were left out.
fn chosen(windows: &[Window]) -> (Vec<&Window>, usize) {
    if windows.len() <= MAX_LINES {
        return (windows.iter().collect(), 0);
    }
    let mut by_share: Vec<usize> = (0..windows.len()).collect();
    by_share.sort_by(|a, b| share(&windows[*b]).unwrap_or(0.0).total_cmp(&share(&windows[*a]).unwrap_or(0.0)));
    let mut keep = by_share[..MAX_LINES].to_vec();
    keep.sort_unstable();
    (keep.into_iter().map(|at| &windows[at]).collect(), windows.len() - MAX_LINES)
}

fn stale(source: &UsageSource, now: SystemTime) -> Option<String> {
    let age = now.duration_since(source.updated_at?).unwrap_or_default();
    (age > USAGE_STALE_AFTER).then(|| format!("Updated {}", format_ago(age)))
}

/// The share of the limit used, from the share the provider gave or else from its counts.
fn share(window: &Window) -> Option<f32> {
    let counted = window.amount.filter(|amount| amount.limit > 0.0).map(|amount| (amount.used / amount.limit) as f32);
    window.used.or(counted).filter(|share| share.is_finite()).map(|share| share.clamp(0.0, 1.0))
}

fn line(window: &Window, now: SystemTime, wall: Wall) -> Line {
    let share = share(window);
    let used = match (window.amount, share) {
        (Some(amount), _) => Some(format!("{} of {}", count_label(amount.used), count_label(amount.limit))),
        (None, Some(share)) if share >= FULL => Some("Limit reached".to_owned()),
        (None, Some(share)) => Some(format!("{}% used", (share * 100.0).round() as i32)),
        (None, None) => None,
    };
    let resets = window.resets_at.map(|at| resets_text(at, now, wall));
    let caption = [used, resets].into_iter().flatten().collect::<Vec<_>>().join(SEPARATOR);
    Line { key: window.label.clone(), label: label(window), share: share.unwrap_or(0.0), caption }
}

/// "5-hour" and "Weekly" for the plan windows, "2.5 Pro" for a Gemini model, and a provider's own words otherwise.
fn label(window: &Window) -> String {
    match window.label.as_str() {
        FIVE_HOURS => window_label(window.minutes, "5-hour"),
        WEEK => window_label(window.minutes, "Weekly"),
        other => model_name(other),
    }
}

fn model_name(id: &str) -> String {
    let Some(rest) = id.strip_prefix("gemini-") else { return id.to_owned() };
    let words: Vec<String> = rest
        .split('-')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        })
        .collect();
    words.join(" ")
}

fn signed_out(source: &UsageSource) -> String {
    match source.id {
        "claude" => "Sign in to Claude or Claude Code to see usage".to_owned(),
        "codex" => "Use Codex on this computer to see ChatGPT usage".to_owned(),
        "gemini" => "Sign in to the Gemini CLI to see usage".to_owned(),
        "copilot" => "Sign in to GitHub Copilot in your editor to see usage".to_owned(),
        _ => format!("Sign in to {} to see usage", source.title),
    }
}

fn expired(source: &UsageSource) -> String {
    match source.id {
        "claude" => "Open the Claude app or run \u{201C}claude\u{201D} to refresh usage".to_owned(),
        "gemini" => "Open the Gemini CLI to refresh usage".to_owned(),
        "copilot" => "Sign in to GitHub Copilot again to see usage".to_owned(),
        _ => format!("Sign in to {} again to see usage", source.title),
    }
}

#[cfg(test)]
mod tests;
