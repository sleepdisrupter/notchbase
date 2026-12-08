//! The Stats page's numbers: hardware gauges, the apps and storage behind them, and every agent's plan usage.
//! Each source works off the main thread, and `Stats::sync` copies what's new into the snapshot.
//!
//! Plan usage is event-driven. A reader sleeps until the Stats page opens (`set_usage_visible`, which prefetches), an
//! agent's turn ends (`usage_activity`), Claude Code's status line pushes (`claude_statusline`) or the refresh button
//! is pressed. The agents switched on (`set_usage_providers`) are the only ones whose logins are ever read.

mod apps;
pub(crate) mod disk;
mod hardware;
mod heat;
mod history;
mod sampler;

use std::sync::Arc;
use std::time::SystemTime;

pub use apps::{AppUsage, LISTED, LISTS_APPS, Resource, top};
pub use disk::{Item, Part, PartUsage, Storage};
pub use heat::{HEAT_EVERY, HEAT_KEPT, Heat, Limit, Pressure, Throttle};
pub use history::{DAYS, Day, UsageHistory, Week};
#[cfg(test)]
pub use notchbase_usage::UsageWindow;
pub use notchbase_usage::{KNOWN, PlanUsage, Support, USAGE_STALE_AFTER, UsageSource};

use notchbase_usage::{Claude, Codex, Remote};

use crate::assistant::Provider;
use crate::poll::{Wake, lock};
use hardware::Readings;
use heat::HeatLog;
use history::History;
use sampler::Sampler;

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub gpu_name: Option<String>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub disk_free: Option<u64>,
    pub disk_total: Option<u64>,
    pub listing: Option<Resource>,
    pub apps: Vec<AppUsage>,
    pub storage: Storage,
    pub claude: PlanUsage,
    pub claude_refreshing: bool,
    pub chatgpt: PlanUsage,
    pub chatgpt_refreshing: bool,
    /// One entry per agent that's switched on and has a usage source, in `KNOWN` order: Claude and ChatGPT included.
    pub sources: Vec<UsageSource>,
    /// Whether any of those is being read right now.
    pub sources_refreshing: bool,
    pub history: UsageHistory,
    /// Temperatures and throttling, a reading every `HEAT_EVERY`, oldest first, at most `HEAT_KEPT`.
    pub heat: Vec<Heat>,
}

impl Snapshot {
    /// One agent's row, when it's switched on and has a usage source.
    pub fn source(&self, assistant: Provider) -> Option<&UsageSource> {
        self.sources.iter().find(|source| source.id == assistant.key())
    }

    fn show(&mut self, readings: Readings) {
        self.cpu = readings.cpu;
        self.gpu = readings.gpu;
        self.gpu_name = readings.gpu_name;
        (self.mem_used, self.mem_total) = readings.memory.map(|m| (m.used, m.total)).unzip();
        (self.disk_free, self.disk_total) = readings.disk.map(|d| (d.free, d.total)).unzip();
        if let Some(apps) = readings.apps {
            self.apps = apps;
        }
    }
}

pub struct Stats {
    snapshot: Snapshot,
    sampler: Sampler,
    heat: HeatLog,
    disk: disk::Disk,
    claude: Claude,
    codex: Codex,
    remotes: Vec<Remote>,
    usage: UsageDemand,
    history: History,
}

/// Which agents' usage is read, and whether anyone is looking at it.
#[derive(Default)]
struct UsageDemand {
    on: Vec<&'static str>,
    /// Set by `set_usage_providers`. Until then the agent the Stats page is showing is the one that's on.
    explicit: bool,
    visible: bool,
    dirty: bool,
}

impl UsageDemand {
    fn is_on(&self, id: &str) -> bool {
        self.on.contains(&id)
    }
}

