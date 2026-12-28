//! The Dock view's rows: notchbase dock, the separate Dock replacement, switched on or off, and its settings in groups.
//! Every change goes to the dock's own `dock.json`, which the running dock takes within half a second.

use egui::{Id, Rect, pos2};

use super::rows::{CHOICE, INSET, Row, Toggle, paint_text, pill, pill_width, stepper, toggled};
use super::search::Said;
use crate::bridge::{Action, DockChange, DockSide, DockStackSort, DockStackView, DockView};
#[cfg(not(windows))]
use crate::bridge::{DockMissionControl, DockSwitcher};
use crate::pages::PageCtx;
use crate::ui::list::TEXT_GAP;
use crate::ui::segmented::segmented;

/// The glass's three looks, lightest first.
const GLASS: [f32; 3] = [0.3, 0.5, 0.72];
#[cfg(not(windows))]
mod words {
    pub(super) const PITCH: &str = "Liquid animations, live previews and its own Cmd+Tab";
    pub(super) const ON: &str = "Replaces the macOS Dock, and puts it back when off";
    pub(super) const SECOND_ROW: &str = "Permissions";
    pub(super) const ASKS: &str = "macOS asks for Accessibility and Screen Recording next";
    pub(super) const USES: &str = "Accessibility moves windows, Screen Recording draws previews";
    pub(super) const SUMMARY_NEW: &str = "Replace the macOS Dock";
    pub(super) const AVOID: &str = "Filled and zoomed windows end above the dock";
    pub(super) const SYSTEM_MINIMIZE: &str = "macOS";
    pub(super) const PULSE: &str = "Spotify or Music swells gently to the beat while it plays";
}
#[cfg(windows)]
mod words {
    pub(super) const PITCH: &str = "Liquid animations, live previews and a Downloads stack";
    pub(super) const ON: &str = "Replaces the taskbar, and puts it back when off";
    pub(super) const SECOND_ROW: &str = "Taskbar";
    pub(super) const ASKS: &str = "Hidden while the dock runs, back as it was when it's off";
    pub(super) const USES: &str = ASKS;
    pub(super) const SUMMARY_NEW: &str = "Replace the taskbar";
    pub(super) const AVOID: &str = "Maximized windows end above the dock";
    pub(super) const SYSTEM_MINIMIZE: &str = "Windows";
    pub(super) const PULSE: &str = "Spotify or another player swells gently to the beat while it plays";
}
use words::*;

const RESET: &str = "Reset";
const RESET_DETAIL: &str = "Quit and start fresh, even if stuck. Apps and settings stay";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DockRow {
    Running,
    Asks,
    Reset,
    Side,
    Size,
    Magnify,
    Glass,
    Names,
    Displays,
    Fullscreen,
    Avoid,
    Previews,
    #[cfg(not(windows))]
    Mission,
    Downloads,
    StackView,
    StackSort,
    OpenEffect,
    MinimizeEffect,
    MinimizeTime,
    Pulse,
    #[cfg(not(windows))]
    Switcher,
    #[cfg(not(windows))]
    WindowsKeys,
    #[cfg(not(windows))]
    SwitcherAsks,
}

use DockRow::*;

