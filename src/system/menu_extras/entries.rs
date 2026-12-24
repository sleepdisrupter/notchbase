//! Turns a menu as Accessibility describes it into the entries the notch lists.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::bridge::{MenuEntry, MenuItem, Tick};

const NO_COMMAND: i64 = 1 << 3;
const CONTROL: i64 = 1 << 2;
const OPTION: i64 = 1 << 1;
const SHIFT: i64 = 1;

/// A menu item as it was read. `handle` is what to press.
#[derive(Clone, Debug, Default)]
pub(super) struct Raw<H> {
    pub(super) handle: H,
    pub(super) title: String,
    pub(super) enabled: bool,
    pub(super) mark: String,
    pub(super) key: String,
    pub(super) modifiers: i64,
    /// Shows in place of another item only while Option is held.
    pub(super) alternate: bool,
    pub(super) entries: Vec<Raw<H>>,
}

pub(super) fn id(parent: u64, name: &str, nth: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    (parent, name, nth).hash(&mut hasher);
    hasher.finish()
}

/// The list to show, with each entry's handle put in `handles` under its id. An entry keeps its id when others come
/// and go around it: it's made from the titles on the way to it, not from where it stands.
pub(super) fn entries<H>(parent: u64, raws: Vec<Raw<H>>, handles: &mut HashMap<u64, H>) -> Vec<MenuEntry> {
    let mut named: HashMap<String, usize> = HashMap::new();
    let mut entries: Vec<MenuEntry> = Vec::with_capacity(raws.len());
    for raw in raws {
        if raw.alternate {
            continue;
        }
        let title = raw.title.trim();
        if title.is_empty() {
            // An item with nothing to say that can still be chosen is a view of the app's own, which can't be read.
            if !raw.enabled && !matches!(entries.last(), None | Some(MenuEntry::Separator)) {
                entries.push(MenuEntry::Separator);
            }
            continue;
        }
        let nth = named.entry(title.to_owned()).or_default();
        let id = id(parent, title, *nth);
        *nth += 1;
        let inside = self::entries(id, raw.entries, handles);
        entries.push(MenuEntry::Item(MenuItem {
            id,
            title: title.to_owned(),
            enabled: raw.enabled,
            ticked: tick(&raw.mark),
            keys: keys(&raw.key, raw.modifiers),
            entries: inside,
        }));
        handles.insert(id, raw.handle);
    }
    if matches!(entries.last(), Some(MenuEntry::Separator)) {
        entries.pop();
    }
    entries
}

fn tick(mark: &str) -> Tick {
    match mark.trim() {
        "" => Tick::No,
        "-" | "\u{2013}" | "\u{2212}" => Tick::Partly,
        _ => Tick::Yes,
    }
}

fn keys(key: &str, modifiers: i64) -> String {
    let key = key.trim();
    if key.is_empty() || key.chars().any(char::is_control) {
        return String::new();
    }
    let held = [
        (modifiers & CONTROL != 0, "\u{2303}"),
        (modifiers & OPTION != 0, "\u{2325}"),
        (modifiers & SHIFT != 0, "\u{21e7}"),
        (modifiers & NO_COMMAND == 0, "\u{2318}"),
    ];
    held.into_iter().filter(|(held, _)| *held).map(|(_, sign)| sign).chain([key.to_uppercase().as_str()]).collect()
}

