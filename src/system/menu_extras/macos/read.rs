//! Finds the icons in the menu bar and keeps hold of their menus. An app stops saying it has an icon while that icon
//! is hidden, but a menu read before still answers, shows its changes and can be pressed. So everything is found
//! while the icons show, and held on to after.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::ColorImage;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use super::ax::Element;
use super::own::{self, Deed};
use super::rooms::Rooms;
use crate::bridge::{Charge, ExtraIcon, MenuEntry, MenuExtra, SystemExtra};
use crate::poll::{Observation, Shift};
use crate::system::menu_extras::entries::{Raw, app_name, entries, id};
use crate::system::menu_extras::{Desk, Report, Request};
use crate::system::permissions::macos::accessibility::trusted;

/// The process macOS draws the menu bar in, whose own icons are Wi-Fi, the battery and the like.
const AGENT: &str = "com.apple.MenuBarAgent";
const ITS_ICONS: &str = "com.apple.menuextra.";
/// These always stay in the menu bar, right of notchbase.
const STAY: [&str; 2] = ["com.apple.menuextra.controlcenter", "com.apple.menuextra.clock"];

const FRESH: Duration = Duration::from_millis(800);
/// Between looks at the menus of an app that has just come to the front.
const SETTLING: Duration = Duration::from_millis(150);
const PERMISSION_CHECK: Duration = Duration::from_secs(1);
/// How long an app gets to put its icon up after it starts.
const SETTLED_IN: f64 = 3.0;
const DEEPEST: usize = 5;
const MOST_ENTRIES: usize = 400;
const LONGEST_READ: Duration = Duration::from_secs(2);
/// The focus goes back to the app that had it before an entry is pressed: some entries act on the app in front.
const FOCUS_SETTLES: Duration = Duration::from_millis(120);
const POPUP_OPENS: Duration = Duration::from_millis(1500);
const POPUP_CHECK: Duration = Duration::from_millis(120);
const NOT_THERE: &str = "That menu bar icon is gone";
const NOT_PRESSED: &str = "Couldn't do that in the menu";

const ON_SCREEN_ONLY: u32 = 1;
/// `kCGMainMenuWindowLevel`.
const MENU_BAR_LAYER: f64 = 24.0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const c_void;
}

struct Kept {
    id: u64,
    key: String,
    app: String,
    pid: i32,
    icon: ExtraIcon,
    charge: Option<Charge>,
    menu: Option<Element>,
    entries: Vec<MenuEntry>,
    handles: HashMap<u64, Handle>,
}

/// What an entry does when it's chosen.
enum Handle {
    Entry(Element),
    Own(Deed),
}

impl Handle {
    fn press(&self) -> bool {
        match self {
            Handle::Entry(entry) => entry.press(),
            Handle::Own(deed) => deed.act(),
        }
    }
}

#[derive(Default)]
struct Reader {
    kept: Vec<Kept>,
    /// Every app that was running at a scan, whether it had an icon or not.
    scanned: HashSet<i32>,
    /// The apps among them that had none, which needn't be looked at again when they start once more.
    without: HashSet<String>,
    icons: HashMap<String, Option<Arc<ColorImage>>>,
    told: Vec<MenuExtra>,
}

