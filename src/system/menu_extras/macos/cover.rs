//! What's left over beside a camera notch: with an app of short menus in front, no width of the blanks keeps the
//! overflow arrow and the live activities out there. So that stretch of the menu bar gets a cover with the picture of
//! what's behind the menu bar, which looks like an empty one. Reading it takes Screen Recording: without that there's no
//! cover.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2::{MainThreadMarker, MainThreadOnly as _};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSMainMenuWindowLevel, NSPanel, NSScreen, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGPreflightScreenCaptureAccess, kCGColorSpaceDisplayP3,
};
use objc2_quartz_core::CATransaction;

use super::read::menu_bar_window;
use crate::poll::{Latest, Shift, Wake, Worker, lock};
use crate::system::menu_extras::blanks::{Room, Stretch, left_over};

/// The wallpaper may change, or be another one on the next Space.
const LOOK_EVERY: Duration = Duration::from_millis(500);
const ON_SCREEN_BELOW_WINDOW: u32 = 1 << 2;
const RGBA: u32 = CGImageAlphaInfo::PremultipliedLast.0;

/// A part of the screen, in points from the top left corner of the main one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    /// Which display's menu bar it's in.
    display: (f64, f64),
}

#[derive(Clone, PartialEq)]
struct Picture {
    part: Part,
    size: [usize; 2],
    rgba: Vec<u8>,
}

struct Desk {
    part: Mutex<Option<Part>>,
    picture: Latest<Option<Picture>>,
    wake: Wake,
}

pub(super) struct Cover {
    panel: Retained<NSPanel>,
    worker: Worker<Desk>,
    part: Option<Part>,
    pictured: Option<Part>,
    up: bool,
}

impl Cover {
    pub(super) fn new(wake: Wake) -> Option<Self> {
        let desk = Desk { part: Mutex::default(), picture: Latest::default(), wake };
        let worker = Worker::start("notchbase-menu-bar-cover", desk, work);
        Some(Self { panel: panel(MainThreadMarker::new()?)?, worker, part: None, pictured: None, up: false })
    }

    /// Covers what's left over between the notch and `taken`, on the display that has a notch.
    pub(super) fn follow(&mut self, rooms: &[Room], taken: f64, mtm: MainThreadMarker) {
        let found = rooms.iter().find_map(|room| part(room, taken, mtm));
        let (part, frame) = found.unzip();
        if part != self.part {
            self.part = part;
            *lock(&self.worker.state().part) = part;
            self.worker.wake();
        }
        if let Some(picture) = self.worker.state().picture.take() {
            self.pictured = picture.as_ref().filter(|picture| self.paint(picture)).map(|picture| picture.part);
        }
        // Never with the picture of another place.
        let up = part.is_some() && self.pictured == part;
        if let Some(frame) = frame.filter(|frame| up && self.panel.frame() != *frame) {
            self.panel.setFrame_display(frame, true);
        }
        if up != self.up {
            self.up = up;
            if up { self.panel.orderFrontRegardless() } else { self.panel.orderOut(None) }
        }
    }

    pub(super) fn hide(&mut self) {
        if std::mem::take(&mut self.up) {
            self.panel.orderOut(None);
        }
        if self.part.take().is_some() {
            *lock(&self.worker.state().part) = None;
        }
    }

    fn paint(&self, picture: &Picture) -> bool {
        let layer = self.panel.contentView().and_then(|view| view.layer());
        let (Some(layer), Some(image)) = (layer, image(picture)) else { return false };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        unsafe { layer.setContents(Some(image.as_ref())) };
        CATransaction::commit();
        true
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        self.panel.orderOut(None);
    }
}

fn part(room: &Room, taken: f64, mtm: MainThreadMarker) -> Option<(Part, CGRect)> {
    let screens = NSScreen::screens(mtm);
    let main = screens.firstObject()?.frame();
    let screen = screens.iter().find(|screen| {
        screen.frame().origin.x == room.left && screen.frame().size.width == room.width && room.notched
    })?;
    let (frame, free) = (screen.frame(), screen.visibleFrame());
    let beside = screen.auxiliaryTopRightArea().size.width;
    let height = frame.origin.y + frame.size.height - free.origin.y - free.size.height;
    let Stretch { start, width } =
        left_over(room, frame.size.width - beside, screen.auxiliaryTopLeftArea().size.width, taken)?;
    // No menu bar to cover while it hides itself.
    if height < screen.safeAreaInsets().top {
        return None;
    }
    let (x, top) = (frame.origin.x + start, frame.origin.y + frame.size.height);
    let y = main.origin.y + main.size.height - top;
    let place = CGRect::new(CGPoint::new(x, top - height), CGSize::new(width, height));
    Some((Part { x, y, width, height, display: (frame.origin.x, frame.size.width) }, place))
}

