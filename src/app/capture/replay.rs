//! Bridge the bundled Record Screen tool to the app-owned replay session.

use std::borrow::Cow;
use std::time::Instant;

use notchbase_sdk::protocol::{Event, Value};
use screen_recorder::{ID, REPLAY_ARMED, REPLAY_LENGTH, REPLAY_STATUS};

use crate::app::App;
use crate::app::tools::{is_replay_hotkey, replay_slot};
use crate::bridge::ToolSlot;
use crate::config::Config;
use crate::record::Display;
use crate::shelf::Notice;
use crate::tools::Tools;

impl App {
    /// Call before writing a tool setting to config. The arm switch only lives in memory.
    pub(in crate::app) fn set_replay_setting(&mut self, slot: ToolSlot, key: &str, value: &Value) -> bool {
        route_replay_setting(replay_slot(&self.tools), slot, key, value, |armed| {
            if armed {
                let display = self.notches.active().and_then(|notch| notch.window().primary_monitor());
                let result = display
                    .as_ref()
                    .ok_or_else(|| "No primary display is available for Instant Replay".into())
                    .and_then(|display| self.recorder.replay.arm(Display::of(display)));
                if let Err(text) = result {
                    self.post_shelf_notice(Notice { text, ok: false }, Instant::now());
                }
            } else {
                self.recorder.replay.disarm();
            }
            self.sync_instant_replay();
            self.redraw_notch();
        })
    }

    /// Intercept the trusted binding before delivering generic tool shortcut events.
    pub(in crate::app) fn replay_hotkey(&mut self, slot: ToolSlot, id: &str, at: Instant) -> bool {
        if !is_replay_hotkey(&self.tools, slot, id) {
            return false;
        }
        if let Err(text) = self.recorder.replay.save(at) {
            self.post_shelf_notice(Notice { text, ok: false }, Instant::now());
        }
        true
    }

    /// Use this projection for starting, configuring and refreshing tools.
    /// The projected values live in memory even when another tool setting is saved.
    pub(in crate::app) fn with_replay_tool_config<T>(&mut self, run: impl FnOnce(&mut Tools, &Config) -> T) -> T {
        let trusted = replay_slot(&self.tools).is_some();
        if !trusted && self.recorder.replay.armed() {
            self.recorder.replay.disarm();
        }
        let replay = &self.recorder.replay;
        let status = replay.armed().then(|| replay.status());
        let projected = projected_config(self.config.config(), trusted, status.as_deref());
        run(&mut self.tools, &projected)
    }

    pub(super) fn sync_instant_replay(&mut self) {
        if let Some(slot) = replay_slot(&self.tools) {
            let window = self
                .config
                .config()
                .tools
                .get(ID)
                .and_then(|tool| tool.settings.get(REPLAY_LENGTH))
                .and_then(Value::as_str)
                .and_then(|value| value.parse().ok())
                .unwrap_or(60);
            self.recorder.replay.set_length(window);
            let replay = &self.recorder.replay;
            let status = replay.armed().then(|| replay.status());
            let status_changed = self.tools.setting(slot, REPLAY_STATUS).and_then(Value::as_str).unwrap_or("")
                != status.as_deref().unwrap_or("");
            let arm = self.tools.setting(slot, REPLAY_ARMED).and_then(Value::as_bool).unwrap_or(false);
            if (status_changed || arm != status.is_some())
                && let Some(host) = self.tools.host(slot)
            {
                let values = crate::tools::settings_of(
                    &projected_config(self.config.config(), true, status.as_deref()),
                    ID,
                    &host.manifest,
                );
                self.tools.send(slot, Event::Settings { values });
            }
        } else if self.recorder.replay.armed() {
            self.recorder.replay.disarm();
        }
        let Some(outcome) = self.recorder.replay.outcome() else { return };
        let notice = match outcome {
            Ok(saved) => {
                self.panel.shelf.add(vec![saved.path]);
                let text =
                    if saved.copied { "Replay saved · Copied" } else { "Replay saved · Clipboard unavailable" };
                Notice { text: text.into(), ok: true }
            }
            Err(text) => Notice { text, ok: false },
        };
        self.post_shelf_notice(notice, Instant::now());
    }
}

