//! The notch's own switches: the popups it replaces, how it wakes and moves aside, and window layouts.

use egui::{Id, Rect};

use super::rows::{Row, Toggle, toggled};
use super::search::Said;
use crate::bridge::{Action, PanelData};
use crate::pages::PageCtx;
use crate::system::brightness;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotchRow {
    Volume,
    Brightness,
    Bluetooth,
    DeviceBattery,
    Throttle,
    Displays,
    Edge,
    OpenOnHover,
    Keys,
    MusicInNotch,
    #[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
    Menus,
    #[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
    LockScreen,
    #[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
    Haptics,
    #[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
    MenuBar,
    Layouts,
}

use NotchRow::*;

pub(super) const POPUPS: &[NotchRow] = if brightness::SUPPORTED {
    &[Volume, Brightness, Bluetooth, DeviceBattery, Throttle]
} else {
    &[Volume, Bluetooth, DeviceBattery, Throttle]
};
#[cfg(target_os = "macos")]
pub(super) const NOTCH: &[NotchRow] =
    &[MenuBar, Displays, Edge, OpenOnHover, Keys, MusicInNotch, Menus, LockScreen, Haptics];
#[cfg(not(target_os = "macos"))]
pub(super) const NOTCH: &[NotchRow] = &[Displays, Edge, OpenOnHover, Keys, MusicInNotch];
pub(super) const WINDOWS: &[NotchRow] = &[Layouts];

const DEVICES_OFF: &str = "Turn on device notices to use this";

#[cfg(target_os = "macos")]
const VOLUME_DETAIL: &str = "Replaces the macOS volume and media popups";
#[cfg(not(target_os = "macos"))]
const VOLUME_DETAIL: &str = "Replaces the Windows volume and media popups";

