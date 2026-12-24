//! notchbase's own menu bar items: the seat the notch sits on, and the blank ones that hide the rest.
//!
//! macOS drops the icons that don't fit, starting from the left. A blank item just left of the seat takes up all the
//! room there is, so every other app's icon falls off the end. Nothing is changed in those apps, and the icons are
//! back the moment the blanks go, even if notchbase crashes.
//!
//! Since macOS 27 that takes blanks of just the right width, or an arrow and the live activities show up in their place.
//! See `blanks`.

use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{AnyThread, MainThreadMarker, sel};
use objc2_app_kit::{NSImage, NSScreen, NSStatusBar, NSStatusItem};
use objc2_core_foundation::{CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGImageAlphaInfo};
use objc2_foundation::{NSString, NSUserDefaults};

use super::cover::Cover;
use crate::platform::BarSeat;
use crate::poll::Wake;
use crate::system::menu_extras::blanks::{Room, widths};
use crate::system::menu_extras::seat::{REMEMBERED_LESS, Seat, WIDE};

const SEAT: &str = "notchbase-seat";
const BLANK: &str = "notchbase-blank";
/// A blank isn't worth changing for less.
const NOTICEABLE: f64 = 8.0;
/// What macOS adds to an item's length, half on each side.
const PADDING: f64 = 16.0;
/// The room kept on each side of the notch's closed shape.
const MARGIN: f64 = 4.0;
const IMAGE_H: f64 = 16.0;
const LOWEST_BAR: f64 = 20.0;
const AT_TOP: f64 = 2.0;
/// Where the blanks go, kept in notchbase's defaults: it changes with every icon that's moved.
const PLACE: &str = "MenuBarBlanksPlace";
/// Where the seat goes, for a macOS that only goes by what it's asked for.
const SEAT_PLACE: &str = "MenuBarSeatPlace";
/// Just left of the seat, as long as no icon was ever moved.
const FIRST_PLACE: f64 = 2.0;
/// How long blanks are in the wrong place before they are put up again. macOS may still be laying the menu bar out.
const SURELY: Duration = Duration::from_secs(2);
const MENDS: u8 = 2;
/// How often that place has changed. macOS goes by the place it noted for a name, so each time takes new names.
const ROUND: &str = "MenuBarBlanksRound";
/// More blanks than there ever are.
const MOST_BLANKS: usize = 24;

pub struct BarItems {
    seat: Retained<NSStatusItem>,
    blanks: Vec<(Retained<NSStatusItem>, f64)>,
    rooms: Vec<Room>,
    hiding: bool,
    width: f64,
    cover: Option<Cover>,
    wrong_since: Option<Instant>,
    mended: u8,
}

impl BarItems {
    pub fn new(wake: Wake) -> Option<Self> {
        MainThreadMarker::new()?;
        Some(Self {
            seat: item(SEAT, noted(SEAT_PLACE).max(1.0)),
            blanks: Vec::new(),
            rooms: Vec::new(),
            hiding: false,
            width: 0.0,
            cover: Cover::new(wake),
            wrong_since: None,
            mended: 0,
        })
    }

    pub fn hide(&mut self) {
        self.hiding = true;
        self.narrow();
        self.settle();
    }

    pub fn reveal(&mut self) {
        self.hiding = false;
        if let Some(cover) = &mut self.cover {
            cover.hide();
        }
        self.remove_blanks();
    }

    fn remove_blanks(&mut self) {
        for (blank, _) in self.blanks.drain(..) {
            NSStatusBar::systemStatusBar().removeStatusItem(&blank);
        }
    }

    pub fn fit(&mut self, rooms: Vec<Room>) {
        self.rooms = rooms;
        self.settle();
    }

    /// Gives the blanks the widths they need, once it's known where notchbase's own item is.
    pub fn settle(&mut self) {
        let Some(mtm) = MainThreadMarker::new().filter(|_| self.hiding && !self.rooms.is_empty()) else { return };
        let Some(taken) = self.taken(mtm) else { return };
        let mut rooms = self.rooms.clone();
        for room in &mut rooms {
            let notch = end_of_the_notch(room, mtm);
            room.notched = notch > 0.0;
            room.menus = room.menus.max(notch);
        }
        let now: Vec<f64> = self.blanks.iter().map(|(_, width)| *width).collect();
        let widths = widths(&rooms, taken, &now);
        if widths.len() != self.blanks.len() {
            self.remove_blanks();
            let (first, round) = (blanks_place().unwrap_or(FIRST_PLACE), noted(ROUND));
            let blank = |index: usize| item(&format!("{BLANK}-{round}-{index}"), first + index as f64);
            self.blanks = (0..widths.len()).map(|index| (blank(index), 0.0)).collect();
        }
        for ((blank, now), width) in self.blanks.iter_mut().zip(widths) {
            if (width - *now).abs() >= NOTICEABLE {
                *now = width;
                size(blank, width, mtm);
            }
        }
    }