/// The switch, the row that says what the system asks the dock for and the one that starts it over, then each group
/// under its heading.
pub(super) const TOP: &[DockRow] = &[Running, Asks, Reset];
#[cfg(not(windows))]
pub(super) const GROUPS: &[(&str, &[DockRow])] = &[
    ("Appearance", &[Side, Size, Magnify, Glass, Names]),
    ("Behaviour", &[Displays, Fullscreen, Avoid, Previews, Mission]),
    ("Downloads", &[Downloads, StackView, StackSort]),
    ("Animations", &[OpenEffect, MinimizeEffect, MinimizeTime, Pulse]),
];
/// The switcher's rows. It runs with the dock off too, so they're under Windows rather than here.
#[cfg(not(windows))]
pub(super) const SWITCHER_TITLE: &str = "App switcher";
#[cfg(not(windows))]
pub(super) const SWITCHER: &[DockRow] = &[Switcher, WindowsKeys, SwitcherAsks];
#[cfg(not(windows))]
pub(super) const SWITCHER_HINT: &str = "Lists the apps with a window on the pointer's screen";
/// Where to find them, for anyone looking where they used to be.
#[cfg(not(windows))]
pub(super) const SWITCHER_MOVED: &str = "The app switcher is in Settings \u{203a} Windows";
/// Windows has no Mission Control or Cmd+Tab rows.
#[cfg(windows)]
pub(super) const GROUPS: &[(&str, &[DockRow])] = &[
    ("Appearance", &[Side, Size, Magnify, Glass, Names]),
    ("Behaviour", &[Displays, Fullscreen, Avoid, Previews]),
    ("Downloads", &[Downloads, StackView, StackSort]),
    ("Animations", &[OpenEffect, MinimizeEffect, MinimizeTime, Pulse]),
];

/// The tile's line.
pub(super) fn summary(dock: &DockView) -> String {
    match (dock.found, dock.running) {
        (_, true) => format!("On \u{b7} {} \u{b7} {} pt", side_name(dock.side).to_lowercase(), dock.tile_size.round()),
        (true, false) => "Off".to_owned(),
        (false, false) => SUMMARY_NEW.to_owned(),
    }
}

fn side_name(side: DockSide) -> &'static str {
    SIDES[DockSide::ALL.iter().position(|s| *s == side).unwrap_or(1)]
}

const SIDES: [&str; 3] = ["Left", "Bottom", "Right"];

