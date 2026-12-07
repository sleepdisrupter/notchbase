//! The agents notchbase can watch. A `Provider` is a cheap handle on one entry of the registry in `registry.rs`, so
//! adding an agent is one hook adapter, one install adapter and one registry entry, with no match to extend anywhere.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::registry;

/// One supported agent, named by its registry key: "claude", "codex", ... The key is also what's written in config
/// files, the history log and on the wire between hook and app.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Provider(&'static str);

/// Whose plan usage the Stats page can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usage {
    Claude,
    Codex,
}

/// What the notch can answer for an agent. Anything it can't answer is shown, and the agent asks on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Approvals {
    /// Progress only: when it works, when it needs you and when it's done.
    Progress,
    /// Permission prompts too.
    Permissions,
    /// Permission prompts and multiple-choice questions.
    Questions,
}

/// The mark drawn for an agent. Claude and ChatGPT keep their own, everyone else gets a pearl initial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brand {
    Claude,
    ChatGpt,
    Initial(char),
}

/// How long a held prompt waits for you before the agent asks on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hold {
    pub main: Duration,
    /// In a subagent, which can't wait as long.
    pub in_agent: Duration,
}

/// What one agent is, apart from how its hooks are read and written.
#[derive(Clone, Copy, Debug)]
pub struct Def {
    pub key: &'static str,
    /// The name beside its prompts: "Claude", "ChatGPT".
    pub title: &'static str,
    /// What you run, for messages: "Claude Code", "Codex".
    pub app: &'static str,
    /// What `assistant.provider` has held since notchbase had one assistant, when that isn't the key.
    pub legacy: Option<&'static str>,
    pub brand: Brand,
    pub usage: Option<Usage>,
    pub approvals: Approvals,
    pub hold: Hold,
    /// Whether denying a permission interrupts the turn, so the agent sends no Stop after it.
    pub interrupts: bool,
    /// What you have to do inside the agent before it runs our hooks, for an agent that asks first.
    pub trust: Option<&'static str>,
}

impl Def {
    pub const fn new(key: &'static str, title: &'static str, app: &'static str, brand: Brand) -> Self {
        let hold = Hold { main: Duration::from_secs(5 * 60), in_agent: Duration::from_secs(5 * 60) };
        Self {
            key,
            title,
            app,
            legacy: None,
            brand,
            usage: None,
            approvals: Approvals::Progress,
            hold,
            interrupts: false,
            trust: None,
        }
    }

    pub const fn legacy(mut self, key: &'static str) -> Self {
        self.legacy = Some(key);
        self
    }

    pub const fn usage(mut self, usage: Usage) -> Self {
        self.usage = Some(usage);
        self
    }

    pub const fn approvals(mut self, approvals: Approvals) -> Self {
        self.approvals = approvals;
        self
    }

    pub const fn hold(mut self, main: Duration, in_agent: Duration) -> Self {
        self.hold = Hold { main, in_agent };
        self
    }

    pub const fn interrupts(mut self) -> Self {
        self.interrupts = true;
        self
    }

    pub const fn trust(mut self, note: &'static str) -> Self {
        self.trust = Some(note);
        self
    }
}

/// Names for the agents the code mentions itself: the first two, and the ones whose adapters credit their own events.
#[allow(non_upper_case_globals)]
impl Provider {
    pub const Claude: Provider = Provider("claude");
    pub const Codex: Provider = Provider("codex");
    pub const Gemini: Provider = Provider("gemini");
    pub const Cursor: Provider = Provider("cursor");
    pub const Copilot: Provider = Provider("copilot");
    pub const Qwen: Provider = Provider("qwen");
    pub const Droid: Provider = Provider("droid");
    pub const Kiro: Provider = Provider("kiro");
    pub const Junie: Provider = Provider("junie");
    pub const Auggie: Provider = Provider("auggie");
    /// An AI client that reached the notch through `notchbase mcp` rather than hooks. It is not in the registry: it has
    /// no hook adapter, no installer entry, no Settings switch and no config key, so `all()` and `from_key` never
    /// yield it.
    pub const Mcp: Provider = Provider("mcp");
}

/// What `Provider::Mcp` is: a neutral pearl "M", never a Claude or ChatGPT mark, which answers multiple choice only.
static MCP_DEF: Def = Def::new("mcp", "AI client", "AI client", Brand::Initial('M')).approvals(Approvals::Questions);