impl Stats {
    pub fn new(wake: Wake, logs_history: bool) -> Self {
        Self {
            snapshot: Snapshot::default(),
            sampler: Sampler::spawn(Arc::clone(&wake)),
            heat: HeatLog::spawn(Arc::clone(&wake)),
            disk: disk::Disk::new(Arc::clone(&wake)),
            history: History::open(Arc::clone(&wake), logs_history),
            codex: Codex::new(Arc::clone(&wake)),
            remotes: notchbase_usage::remotes(&wake),
            usage: UsageDemand::default(),
            claude: Claude::new(wake),
        }
    }

    /// Called once per refresh while the page shows. Asks for new hardware readings and prefetches plan usage when the
    /// page has just opened. `assistant` is the agent shown, which counts as switched on until
    /// `set_usage_providers` says which are.
    pub fn sample(&mut self, assistant: Option<Provider>) {
        self.sampler.request(self.lists_apps());
        if self.snapshot.listing == Some(Resource::Disk) {
            self.disk.measure();
        }
        if let Some(assistant) = assistant.filter(|_| !self.usage.explicit)
            && !self.usage.is_on(assistant.key())
        {
            self.usage.on.push(assistant.key());
            self.usage.dirty = true;
        }
        self.set_usage_visible(true);
        self.apply_usage_demand();
        self.sync();
    }

    /// Which agents are switched on. Only their logins are read, and only they get a row.
    pub fn set_usage_providers(&mut self, watched: &[Provider]) {
        let on: Vec<&'static str> = KNOWN
            .iter()
            .filter(|known| matches!(known.support, Support::Live { .. }))
            .filter(|known| watched.iter().any(|provider| provider.key() == known.id))
            .map(|known| known.id)
            .collect();
        if self.usage.explicit && on == self.usage.on {
            return;
        }
        self.usage.explicit = true;
        self.usage.on = on;
        self.usage.dirty = true;
        self.apply_usage_demand();
        self.sync();
    }

    /// Whether the usage numbers are on screen. Becoming visible prefetches, so they are never stale on opening.
    pub fn set_usage_visible(&mut self, visible: bool) {
        if self.usage.visible != visible {
            self.usage.visible = visible;
            self.apply_usage_demand();
        }
    }

    /// An agent's turn just ended, so its usage just changed. Reads it again, within the provider's minimum gap, even
    /// while the Stats page is closed, so the numbers are current when it opens.
    pub fn usage_activity(&mut self, provider: Provider) {
        if !self.usage.is_on(provider.key()) {
            return;
        }
        match provider {
            Provider::Claude => self.claude.activity(),
            Provider::Codex => self.codex.activity(),
            other => self.remotes.iter_mut().filter(|remote| remote.id() == other.key()).for_each(Remote::activity),
        }
    }

    /// The JSON Claude Code sends a status-line command, forwarded by notchbase's own status-line command. Its
    /// `rate_limits` are Claude's own current numbers. True when it carried any.
    pub fn claude_statusline(&mut self, input: &serde_json::Value) -> bool {
        self.usage.is_on(Provider::Claude.key()) && self.claude.statusline(input, SystemTime::now())
    }

    fn apply_usage_demand(&mut self) {
        let UsageDemand { visible, .. } = self.usage;
        self.claude.set_demand(self.usage.is_on(Provider::Claude.key()), visible);
        self.codex.set_demand(self.usage.is_on(Provider::Codex.key()), visible);
        for remote in &mut self.remotes {
            remote.set_demand(self.usage.is_on(remote.id()), visible);
        }
    }

    pub fn list_apps(&mut self, by: Option<Resource>) {
        self.snapshot.listing = by;
        if self.lists_apps() {
            self.sampler.request(true);
        }
        if by == Some(Resource::Disk) {
            self.disk.measure();
        }
    }

    fn lists_apps(&self) -> bool {
        self.snapshot.listing.is_some_and(Resource::lists_apps)
    }

    /// Shows fixed storage, for previews.
    pub fn pin_storage(&mut self, storage: Storage) {
        self.snapshot.listing = Some(Resource::Disk);
        self.snapshot.storage = storage;
    }

