//! Menu bar mode: notchbase sits in the menu bar as one icon, and holds the menus of all the others.
//!
//! The others are hidden by `BarItems` and read by `MenuExtras`. They go only once their menus have been read, and
//! come back whenever something needs the real ones: to look at an app that started since, or to open a popup that
//! can't be listed.

use std::time::{Duration, Instant};

use crate::bridge::{MenuBarView, Page};
use crate::config::Config;
use crate::platform::BarSeat;
use crate::system::menu_extras::{self, BarItems, MenuExtras, Report, Request};
use crate::system::permissions::{self, Access};

use super::App;
use super::preview::previewing;

/// How long the icons take to be back in the menu bar, and in what their apps say about it.
const COMES_BACK: Duration = Duration::from_millis(900);
const NOT_SAVED: &str = "Couldn't save the menu bar setting";

pub(super) fn wanted(config: &Config) -> bool {
    menu_extras::SUPPORTED && config.notch.menu_bar
}

#[derive(Default)]
pub(super) struct MenuBar {
    running: Option<Running>,
}

struct Running {
    extras: MenuExtras,
    items: BarItems,
    icons: Icons,
    seat: Option<BarSeat>,
    watching: bool,
    /// An app has started that may have an icon. The look for it waits until nobody is looking at the menu.
    newcomers: bool,
}

/// Where the other icons are, and what happens once they've had time to come back.
#[derive(Clone, Debug, Default, PartialEq)]
enum Icons {
    #[default]
    Out,
    Hidden,
    ComingBack {
        at: Instant,
        then: Request,
    },
}

impl Icons {
    fn bring_back(&mut self, now: Instant, then: Request) {
        // Already out, as before the first read: there's nothing to wait for.
        let at = if *self == Icons::Out { now } else { now + COMES_BACK };
        *self = Icons::ComingBack { at, then };
    }

    fn due(&mut self, now: Instant) -> Option<Request> {
        match self {
            Icons::ComingBack { at, .. } if *at <= now => match std::mem::take(self) {
                Icons::ComingBack { then, .. } => Some(then),
                _ => None,
            },
            _ => None,
        }
    }

    /// Takes in a report. True when the icons are to be hidden or shown accordingly.
    fn hear(&mut self, report: &Report, now: Instant) -> bool {
        let before = self.clone();
        match report {
            Report::Allowed(true) => *self = Icons::ComingBack { at: now, then: Request::Scan },
            Report::Allowed(false) => *self = Icons::Out,
            // A popup asked for meanwhile still gets its turn.
            Report::Scanned | Report::Closed if *self == Icons::Out => *self = Icons::Hidden,
            _ => {}
        }
        *self != before
    }
}

impl MenuBar {
    pub(super) fn seat(&self) -> Option<BarSeat> {
        self.running.as_ref()?.seat
    }
}

impl App {
    pub(super) fn sync_menu_bar(&mut self, now: Instant) {
        if previewing() {
            return;
        }
        let on = wanted(self.config.config());
        if on != self.menu_bar.running.is_some() {
            self.menu_bar.running = if on { self.start_menu_bar() } else { None };
            self.panel.menu_bar = MenuBarView { on: self.menu_bar.running.is_some(), ..MenuBarView::default() };
            self.rearrange = true;
            self.redraw_notch();
        }
        let watching = self.visible_page() == Some(Page::MenuBar);
        let Some(bar) = &mut self.menu_bar.running else { return };
        if watching != bar.watching {
            bar.watching = watching;
            bar.extras.ask(Request::Watch(watching));
        }
        let seat = bar.items.seat();
        if seat.is_some() && seat != bar.seat {
            bar.seat = seat;
            bar.items.settle();
            self.rearrange = true;
        }
        let mut failed = None;
        let mut heard = false;
        for report in bar.extras.take() {
            heard = true;
            if bar.icons.hear(&report, now) {
                bar.show_icons();
            }
            let view = &mut self.panel.menu_bar;
            match report {
                Report::Allowed(allowed) => *view = MenuBarView { on: true, allowed, ..MenuBarView::default() },
                Report::Extras(extras) => view.extras = extras,
                Report::Scanned => view.ready = true,
                Report::Failed(message) => failed = Some(message),
                Report::Rooms(rooms) => bar.items.fit(rooms),
                Report::Newcomers => bar.newcomers = true,
                Report::Closed => {}
            }
        }
        if bar.newcomers && !watching && bar.icons == Icons::Hidden {
            bar.newcomers = false;
            bar.icons.bring_back(now, Request::Scan);
            bar.show_icons();
        }
        if let Some(request) = bar.icons.due(now) {
            bar.extras.ask(request);
        }
        let there = !self.in_mission_control() && !self.screen_locked();
        if let Some(bar) = &mut self.menu_bar.running {
            bar.items.cover(there);
        }
        if heard {
            self.redraw_notch();
        }
        if let Some(message) = failed {
            self.notify(message);
        }
    }

