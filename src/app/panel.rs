//! What the open panel shows, kept between frames, and the `PanelData` built from it.

use std::time::Instant;

use crate::assistant::Provider;
use crate::audio::Mixer;
use crate::bridge::{
    AgentSwitch, AgentsView, AppView, FindView, Locations, MenuBarView, Page, PanelData, Tab, WelcomeView,
};
use crate::config::{self, Config};
use crate::media::NowPlaying;
use crate::poll::Wake;
use crate::shelf::{Notice, Shelf};
use crate::stats::Stats;
use crate::tools::Tools;
use crate::tools::shortcuts::ShortcutView;

use super::assistant::connect::Connector;
use super::config::{assistant_of, switches, watched};
use super::preview::previewing;

pub(super) struct Panel {
    pub(super) mixer: Mixer,
    pub(super) stats: Stats,
    pub(super) shelf: Shelf,
    pub(super) now_playing: Option<NowPlaying>,
    pub(super) agents: AgentsView,
    pub(super) switches: Vec<AgentSwitch>,
    pub(super) connect: Connector,
    pub(super) find: FindView,
    pub(super) welcome: WelcomeView,
    pub(super) dock: crate::system::dock::DockLink,
    pub(super) menu_bar: MenuBarView,
    notice: Option<(Notice, Instant)>,
    last_refresh: Option<Instant>,
}

impl Panel {
    pub(super) fn new(wake: &Wake) -> Self {
        Self {
            mixer: Mixer::new(),
            stats: Stats::new(wake.clone(), !previewing()),
            shelf: Shelf::new(wake.clone()),
            now_playing: None,
            agents: AgentsView::default(),
            switches: Vec::new(),
            connect: Connector::start(wake),
            find: FindView::default(),
            welcome: WelcomeView::default(),
            dock: crate::system::dock::DockLink::default(),
            menu_bar: MenuBarView::default(),
            notice: None,
            last_refresh: None,
        }
    }