fn panel(mtm: MainThreadMarker) -> Option<Retained<NSPanel>> {
    let nowhere = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0));
    // Clicks on it go nowhere and leave the app in front alone.
    let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        nowhere,
        style,
        NSBackingStoreType::Buffered,
        false,
    );
    unsafe { panel.setReleasedWhenClosed(false) };
    // Above the menu bar and under the notch.
    panel.setLevel(NSMainMenuWindowLevel + 1);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenNone,
    );
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setHidesOnDeactivate(false);
    panel.setCanHide(false);
    panel.setMovable(false);
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    panel.contentView()?.setWantsLayer(true);
    Some(panel)
}

fn image(picture: &Picture) -> Option<CFRetained<CGImage>> {
    let (mut rgba, [width, height]) = (picture.rgba.clone(), picture.size);
    let context = bitmap(&mut rgba, width, height)?;
    CGBitmapContextCreateImage(Some(&context))
}

fn bitmap(rgba: &mut [u8], width: usize, height: usize) -> Option<CFRetained<CGContext>> {
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceDisplayP3 }))?;
    unsafe { CGBitmapContextCreate(rgba.as_mut_ptr().cast(), width, height, 8, width * 4, Some(&space), RGBA) }
}

fn work(shift: &Shift<Desk>) {
    while shift.on_duty() {
        let checkpoint = shift.checkpoint();
        let part = *lock(&shift.state().part);
        if let Some(part) = part {
            let picture = autoreleasepool(|_| look(part));
            if shift.state().picture.publish(picture) {
                (shift.state().wake)();
            }
        }
        shift.wait(checkpoint, part.map(|_| Instant::now() + LOOK_EVERY));
    }
}

type CreateImage = unsafe extern "C" fn(CGRect, u32, u32, u32) -> *mut CGImage;

/// `CGWindowListCreateImage`, looked up at run time since newer SDKs hide it.
fn create_image() -> Option<CreateImage> {
    static FOUND: OnceLock<usize> = OnceLock::new();
    let find = || unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CGWindowListCreateImage".as_ptr()) } as usize;
    let found = *FOUND.get_or_init(find);
    (found != 0).then(|| unsafe { std::mem::transmute::<*const c_void, CreateImage>(found as *const c_void) })
}

/// The picture of everything under the menu bar there.
fn look(part: Part) -> Option<Picture> {
    if !CGPreflightScreenCaptureAccess() {
        return None;
    }
    let bar = menu_bar_window(part.display)?;
    let rect = CGRect::new(CGPoint::new(part.x, part.y), CGSize::new(part.width, part.height));
    let raw = NonNull::new(unsafe { create_image()?(rect, ON_SCREEN_BELOW_WINDOW, bar, 0) })?;
    let seen = unsafe { CFRetained::from_raw(raw) };
    let (width, height) = (CGImage::width(Some(&seen)), CGImage::height(Some(&seen)));
    if width == 0 || height == 0 {
        return None;
    }
    let mut rgba = vec![0; width * height * 4];
    let context = bitmap(&mut rgba, width, height)?;
    let all = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64));
    CGContext::draw_image(Some(&context), all, Some(&seen));
    drop(context);
    // With nothing there, as between two Spaces, the last picture is the better one.
    let opaque = rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == u8::MAX);
    opaque.then_some(Picture { part, size: [width, height], rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads the screen, which needs Screen Recording and a camera notch"]
    fn the_desktop_behind_the_menu_bar_can_be_read() {
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        let screens = NSScreen::screens(mtm);
        let screen = screens.iter().find(|screen| screen.safeAreaInsets().top > 0.0).expect("a notch");
        let frame = screen.frame();
        let room = Room { left: frame.origin.x, width: frame.size.width, menus: 392.0, notched: true };
        let (part, place) = part(&room, 244.0, mtm).expect("a part");
        let start = Instant::now();
        let picture = look(part).expect("a picture");
        let first = &picture.rgba[..4];
        eprintln!("{part:?} at {place:?}: {:?} in {:?}, first {first:?}", picture.size, start.elapsed());
    }
}
