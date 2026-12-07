//! Follows config.json while the app runs and applies whatever changed.

use std::time::Instant;

use winit::event_loop::ActiveEventLoop;

use crate::assistant::{self, Hooks, Provider};
use crate::bridge::AgentSwitch;
use crate::config::{Config, Refresh};

use super::App;
use super::tools::tabs;

impl App {
    pub(super) fn follow_config(&mut self, event_loop: &ActiveEventLoop, now: Instant) {
        match self.config.refresh(now) {
            Refresh::Unchanged => {}
            Refresh::Broken(problem) => self.notify(&problem),
            Refresh::Changed(previous) => self.apply_config(event_loop, &previous),
        }
    }

    fn apply_config(&mut self, event_loop: &ActiveEventLoop, previous: &Config) {
        let current = self.config.config().clone();
        let enabled = |config: &Config| {
            config.tools.iter().filter(|(_, tool)| !tool.enabled).map(|(id, _)| id.clone()).collect::<Vec<_>>()
        };
        if enabled(previous) != enabled(&current) {
            self.reload_tools(event_loop);
        } else {
            if previous.layout.tools != current.layout.tools {
                self.reorder_tools();
            }
            // Through replay's view of the config, so an outside edit keeps Instant Replay armed.
            self.configure_tools();
            let shortcuts = |config: &Config| {
                config.tools.iter().map(|(id, tool)| (id.clone(), tool.shortcuts.clone())).collect::<Vec<_>>()
            };
            if shortcuts(previous) != shortcuts(&current) {
                self.rebind_shortcuts();
            }
        }
        self.tabs = tabs(&current, self.tools.hosts());
        if previous.displays.all != current.displays.all {
            self.rearrange = true;
        }
        self.follow_auto_update(previous);
        self.follow_find(previous);
        self.follow_whats_new(previous);
        if previous.volume.indicator != current.volume.indicator
            || previous.brightness.indicator != current.brightness.indicator
        {
            self.start_volume_indicator();
        }
        if hooked(previous) != hooked(&current) {
            let was: Vec<Provider> = hooked(previous).into_iter().map(|(provider, _)| provider).collect();
            let added: Vec<Provider> =
                watched(&current).into_iter().filter(|provider| !was.contains(provider)).collect();
            self.connect_assistant(&was, &added, true);
        }
        self.redraw_notch();
    }
}

/// The agents to hook, each with how much of it: every agent that is on, with questions or with progress only.
pub(super) fn hooked(config: &Config) -> Vec<(Provider, Hooks)> {
    let hooks = match (config.assistant.questions_in_notch, config.assistant.progress_in_notch) {
        (true, _) => Hooks::Questions,
        (false, true) => Hooks::Progress,
        (false, false) => return Vec::new(),
    };
    watched(config).into_iter().map(|provider| (provider, hooks)).collect()
}

/// Every agent that is on, in the registry's order. Each has its own switch, and an agent without one is on only when
/// it's the `provider` an older notchbase chose, so a config from before the switches keeps what it had.
pub(super) fn watched(config: &Config) -> Vec<Provider> {
    if !config.assistant.enabled {
        return Vec::new();
    }
    let chosen = chosen(config);
    Provider::all()
        .filter(|provider| match config.assistant.agents.get(provider.key()) {
            Some(agent) => agent.enabled,
            None => *provider == chosen,
        })
        .collect()
}

/// The agent `assistant.provider` names. An unknown name is Claude, as it always was.
fn chosen(config: &Config) -> Provider {
    Provider::from_key(&config.assistant.provider).unwrap_or(Provider::Claude)
}

/// Every agent with whether it's on and whether it's installed here, for the Settings rows.
pub(super) fn switches(config: &Config) -> Vec<AgentSwitch> {
    let on = watched(config);
    Provider::all()
        .map(|provider| AgentSwitch { provider, on: on.contains(&provider), found: assistant::detected(provider) })
        .collect()
}

