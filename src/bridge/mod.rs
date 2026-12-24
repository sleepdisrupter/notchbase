//! The types the app and the notch pass each other. Each frame the app fills a `PanelData`, and the
//! notch hands back the `Action`s for whatever was pressed.

mod action;
mod agents;
mod app;
mod connect;
mod dock;
mod live;
mod menu_bar;
mod page;
mod tools;
mod welcome;

pub use crate::find::view::*;
pub use action::*;
pub use agents::*;
pub use app::*;
pub use connect::*;
pub use dock::*;
pub use live::*;
pub use menu_bar::*;
pub use page::*;
pub use tools::*;
pub use welcome::*;

use crate::assistant::Provider;
use crate::audio::Mixer;
use crate::media::NowPlaying;
use crate::shelf::{Notice, Shelf};
use crate::stats::Snapshot;
use crate::tools::ImageStore;
use crate::tools::shortcuts::ShortcutView;

pub struct PanelData<'a> {
    pub shortcuts: &'a [ShortcutView],
    pub tabs: &'a [Tab],
    pub tools: &'a [ToolView],
    pub catalog: &'a [ToolInfo],
    pub locations: &'a Locations,
    pub images: &'a ImageStore,
    pub mixer: &'a Mixer,
    pub now_playing: Option<&'a NowPlaying>,
    pub stats: &'a Snapshot,
    pub shelf: &'a Shelf,
    pub shelf_notice: Option<&'a Notice>,
    pub agents: &'a AgentsView,
    pub find: &'a FindView,
    pub welcome: &'a WelcomeView,
    pub typing: bool,
    /// The agent whose plan usage the Stats page shows.
    pub assistant: Option<Provider>,
    /// Every agent notchbase can watch: whether it is on, and whether it is installed here.
    pub assistants: &'a [AgentSwitch],
    /// Where each AI client stands for "Add notchbase to your AIs".
    pub connect: &'a ConnectView,
    pub questions_in_notch: bool,
    pub progress_in_notch: bool,
    pub volume_indicator: bool,
    pub brightness_indicator: bool,
    pub all_displays: bool,
    pub wake_at_edge: bool,
    pub flee_from_keys: bool,
    pub haptics: bool,
    pub dodge_menus: bool,
    pub snap_windows: bool,
    pub throttle_notices: bool,
    /// `bluetooth.indicator`: the notice when a device connects or disconnects.
    pub bluetooth_indicator: bool,
    /// `bluetooth.battery`: the device's battery in that notice.
    pub bluetooth_battery: bool,
    /// `notch.open_on_hover`: the notch peeks when the pointer rests on it; off, it opens on a click.
    pub open_on_hover: bool,
    /// `music.in_notch`: the song shows on the closed notch.
    pub music_in_notch: bool,
    pub lock_screen: bool,
    /// The other menu bar icons and their menus, in menu bar mode.
    pub menu_bar: &'a MenuBarView,
    pub app: AppView,
    pub dock: &'a DockView,
}

impl PanelData<'_> {
    pub fn tool(&self, slot: ToolSlot) -> Option<&ToolView> {
        self.tools.iter().find(|tool| tool.slot == slot)
    }
}