pub(in crate::system::menu_extras) fn work(shift: &Shift<Desk>) {
    let mut reader = Reader::default();
    let mut allowed = None;
    let mut watching = false;
    let mut told_of_newcomers = false;
    let mut opened = false;
    let mut rooms = Rooms::default();
    // Another app in front has other menus, so the room is another too.
    let _switches = autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        unsafe {
            [NSWorkspaceDidActivateApplicationNotification, NSWorkspaceActiveSpaceDidChangeNotification]
                .map(|name| Observation::new(&workspace, name, shift.waker()))
        }
    });
    while shift.on_duty() {
        let checkpoint = shift.checkpoint();
        autoreleasepool(|_| {
            let desk = shift.state();
            let now_allowed = trusted();
            if allowed != Some(now_allowed) {
                allowed = Some(now_allowed);
                desk.reports.post(Report::Allowed(now_allowed));
            }
            if now_allowed && let Some(rooms) = rooms.look() {
                desk.reports.post(Report::Rooms(rooms));
            }
            for request in desk.requests.take_all() {
                match request {
                    Request::Watch(on) => {
                        watching = on;
                        // An app may take its time to answer, and the battery needn't wait for it.
                        if on {
                            reader.refresh_own();
                            reader.tell(desk);
                        }
                    }
                    Request::Scan => {
                        reader.scan();
                        told_of_newcomers = false;
                        reader.tell(desk);
                        desk.reports.post(Report::Scanned);
                    }
                    Request::Press(id) => {
                        std::thread::sleep(FOCUS_SETTLES);
                        if !reader.press(id) {
                            desk.reports.post(Report::Failed(NOT_PRESSED));
                        }
                    }
                    Request::Open(key) => {
                        match find(&key) {
                            Some(item) => open(shift, &item),
                            None => desk.reports.post(Report::Failed(NOT_THERE)),
                        }
                        opened = true;
                    }
                }
            }
            // Not while another icon waits its turn: it needs them all to stay.
            if opened && desk.requests.is_empty() {
                opened = false;
                desk.reports.post(Report::Closed);
            }
            if watching && now_allowed {
                let running = running();
                reader.refresh(&running);
                reader.tell(desk);
            } else if now_allowed && reader.has_scanned() && !told_of_newcomers && reader.newcomers(&running()) {
                told_of_newcomers = true;
                desk.reports.post(Report::Newcomers);
            }
        });
        let again = if watching { FRESH } else { PERMISSION_CHECK };
        let again = if rooms.settling() { again.min(SETTLING) } else { again };
        shift.wait(checkpoint, Some(Instant::now() + again));
    }
}

impl Reader {
    fn scan(&mut self) {
        let running = running();
        let mut found: Vec<Kept> = Vec::new();
        for app in &running {
            for (index, item) in extras(app.processIdentifier()).unwrap_or_default().into_iter().enumerate() {
                if let Some(kept) = self.keep(app, index, &item) {
                    found.push(kept);
                }
            }
        }
        // An app that didn't answer this time keeps what it had.
        let alive: HashSet<i32> = running.iter().map(|app| app.processIdentifier()).collect();
        let missed: Vec<Kept> = std::mem::take(&mut self.kept)
            .into_iter()
            .filter(|old| alive.contains(&old.pid) && found.iter().all(|new| new.pid != old.pid))
            .collect();
        self.kept = found.into_iter().chain(missed).collect();
        self.kept.sort_by_cached_key(|kept| (matches!(kept.icon, ExtraIcon::System(_)), kept.name().to_lowercase()));
        self.scanned = alive;
        let with: HashSet<i32> = self.kept.iter().map(|kept| kept.pid).collect();
        self.without
            .extend(running.iter().filter(|app| !with.contains(&app.processIdentifier())).map(|app| bundle(app)));
    }

    fn has_scanned(&self) -> bool {
        !self.scanned.is_empty()
    }

    fn keep(&mut self, app: &NSRunningApplication, index: usize, item: &Element) -> Option<Kept> {
        let bundle = bundle(app);
        let app_name = app.localizedName().map(|name| name.to_string()).unwrap_or_default();
        let name = item.text("AXIdentifier");
        let (key, label, icon) = if bundle == AGENT {
            let label = item.text("AXDescription");
            let label = label.split(',').next().unwrap_or_default().trim().to_owned();
            (name.clone(), label, ExtraIcon::System(system(&name)))
        } else {
            let icon = self.icons.entry(bundle.clone()).or_insert_with(|| crate::audio::app_icon(app)).clone();
            (key(&bundle, &app_name, index), app_name, ExtraIcon::App(icon))
        };
        if label.is_empty() {
            return None;
        }
        let menu = item.children()?.into_iter().find(|child| child.text("AXRole") == "AXMenu");
        let id = id(0, &key, 0);
        let mut kept = Kept {
            id,
            key,
            app: label,
            pid: app.processIdentifier(),
            icon,
            charge: None,
            menu,
            entries: Vec::new(),
            handles: HashMap::new(),
        };
        kept.read();
        Some(kept)
    }

