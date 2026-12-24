//! notchbase's own menu bar items: the seat the notch sits on, and the blank ones that hide the rest.
//!
//! macOS drops the icons that don't fit, starting from the left. A blank item just left of the seat takes up all the
//! room there is, so every other app's icon falls off the end. Nothing is changed in those apps, and the icons are
//! back the moment the blanks go, even if notchbase crashes.
//!
//! Since macOS 27 that takes blanks of just the right width, or an arrow and the live activities show up in their place.
//! See `blanks`.

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{AnyThread, MainThreadMarker, sel};
use objc2_app_kit::{NSImage, NSScreen, NSStatusBar, NSStatusItem};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::{CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGImageAlphaInfo};
use objc2_foundation::{NSString, NSUserDefaults};

use super::cover::Cover;
use crate::platform::BarSeat;
use crate::poll::Wake;
use crate::system::menu_extras::blanks::{Room, widths};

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

pub struct BarItems {
    seat: Retained<NSStatusItem>,
    blanks: Vec<(Retained<NSStatusItem>, f64)>,
    rooms: Vec<Room>,
    hiding: bool,
    width: f64,
    cover: Option<Cover>,
}

impl BarItems {
    pub fn new(wake: Wake) -> Option<Self> {
        MainThreadMarker::new()?;
        Some(Self {
            seat: item(SEAT, 1),
            blanks: Vec::new(),
            rooms: Vec::new(),
            hiding: false,
            width: 0.0,
            cover: Cover::new(wake),
        })
    }

    pub fn hide(&mut self) {
        self.hiding = true;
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
            self.blanks = (0..widths.len()).map(|index| (item(&format!("{BLANK}-{index}"), index + 2), 0.0)).collect();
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
/// app's settings under the item's name and forgets it with the item, so it's written before each start.
fn item(name: &str, place: usize) -> Retained<NSStatusItem> {
    let key = NSString::from_str(&format!("NSStatusItem Preferred Position {name}"));
    NSUserDefaults::standardUserDefaults().setDouble_forKey(place as f64, &key);
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(PADDING);
    item.setAutosaveName(Some(&NSString::from_str(name)));
    item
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
