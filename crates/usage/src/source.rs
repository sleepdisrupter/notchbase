//! One generic shape for every provider's plan usage, so the Stats page can show a row per provider whatever the
//! provider measures: Claude's 5-hour and weekly shares, a Gemini model's daily requests, Copilot's monthly allowance.

use std::time::SystemTime;

use crate::PlanUsage;

/// The label of Claude's and ChatGPT's session window.
pub const FIVE_HOURS: &str = "5 hours";
/// The label of Claude's and ChatGPT's weekly window.
pub const WEEK: &str = "Week";

/// One limit of a provider: how much is used and when it resets.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// What the limit covers: "5 hours", "Week", a model's name, "Premium requests".
    pub label: String,
    /// The share used, 0 to 1, when the provider reports one.
    pub used: Option<f32>,
    /// The counts behind the share, when the provider reports them.
    pub amount: Option<Amount>,
    pub resets_at: Option<SystemTime>,
    /// The window's length in minutes, when it's a rolling one.
    pub minutes: Option<u64>,
    /// Whether the numbers are guessed, as after a reset time has passed.
    pub estimated: bool,
}

impl Window {
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), used: None, amount: None, resets_at: None, minutes: None, estimated: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Amount {
    pub used: f64,
    pub limit: f64,
}

/// What a provider's row shows when it has no numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Loading,
    Ready,
    /// There is no login for it on this computer.
    SignedOut,
    /// The login is there but was refused. Signing in again in the agent fixes it.
    Expired,
    Error(String),
}

/// One provider's usage: its windows, how it's doing and how old the numbers are.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageSource {
    /// The registry key of the agent: "claude", "codex", "gemini", "copilot".
    pub id: &'static str,
    pub title: &'static str,
    pub state: State,
    pub windows: Vec<Window>,
    /// When the numbers were read (or, for a push, when the provider said so).
    pub updated_at: Option<SystemTime>,
    /// Whether the source is an undocumented endpoint that may change without notice.
    pub fragile: bool,
}

impl UsageSource {
    pub fn new(id: &'static str, title: &'static str, fragile: bool) -> Self {
        Self { id, title, state: State::Loading, windows: Vec::new(), updated_at: None, fragile }
    }

    /// Claude's or ChatGPT's reading in the generic shape.
    pub fn from_plan(id: &'static str, title: &'static str, plan: &PlanUsage) -> Self {
        let mut source = Self::new(id, title, false);
        match plan {
            PlanUsage::Loading => {}
            PlanUsage::Ready { five_hour, weekly, fetched_at } => {
                source.state = State::Ready;
                source.updated_at = Some(*fetched_at);
                for (label, window) in [(FIVE_HOURS, five_hour), (WEEK, weekly)] {
                    source.windows.extend(window.as_ref().map(|w| Window {
                        label: label.to_owned(),
                        used: Some(w.used),
                        amount: None,
                        resets_at: w.resets_at,
                        minutes: w.minutes,
                        estimated: w.estimated,
                    }));
                }
            }
            PlanUsage::SignedOut => source.state = State::SignedOut,
            PlanUsage::Expired => source.state = State::Expired,
            PlanUsage::Error(message) => source.state = State::Error(message.clone()),
        }
        source
    }
}

/// How notchbase learns a provider's usage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// Read today.
    Live { fragile: bool },
    /// A source exists but isn't built: it needs something this crate doesn't have.
    Planned(&'static str),
    /// The vendor has no way to read usage from outside its own app.
    None(&'static str),
}

/// An agent notchbase knows about, and what's known about reading its usage.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub id: &'static str,
    pub title: &'static str,
    pub support: Support,
}

/// Every agent in the registry, with its usage source. The Stats page lists the `Live` ones that are switched on.
pub const KNOWN: [Known; 8] = [
    Known { id: "claude", title: "Claude", support: Support::Live { fragile: false } },
    Known { id: "codex", title: "ChatGPT", support: Support::Live { fragile: false } },
    Known { id: "gemini", title: "Gemini", support: Support::Live { fragile: true } },
    Known { id: "copilot", title: "Copilot", support: Support::Live { fragile: true } },
    Known {
        id: "cursor",
        title: "Cursor",
        support: Support::Planned("Its login sits in an SQLite file and its usage endpoint is undocumented"),
    },
    Known {
        id: "kiro",
        title: "Kiro",
        support: Support::Planned("Its login sits in an SQLite file and its usage endpoint is private"),
    },
    Known {
        id: "droid",
        title: "Droid",
        support: Support::Planned("Needs a Factory API key, and its usage reply isn't documented"),
    },
    Known {
        id: "qwen",
        title: "Qwen",
        support: Support::None("No documented way to read quota: Qwen manages its plans on the vendor's website"),
    },
];

pub fn known(id: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|provider| provider.id == id)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::UsageWindow;

    #[test]
    fn plans_map_to_labelled_windows() {
        let at = UNIX_EPOCH + Duration::from_secs(9);
        let window = |used| UsageWindow { used, resets_at: Some(at), estimated: false, minutes: Some(300) };
        let plan = PlanUsage::Ready { five_hour: window(0.25).into(), weekly: None, fetched_at: at };
        let source = UsageSource::from_plan("claude", "Claude", &plan);
        assert_eq!((source.state.clone(), source.updated_at), (State::Ready, Some(at)));
        assert_eq!(source.windows.len(), 1);
        let five = &source.windows[0];
        assert_eq!(
            (five.label.as_str(), five.used, five.minutes, five.resets_at),
            ("5 hours", Some(0.25), Some(300), Some(at))
        );
        let states = [
            (PlanUsage::Loading, State::Loading),
            (PlanUsage::SignedOut, State::SignedOut),
            (PlanUsage::Expired, State::Expired),
            (PlanUsage::Error("x".into()), State::Error("x".into())),
        ];
        for (plan, state) in states {
            let source = UsageSource::from_plan("codex", "ChatGPT", &plan);
            assert_eq!((source.state, source.windows.len(), source.updated_at), (state, 0, None));
        }
    }

    #[test]
    fn every_provider_is_listed_once_and_gemini_and_copilot_are_fragile() {
        let mut ids: Vec<_> = KNOWN.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), KNOWN.len());
        assert_eq!(known("gemini").map(|p| p.support), Some(Support::Live { fragile: true }));
        assert_eq!(known("claude").map(|p| p.support), Some(Support::Live { fragile: false }));
        assert!(known("nobody").is_none());
    }
}
