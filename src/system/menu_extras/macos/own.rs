//! Menus for macOS's own icons. Those open popups that can't be read, and only while the icon is in the menu bar. So
//! notchbase lists the essentials itself, and the rest is a press away in System Settings.

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

use notchbase_sdk::protocol::Power;

use crate::bridge::SystemExtra;
use crate::system::menu_extras::entries::Raw;
use crate::system::power;

const PANE: &str = "x-apple.systempreferences:";
const WIFI: &str = "Wi-Fi";
const TICK: &str = "\u{2713}";

#[link(name = "CoreWLAN", kind = "framework")]
unsafe extern "C" {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Deed {
    /// Only says something.
    Nothing,
    Wifi(bool),
    Pane(&'static str),
}

impl Deed {
    /// Whether it was done.
    pub(super) fn act(self) -> bool {
        match self {
            Deed::Nothing => true,
            Deed::Wifi(on) => wifi().is_some_and(|wifi| {
                let none: *mut *mut AnyObject = std::ptr::null_mut();
                unsafe { msg_send![&*wifi, setPower: on, error: none] }
            }),
            Deed::Pane(pane) => NSURL::URLWithString(&NSString::from_str(&format!("{PANE}{pane}")))
                .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url)),
        }
    }
}

/// The menu for an icon, or nothing for one with no settings of its own to lead to.
pub(super) fn menu(icon: SystemExtra) -> Vec<Raw<Deed>> {
    let (title, pane) = match icon {
        SystemExtra::Wifi => ("Wi-Fi Settings…", "com.apple.wifi-settings-extension"),
        SystemExtra::Battery => ("Battery Settings…", "com.apple.Battery-Settings.extension"),
        SystemExtra::Bluetooth => ("Bluetooth Settings…", "com.apple.BluetoothSettings"),
        SystemExtra::Sound => ("Sound Settings…", "com.apple.Sound-Settings.extension"),
        SystemExtra::Focus => ("Focus Settings…", "com.apple.Focus-Settings.extension"),
        SystemExtra::Display => ("Display Settings…", "com.apple.Displays-Settings.extension"),
        SystemExtra::Playing | SystemExtra::Other => return Vec::new(),
    };
    let mut menu = match icon {
        SystemExtra::Wifi => wifi_now(),
        SystemExtra::Battery => battery_now(power::read()),
        _ => Vec::new(),
    };
    if !menu.is_empty() {
        menu.push(separator());
    }
    menu.push(entry(title, Deed::Pane(pane)));
    menu
}

fn entry(title: &str, handle: Deed) -> Raw<Deed> {
    Raw {
        handle,
        title: title.to_owned(),
        enabled: true,
        mark: String::new(),
        key: String::new(),
        modifiers: 0,
        alternate: false,
        entries: Vec::new(),
    }
}

fn word(title: &str) -> Raw<Deed> {
    Raw { enabled: false, ..entry(title, Deed::Nothing) }
}

fn separator() -> Raw<Deed> {
    word("")
}

fn battery_now(power: Power) -> Vec<Raw<Deed>> {
    let Some(level) = power.level else { return Vec::new() };
    let state = match (power.charging, power.plugged) {
        (true, _) => "Charging",
        (false, true) => "Plugged in",
        (false, false) => "On battery",
    };
    vec![word(&format!("{level}%")), word(state)]
}

fn wifi() -> Option<Retained<AnyObject>> {
    let client: &AnyClass = class!(CWWiFiClient);
    let client: Option<Retained<AnyObject>> = unsafe { msg_send![client, sharedWiFiClient] };
    unsafe { msg_send![&*client?, interface] }
}

/// The network's name is only there with access to the location, which isn't worth asking for.
fn wifi_now() -> Vec<Raw<Deed>> {
    let Some(wifi) = wifi() else { return Vec::new() };
    let on: bool = unsafe { msg_send![&*wifi, powerOn] };
    let switch = Raw { mark: if on { TICK } else { "" }.to_owned(), ..entry(WIFI, Deed::Wifi(!on)) };
    let name: Option<Retained<NSString>> = unsafe { msg_send![&*wifi, ssid] };
    let name = name.filter(|_| on).map(|name| word(&name.to_string()));
    [Some(switch), name].into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(menu: &[Raw<Deed>]) -> Vec<&str> {
        menu.iter().map(|raw| raw.title.as_str()).collect()
    }

    #[test]
    fn the_battery_says_how_it_is() {
        let power = |charging, plugged| Power { level: Some(82), charging, plugged };
        assert_eq!(titles(&battery_now(power(false, false))), ["82%", "On battery"]);
        assert_eq!(titles(&battery_now(power(true, true))), ["82%", "Charging"]);
        assert_eq!(titles(&battery_now(power(false, true))), ["82%", "Plugged in"]);
        assert!(battery_now(Power::default()).is_empty(), "a Mac without one");
    }

    #[test]
    fn every_icon_with_settings_leads_to_them() {
        for icon in [SystemExtra::Wifi, SystemExtra::Battery, SystemExtra::Bluetooth, SystemExtra::Sound] {
            let menu = menu(icon);
            assert!(matches!(menu.last(), Some(Raw { handle: Deed::Pane(_), enabled: true, .. })), "{icon:?}");
        }
        assert!(menu(SystemExtra::Other).is_empty(), "its own popup is all there is");
    }
}