impl DockRow {
    fn title(self) -> &'static str {
        match self {
            Running => "notchbase dock",
            Asks => SECOND_ROW,
            Reset => "Reset dock",
            Side => "Position",
            Size => "Icon size",
            Magnify => "Magnification",
            Glass => "Glass",
            Names => "App names",
            Displays => "Displays",
            Fullscreen => "Hide in full screen",
            Avoid => "Keep windows clear",
            Previews => "Window previews",
            #[cfg(not(windows))]
            Mission => "Mission Control",
            Downloads => "Show Downloads",
            StackView => "Opens as",
            StackSort => "Sort by",
            OpenEffect => "Open effect",
            MinimizeEffect => "Minimize effect",
            MinimizeTime => "Minimize time",
            Pulse => "Music pulse",
            #[cfg(not(windows))]
            Switcher => "Switcher",
            #[cfg(not(windows))]
            WindowsKeys => "Windows shortcuts",
            #[cfg(not(windows))]
            SwitcherAsks => "Permissions",
        }
    }

    fn detail(self, dock: &DockView) -> &'static str {
        match self {
            Running if dock.running => ON,
            Running => PITCH,
            Asks if dock.running => USES,
            Asks => ASKS,
            Reset => RESET_DETAIL,
            Side => "The edge it stands on",
            Size => "How big the icons are at rest",
            Magnify => "Icons swell gently under the pointer",
            Glass => "How dark it is",
            Names => "A name over the icon under the pointer",
            Displays => "The main screen only, or a dock on each",
            Fullscreen => "Push the pointer on its edge to bring it up",
            Avoid => AVOID,
            Previews => "Rest on a running app to see its windows",
            #[cfg(not(windows))]
            Mission => "Stay over it, or fade away",
            Downloads => "A stack of your newest files, beside the Trash",
            StackView => "Fan for few, grid for many",
            StackSort => "Which file is on top",
            OpenEffect => "The dock swells as an app opens",
            MinimizeEffect => "How windows go down into the dock",
            MinimizeTime => "Shorter is snappier",
            Pulse => PULSE,
            #[cfg(not(windows))]
            Switcher => match dock.switcher() {
                DockSwitcher::Off => "macOS's own",
                DockSwitcher::WithDock => "With the dock",
                DockSwitcher::Always => "Dock on or off",
            },
            #[cfg(not(windows))]
            WindowsKeys if !dock.replace_switcher => "Turn on the switcher to use this",
            #[cfg(not(windows))]
            WindowsKeys if dock.switcher() == DockSwitcher::WithDock && !dock.running => {
                "Choose Always above to use this without the dock"
            }
            #[cfg(not(windows))]
            WindowsKeys => "\u{2325}Tab switches apps, \u{2318}Tab opens Mission Control",
            #[cfg(not(windows))]
            SwitcherAsks => "Accessibility for keys, Screen Recording for pictures",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Running => "dock taskbar replace on off",
            Asks => "accessibility screen recording taskbar permissions",
            Reset => "reset restart relaunch fix stuck broken refresh force quit start over",
            Side => "left right bottom vertical side edge",
            Size => "icons small big tile",
            Magnify => "zoom magnify",
            Glass => "dark light smoked transparency blur",
            Names => "labels titles tooltip",
            Displays => "screens monitors external all",
            Fullscreen => "hide auto",
            Avoid => "maximize fill zoom windows",
            Previews => "thumbnails windows hover",
            #[cfg(not(windows))]
            Mission => "expose spaces",
            Downloads => "stack files trash",
            StackView => "stack fan grid",
            StackSort => "stack order newest name",
            OpenEffect => "launch bounce animation",
            MinimizeEffect => "genie liquid animation",
            MinimizeTime => "speed animation duration",
            Pulse => "music beat spotify",
            #[cfg(not(windows))]
            Switcher => "cmd tab app switcher alt without dock",
            #[cfg(not(windows))]
            WindowsKeys => "alt option tab win windows pc keyboard mission control task view switcher",
            #[cfg(not(windows))]
            SwitcherAsks => "accessibility screen recording switcher",
        }
    }

    pub(super) fn said(self, dock: &DockView) -> Said {
        Said { title: self.title().to_owned(), detail: self.detail(dock).to_owned(), words: self.words() }
    }

    pub(super) fn paint(self, ctx: &mut PageCtx<'_>, rect: Rect, dock: &DockView, live: bool) -> Option<Action> {
        // Nothing to change until the dock has made its file, with the apps it took from the system's dock.
        let can = live && dock.found;
        let (title, detail) = (self.title(), self.detail(dock));
        let row = (rect, title, detail);
        let change = match self {
            Running => {
                let toggle = Toggle { id: id("running"), on: dock.running, enabled: live };
                toggled(ctx, &Row { rect, title, detail }, &toggle).then_some(DockChange::Running(!dock.running))
            }
            Asks => {
                // No control on this row: its text may reach as far as the other rows' controls do.
                paint_text(ctx, &Row { rect, title, detail }, rect.right() - INSET + TEXT_GAP);
                None
            }
            Reset => {
                let control_left = rect.right() - INSET - pill_width(ctx.canvas, RESET);
                paint_text(ctx, &Row { rect, title, detail }, control_left);
                let id = id("reset");
                pill(ctx, rect.right() - INSET, rect.center().y, id, RESET, live).1.then_some(DockChange::Reset)
            }
            Side => {
                let current = DockSide::ALL.iter().position(|s| *s == dock.side).unwrap_or(1);
                choice(ctx, row, &SIDES, current, can).map(|i| DockChange::Side(DockSide::ALL[i]))
            }
            Size => {
                let value = [f64::from(dock.tile_size), 16.0, 96.0, 4.0];
                let row = Row { rect, title, detail };
                stepper(ctx, &row, id("size"), value, "pt", can).map(|next| DockChange::TileSize(next as f32))
            }
            Magnify => {
                flag(ctx, row, dock.magnification, can).then_some(DockChange::Magnification(!dock.magnification))
            }
            Glass => {
                let near = |a: &(usize, &f32), b: &(usize, &f32)| {
                    (a.1 - dock.glass).abs().total_cmp(&(b.1 - dock.glass).abs())
                };
                let shade = GLASS.iter().enumerate().min_by(near).map_or(1, |(i, _)| i);
                choice(ctx, row, &["Light", "Smoked", "Dark"], shade, can).map(|i| DockChange::Glass(GLASS[i]))
            }
            Names => flag(ctx, row, dock.show_names, can).then_some(DockChange::ShowNames(!dock.show_names)),
            Displays => choice(ctx, row, &["Main", "All"], usize::from(dock.all_displays), can)
                .map(|i| DockChange::AllDisplays(i == 1)),
            Fullscreen => flag(ctx, row, dock.hide_in_fullscreen, can)
                .then_some(DockChange::HideInFullscreen(!dock.hide_in_fullscreen)),
            Avoid => flag(ctx, row, dock.avoid_windows, can).then_some(DockChange::AvoidWindows(!dock.avoid_windows)),
            Previews => {
                flag(ctx, row, dock.window_previews, can).then_some(DockChange::WindowPreviews(!dock.window_previews))
            }
            #[cfg(not(windows))]
            Mission => {
                let current = usize::from(dock.mission_control == DockMissionControl::Fade);
                choice(ctx, row, &["Stay", "Fade"], current, can).map(|i| {
                    DockChange::MissionControl(if i == 1 {
                        DockMissionControl::Fade
                    } else {
                        DockMissionControl::Cover
                    })
                })
            }
            Downloads => {
                flag(ctx, row, dock.show_downloads, can).then_some(DockChange::ShowDownloads(!dock.show_downloads))
            }
            StackView => {
                let current = DockStackView::ALL.iter().position(|v| *v == dock.stack_view).unwrap_or(0);
                choice(ctx, row, &["Auto", "Fan", "Grid"], current, can)
                    .map(|i| DockChange::StackView(DockStackView::ALL[i]))
            }
            StackSort => {
                let current = DockStackSort::ALL.iter().position(|s| *s == dock.stack_sort).unwrap_or(0);
                choice(ctx, row, &["Added", "Changed", "Name"], current, can)
                    .map(|i| DockChange::StackSort(DockStackSort::ALL[i]))
            }
            OpenEffect => flag(ctx, row, dock.launch_pop, can).then_some(DockChange::LaunchPop(!dock.launch_pop)),
            MinimizeEffect => {
                let current = usize::from(!dock.minimize_liquid);
                choice(ctx, row, &["Liquid", SYSTEM_MINIMIZE], current, can).map(|i| DockChange::MinimizeLiquid(i == 0))
            }
            MinimizeTime => {
                let seconds = (f64::from(dock.minimize_duration) * 100.0).round() / 100.0;
                let row = Row { rect, title, detail };
                stepper(ctx, &row, id("speed"), [seconds, 0.25, 0.8, 0.05], "s", can && dock.minimize_liquid)
                    .map(|next| DockChange::MinimizeDuration(next as f32))
            }
            Pulse => flag(ctx, row, dock.music_pulse, can).then_some(DockChange::MusicPulse(!dock.music_pulse)),
            #[cfg(not(windows))]
            // The switcher doesn't wait for the dock to have run: it needs none of its file.
            Switcher => {
                let current = DockSwitcher::ALL.iter().position(|s| *s == dock.switcher()).unwrap_or(0);
                choice(ctx, row, &["Off", "With dock", "Always"], current, live)
                    .map(|i| DockChange::Switcher(DockSwitcher::ALL[i]))
            }
            // Only notchbase's own switcher takes Option+Tab, so it waits for that one.
            #[cfg(not(windows))]
            WindowsKeys => flag(ctx, row, dock.windows_shortcuts, live && dock.replace_switcher)
                .then_some(DockChange::WindowsShortcuts(!dock.windows_shortcuts)),
            #[cfg(not(windows))]
            SwitcherAsks => {
                paint_text(ctx, &Row { rect, title, detail }, rect.right() - INSET + TEXT_GAP);
                None
            }
        };
        change.map(Action::Dock)
    }
}