    /// Keeps what's left over beside a camera notch covered while the icons are hidden, unless the menu bar isn't
    /// there to cover.
    pub fn cover(&mut self, there: bool) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        self.mend(mtm);
        let taken = self.taken(mtm);
        let Some(cover) = &mut self.cover else { return };
        if !self.hiding || !there {
            return cover.hide();
        }
        // Until macOS has placed the item again, everything stays as it is.
        if let Some(taken) = taken {
            let mut rooms = self.rooms.clone();
            rooms.iter_mut().for_each(|room| room.notched = end_of_the_notch(room, mtm) > 0.0);
            cover.follow(&rooms, taken, mtm);
        }
    }

    /// How much of the menu bar is right of the blanks.
    fn taken(&self, mtm: MainThreadMarker) -> Option<f64> {
        self.seat()?;
        let window = self.seat.button(mtm)?.window()?;
        let (frame, screen) = (window.frame(), window.screen()?.frame());
        Some(screen.origin.x + screen.size.width - frame.origin.x)
    }

    /// How much of the menu bar right of the seat blanks take up, where they hide nothing. Moving an icon by hand can
    /// put them there, since macOS then notes another place for the seat too.
    fn astray(&self, mtm: MainThreadMarker) -> f64 {
        let frame = |item: &NSStatusItem| {
            let window = item.button(mtm)?.window()?;
            Some((window.frame(), window.screen()?.frame()))
        };
        let Some((seat, screen)) = self.place().and_then(|_| frame(&self.seat)) else { return 0.0 };
        // Blanks that were dropped, or are still on their way to the display in use, have places that mean nothing.
        let misplaced = |(blank, its): &(CGRect, CGRect)| {
            *its == screen
                && blank.origin.y == seat.origin.y
                && blank.origin.x >= seat.origin.x + seat.size.width
                && blank.origin.x + blank.size.width <= screen.origin.x + screen.size.width
        };
        self.blanks.iter().filter_map(|(blank, _)| frame(blank)).filter(misplaced).map(|(it, _)| it.size.width).sum()
    }

    /// Puts blanks that have been astray for a while where they belong.
    fn mend(&mut self, mtm: MainThreadMarker) {
        let astray = if self.hiding && self.mended < MENDS { self.astray(mtm) } else { 0.0 };
        if astray <= 0.0 {
            self.wrong_since = None;
        } else if self.wrong_since.get_or_insert_with(Instant::now).elapsed() > SURELY {
            self.wrong_since = None;
            self.mended += 1;
            if let Some(seat) = self.place() {
                let less = if self.mended == 1 { REMEMBERED_LESS } else { 0.0 };
                // Without them it would be this far to the right.
                self.note_place(Seat { right: seat.right - astray, ..seat }.beside(less));
            }
            self.remove_blanks();
            self.settle();
        }
    }

    /// Makes the seat wide for icons to be moved past it.
    pub fn widen(&mut self) {
        self.resize(WIDE);
    }

    pub fn narrow(&mut self) {
        self.resize(self.width + 2.0 * MARGIN);
    }

    fn resize(&self, width: f64) {
        if let Some(mtm) = MainThreadMarker::new().filter(|_| self.seat.length() != width - PADDING) {
            size(&self.seat, width, mtm);
        }
    }

    /// Takes note of where blanks have to go now. After icons were moved, that's while the seat is still wide.
    pub fn remember_places(&mut self) {
        if let Some(seat) = self.place() {
            note(SEAT_PLACE, seat.its_own());
            self.note_place(seat.beside(REMEMBERED_LESS));
        }
    }

    fn note_place(&self, beside: f64) {
        let round = noted(ROUND);
        for index in 0..MOST_BLANKS {
            forget(&format!("{BLANK}-{index}"));
            forget(&format!("{BLANK}-{round}-{index}"));
        }
        note(PLACE, beside);
        note(ROUND, round + 1.0);
    }

    /// Where the seat is in the menu bar.
    pub fn place(&self) -> Option<Seat> {
        self.seat()?;
        place(&self.seat, MainThreadMarker::new()?)
    }

    /// Makes room for a button this wide.
    pub fn set_width(&mut self, width: f32) {
        let width = f64::from(width).round();
        if let Some(mtm) = MainThreadMarker::new().filter(|_| width != self.width) {
            self.width = width;
            size(&self.seat, width + 2.0 * MARGIN, mtm);
        }
    }

    /// Where the notch belongs. Nothing while the item isn't on screen, as before macOS has placed it or while a
    /// full-screen app has the menu bar away.
    pub fn seat(&self) -> Option<BarSeat> {
        let mtm = MainThreadMarker::new()?;
        let window = self.seat.button(mtm)?.window()?;
        let (frame, screen) = (window.frame(), window.screen()?.frame());
        let below_top = screen.origin.y + screen.size.height - frame.origin.y - frame.size.height;
        let from_right = screen.origin.x + screen.size.width - frame.origin.x - frame.size.width;
        let seated = below_top.abs() <= AT_TOP
            && frame.size.height >= LOWEST_BAR
            && from_right >= 0.0
            && frame.size.width >= self.width;
        seated.then_some(BarSeat { height: frame.size.height as f32, from_right: (from_right + MARGIN) as f32 })
    }
}