/// What to call the app behind an icon. A helper is often named after its job; "Quit Karabiner-Elements" in its menu
/// names the app people know.
pub(super) fn app_name(app: &str, entries: &[MenuEntry]) -> String {
    let quits = entries.iter().rev().find_map(|entry| match entry {
        MenuEntry::Item(item) => item.title.strip_prefix("Quit "),
        MenuEntry::Separator => None,
    });
    let start = |name: &str| name.chars().filter(|c| c.is_alphanumeric()).take(4).collect::<String>().to_lowercase();
    match quits.map(str::trim) {
        Some(known) if start(known).chars().count() == 4 && start(known) == start(app) => known.to_owned(),
        _ => app.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str) -> Raw<usize> {
        Raw { title: title.into(), enabled: true, ..Raw::default() }
    }

    fn line() -> Raw<usize> {
        Raw::default()
    }

    fn read(raws: Vec<Raw<usize>>) -> (Vec<MenuEntry>, HashMap<u64, usize>) {
        let mut handles = HashMap::new();
        let raws = raws.into_iter().enumerate().map(|(handle, raw)| Raw { handle, ..raw }).collect();
        (entries(7, raws, &mut handles), handles)
    }

    fn told(entries: &[MenuEntry]) -> Vec<String> {
        let line = |entry: &MenuEntry| match entry {
            MenuEntry::Separator => "-".to_owned(),
            MenuEntry::Item(item) => item.title.clone(),
        };
        entries.iter().map(line).collect()
    }

    fn items(entries: &[MenuEntry]) -> Vec<&MenuItem> {
        entries.iter().filter_map(|e| if let MenuEntry::Item(item) = e { Some(item) } else { None }).collect()
    }

    /// LinearMouse's menu, as it read on macOS 27.3.
    #[test]
    fn a_real_menu_keeps_everything_it_offers() {
        let config = Raw { entries: vec![item("Reload"), item("Reveal in Finder")], ..item("Config") };
        let (entries, handles) = read(vec![
            Raw { key: ",".into(), ..item("LinearMouse Settings\u{2026}") },
            line(),
            config,
            Raw { mark: "\u{2713}".into(), ..item("Start at login") },
            line(),
            item("Configure for Zen\u{2026}"),
            Raw { key: "Q".into(), ..item("Quit LinearMouse") },
        ]);
        assert_eq!(
            told(&entries),
            [
                "LinearMouse Settings\u{2026}",
                "-",
                "Config",
                "Start at login",
                "-",
                "Configure for Zen\u{2026}",
                "Quit LinearMouse"
            ]
        );
        let items = items(&entries);
        assert_eq!((items[0].keys.as_str(), items[4].keys.as_str()), ("\u{2318},", "\u{2318}Q"));
        assert_eq!((items[2].ticked, items[3].ticked), (Tick::Yes, Tick::No));
        assert_eq!(told(&items[1].entries), ["Reload", "Reveal in Finder"]);
        assert_eq!(handles.len(), 7, "five entries and the two in the submenu can be pressed");
        assert_eq!(handles[&items[4].id], 6);
    }

    #[test]
    fn stray_separators_and_option_alternates_go() {
        let (entries, _) = read(vec![
            line(),
            item("One"),
            line(),
            line(),
            Raw { alternate: true, ..item("One, but with Option") },
            item("Two"),
            line(),
        ]);
        assert_eq!(told(&entries), ["One", "-", "Two"]);
    }

    #[test]
    fn a_greyed_entry_is_not_a_separator() {
        let (entries, _) = read(vec![Raw { enabled: false, ..item("Profiles") }, item("Default profile")]);
        assert_eq!(told(&entries), ["Profiles", "Default profile"]);
        assert!(!items(&entries)[0].enabled);
    }

    #[test]
    fn an_entry_keeps_its_id_as_others_come_and_go() {
        let (before, _) = read(vec![item("Quit"), item("Same"), item("Same")]);
        let (after, _) = read(vec![item("New"), line(), item("Quit"), item("Same"), item("Same")]);
        let (before, after) = (items(&before), items(&after));
        assert_eq!(before[0].id, after[1].id);
        assert_eq!((before[1].id, before[2].id), (after[2].id, after[3].id));
        assert_ne!(before[1].id, before[2].id, "two with one name are told apart");
    }

    #[test]
    fn shortcuts_read_as_a_menu_writes_them() {
        assert_eq!(keys("q", 0), "\u{2318}Q");
        assert_eq!(keys("s", SHIFT | OPTION | CONTROL), "\u{2303}\u{2325}\u{21e7}\u{2318}S");
        assert_eq!(keys("F", NO_COMMAND), "F");
        assert_eq!(keys("", 0), "");
        assert_eq!(keys("\u{1b}", 0), "", "a key with no sign of its own says nothing");
    }

    #[test]
    fn ticks() {
        assert_eq!(
            (tick(""), tick("\u{2713}"), tick("\u{2022}"), tick("-")),
            (Tick::No, Tick::Yes, Tick::Yes, Tick::Partly)
        );
    }

    #[test]
    fn a_helper_goes_by_its_apps_name() {
        let (karabiner, _) = read(vec![item("Settings\u{2026}"), item("Quit Karabiner-Elements")]);
        assert_eq!(app_name("Karabiner-Console-User-Server", &karabiner), "Karabiner-Elements");
        let (other, _) = read(vec![item("Quit Everything")]);
        assert_eq!(app_name("LinearMouse", &other), "LinearMouse");
        assert_eq!(app_name("LinearMouse", &[]), "LinearMouse");
    }
}