    /// Only an app in the snapshot that's marked quittable is touched.
    pub fn quit_app(&self, key: &str, force: bool) -> bool {
        self.snapshot.apps.iter().any(|app| app.key == key && app.quittable) && apps::quit(key, force)
    }

    /// Shows a fixed app list, for previews.
    pub fn pin_apps(&mut self, by: Resource, apps: Vec<AppUsage>) {
        self.snapshot.listing = Some(by);
        self.snapshot.apps = apps;
    }

    pub fn refresh_usage(&mut self) {
        if self.usage.is_on(Provider::Claude.key()) {
            self.claude.force();
        }
        if self.usage.is_on(Provider::Codex.key()) {
            self.codex.force();
        }
        for remote in self.remotes.iter_mut().filter(|remote| self.usage.is_on(remote.id())) {
            remote.force();
        }
        self.refreshing();
    }

    fn refreshing(&mut self) {
        self.snapshot.claude_refreshing = self.claude.busy();
        self.snapshot.chatgpt_refreshing = self.codex.busy();
        self.snapshot.sources_refreshing =
            self.claude.busy() || self.codex.busy() || self.remotes.iter().any(Remote::busy);
    }

    pub fn sync(&mut self) {
        if let Some(readings) = self.sampler.take() {
            self.snapshot.show(readings);
        }
        if let Some(heat) = self.heat.take() {
            self.snapshot.heat = heat;
        }
        if let Some(storage) = self.disk.take() {
            self.snapshot.storage = storage;
        }
        if let Some(usage) = self.claude.latest() {
            self.history.observe(Provider::Claude, &usage);
            self.snapshot.claude = usage;
            self.usage.dirty = true;
        }
        if let Some(usage) = self.codex.latest() {
            self.history.observe(Provider::Codex, &usage);
            self.snapshot.chatgpt = usage;
            self.usage.dirty = true;
        }
        for remote in &mut self.remotes {
            self.usage.dirty |= remote.latest().is_some();
        }
        if std::mem::take(&mut self.usage.dirty) {
            self.snapshot.sources = self.sources();
        }
        if self.history.sync(SystemTime::now()) {
            self.snapshot.history = *self.history.weeks();
        }
        self.refreshing();
    }

    fn sources(&self) -> Vec<UsageSource> {
        KNOWN
            .iter()
            .filter(|known| self.usage.is_on(known.id))
            .filter_map(|known| match known.id {
                "claude" => Some(UsageSource::from_plan(known.id, known.title, &self.snapshot.claude)),
                "codex" => Some(UsageSource::from_plan(known.id, known.title, &self.snapshot.chatgpt)),
                id => self.remotes.iter().find(|remote| remote.id() == id).map(Remote::source),
            })
            .collect()
    }

    /// Shows a fixed week of usage, for previews.
    pub fn pin_history(&mut self, history: UsageHistory) {
        self.history.pin(history);
        self.snapshot.history = history;
    }

    /// When the computer started or stopped throttling since the last call. Read every frame, whatever page shows.
    pub fn throttle_change(&mut self) -> Option<Throttle> {
        self.heat.take_change()
    }

    /// Whether the Stats page shows and whether throttle notices are on. The temperature graph is sampled either way, so
    /// it has a past when it opens; while it shows, a reading reads every sensor.
    pub fn set_heat_demand(&self, visible: bool, notices: bool) {
        self.heat.set_demand(visible, notices);
    }