    fn refresh(&mut self, running: &[Retained<NSRunningApplication>]) {
        self.kept.retain(|kept| running.iter().any(|app| app.processIdentifier() == kept.pid));
        self.kept.iter_mut().for_each(Kept::read);
    }

    fn refresh_own(&mut self) {
        self.kept.iter_mut().filter(|kept| matches!(kept.icon, ExtraIcon::System(_))).for_each(Kept::read);
    }

    /// Whether an app has started that may have put an icon up. To find out, all the icons have to come back for a
    /// moment, so not for a background process, one of macOS's own or an app known to have none.
    fn newcomers(&self, running: &[Retained<NSRunningApplication>]) -> bool {
        running.iter().any(|app| {
            let settled = app.launchDate().is_none_or(|at| at.timeIntervalSinceNow() <= -SETTLED_IN);
            settled
                && !self.scanned.contains(&app.processIdentifier())
                && app.activationPolicy() != NSApplicationActivationPolicy::Prohibited
                && may_have_an_icon(&bundle(app), &self.without)
        })
    }

    fn tell(&mut self, desk: &Desk) {
        let extras: Vec<MenuExtra> = self
            .kept
            .iter()
            .map(|kept| MenuExtra {
                id: kept.id,
                key: kept.key.clone(),
                name: kept.name(),
                icon: kept.icon.clone(),
                charge: kept.charge,
                entries: kept.entries.clone(),
            })
            .collect();
        if extras != self.told {
            self.told.clone_from(&extras);
            desk.reports.post(Report::Extras(extras));
        }
    }

    fn press(&self, id: u64) -> bool {
        self.kept.iter().find_map(|kept| kept.handles.get(&id)).is_some_and(Handle::press)
    }
}

impl Kept {
    fn name(&self) -> String {
        app_name(&self.app, &self.entries)
    }

    /// Reads the menu again. One that doesn't answer stays as it was.
    fn read(&mut self) {
        if let ExtraIcon::System(icon) = self.icon {
            let mut handles = HashMap::new();
            self.charge = own::charge(icon);
            self.entries = entries(self.id, own::menu(icon), &mut handles);
            self.handles = handles.into_iter().map(|(id, deed)| (id, Handle::Own(deed))).collect();
            return;
        }
        let Some(menu) = &self.menu else { return };
        let mut budget = Budget { left: MOST_ENTRIES, until: Instant::now() + LONGEST_READ };
        let Some(raws) = raws(menu, DEEPEST, &mut budget) else { return };
        let mut handles = HashMap::new();
        self.entries = entries(self.id, raws, &mut handles);
        self.handles = handles.into_iter().map(|(id, entry)| (id, Handle::Entry(entry))).collect();
    }
}

struct Budget {
    left: usize,
    until: Instant,
}

impl Budget {
    fn spend(&mut self) -> bool {
        let can = self.left > 0 && Instant::now() < self.until;
        self.left = self.left.saturating_sub(1);
        can
    }
}

fn raws(menu: &Element, deepest: usize, budget: &mut Budget) -> Option<Vec<Raw<Element>>> {
    let mut read = Vec::new();
    for item in menu.children()? {
        if !budget.spend() {
            break;
        }
        let inside = item.children().unwrap_or_default().into_iter().find(|child| child.text("AXRole") == "AXMenu");
        let inside = inside.filter(|_| deepest > 1).and_then(|menu| raws(&menu, deepest - 1, budget));
        read.push(Raw {
            title: item.text("AXTitle"),
            enabled: item.number("AXEnabled") == Some(1),
            mark: item.text("AXMenuItemMarkChar"),
            key: item.text("AXMenuItemCmdChar"),
            modifiers: item.number("AXMenuItemCmdModifiers").unwrap_or(0),
            alternate: item.points_elsewhere("AXMenuItemPrimaryUIElement"),
            entries: inside.unwrap_or_default(),
            handle: item,
        });
    }
    Some(read)
}