    pub(super) fn data<'a>(
        &'a self,
        shortcuts: &'a [ShortcutView],
        tabs: &'a [Tab],
        tools: &'a Tools,
        locations: &'a Locations,
        config: &Config,
        app: AppView,
    ) -> PanelData<'a> {
        PanelData {
            shortcuts,
            tabs,
            tools: tools.views(),
            catalog: tools.catalog(),
            locations,
            images: &tools.images,
            mixer: &self.mixer,
            now_playing: self.now_playing.as_ref(),
            stats: self.stats.snapshot(),
            shelf: &self.shelf,
            shelf_notice: self.notice.as_ref().map(|(notice, _)| notice),
            agents: &self.agents,
            find: &self.find,
            welcome: &self.welcome,
            typing: false,
            assistant: assistant_of(config),
            assistants: &self.switches,
            connect: self.connect.view(),
            questions_in_notch: config.assistant.questions_in_notch,
            progress_in_notch: config.assistant.progress_in_notch,
            volume_indicator: config.volume.indicator,
            brightness_indicator: config.brightness.indicator,
            all_displays: config.displays.all,
            wake_at_edge: config.notch.wake_at_edge,
            flee_from_keys: config.notch.flee_from_keys,
            haptics: config.notch.haptics,
            dodge_menus: config.notch.dodge_menus,
            snap_windows: config.snap.enabled,
            throttle_notices: config.stats.throttle_notices,
            bluetooth_indicator: config.bluetooth.indicator,
            bluetooth_battery: config.bluetooth.battery,
            open_on_hover: config.notch.open_on_hover,
            music_in_notch: config.music.in_notch,
            lock_screen: config.notch.lock_screen,
            menu_bar: &self.menu_bar,
            app,
            dock: self.dock.view(),
        }
    }

    pub(super) fn show_notice(&mut self, notice: Notice, now: Instant) {
        self.notice = Some((notice, now));
    }

    pub(super) fn notice_expiry(&self) -> Option<Instant> {
        self.notice.as_ref().map(|(_, shown)| *shown + config::current().notices.shelf())
    }

    pub(super) fn expire_notice(&mut self, now: Instant) -> bool {
        let expired = self.notice_expiry().is_some_and(|at| now >= at);
        if expired {
            self.notice = None;
        }
        expired
    }

    pub(super) fn refresh(&mut self, page: Option<Page>, assistant: Option<Provider>, now: Instant) -> bool {
        // Whatever the AI clients job found, even when no page is open to show it yet.
        let connected = self.connect.take();
        self.stats.set_heat_demand(page == Some(Page::Stats), config::current().stats.throttle_notices);
        let (agents, visible) = usage_demand(page, &config::current());
        self.stats.set_usage_providers(&agents);
        self.stats.set_usage_visible(visible);
        if page == Some(Page::Settings) {
            self.dock.refresh(now);
            // An agent installed while Settings is open shows up as found.
            self.switches = switches(&config::current());
        }
        let Some(page) = page else {
            self.last_refresh = None;
            return connected;
        };
        let due = self.last_refresh.is_none_or(|at| now.duration_since(at) >= config::current().stats.refresh());
        if due {
            self.last_refresh = Some(now);
            self.sample(page, assistant);
        }
        self.poll_changes(page, due) | connected
    }

    fn sample(&mut self, page: Page, assistant: Option<Provider>) {
        match page {
            Page::Sound | Page::Tools | Page::Media => self.mixer.refresh(),
            Page::Stats => self.stats.sample(assistant),
            Page::Shelf => {
                self.shelf.prune_missing();
            }
            Page::Agents
            | Page::MenuBar
            | Page::Settings
            | Page::Notifications
            | Page::Find
            | Page::WhatsNew
            | Page::Welcome
            | Page::Tool(_) => {}
        }
    }

    fn poll_changes(&mut self, page: Page, sampled: bool) -> bool {
        match page {
            Page::Sound | Page::Tools | Page::Media => self.mixer.poll(),
            Page::Stats => sampled,
            Page::Shelf => sampled || self.shelf.busy().is_some(),
            Page::Agents
            | Page::MenuBar
            | Page::Settings
            | Page::Notifications
            | Page::Find
            | Page::WhatsNew
            | Page::Welcome
            | Page::Tool(_) => false,
        }
    }
}

/// What the Stats page asks of the usage readers: which agents are switched on, so only they are read and get a card,
/// and whether the page is showing, so its numbers are read when it opens and left alone when it closes.
fn usage_demand(page: Option<Page>, config: &Config) -> (Vec<Provider>, bool) {
    (watched(config), page == Some(Page::Stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AgentConfig;

    fn on(config: &mut Config, provider: Provider, enabled: bool) {
        config.assistant.agents.insert(provider.key().to_owned(), AgentConfig { enabled });
    }

    #[test]
    fn the_page_opening_and_closing_sets_whether_usage_is_visible() {
        let config = Config::default();
        assert!(usage_demand(Some(Page::Stats), &config).1);
        for page in [None, Some(Page::Tools), Some(Page::Media), Some(Page::Agents), Some(Page::Settings)] {
            assert!(!usage_demand(page, &config).1, "{page:?}");
        }
    }

    #[test]
    fn the_agents_switched_on_are_the_ones_that_are_read() {
        let mut config = Config::default();
        assert_eq!(usage_demand(Some(Page::Stats), &config).0, [Provider::Claude]);
        on(&mut config, Provider::Gemini, true);
        on(&mut config, Provider::Copilot, true);
        assert_eq!(
            usage_demand(None, &config).0,
            [Provider::Claude, Provider::Gemini, Provider::Copilot],
            "also with the page closed, so a turn ending still reads the numbers for when it opens"
        );
        on(&mut config, Provider::Claude, false);
        assert_eq!(usage_demand(Some(Page::Stats), &config).0, [Provider::Gemini, Provider::Copilot]);
        config.assistant.enabled = false;
        assert!(usage_demand(Some(Page::Stats), &config).0.is_empty(), "the master switch turns every reader off");
    }
}