fn route_replay_setting(
    trusted: Option<ToolSlot>,
    slot: ToolSlot,
    key: &str,
    value: &Value,
    set_armed: impl FnOnce(bool),
) -> bool {
    if trusted != Some(slot) {
        return false;
    }
    match key {
        REPLAY_ARMED => set_armed(value.as_bool() == Some(true)),
        REPLAY_STATUS => {}
        _ => return false,
    }
    true
}

fn projected_config<'a>(config: &'a Config, trusted: bool, status: Option<&str>) -> Cow<'a, Config> {
    if !trusted {
        return Cow::Borrowed(config);
    }
    let stale = config
        .tools
        .get(ID)
        .is_some_and(|tool| tool.settings.contains_key(REPLAY_ARMED) || tool.settings.contains_key(REPLAY_STATUS));
    if status.is_none() && !stale {
        return Cow::Borrowed(config);
    }
    let mut projected = config.clone();
    let settings = &mut projected.tools.entry(ID.into()).or_default().settings;
    settings.insert(REPLAY_ARMED.into(), status.is_some().into());
    settings.insert(REPLAY_STATUS.into(), status.unwrap_or("").into());
    Cow::Owned(projected)
}

#[cfg(test)]
mod tests {
    use notchbase_sdk::Tool;

    use super::*;

    #[test]
    fn routes_only_the_bundled_recorders_replay_session_settings() {
        let slot = ToolSlot(1);
        let trusted = Some(slot);
        for armed in [true, false] {
            let mut applied = None;
            assert!(route_replay_setting(trusted, slot, REPLAY_ARMED, &armed.into(), |on| applied = Some(on)));
            assert_eq!(applied, Some(armed));
        }
        let unexpected = |_| panic!("only the bundled recorder's arm switch changes replay");
        assert!(route_replay_setting(trusted, slot, REPLAY_STATUS, &"ignored".into(), unexpected));
        assert!(!route_replay_setting(trusted, slot, REPLAY_LENGTH, &"300".into(), unexpected));
        assert!(!route_replay_setting(trusted, ToolSlot(2), REPLAY_ARMED, &true.into(), unexpected));
        assert!(!route_replay_setting(None, slot, REPLAY_ARMED, &true.into(), unexpected));
    }

    #[test]
    fn replay_projection_uses_session_state_after_config_changes_and_restart() {
        let mut config = Config::default();
        let manifest = screen_recorder::ScreenRecorder::manifest();
        let values = |config: &Config, status: Option<&str>| {
            crate::tools::settings_of(&projected_config(config, true, status), ID, &manifest)
        };
        let initial = values(&config, Some("Replay armed"));
        assert_eq!(initial[REPLAY_ARMED].as_bool(), Some(true));
        assert_eq!(initial[REPLAY_STATUS].as_str(), Some("Replay armed"));

        crate::tools::save_setting(&mut config, ID.into(), REPLAY_LENGTH.into(), "300".into());
        let changed = values(&config, Some("Replay armed"));
        assert_eq!(changed[REPLAY_ARMED].as_bool(), Some(true));
        assert_eq!(changed[REPLAY_LENGTH].as_str(), Some("300"));
        let saved = serde_json::to_vec(&config).unwrap();
        let mut reopened: Config = serde_json::from_slice(&saved).unwrap();
        assert_eq!(values(&reopened, None)[REPLAY_ARMED].as_bool(), Some(false));
        let stale = &mut reopened.tools.get_mut(ID).unwrap().settings;
        stale.insert(REPLAY_ARMED.into(), true.into());
        stale.insert(REPLAY_STATUS.into(), "Replay armed".into());
        let off = values(&reopened, None);
        assert_eq!(off[REPLAY_ARMED].as_bool(), Some(false));
        assert_eq!(off[REPLAY_STATUS].as_str(), Some(""));
        assert_eq!(off[REPLAY_LENGTH].as_str(), Some("300"));
    }
}