fn bundle(app: &NSRunningApplication) -> String {
    app.bundleIdentifier().map(|id| id.to_string()).unwrap_or_default()
}

fn may_have_an_icon(bundle: &str, without: &HashSet<String>) -> bool {
    !bundle.is_empty() && !bundle.starts_with("com.apple.") && !without.contains(bundle)
}

fn running() -> Vec<Retained<NSRunningApplication>> {
    let me = std::process::id() as i32;
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    apps.iter().filter(|app| app.processIdentifier() > 0 && app.processIdentifier() != me).collect()
}

/// The app's icons that notchbase takes in. `None` when it has none, or none that shows.
fn extras(pid: i32) -> Option<Vec<Element>> {
    let bar = Element::app(pid)?.element("AXExtrasMenuBar")?;
    let mut items = Vec::new();
    collect(&bar, 3, &mut items);
    items.retain(|item| item.text("AXSubrole") == "AXMenuExtra" && !STAY.contains(&item.text("AXIdentifier").as_str()));
    Some(items)
}

fn collect(element: &Element, deepest: usize, items: &mut Vec<Element>) {
    for child in element.children().unwrap_or_default() {
        if child.text("AXRole") == "AXMenuBarItem" {
            items.push(child);
        } else if deepest > 1 {
            collect(&child, deepest - 1, items);
        }
    }
}

fn key(bundle: &str, app: &str, index: usize) -> String {
    format!("{}#{index}", if bundle.is_empty() { app } else { bundle })
}

fn system(identifier: &str) -> SystemExtra {
    match identifier.strip_prefix(ITS_ICONS).unwrap_or(identifier) {
        "wifi" => SystemExtra::Wifi,
        "battery" => SystemExtra::Battery,
        "bluetooth" => SystemExtra::Bluetooth,
        "sound" | "volume" => SystemExtra::Sound,
        "focusmode" | "focus" => SystemExtra::Focus,
        "display" | "screenmirroring" => SystemExtra::Display,
        "now-playing" | "nowplaying" => SystemExtra::Playing,
        _ => SystemExtra::Other,
    }
}

/// The icon with this key, looked up afresh: one that has been hidden comes back as a new element.
fn find(wanted: &str) -> Option<Element> {
    running().iter().find_map(|app| {
        let bundle = bundle(app);
        let theirs = if bundle == AGENT {
            wanted.starts_with(ITS_ICONS)
        } else {
            let name = app.localizedName().map(|name| name.to_string()).unwrap_or_default();
            wanted.rsplit_once('#').is_some_and(|(owner, _)| owner == if bundle.is_empty() { &name } else { &bundle })
        };
        if !theirs {
            return None;
        }
        let mut items = extras(app.processIdentifier())?.into_iter().enumerate();
        items
            .find(|(index, item)| match bundle == AGENT {
                true => item.text("AXIdentifier") == wanted,
                false => wanted.ends_with(&format!("#{index}")),
            })
            .map(|(_, item)| item)
    })
}

/// Presses the icon and waits for whatever it opened to close, or for something else to do.
fn open(shift: &Shift<Desk>, item: &Element) {
    let before = popups();
    if !item.press() {
        shift.state().reports.post(Report::Failed(NOT_PRESSED));
        return;
    }
    let patience = Instant::now() + POPUP_OPENS;
    let mut seen: HashSet<u32> = HashSet::new();
    while shift.on_duty() {
        let checkpoint = shift.checkpoint();
        if !shift.state().requests.is_empty() {
            return;
        }
        let open: HashSet<u32> = autoreleasepool(|_| popups()).difference(&before).copied().collect();
        // Some pop up in more than one window, or put a passing one up first.
        if Instant::now() < patience {
            seen.extend(open);
        } else if open.is_disjoint(&seen) {
            return;
        }
        shift.wait(checkpoint, Some(Instant::now() + POPUP_CHECK));
    }
}