fn id(name: &str) -> Id {
    Id::new("notchbase.settings.dock").with(name)
}

fn flag(ctx: &mut PageCtx<'_>, (rect, title, detail): (Rect, &str, &str), on: bool, enabled: bool) -> bool {
    toggled(ctx, &Row { rect, title, detail }, &Toggle { id: id(title), on, enabled })
}

fn choice(
    ctx: &mut PageCtx<'_>,
    (rect, title, detail): (Rect, &str, &str),
    titles: &[&str],
    selected: usize,
    live: bool,
) -> Option<usize> {
    let width = CHOICE.x.min(titles.len() as f32 * 64.0);
    let control =
        Rect::from_center_size(pos2(rect.right() - INSET - width * 0.5, rect.center().y), egui::vec2(width, CHOICE.y));
    paint_text(ctx, &Row { rect, title, detail }, control.left());
    segmented(ctx.ui, ctx.canvas, control, id(title), titles, selected, live).filter(|i| *i != selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::harness::Harness;
    use crate::pages::settings::rows::ROW_H;

    #[test]
    fn tile_says_whether_it_is_on() {
        let on = DockView { found: true, running: true, side: DockSide::Left, tile_size: 48.0, ..DockView::DEFAULT };
        assert_eq!(summary(&on), "On \u{b7} left \u{b7} 48 pt");
        assert_eq!(summary(&DockView { running: false, ..on.clone() }), "Off");
        assert_eq!(summary(&DockView::DEFAULT), SUMMARY_NEW);
    }

    /// The words any shape painted in a row ended with an ellipsis, so the row was cut short.
    fn cut_words(harness: &mut Harness, row: DockRow, dock: &DockView) -> Vec<String> {
        harness.frame(Vec::new(), |ctx| {
            let rect = Rect::from_min_size(ctx.rect.min, egui::vec2(ctx.rect.width(), ROW_H));
            // Painted live with the dock found, so every control is drawn as it is when it can be used.
            row.paint(ctx, rect, dock, true);
            ctx.canvas
                .shapes
                .iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .filter(|text| text.ends_with('\u{2026}'))
                .collect()
        })
    }

    #[test]
    fn no_row_is_cut_short() {
        let mut harness = Harness::new();
        let mut cut = Vec::new();
        for running in [false, true] {
            let dock = DockView { found: true, running, ..DockView::DEFAULT };
            let rows = TOP.iter().chain(GROUPS.iter().flat_map(|(_, rows)| rows.iter()));
            for row in rows {
                cut.extend(cut_words(&mut harness, *row, &dock).into_iter().map(|words| format!("{row:?}: {words}")));
            }
        }
        // The switcher's words change with what it's set to.
        #[cfg(not(windows))]
        for (replace_switcher, switcher_without_dock) in [(false, false), (true, false), (true, true)] {
            let dock = DockView { found: true, replace_switcher, switcher_without_dock, ..DockView::DEFAULT };
            for row in SWITCHER {
                cut.extend(cut_words(&mut harness, *row, &dock).into_iter().map(|words| format!("{row:?}: {words}")));
            }
        }
        assert!(cut.is_empty(), "{cut:#?}");
    }

    /// What pressing the Windows shortcuts switch asks for, with the dock's own switcher on or off.
    #[cfg(not(windows))]
    fn pressed_keys(replace_switcher: bool) -> Vec<Action> {
        use crate::pages::harness::{PAGE, press, release};
        let mut harness = Harness::new();
        let dock = DockView { found: true, running: true, replace_switcher, ..DockView::DEFAULT };
        let rect = Rect::from_min_size(PAGE.min, egui::vec2(PAGE.width(), ROW_H));
        let frame =
            |harness: &mut Harness, events| harness.frame(events, |ctx| WindowsKeys.paint(ctx, rect, &dock, true));
        frame(&mut harness, Vec::new());
        // A greyed-out switch takes no clicks, so it has no place to look up: aim where it sits.
        let switch = id("Windows shortcuts");
        let at = if harness.drawn(switch) {
            harness.rect_of(switch).center()
        } else {
            egui::pos2(rect.right() - INSET - 20.0, rect.center().y)
        };
        frame(&mut harness, press(at)).into_iter().chain(frame(&mut harness, release(at))).collect()
    }

    #[cfg(not(windows))]
    #[test]
    fn windows_shortcuts_wait_for_the_dock_switcher() {
        assert_eq!(pressed_keys(true), [Action::Dock(DockChange::WindowsShortcuts(true))]);
        assert!(pressed_keys(false).is_empty(), "macOS's own switcher can't take Option+Tab");
        let off = DockView { found: true, running: true, replace_switcher: false, ..DockView::DEFAULT };
        let on = DockView { replace_switcher: true, ..off.clone() };
        assert!(WindowsKeys.detail(&on).contains("Mission Control"));
        assert_ne!(WindowsKeys.detail(&off), WindowsKeys.detail(&on), "and says why it's greyed out");
        // With the dock off, keys that only run beside it say how to get them.
        let idle = DockView { running: false, ..on.clone() };
        assert!(WindowsKeys.detail(&idle).contains("Always"));
        let always = DockView { switcher_without_dock: true, ..idle };
        assert!(WindowsKeys.detail(&always).contains("Mission Control"));
        assert!(SWITCHER.contains(&WindowsKeys));
    }

    /// The choice is there to press before the dock has ever run, since it doesn't need the dock.
    #[cfg(not(windows))]
    #[test]
    fn always_can_be_chosen_without_ever_running_the_dock() {
        use crate::pages::harness::{PAGE, press, release};
        let mut harness = Harness::new();
        let dock = DockView::DEFAULT;
        let rect = Rect::from_min_size(PAGE.min, egui::vec2(PAGE.width(), ROW_H));
        let frame = |harness: &mut Harness, events| harness.frame(events, |ctx| Switcher.paint(ctx, rect, &dock, true));
        frame(&mut harness, Vec::new());
        // The last of the three, at the control's right end.
        let at = egui::pos2(rect.right() - INSET - 20.0, rect.center().y);
        let asked: Vec<Action> =
            frame(&mut harness, press(at)).into_iter().chain(frame(&mut harness, release(at))).collect();
        assert_eq!(asked, [Action::Dock(DockChange::Switcher(DockSwitcher::Always))]);
    }

    #[test]
    fn the_reset_button_asks_for_a_reset_even_before_the_dock_has_run() {
        use crate::pages::harness::{PAGE, press, release};
        let mut harness = Harness::new();
        let dock = DockView::DEFAULT;
        assert!(!dock.found && !dock.running);
        let rect = Rect::from_min_size(PAGE.min, egui::vec2(PAGE.width(), ROW_H));
        let frame = |harness: &mut Harness, events| harness.frame(events, |ctx| Reset.paint(ctx, rect, &dock, true));
        frame(&mut harness, Vec::new());
        let at = harness.rect_of(id("reset")).center();
        let asked: Vec<Action> =
            frame(&mut harness, press(at)).into_iter().chain(frame(&mut harness, release(at))).collect();
        assert_eq!(asked, [Action::Dock(DockChange::Reset)]);
    }

    #[test]
    fn every_row_has_words() {
        let rows = TOP.iter().chain(GROUPS.iter().flat_map(|(_, rows)| rows.iter()));
        #[cfg(not(windows))]
        let rows = rows.chain(SWITCHER);
        for row in rows {
            let said = row.said(&DockView::DEFAULT);
            assert!(!said.title.is_empty() && !said.detail.is_empty() && !said.words.is_empty(), "{row:?}");
        }
    }
}