    /// Shows fixed temperatures, for previews.
    pub fn pin_heat(&mut self, heat: Vec<Heat>) {
        self.heat = HeatLog::pinned();
        self.snapshot.heat = heat;
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::hardware::{Disk, Memory};
    use super::*;

    #[test]
    fn readings_replace_the_hardware_half() {
        let mut snapshot = Snapshot { claude_refreshing: true, ..Snapshot::default() };
        snapshot.show(Readings {
            cpu: Some(0.25),
            gpu: None,
            gpu_name: Some("Apple M4 GPU".into()),
            memory: Some(Memory { used: 3, total: 8 }),
            disk: Some(Disk { free: 5, total: 9 }),
            apps: Some(vec![AppUsage {
                key: "com.apple.Safari".into(),
                name: "Safari".into(),
                icon: None,
                cpu: 0.1,
                memory: 2,
                quittable: true,
            }]),
        });
        assert_eq!(
            (snapshot.cpu, snapshot.gpu, snapshot.gpu_name.as_deref()),
            (Some(0.25), None, Some("Apple M4 GPU"))
        );
        assert_eq!(
            (snapshot.mem_used, snapshot.mem_total, snapshot.disk_free, snapshot.disk_total),
            (Some(3), Some(8), Some(5), Some(9))
        );
        snapshot.show(Readings::default());
        assert_eq!((snapshot.mem_used, snapshot.mem_total, snapshot.disk_free), (None, None, None));
        assert_eq!(snapshot.apps.len(), 1, "a sample that did not read the apps keeps the last list");
        assert!(snapshot.claude_refreshing && snapshot.claude == PlanUsage::Loading, "Claude state is left alone");
    }

    fn stats() -> Stats {
        Stats::new(Arc::new(|| {}), false)
    }

    fn ids(stats: &Stats) -> Vec<&'static str> {
        stats.snapshot().sources.iter().map(|source| source.id).collect()
    }

    #[test]
    fn only_switched_on_agents_with_a_source_get_a_row() {
        let mut stats = stats();
        stats.set_usage_providers(&[Provider::Gemini, Provider::Claude, Provider::Cursor, Provider::Codex]);
        assert_eq!(ids(&stats), ["claude", "codex", "gemini"], "in the catalogue's order, and Cursor has no source");
        assert!(stats.snapshot().sources.iter().all(|source| source.state == notchbase_usage::State::Loading));
        stats.set_usage_providers(&[Provider::Copilot]);
        assert_eq!(ids(&stats), ["copilot"]);
        stats.set_usage_providers(&[]);
        assert!(ids(&stats).is_empty());
    }

    #[test]
    fn a_turn_ending_in_an_agent_that_is_off_reads_nothing() {
        let mut stats = stats();
        stats.set_usage_providers(&[Provider::Codex]);
        for off in [Provider::Claude, Provider::Gemini, Provider::Copilot, Provider::Cursor] {
            stats.usage_activity(off);
        }
        stats.sync();
        assert!(!stats.snapshot().sources_refreshing, "nothing was asked, so nothing is being read");
        assert_eq!(ids(&stats), ["codex"]);
    }

    #[test]
    fn a_status_line_push_updates_claudes_row_at_once_and_only_when_claude_is_on() {
        let mut stats = stats();
        let in_an_hour = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() + 3600;
        let push =
            serde_json::json!({"rate_limits": {"five_hour": {"used_percentage": 30.0, "resets_at": in_an_hour}}});
        assert!(!stats.claude_statusline(&push), "Claude is not switched on, so nothing is taken");
        stats.set_usage_providers(&[Provider::Claude]);
        assert!(!stats.claude_statusline(&serde_json::json!({"hook_event_name": "Stop"})));
        assert!(stats.claude_statusline(&push));
        stats.sync();
        let source = stats.snapshot().source(Provider::Claude).expect("Claude's row");
        assert_eq!(source.state, notchbase_usage::State::Ready);
        assert_eq!(source.windows.len(), 1);
        assert_eq!((source.windows[0].label.as_str(), source.windows[0].used), ("5 hours", Some(0.3)));
        assert!(
            matches!(&stats.snapshot().claude, PlanUsage::Ready { five_hour: Some(w), .. } if w.minutes == Some(300))
        );
    }
}