/// Everything on screen, frontmost first.
fn windows() -> Vec<Retained<NSDictionary>> {
    let raw = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_ONLY, 0) };
    let windows = unsafe { Retained::from_raw(raw.cast_mut().cast::<NSArray<NSDictionary>>()) };
    windows.map(|windows| windows.to_vec()).unwrap_or_default()
}

/// The window macOS draws a display's menu bar in, for the display with this left edge and width.
pub(super) fn menu_bar_window((left, width): (f64, f64)) -> Option<u32> {
    let bounds = NSString::from_str("kCGWindowBounds");
    let bounds: &AnyObject = &bounds;
    let it = |window: &Retained<NSDictionary>| {
        let place = window.objectForKey(bounds).and_then(|place| place.downcast::<NSDictionary>().ok());
        number(window, "kCGWindowLayer") == Some(MENU_BAR_LAYER)
            && place.is_some_and(|place| number(&place, "X") == Some(left) && number(&place, "Width") == Some(width))
    };
    windows().iter().find(|window| it(window)).and_then(|window| number(window, "kCGWindowNumber")).map(|id| id as u32)
}

/// The windows floating over the ordinary ones, other than notchbase's.
fn popups() -> HashSet<u32> {
    let me = f64::from(std::process::id());
    windows()
        .iter()
        .filter(|window| number(window, "kCGWindowLayer").is_some_and(|layer| layer > 0.0))
        .filter(|window| number(window, "kCGWindowOwnerPID") != Some(me))
        .filter_map(|window| number(window, "kCGWindowNumber"))
        .map(|number| number as u32)
        .collect()
}

fn number(window: &NSDictionary, key: &str) -> Option<f64> {
    let key = NSString::from_str(key);
    let key: &AnyObject = &key;
    Some(window.objectForKey(key)?.downcast_ref::<NSNumber>()?.doubleValue())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_icons_are_known_by_their_identifier() {
        assert_eq!(system("com.apple.menuextra.wifi"), SystemExtra::Wifi);
        assert_eq!(system("com.apple.menuextra.battery"), SystemExtra::Battery);
        assert_eq!(system("com.apple.menuextra.something-new"), SystemExtra::Other);
    }

    #[test]
    fn only_an_unknown_app_is_worth_a_look() {
        let without = HashSet::from(["com.example.editor".to_owned()]);
        assert!(may_have_an_icon("com.example.new", &without));
        assert!(!may_have_an_icon("com.example.editor", &without));
        assert!(!may_have_an_icon("com.apple.TextEdit", &without));
        assert!(!may_have_an_icon("", &without));
    }

    #[test]
    fn keys_tell_an_apps_icons_apart() {
        assert_eq!(key("com.lujjjh.LinearMouse", "LinearMouse", 0), "com.lujjjh.LinearMouse#0");
        assert_ne!(key("a", "A", 0), key("a", "A", 1));
        assert_eq!(key("", "Tool", 0), "Tool#0", "a bare program has no bundle id");
    }

    #[test]
    #[ignore = "reads the menus of every icon in the menu bar, which needs Accessibility"]
    fn menus_can_be_read() {
        assert!(trusted(), "needs Accessibility");
        let mut reader = Reader::default();
        let start = Instant::now();
        reader.scan();
        eprintln!("scanned in {:?}", start.elapsed());
        for kept in &reader.kept {
            eprintln!("{} ({}) {:?}", kept.name(), kept.key, system(&kept.key));
            show(&kept.entries, 1);
        }
        let start = Instant::now();
        reader.refresh(&running());
        eprintln!("read again in {:?}", start.elapsed());
    }

    fn show(entries: &[MenuEntry], depth: usize) {
        for entry in entries {
            match entry {
                MenuEntry::Separator => eprintln!("{}----", "  ".repeat(depth)),
                MenuEntry::Item(item) => {
                    eprintln!("{}{} {:?} {} {}", "  ".repeat(depth), item.title, item.ticked, item.keys, item.enabled);
                    show(&item.entries, depth + 1);
                }
            }
        }
    }
}