impl NotchRow {
    fn title(self) -> &'static str {
        match self {
            Volume => "Volume indicator",
            Brightness => "Brightness indicator",
            Bluetooth => "Bluetooth device notices",
            DeviceBattery => "Device battery",
            Throttle => "Throttle notices",
            Displays => "All displays",
            Edge => "Wake at the top edge",
            OpenOnHover => "Open on hover",
            Keys => "Move away for keys and clicks",
            MusicInNotch => "Music in the notch",
            Menus => "Make room for menus",
            LockScreen => "Show on the lock screen",
            Haptics => "Haptics",
            MenuBar => "Menu bar mode",
            Layouts => "Window layouts",
        }
    }

    /// `devices` is whether device notices are on, which the battery's subtitle depends on.
    fn detail(self, devices: bool) -> &'static str {
        match self {
            Volume => VOLUME_DETAIL,
            Brightness => "Replaces the macOS brightness popup",
            Bluetooth => "A notice when a device connects or disconnects",
            DeviceBattery if !devices => DEVICES_OFF,
            DeviceBattery => "Its charge shows in that notice",
            Throttle => "A notice when it slows to cool off, and when it's back",
            Displays => "Show an island on every screen",
            Edge => "Wakes only when the pointer hits the top",
            OpenOnHover => "Opens when the pointer rests on it; off, on a click",
            Keys => "Slides aside for a held key or a click beside it",
            MusicInNotch => "The song shows on the closed notch while it plays",
            Menus => "Slides right when an app's menus reach it",
            LockScreen => "Stays visible, untouchable, while the Mac is locked",
            Haptics => "A light tap on the trackpad as things open",
            MenuBar => "Your menu bar icons tuck into notchbase",
            Layouts => "Drag a window to the notch to lay it out",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Volume => "sound audio media music popup hud",
            Brightness => "screen display light popup hud",
            Bluetooth => "headphones airpods earbuds speaker accessory connect disconnect popup",
            DeviceBattery => "bluetooth charge level percent headphones airpods",
            Throttle => "temperature heat hot thermal throttling cpu slow speed",
            Displays => "screens monitors external island",
            Edge => "hover open pointer mouse",
            OpenOnHover => "peek pointer mouse cursor rest click open",
            Keys => "keyboard dodge hide",
            MusicInNotch => "song playing now player media track artist closed",
            Menus => "menu bar apps",
            LockScreen => "locked login",
            Haptics => "trackpad vibration feedback",
            MenuBar => "menubar icons hide tray status items bartender ice collapse",
            Layouts => "snap tile halves thirds windows",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Volume => "volume",
            Brightness => "brightness",
            Bluetooth => "bluetooth",
            DeviceBattery => "device.battery",
            Throttle => "throttle",
            Displays => "displays",
            Edge => "edge",
            OpenOnHover => "hover",
            Keys => "keys",
            MusicInNotch => "music",
            Menus => "menus",
            LockScreen => "lock",
            Haptics => "haptics",
            MenuBar => "menu-bar",
            Layouts => "snap",
        }
    }

    pub(super) fn on(self, data: &PanelData) -> bool {
        match self {
            Volume => data.volume_indicator,
            Brightness => data.brightness_indicator,
            Bluetooth => data.bluetooth_indicator,
            DeviceBattery => data.bluetooth_battery && data.bluetooth_indicator,
            Throttle => data.throttle_notices,
            Displays => data.all_displays,
            Edge => data.wake_at_edge,
            OpenOnHover => data.open_on_hover,
            Keys => data.flee_from_keys,
            MusicInNotch => data.music_in_notch,
            Menus => data.dodge_menus,
            LockScreen => data.lock_screen,
            Haptics => data.haptics,
            MenuBar => data.menu_bar.on,
            Layouts => data.snap_windows,
        }
    }

    /// Whether the switch does anything now: a device's battery shows only in a device notice.
    fn usable(self, data: &PanelData) -> bool {
        self != DeviceBattery || data.bluetooth_indicator
    }

    /// What flipping the row writes, from where it stands now.
    fn set(self, on: bool) -> Action {
        match self {
            Volume => Action::SetVolumeIndicator(on),
            Brightness => Action::SetBrightnessIndicator(on),
            Bluetooth => Action::SetBluetoothIndicator(on),
            DeviceBattery => Action::SetBluetoothBattery(on),
            Throttle => Action::SetThrottleNotices(on),
            Displays => Action::SetAllDisplays(on),
            Edge => Action::SetWakeAtEdge(on),
            OpenOnHover => Action::SetOpenOnHover(on),
            Keys => Action::SetFleeFromKeys(on),
            MusicInNotch => Action::SetMusicInNotch(on),
            Menus => Action::SetDodgeMenus(on),
            LockScreen => Action::SetLockScreen(on),
            Haptics => Action::SetHaptics(on),
            MenuBar => Action::SetMenuBar(on),
            Layouts => Action::SetSnapWindows(on),
        }
    }

    pub(super) fn said(self, data: &PanelData) -> Said {
        Said {
            title: self.title().to_owned(),
            detail: self.detail(data.bluetooth_indicator).to_owned(),
            words: self.words(),
        }
    }

    pub(super) fn paint(self, ctx: &mut PageCtx<'_>, rect: Rect, data: &PanelData, live: bool) -> Option<Action> {
        let on = self.on(data);
        let row = Row { rect, title: self.title(), detail: self.detail(data.bluetooth_indicator) };
        let toggle = Toggle {
            id: Id::new(format!("notchbase.settings.{}", self.key())),
            on,
            enabled: live && self.usable(data),
        };
        toggled(ctx, &row, &toggle).then(|| self.set(!on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [NotchRow; 15] = [
        Volume,
        Brightness,
        Bluetooth,
        DeviceBattery,
        Throttle,
        Displays,
        Edge,
        OpenOnHover,
        Keys,
        MusicInNotch,
        Menus,
        LockScreen,
        Haptics,
        MenuBar,
        Layouts,
    ];

    #[test]
    fn each_row_sets_its_own_switch() {
        let mut keys: Vec<&str> = ALL.iter().map(|row| row.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), ALL.len(), "no two rows share an id");
        assert_eq!(Layouts.set(true), Action::SetSnapWindows(true));
        assert_eq!(Volume.set(false), Action::SetVolumeIndicator(false));
        assert!(ALL.iter().all(|row| !row.title().is_empty() && !row.detail(true).is_empty()));
    }

    #[test]
    fn four_rows_for_what_config_json_already_held() {
        assert_eq!(Bluetooth.set(false), Action::SetBluetoothIndicator(false));
        assert_eq!(DeviceBattery.set(true), Action::SetBluetoothBattery(true));
        assert_eq!(OpenOnHover.set(false), Action::SetOpenOnHover(false));
        assert_eq!(MusicInNotch.set(true), Action::SetMusicInNotch(true));
        assert!(POPUPS.contains(&Bluetooth) && POPUPS.contains(&DeviceBattery));
        assert!(NOTCH.contains(&OpenOnHover) && NOTCH.contains(&MusicInNotch));
        let edge = NOTCH.iter().position(|row| *row == Edge);
        assert!(edge < NOTCH.iter().position(|row| *row == OpenOnHover), "hover opening sits with the wake row");
    }

    #[test]
    fn battery_waits_for_device_notices() {
        assert_eq!(DeviceBattery.detail(false), DEVICES_OFF);
        assert_ne!(DeviceBattery.detail(true), DEVICES_OFF);
        assert_eq!(Bluetooth.detail(false), Bluetooth.detail(true), "only the battery's words depend on it");
    }

    #[test]
    fn new_rows_are_found_by_the_words_people_use() {
        let said = |row: NotchRow, devices: bool| Said {
            title: row.title().to_owned(),
            detail: row.detail(devices).to_owned(),
            words: row.words(),
        };
        let found = |row: NotchRow, query: &str| {
            let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
            let said = said(row, true);
            let all = format!("{} {} {}", said.title, said.detail, said.words).to_lowercase();
            terms.iter().all(|term| all.contains(term.as_str()))
        };
        assert!(found(Bluetooth, "airpods") && found(Bluetooth, "bluetooth"));
        assert!(found(DeviceBattery, "battery") && found(DeviceBattery, "airpods charge"));
        assert!(found(OpenOnHover, "hover") && found(OpenOnHover, "peek"));
        assert!(found(MusicInNotch, "music") && found(MusicInNotch, "song"));
    }

    #[test]
    fn no_row_is_cut_short() {
        use crate::pages::harness::Harness;
        let mut harness = Harness::new();
        for row in ALL {
            let cut = harness.frame(Vec::new(), |ctx| {
                let rect = Rect::from_min_size(ctx.rect.min, egui::vec2(ctx.rect.width(), super::super::rows::ROW_H));
                let toggle = Toggle { id: Id::new(row.key()), on: true, enabled: true };
                for devices in [true, false] {
                    toggled(ctx, &Row { rect, title: row.title(), detail: row.detail(devices) }, &toggle);
                }
                let texts = ctx.canvas.shapes.iter().filter_map(|shape| match shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                });
                texts.filter(|text| text.ends_with('\u{2026}')).collect::<Vec<_>>()
            });
            assert!(cut.is_empty(), "{row:?} is cut: {cut:?}");
        }
    }

    #[test]
    fn platform_keeps_its_own_rows() {
        assert_eq!(POPUPS.contains(&Brightness), brightness::SUPPORTED);
        assert!(POPUPS.contains(&Throttle));
        assert_eq!(Throttle.set(false), Action::SetThrottleNotices(false));
        assert_eq!(NOTCH.contains(&Haptics), cfg!(target_os = "macos"));
        assert_eq!(WINDOWS, [Layouts]);
    }
}
