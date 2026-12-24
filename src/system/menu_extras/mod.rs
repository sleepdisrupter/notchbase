//! The other icons in the menu bar, for menu bar mode: hiding them behind notchbase's own item, reading their menus
//! through Accessibility and choosing entries in them. macOS only.

mod blanks;
#[cfg(any(target_os = "macos", test))]
mod entries;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use self::macos as imp;
#[cfg(not(target_os = "macos"))]
mod other;
mod seat;
#[cfg(not(target_os = "macos"))]
use self::other as imp;

use std::sync::Mutex;

use crate::bridge::MenuExtra;
use crate::poll::{Mailbox, Outbox, Wake, Worker, lock};

pub use blanks::Room;
pub use imp::{BarItems, SUPPORTED};
pub use seat::Seat;

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Keep the menus fresh, while they're on show.
    Watch(bool),
    /// Read the whole menu bar. Only finds an icon that isn't hidden.
    Scan,
    Press(u64),
    /// Open the icon's own popup, and say when it has closed. The icon must not be hidden.
    Open(String),
    /// Move an icon past notchbase's own item: to its right, where it stays in the menu bar, or to its left, where
    /// it's hidden. The icon must not be hidden.
    Move {
        key: String,
        stay: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(target_os = "macos"), expect(dead_code))]
pub enum Report {
    Allowed(bool),
    Extras(Vec<MenuExtra>),
    /// The room in each display's menu bar, when it's another than before.
    Rooms(Vec<Room>),
    /// The displays whose menu bar is away, as in a full-screen app, by their ids.
    BarsAway(Vec<u32>),
    Scanned,
    /// Apps have started since the last scan, and may have put icons in the menu bar.
    Newcomers,
    Closed,
    /// Whether the icon asked for went where it should.
    Moved(bool),
    Failed(&'static str),
}

struct Desk {
    requests: Outbox<Request>,
    reports: Mailbox<Report>,
    seat: Mutex<Option<Seat>>,
}

/// Reads the menus on a thread of its own: an app answers for its menu itself, and may take its time.
pub struct MenuExtras {
    worker: Worker<Desk>,
}

impl MenuExtras {
    pub fn start(wake: Wake) -> Self {
        let desk = Desk { requests: Outbox::default(), reports: Mailbox::new(wake), seat: Mutex::default() };
        Self { worker: Worker::start("notchbase-menu-extras", desk, imp::work) }
    }

    /// `seat` is where notchbase's own item is now, if it's in the menu bar.
    pub fn ask(&self, request: Request, seat: Option<Seat>) {
        *lock(&self.worker.state().seat) = seat;
        self.worker.state().requests.push(request);
        self.worker.wake();
    }

    pub fn take(&self) -> Vec<Report> {
        self.worker.state().reports.take()
    }
}