    fn start_menu_bar(&self) -> Option<Running> {
        let wake = super::events::wake(&self.proxy);
        let mut items = BarItems::new(wake.clone())?;
        items.set_width(crate::notch::BAR_IDLE_W);
        let extras = MenuExtras::start(wake);
        Some(Running { extras, items, icons: Icons::Out, seat: None, watching: false, newcomers: false })
    }

    pub(super) fn set_menu_bar(&mut self, on: bool) {
        if let Err(err) = self.config.update(|config| config.notch.menu_bar = on) {
            self.report(NOT_SAVED, err);
        }
        self.tabs = super::tools::tabs(self.config.config(), self.tools.hosts());
        if on && permissions::standing(Access::Accessibility) != Some(permissions::Standing::Granted) {
            self.allow_menu_bar();
        }
        self.redraw_notch();
    }

    pub(super) fn allow_menu_bar(&mut self) {
        permissions::ask(Access::Accessibility);
    }

    pub(super) fn press_menu_entry(&mut self, id: u64) {
        self.step_back_for_a_menu();
        if let Some(bar) = &self.menu_bar.running {
            bar.extras.ask(Request::Press(id));
        }
    }

    pub(super) fn open_menu_extra(&mut self, key: String) {
        self.step_back_for_a_menu();
        self.bring_icons_back(Request::Open(key));
    }

    pub(super) fn look_at_menu_bar(&mut self) {
        self.bring_icons_back(Request::Scan);
    }

    fn bring_icons_back(&mut self, then: Request) {
        if let Some(bar) = &mut self.menu_bar.running {
            bar.icons.bring_back(Instant::now(), then);
            bar.show_icons();
        }
    }

    /// Closes the notch and gives the keyboard back, as a menu does before it acts: what's chosen may be about the
    /// app in front, or open a window that has to stay in front.
    fn step_back_for_a_menu(&mut self) {
        let ways_back: Vec<_> = self.notches.windows_mut().filter_map(|(_, nw)| nw.leave_hover()).collect();
        self.update_notch(|notch| notch.collapse());
        ways_back.into_iter().for_each(|remembered| self.hand_focus_back(remembered));
    }
}

impl Running {
    fn show_icons(&mut self) {
        if self.icons == Icons::Hidden { self.items.hide() } else { self.items.reveal() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(now: Instant) -> Icons {
        let mut icons = Icons::default();
        icons.hear(&Report::Allowed(true), now);
        assert_eq!(icons.due(now), Some(Request::Scan));
        icons.hear(&Report::Scanned, now);
        icons
    }

    #[test]
    fn icons_go_only_once_their_menus_are_read() {
        let now = Instant::now();
        let mut icons = Icons::default();
        assert!(!icons.hear(&Report::Allowed(false), now));
        assert_eq!(icons, Icons::Out, "without Accessibility nothing is ever hidden");
        assert_eq!(icons.due(now), None);
        icons.hear(&Report::Allowed(true), now);
        assert_eq!(icons.due(now), Some(Request::Scan));
        assert_eq!(icons, Icons::Out, "still out while they're read");
        assert!(icons.hear(&Report::Scanned, now));
        assert_eq!(icons, Icons::Hidden);
    }

    #[test]
    fn losing_the_permission_brings_them_back() {
        let now = Instant::now();
        let mut icons = hidden(now);
        assert!(icons.hear(&Report::Allowed(false), now));
        assert_eq!(icons, Icons::Out);
    }

    #[test]
    fn a_popup_waits_for_the_icon_and_hides_it_after() {
        let now = Instant::now();
        let mut icons = hidden(now);
        icons.bring_back(now, Request::Open("wifi".into()));
        assert_eq!(icons.due(now), None, "the icon isn't back yet");
        assert_eq!(icons.due(now + COMES_BACK), Some(Request::Open("wifi".into())));
        assert_eq!(icons, Icons::Out, "and it stays while the popup is open");
        icons.hear(&Report::Closed, now + COMES_BACK);
        assert_eq!(icons, Icons::Hidden);
    }

    #[test]
    fn a_scan_that_ends_meanwhile_leaves_a_popups_icon() {
        let now = Instant::now();
        let mut icons = hidden(now);
        assert!(!icons.hear(&Report::Newcomers, now), "they stay hidden for now");
        let mut opening = hidden(now);
        opening.bring_back(now, Request::Open("wifi".into()));
        assert!(!opening.hear(&Report::Newcomers, now));
        assert!(!opening.hear(&Report::Scanned, now), "a scan that ends meanwhile doesn't hide the icon");
        assert_eq!(opening.due(now + COMES_BACK), Some(Request::Open("wifi".into())));
    }

    #[test]
    fn off_until_asked_for() {
        assert!(!wanted(&Config::default()));
    }
}