/// The agent whose plan usage the Stats page shows: the chosen one when it's on, else the first that has a plan.
pub(super) fn assistant_of(config: &Config) -> Option<Provider> {
    let on = watched(config);
    let with_plan = |provider: &&Provider| provider.usage().is_some();
    on.iter()
        .find(|provider| **provider == chosen(config))
        .filter(with_plan)
        .or_else(|| on.iter().find(with_plan))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AgentConfig;

    fn on(config: &mut Config, provider: Provider, enabled: bool) {
        config.assistant.agents.insert(provider.key().to_owned(), AgentConfig { enabled });
    }

    #[test]
    fn plan_usage_follows_the_chosen_agent() {
        let mut config = Config::default();
        assert_eq!(assistant_of(&config), Some(Provider::Claude));
        config.assistant.provider = "codex".into();
        assert_eq!(assistant_of(&config), Some(Provider::Codex));
        config.assistant.provider = "chatgpt".into();
        assert_eq!(assistant_of(&config), Some(Provider::Codex), "the name from before the switches still works");
        config.assistant.enabled = false;
        assert_eq!(assistant_of(&config), None);
        assert_eq!(Provider::Codex.config_key(), "chatgpt");
    }

    #[test]
    fn old_config_keeps_its_one_agent() {
        let mut config = Config::default();
        assert_eq!(watched(&config), [Provider::Claude]);
        config.assistant.provider = "chatgpt".into();
        assert_eq!(watched(&config), [Provider::Codex]);
        config.assistant.provider = "unheard-of".into();
        assert_eq!(watched(&config), [Provider::Claude], "an unknown name was always Claude");
    }

    #[test]
    fn switches_add_agents_and_the_master_switch_wins() {
        let mut config = Config::default();
        on(&mut config, Provider::Codex, true);
        assert_eq!(watched(&config), [Provider::Claude, Provider::Codex]);
        on(&mut config, Provider::Claude, false);
        assert_eq!(watched(&config), [Provider::Codex]);
        assert_eq!(assistant_of(&config), Some(Provider::Codex), "the chosen one is off, so plan usage moves on");
        config.assistant.enabled = false;
        assert!(watched(&config).is_empty() && hooked(&config).is_empty());
    }

    #[test]
    fn hooks_follow_the_switches() {
        let mut config = Config::default();
        on(&mut config, Provider::Codex, true);
        assert_eq!(hooked(&config), [(Provider::Claude, Hooks::Questions), (Provider::Codex, Hooks::Questions)]);
        config.assistant.questions_in_notch = false;
        assert_eq!(hooked(&config), [(Provider::Claude, Hooks::Progress), (Provider::Codex, Hooks::Progress)]);
        config.assistant.progress_in_notch = false;
        assert!(hooked(&config).is_empty());
        assert_eq!(watched(&config).len(), 2, "usage still shows with both off");
    }

    /// A config.json as notchbase wrote it before every agent had a switch (a version 4 file, from the default file in
    /// the wiki, with Codex chosen and questions turned off).
    const OLD: &str = r##"{
  "version": 4,
  "displays": { "all": false },
  "notch": {
    "open_on_hover": true, "wake_at_edge": true, "flee_from_keys": true, "haptics": false, "dodge_menus": true,
    "lock_screen": true, "hover_delay_ms": 120, "close_delay_ms": 220, "start_page": "tools",
    "collapse_before_capture_ms": 260
  },
  "music": { "in_notch": true, "dance": true, "open_to_player": true, "reveal_ms": 4000, "hover_reveal_ms": 300 },
  "stats": { "refresh_ms": 1000, "throttle_notices": true },
  "assistant": { "enabled": true, "provider": "chatgpt", "questions_in_notch": false, "progress_in_notch": true },
  "updates": { "automatic": true, "seen": "0.14.0" },
  "annotate": { "color": "#EC545A", "size": 5.0 }
}"##;

    #[test]
    fn real_old_config_loads_unchanged() {
        let config: Config = serde_json::from_str(OLD).unwrap();
        assert!(config.assistant.agents.is_empty());
        assert_eq!(watched(&config), [Provider::Codex], "the agent it had stays on, and only that one");
        assert_eq!(hooked(&config), [(Provider::Codex, Hooks::Progress)]);
        assert_eq!(assistant_of(&config), Some(Provider::Codex));
        assert!(!config.notch.haptics && config.music.in_notch);
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved["assistant"].get("agents").is_none(), "a config that never used the switches stays as it was");
        assert_eq!(saved["assistant"]["provider"], "chatgpt");
        let off: Config =
            serde_json::from_str(r#"{ "assistant": { "enabled": false, "provider": "claude" } }"#).unwrap();
        assert!(watched(&off).is_empty(), "off stays off");
    }

    #[test]
    fn switches_survive_a_save() {
        let mut config: Config = serde_json::from_str(OLD).unwrap();
        on(&mut config, Provider::Claude, true);
        let again: Config = serde_json::from_str(&serde_json::to_string_pretty(&config).unwrap()).unwrap();
        assert_eq!(again.assistant, config.assistant);
        assert_eq!(watched(&again), [Provider::Claude, Provider::Codex]);
        let named: Config = serde_json::from_str(
            r#"{ "assistant": { "agents": { "codex": { "enabled": false }, "somebody-new": {} } } }"#,
        )
        .unwrap();
        assert!(watched(&named).len() == 1 && watched(&named)[0] == Provider::Claude);
        assert!(named.assistant.agents.contains_key("somebody-new"), "a switch for an agent this build lacks is kept");
    }
}