impl Provider {
    /// Every supported agent, in the registry's order.
    pub fn all() -> impl Iterator<Item = Provider> {
        registry::entries().iter().map(|entry| Provider(entry.def.key))
    }

    /// The agent a config or hook argument names, by key or by the name config files used before.
    pub fn from_key(name: &str) -> Option<Provider> {
        let name = name.trim();
        registry::entries()
            .iter()
            .find(|entry| entry.def.key == name || entry.def.legacy == Some(name))
            .map(|entry| Provider(entry.def.key))
    }

    pub fn key(self) -> &'static str {
        self.0
    }

    pub fn def(self) -> &'static Def {
        if self == Self::Mcp {
            return &MCP_DEF;
        }
        // A Provider only comes from the registry or its own constants, so a miss means a constant lost its entry.
        &registry::entry(self).def
    }

    pub fn title(self) -> &'static str {
        self.def().title
    }

    /// What you run, like "Claude Code".
    pub fn app(self) -> &'static str {
        self.def().app
    }

    /// What `assistant.provider` held when this was the one chosen, in the notchbase versions that wrote it.
    #[cfg(test)]
    pub fn config_key(self) -> &'static str {
        let def = self.def();
        def.legacy.unwrap_or(def.key)
    }

    pub fn brand(self) -> Brand {
        self.def().brand
    }

    pub fn usage(self) -> Option<Usage> {
        self.def().usage
    }

    pub fn approvals(self) -> Approvals {
        self.def().approvals
    }

    pub(super) fn hold(self, in_agent: bool) -> Duration {
        let hold = self.def().hold;
        if in_agent { hold.in_agent } else { hold.main }
    }
}

impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Provider({})", self.0)
    }
}

impl Serialize for Provider {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for Provider {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        registry::entries()
            .iter()
            .find(|entry| entry.def.key == name)
            .map(|entry| Provider(entry.def.key))
            .ok_or_else(|| serde::de::Error::custom(format!("unknown agent \"{name}\"")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_live_in_the_registry() {
        for provider in [Provider::Claude, Provider::Codex] {
            assert_eq!(Provider::from_key(provider.key()), Some(provider));
            assert_eq!(provider.def().key, provider.key());
        }
        assert_eq!(Provider::all().count(), registry::entries().len());
    }

    #[test]
    fn mcp_clients_are_not_in_the_registry() {
        assert!(!Provider::all().any(|provider| provider == Provider::Mcp));
        assert_eq!(Provider::from_key("mcp"), None, "no config or hook can name it");
        assert!(serde_json::from_str::<Provider>("\"mcp\"").is_err());
        assert_eq!(Provider::Mcp.def().key, "mcp");
        assert_eq!(Provider::Mcp.brand(), Brand::Initial('M'), "a neutral initial, never a vendor's mark");
        assert_eq!(Provider::Mcp.approvals(), Approvals::Questions);
        assert!(!Provider::Mcp.def().interrupts && Provider::Mcp.usage().is_none());
    }

    #[test]
    fn keys_are_unique_and_names_resolve() {
        let all: Vec<Provider> = Provider::all().collect();
        for (at, provider) in all.iter().enumerate() {
            assert!(!all[..at].contains(provider), "{provider:?} twice");
            assert_eq!(Provider::from_key(provider.config_key()), Some(*provider), "{provider:?}");
        }
        assert_eq!(Provider::from_key("chatgpt"), Some(Provider::Codex));
        assert_eq!(Provider::from_key("codex"), Some(Provider::Codex));
        assert_eq!(Provider::from_key(" claude "), Some(Provider::Claude));
        assert_eq!(Provider::from_key("nobody"), None);
        assert_eq!(Provider::Codex.config_key(), "chatgpt");
        assert_eq!(Provider::Claude.config_key(), "claude");
    }

    #[test]
    fn serialized_as_the_key() {
        assert_eq!(serde_json::to_string(&Provider::Codex).unwrap(), "\"codex\"");
        assert_eq!(serde_json::from_str::<Provider>("\"claude\"").unwrap(), Provider::Claude);
        assert!(serde_json::from_str::<Provider>("\"chatgpt\"").is_err(), "only the key is a wire name");
        assert!(serde_json::from_str::<Provider>("\"nobody\"").is_err());
    }
}
