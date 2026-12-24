//! Menu bar mode as the notch sees it: the icons it hides, each with its menu.

use std::sync::Arc;

use egui::ColorImage;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuBarView {
    pub on: bool,
    /// Accessibility is granted. Without it nothing can be read, so nothing is hidden either.
    pub allowed: bool,
    /// The menu bar has been read at least once.
    pub ready: bool,
    pub extras: Vec<MenuExtra>,
    /// Icons that are to stay in the menu bar or be hidden from now on, by their keys. They move once Settings is
    /// closed.
    pub moves: Vec<(String, bool)>,
}

impl MenuBarView {
    /// The icons that are hidden, so notchbase's menu lists them.
    pub fn hidden(&self) -> impl Iterator<Item = &MenuExtra> {
        self.extras.iter().filter(|extra| !extra.stays)
    }

    /// Where the icon will be once everything has moved.
    pub fn will_stay(&self, extra: &MenuExtra) -> bool {
        self.moves.iter().find(|(key, _)| *key == extra.key).map_or(extra.stays, |(_, stay)| *stay)
    }

    pub fn ask_to_keep(&mut self, key: &str, stay: bool) {
        self.moves.retain(|(asked, _)| asked != key);
        if self.extras.iter().any(|extra| extra.key == key && extra.stays != stay) {
            self.moves.push((key.to_owned(), stay));
        }
    }
}

/// One menu bar icon.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuExtra {
    pub id: u64,
    pub key: String,
    pub name: String,
    pub icon: ExtraIcon,
    /// Shown right after the name.
    pub charge: Option<Charge>,
    /// It stays in the menu bar, right of notchbase, instead of being hidden.
    pub stays: bool,
    /// Its menu. Empty for one that can only open a popup of its own.
    pub entries: Vec<MenuEntry>,
}

/// How full the battery is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Charge {
    pub percent: u8,
    pub charging: bool,
    pub low_power: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only a Mac has these icons"))]
#[derive(Clone, Debug, PartialEq)]
pub enum ExtraIcon {
    App(Option<Arc<ColorImage>>),
    System(SystemExtra),
}

/// The icons macOS puts there itself, as far as notchbase has a drawing for them.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only a Mac has these icons"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemExtra {
    Wifi,
    Battery,
    Bluetooth,
    Sound,
    Focus,
    Display,
    Playing,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
pub enum MenuEntry {
    Separator,
    Item(MenuItem),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuItem {
    pub id: u64,
    pub title: String,
    pub enabled: bool,
    pub ticked: Tick,
    /// Its shortcut as a menu writes it, like ⇧⌘Q.
    pub keys: String,
    pub entries: Vec<MenuEntry>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
pub enum Tick {
    #[default]
    No,
    Yes,
    /// Some of what it stands for is on.
    Partly,
}
