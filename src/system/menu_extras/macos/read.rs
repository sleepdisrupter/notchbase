//! Finds the icons in the menu bar and keeps hold of their menus. An app stops saying it has an icon while that icon
//! is hidden, but a menu read before still answers, shows its changes and can be pressed. So everything is found
//! while the icons show, and held on to after.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use egui::ColorImage;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceDidActivateApplicationNotification,
};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use super::ax::Element;
use super::moves;
use super::own::{self, Deed};
use super::rooms::{Rooms, displays_with_ids};
use crate::bridge::{Charge, ExtraIcon, MenuEntry, MenuExtra, SystemExtra};
use crate::poll::{Observation, Shift, Wake, lock};
use crate::system::menu_extras::entries::{Raw, app_name, entries, id};
use crate::system::menu_extras::{Desk, Report, Request, Seat};
use crate::system::permissions::macos::accessibility::trusted;

/// The process macOS draws the menu bar in, whose own icons are Wi-Fi, the battery and the like.
const AGENT: &str = "com.apple.MenuBarAgent";
/// The one that puts them there before macOS 27.
const CONTROL_CENTER: &str = "com.apple.controlcenter";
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
/// A menu bar on its way in or out of a full-screen app may be this far from the top.
const LOWEST_TOP: f64 = 10.0;
/// Between looks for the menu bar while one is away: it's back the moment the pointer pushes against the top.
const BAR_CHECK: Duration = Duration::from_millis(200);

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
    /// It's right of notchbase's own item, so it's never hidden.
    stays: bool,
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
    let mut bars = Bars::default();
    // Another app in front has other menus, so the room is another too.
    let new_space = Arc::new(AtomicBool::new(false));
    let _switches = autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let (wake, flag) = (shift.waker(), Arc::clone(&new_space));
        let spaces: Wake = Arc::new(move || {
            flag.store(true, Ordering::Release);
            wake();
        });
        unsafe {
            [
                Observation::new(&workspace, NSWorkspaceDidActivateApplicationNotification, shift.waker()),
                Observation::new(&workspace, NSWorkspaceActiveSpaceDidChangeNotification, spaces),
            ]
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
            // The menu bar may go a moment after a full-screen app came.
            if new_space.swap(false, Ordering::Acquire) {
                rooms.expect_changes();
            }
            if now_allowed && let Some(rooms) = rooms.look() {
                desk.reports.post(Report::Rooms(rooms));
            }
            if let Some(away) = bars.look() {
                desk.reports.post(Report::BarsAway(away));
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
                        let seat = *lock(&desk.seat);
                        reader.scan(seat);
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
                    Request::Move { key, stay } => {
                        let seat = *lock(&desk.seat);
                        desk.reports.post(Report::Moved(seat.is_some_and(|seat| moves::go(&key, stay, seat))));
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
        let again = if bars.away.is_empty() { again } else { again.min(BAR_CHECK) };
        shift.wait(checkpoint, Some(Instant::now() + again));
    }
}

impl Reader {
    fn scan(&mut self, seat: Option<Seat>) {
        let running = running();
        let mut found: Vec<Kept> = Vec::new();
        for app in &running {
            for (index, item) in extras(app.processIdentifier()).unwrap_or_default().into_iter().enumerate() {
                if let Some(kept) = self.keep(app, index, &item, seat) {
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

    fn keep(&mut self, app: &NSRunningApplication, index: usize, item: &Element, seat: Option<Seat>) -> Option<Kept> {
        let bundle = bundle(app);
        let app_name = app.localizedName().map(|name| name.to_string()).unwrap_or_default();
        let name = item.text("AXIdentifier");
        let (key, label, icon) = if from_macos(&bundle, &name) {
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
            stays: seat.zip(moves::middle(item)).is_some_and(|(seat, middle)| seat.keeps(middle)),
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
        // One that was dragged away by hand is hidden now, and belongs in the menu.
        self.kept.iter_mut().filter(|kept| kept.stays).for_each(|kept| kept.stays = find(&kept.key).is_some());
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
                stays: kept.stays,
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

/// Whether an icon with this identifier in this app's part of the menu bar is one of macOS's own.
fn from_macos(bundle: &str, identifier: &str) -> bool {
    bundle == AGENT || (bundle == CONTROL_CENTER && identifier.starts_with(ITS_ICONS))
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
pub(super) fn find(wanted: &str) -> Option<Element> {
    running().iter().find_map(|app| {
        let bundle = bundle(app);
        let by_name = from_macos(&bundle, wanted) && wanted.starts_with(ITS_ICONS);
        let theirs = by_name || {
            let name = app.localizedName().map(|name| name.to_string()).unwrap_or_default();
            wanted.rsplit_once('#').is_some_and(|(owner, _)| owner == if bundle.is_empty() { &name } else { &bundle })
        };
        if !theirs {
            return None;
        }
        let mut items = extras(app.processIdentifier())?.into_iter().enumerate();
        items
            .find(|(index, item)| match by_name {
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

/// Which displays have no menu bar for now, as in a full-screen app or while it hides itself.
#[derive(Default)]
struct Bars {
    /// A macOS that draws its menu bars in some other way would never seem to have one.
    seen: bool,
    away: Vec<u32>,
}

impl Bars {
    /// The displays without one, when they're others than before.
    fn look(&mut self) -> Option<Vec<u32>> {
        let bars = menu_bars();
        self.hear(displays_with_ids().map(|(id, display)| (id, bars.iter().any(|bar| bar.is_on(display)))).collect())
    }

    fn hear(&mut self, displays: Vec<(u32, bool)>) -> Option<Vec<u32>> {
        self.seen |= displays.iter().any(|(_, has)| *has);
        let away: Vec<u32> = displays.into_iter().filter(|(_, has)| self.seen && !has).map(|(id, _)| id).collect();
        (away != self.away).then(|| {
            self.away.clone_from(&away);
            away
        })
    }
}

/// A window macOS draws a display's menu bar in.
struct BarWindow {
    number: u32,
    left: f64,
    top: f64,
    width: f64,
}

impl BarWindow {
    fn is_on(&self, display: CGRect) -> bool {
        let top = display.origin.y;
        self.left == display.origin.x
            && self.width == display.size.width
            && (top - LOWEST_TOP..=top + LOWEST_TOP).contains(&self.top)
    }
}

fn menu_bars() -> Vec<BarWindow> {
    let bounds = NSString::from_str("kCGWindowBounds");
    let bounds: &AnyObject = &bounds;
    let bar = |window: &Retained<NSDictionary>| {
        if number(window, "kCGWindowLayer") != Some(MENU_BAR_LAYER) {
            return None;
        }
        let place = window.objectForKey(bounds)?.downcast::<NSDictionary>().ok()?;
        Some(BarWindow {
            number: number(window, "kCGWindowNumber")? as u32,
            left: number(&place, "X")?,
            top: number(&place, "Y")?,
            width: number(&place, "Width")?,
        })
    };
    windows().iter().filter_map(bar).collect()
}

/// The window of the menu bar on the display with this left edge and width.
pub(super) fn menu_bar_window((left, width): (f64, f64)) -> Option<u32> {
    menu_bars().iter().find(|bar| bar.left == left && bar.width == width).map(|bar| bar.number)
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
    fn a_display_without_a_menu_bar_is_told_once() {
        let mut bars = Bars::default();
        assert_eq!(bars.hear(vec![(1, false), (2, false)]), None, "none ever seen, so there's no telling");
        assert_eq!(bars.hear(vec![(1, true), (2, true)]), None);
        assert_eq!(bars.hear(vec![(1, false), (2, true)]), Some(vec![1]), "a full-screen app on the first");
        assert_eq!(bars.hear(vec![(1, false), (2, true)]), None);
        assert_eq!(bars.hear(vec![(1, true), (2, true)]), Some(Vec::new()), "and back");
    }

    #[test]
    fn macos_icons_are_known_before_macos_27_too() {
        assert!(from_macos(AGENT, "com.apple.menuextra.wifi"));
        assert!(from_macos(CONTROL_CENTER, "com.apple.menuextra.wifi"));
        assert!(!from_macos(CONTROL_CENTER, ""), "something else it shows there");
        assert!(!from_macos("com.lujjjh.LinearMouse", "com.apple.menuextra.wifi"));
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
        reader.scan(None);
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