impl Drop for BarItems {
    fn drop(&mut self) {
        self.reveal();
        NSStatusBar::systemStatusBar().removeStatusItem(&self.seat);
    }
}

/// An item in the menu bar, `place` from the right end of the ones apps can put there. macOS keeps that place in the
/// app's settings under the item's name and forgets it with the item, so it's written before each start. Once any icon
/// was dragged, macOS goes by the place it noted then for every name it knows.
fn item(name: &str, place: f64) -> Retained<NSStatusItem> {
    NSUserDefaults::standardUserDefaults().setDouble_forKey(place, &place_key(name));
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(PADDING);
    item.setAutosaveName(Some(&NSString::from_str(name)));
    item
}

fn blanks_place() -> Option<f64> {
    Some(noted(PLACE)).filter(|place| *place > 0.0)
}

fn noted(name: &str) -> f64 {
    NSUserDefaults::standardUserDefaults().doubleForKey(&NSString::from_str(name))
}

fn note(name: &str, value: f64) {
    NSUserDefaults::standardUserDefaults().setDouble_forKey(value, &NSString::from_str(name));
}

fn place_key(name: &str) -> Retained<NSString> {
    NSString::from_str(&format!("NSStatusItem Preferred Position {name}"))
}

fn forget(name: &str) {
    NSUserDefaults::standardUserDefaults().removeObjectForKey(&place_key(name));
}

/// Where an item is, unless it isn't in the menu bar.
fn place(item: &NSStatusItem, mtm: MainThreadMarker) -> Option<Seat> {
    let window = item.button(mtm)?.window()?;
    let (frame, screen) = (window.frame(), window.screen()?.frame());
    let below_top = screen.origin.y + screen.size.height - frame.origin.y - frame.size.height;
    let right = screen.origin.x + screen.size.width - frame.origin.x - frame.size.width;
    (below_top.abs() <= AT_TOP && right >= 0.0).then_some(Seat { right, width: frame.size.width })
}

/// Icons can't go left of a camera notch, whatever the menus leave.
fn end_of_the_notch(room: &Room, mtm: MainThreadMarker) -> f64 {
    let screens = NSScreen::screens(mtm);
    let its = |screen: &Retained<NSScreen>| {
        screen.frame().origin.x == room.left
            && screen.frame().size.width == room.width
            && screen.respondsToSelector(sel!(auxiliaryTopRightArea))
    };
    let free = screens.iter().find(its).map_or(0.0, |screen| screen.auxiliaryTopRightArea().size.width);
    if free > 0.0 { room.width - free } else { 0.0 }
}

fn size(item: &NSStatusItem, width: f64, mtm: MainThreadMarker) {
    let length = (width - PADDING).max(1.0);
    if let Some(button) = item.button(mtm) {
        button.setImage(clear_image(length).as_deref());
    }
    item.setLength(length);
}

/// An item with no image at all is left out of the menu bar.
fn clear_image(width: f64) -> Option<Retained<NSImage>> {
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGImageAlphaInfo::PremultipliedLast.0;
    let context = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), 1, 1, 8, 4, Some(&space), info) }?;
    let pixel = CGBitmapContextCreateImage(Some(&context))?;
    Some(NSImage::initWithCGImage_size(NSImage::alloc(), &pixel, CGSize::new(width, IMAGE_H)))
}
