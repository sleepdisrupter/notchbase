//! How much of each display's menu bar the app's own menus take up. Every display shows the menus of the app last in
//! front there, dimmed on all but the one in use.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::CGRect;

use super::ax::Element;
use crate::system::menu_extras::blanks::Room;

const MOST_DISPLAYS: usize = 16;
/// Where the Apple menu begins, from the display's left edge.
const MARGIN: f64 = 10.0;
/// A point in the menu bar, left of the Apple menu.
const INSIDE: (f64, f64) = (5.0, 15.0);

/// An app that comes to the front may put its menus up a moment later.
const SETTLES: Duration = Duration::from_secs(2);
/// Fast enough to be there before the bar has finished changing, and sure to have asked the app itself soon after.
const TRUSTED: Duration = Duration::from_millis(120);
const NOW_AND_THEN: Duration = Duration::from_secs(4);

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> CGRect;
}

#[derive(Default)]
pub(super) struct Rooms {
    front: Option<i32>,
    came: Option<Instant>,
    looked: Option<Instant>,
    told: Vec<Room>,
    /// How far each app's menus reached the last time, to go by the moment it comes to the front.
    known: HashMap<i32, f64>,
}

impl Rooms {
    /// The rooms, when they have changed. Every app shown is asked, so that's not on every call.
    pub(super) fn look(&mut self) -> Option<Vec<Room>> {
        let (now, front) = (Instant::now(), owner());
        if front != self.front {
            (self.front, self.came) = (front, Some(now));
        }
        let since = |at: Option<Instant>| at.map_or(Duration::MAX, |at| now - at);
        if since(self.came) > SETTLES && since(self.looked) < NOW_AND_THEN {
            return None;
        }
        self.looked = Some(now);
        let rooms = self.rooms(since(self.came) < TRUSTED);
        (rooms != self.told).then(|| {
            self.told.clone_from(&rooms);
            rooms
        })
    }
}

impl Rooms {
    /// Looks more often for a while, as when another app has come to the front.
    pub(super) fn expect_changes(&mut self) {
        self.came = Some(Instant::now());
    }

    pub(super) fn settling(&self) -> bool {
        self.came.is_some_and(|at| at.elapsed() <= SETTLES)
    }

    /// Nothing for a display when neither its app nor the one in front says.
    fn rooms(&mut self, quickly: bool) -> Vec<Room> {
        let mut reach = |pid: i32| {
            if let Some(known) = self.known.get(&pid).filter(|_| quickly) {
                return Some(*known);
            }
            let menus = menus(pid)?;
            self.known.insert(pid, menus);
            Some(menus)
        };
        let room = |display: CGRect| {
            // The menu bar knows whose menus it shows. That app may have no window there, or none at all.
            let shown = Element::at(display.origin.x + INSIDE.0, display.origin.y + INSIDE.1).and_then(|bar| bar.pid());
            let menus = shown.and_then(&mut reach).or_else(|| reach(owner()?))?;
            Some(Room { left: display.origin.x, width: display.size.width, menus, notched: false })
        };
        displays().into_iter().filter_map(room).collect()
    }
}

fn owner() -> Option<i32> {
    NSWorkspace::sharedWorkspace().menuBarOwningApplication().map(|app| app.processIdentifier())
}

/// How far an app's menus reach, going by the menus alone: the bar they're in may say it's on another display.
fn menus(pid: i32) -> Option<f64> {
    let items = Element::app(pid)?.element("AXMenuBar")?.children()?;
    let start = items.first()?.place()?.0;
    let end = items.iter().filter_map(|item| Some(item.place()?.0 + item.size()?.0)).fold(start, f64::max);
    (end > start).then_some(MARGIN + end - start)
}

pub(super) fn displays() -> Vec<CGRect> {
    displays_with_ids().map(|(_, bounds)| bounds).collect()
}

pub(super) fn displays_with_ids() -> impl Iterator<Item = (u32, CGRect)> {
    let (mut ids, mut count) = ([0; MOST_DISPLAYS], 0);
    if unsafe { CGGetActiveDisplayList(MOST_DISPLAYS as u32, ids.as_mut_ptr(), &mut count) } != 0 {
        count = 0;
    }
    ids.into_iter().take(count as usize).map(|id| (id, unsafe { CGDisplayBounds(id) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads the menu bar of every display, which needs Accessibility"]
    fn rooms_can_be_read() {
        let start = std::time::Instant::now();
        eprintln!("{:#?} in {:?}", Rooms::default().rooms(false), start.elapsed());
    }
}
