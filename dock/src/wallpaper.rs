//! The glass's stand-in for Mission Control. There the system can't blur what's behind the dock and shows flat grey,
//! so the dock draws its own: the desktop picture, cropped to the dock's window as the screen shows it, scaled down
//! and blurred like the live blur.
//!
//! The picture is read off the screen: macOS keeps a Wallpaper window for each display, whatever the desktop shows
//! (a photo, a colour, a dynamic or an aerial picture, on whichever Space), and a thread of its own looks at the part
//! behind the dock a few times a second, so a new wallpaper reaches Mission Control within a moment. Without Screen
//! Recording it falls back on the picture's file, which macOS names only for photos and sometimes wrongly.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use winit::event_loop::EventLoopProxy;

use objc2::AnyThread as _;
use objc2::MainThreadMarker;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSImage, NSScreen, NSWorkspace};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
    CGInterpolationQuality, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSNumber, NSRect, NSString};

/// Points per pixel of the picture: the blur hides any detail finer than this.
const STEP: f64 = 4.0;
/// The box blur's reach in pixels; three passes of it come close to the live blur's 24 point Gaussian.
const BLUR_PX: usize = 5;
/// The live blur keeps a little more colour than a plain average does.
const SATURATION: f32 = 1.15;
/// How often the screen's picture is looked at: a new wallpaper shows in Mission Control about this soon, and macOS's
/// own crossfade to it (a second or so) is followed along the way.
const LOOK_EVERY: Duration = Duration::from_millis(220);
/// The picture is built again once it has drifted this far from the one shown (an average of the colour channels, out
/// of 255): a slow aerial film moves the glass now and then and not on every look.
const DRIFT: f32 = 2.0;
/// Failed looks in a row before the picture's file is trusted instead.
const GIVE_UP: u32 = 4;

/// Which picture to draw and where the window sits: when this changes, the picture is built again.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    path: PathBuf,
    modified: Option<SystemTime>,
    /// Shown whole inside the screen (with black around it) rather than filling it.
    fit: bool,
    /// The primary screen's size, in points.
    screen: [f64; 2],
    /// The dock's window: its top left from the primary screen's top left, and its size, in points.
    window: [f64; 4],
}

/// The blurred desktop behind the window, premultiplied RGBA, its first row the window's top.
pub struct Picture {
    pub rgba: Vec<u8>,
    pub size: [usize; 2],
}

/// The dock window a picture is for: its display (the number AppKit and Quartz share) and the window's top left and
/// size in points from that display's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub display: u32,
    pub window: [f64; 4],
}

/// Whether the live look at the screen works: not known before the first look, working, or not (no permission).
const UNKNOWN: u8 = 0;
const LIVE: u8 = 1;
const FILE: u8 = 2;

/// A thread of its own that looks at the screen's desktop picture behind one dock window and hands over a new blurred
/// picture whenever it changes. It stops when this is dropped.
struct Watch {
    aim: Arc<Mutex<Option<Target>>>,
    state: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
}

impl Watch {
    /// `pause` is set while Mission Control shows: what it does to the screen is not the wallpaper's to follow.
    fn start(built: Arc<Mutex<Option<Picture>>>, pause: Arc<AtomicBool>, proxy: EventLoopProxy<()>) -> Self {
        let watch = Self { aim: Arc::default(), state: Arc::new(AtomicU8::new(UNKNOWN)), stop: Arc::default() };
        let (aim, state, stop) = (Arc::clone(&watch.aim), Arc::clone(&watch.state), Arc::clone(&watch.stop));
        let _ = std::thread::Builder::new().name("wallpaper".into()).spawn(move || {
            let mut shown: Option<(Target, Vec<u8>)> = None;
            let mut health = Health::default();
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(LOOK_EVERY);
                let target = aim.lock().ok().and_then(|aim| *aim);
                let Some(target) = target.filter(|_| !pause.load(Ordering::Relaxed)) else { continue };
                let [_, _, ww, wh] = target.window;
                let size = [(ww / STEP).ceil() as usize, (wh / STEP).ceil() as usize];
                let seen = objc2::rc::autoreleasepool(|_| {
                    crate::windows::desktop_picture(target.display, target.window, size)
                });
                if seen.is_none() {
                    log_miss(&target);
                }
                state.store(health.look(seen.is_some()), Ordering::Relaxed);
                let Some(mut rgba) = seen else { continue };
                if let Some((was, before)) = &shown
                    && *was == target
                    && !differs(before, &rgba)
                {
                    continue;
                }
                let raw = rgba.clone();
                finish(&mut rgba, size);
                log_picture(&target, &rgba);
                shown = Some((target, raw));
                if let Ok(mut slot) = built.lock() {
                    *slot = Some(Picture { rgba, size });
                    if proxy.send_event(()).is_err() {
                        return;
                    }
                }
            }
        });
        watch
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Tells whether the screen can be read at all. Only a screen that has never been readable (no Screen Recording)
/// hands over to the picture's file; once it has been read, a look that fails (a full-screen app, a Space sliding by)
/// keeps the last picture, since the file is often the stock default and would put the wrong glass over the right one.
#[derive(Default)]
struct Health {
    failed: u32,
    worked: bool,
}

impl Health {
    /// Takes one look's outcome; says whether to go by the screen or by the file.
    fn look(&mut self, worked: bool) -> u8 {
        self.worked |= worked;
        self.failed = if worked { 0 } else { self.failed.saturating_add(1) };
        if self.worked || self.failed == 0 {
            LIVE
        } else if self.failed >= GIVE_UP {
            FILE
        } else {
            UNKNOWN
        }
    }
}

/// Whether `now` is far enough from `before` (the same size, premultiplied RGBA) to build the picture again.
fn differs(before: &[u8], now: &[u8]) -> bool {
    if before.len() != now.len() || now.is_empty() {
        return true;
    }
    let pairs = || before.as_chunks::<4>().0.iter().zip(now.as_chunks::<4>().0);
    let total: u64 = pairs().map(|(a, b)| (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum::<u64>()).sum();
    total as f32 / (pairs().count() * 3) as f32 >= DRIFT
}

/// With `NOTCHBASE_DOCK_LOG_WALLPAPER` set, says a look at the screen that found no picture.
fn log_miss(target: &Target) {
    if std::env::var_os("NOTCHBASE_DOCK_LOG_WALLPAPER").is_some() {
        eprintln!("wallpaper display {}: no picture on screen", target.display);
    }
}

/// With `NOTCHBASE_DOCK_LOG_WALLPAPER` set, says each picture the glass is built from: where, and its mean colour.
fn log_picture(target: &Target, rgba: &[u8]) {
    if std::env::var_os("NOTCHBASE_DOCK_LOG_WALLPAPER").is_none() {
        return;
    }
    let pixels = (rgba.len() / 4).max(1) as u64;
    let mean = |c: usize| rgba.as_chunks::<4>().0.iter().map(|px| u64::from(px[c])).sum::<u64>() / pixels;
    eprintln!(
        "wallpaper display {} window {:?}: mean colour {} {} {}",
        target.display,
        target.window,
        mean(0),
        mean(1),
        mean(2)
    );
}

/// One dock window's desktop picture: kept up to date by the look at the screen, or by the picture's file where
/// that can't be read.
pub struct Desktop {
    source: Option<Source>,
    built: Arc<Mutex<Option<Picture>>>,
    watch: Watch,
}

impl Desktop {
    pub fn new(pause: Arc<AtomicBool>, proxy: &EventLoopProxy<()>) -> Self {
        let built = Arc::new(Mutex::new(None));
        let watch = Watch::start(Arc::clone(&built), pause, proxy.clone());
        Self { source: None, built, watch }
    }

    /// The picture built since the last call, if there is one.
    pub fn take(&self) -> Option<Picture> {
        self.built.lock().ok().and_then(|mut built| built.take())
    }

    /// Looks after the picture for the window `target`: points the look at it, or, with nothing to see there, builds
    /// the picture from its file when that changed. Main thread only.
    pub fn follow(&mut self, target: Option<Target>, proxy: &EventLoopProxy<()>) {
        if let Ok(mut aim) = self.watch.aim.lock() {
            *aim = target;
        }
        let Some(target) = target else { return };
        // Until the look has failed a few times in a row, the screen is trusted: a file built meanwhile could land
        // after the screen's picture and put the wrong one over it.
        if self.watch.state.load(Ordering::Relaxed) != FILE {
            self.source = None;
            return;
        }
        let source = source(target.display, target.window);
        if source == self.source {
            return;
        }
        self.source.clone_from(&source);
        let Some(source) = source else { return };
        let built = Arc::clone(&self.built);
        let proxy = proxy.clone();
        let _ = std::thread::Builder::new().name("wallpaper file".into()).spawn(move || {
            if let Some(picture) = objc2::rc::autoreleasepool(|_| render(&source))
                && let Ok(mut slot) = built.lock()
            {
                *slot = Some(picture);
                let _ = proxy.send_event(());
            }
        });
    }
}

/// Blurs and colours a drawn picture the way the live glass looks.
fn finish(rgba: &mut [u8], size: [usize; 2]) {
    blur(rgba, size[0], size[1]);
    saturate(rgba, SATURATION);
}

/// Display `display`'s desktop picture now (the main screen's if it's not found), for the window at `window` (top
/// left x, y and size, in points from that screen's top left). Main thread only.
pub fn source(display: u32, window: [f64; 4]) -> Option<Source> {
    let mtm = MainThreadMarker::new()?;
    autoreleasepool(|_| {
        let screens = NSScreen::screens(mtm);
        let number = |s: &NSScreen| {
            s.deviceDescription()
                .objectForKey(&NSString::from_str("NSScreenNumber"))
                .and_then(|n| n.downcast::<NSNumber>().ok())
                .map(|n| n.unsignedIntValue())
        };
        let screen = screens.iter().find(|s| number(s) == Some(display)).or_else(|| screens.firstObject())?;
        let workspace = NSWorkspace::sharedWorkspace();
        let url = workspace.desktopImageURLForScreen(&screen)?;
        let path = PathBuf::from(url.path()?.to_string());
        let options = workspace.desktopImageOptionsForScreen(&screen);
        let clips = options
            .as_ref()
            .and_then(|o| o.objectForKey(&NSString::from_str("NSWorkspaceDesktopImageAllowClippingKey")))
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .is_none_or(|n| n.boolValue());
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let size = screen.frame().size;
        Some(Source { path, modified, fit: !clips, screen: [size.width, size.height], window })
    })
}

/// Draws and blurs the picture for `source`. Slow (it decodes the whole file), so it runs off the main thread.
pub fn render(source: &Source) -> Option<Picture> {
    const RGBA: u32 = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
    let [wx, wy, ww, wh] = source.window;
    let (w, h) = ((ww / STEP).ceil() as usize, (wh / STEP).ceil() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let mut rgba = vec![0u8; w * h * 4];
    autoreleasepool(|_| {
        let image =
            NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&source.path.to_string_lossy()))?;
        let cg = unsafe { image.CGImageForProposedRect_context_hints(std::ptr::null_mut::<NSRect>(), None, None) }?;
        let (iw, ih) = (CGImage::width(Some(&cg)) as f64, CGImage::height(Some(&cg)) as f64);
        if iw <= 0.0 || ih <= 0.0 {
            return None;
        }
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
        let context = unsafe { CGBitmapContextCreate(rgba.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), RGBA) }?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
        CGContext::set_rgb_fill_color(Some(&context), 0.0, 0.0, 0.0, 1.0);
        CGContext::fill_rect(Some(&context), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)));
        let [x, y, dw, dh] = placed(source.screen, [iw, ih], source.fit);
        // In the context y runs up from the window's bottom; the screen's from its own bottom.
        let bottom = source.screen[1] - (wy + wh);
        let rect = CGRect::new(
            CGPoint::new((x - wx) / STEP, (y - bottom) / STEP),
            CGSize::new(dw / STEP as CGFloat, dh / STEP as CGFloat),
        );
        CGContext::draw_image(Some(&context), rect, Some(&cg));
        Some(())
    })?;
    finish(&mut rgba, [w, h]);
    Some(Picture { rgba, size: [w, h] })
}

/// Where the picture lands on a `screen` of that size, from its bottom left, in points: filling it (cropping the
/// overflow, centred), as the desktop does by default, or fitting inside it.
fn placed(screen: [f64; 2], image: [f64; 2], fit: bool) -> [f64; 4] {
    let (kx, ky) = (screen[0] / image[0], screen[1] / image[1]);
    let k = if fit { kx.min(ky) } else { kx.max(ky) };
    let (dw, dh) = (image[0] * k, image[1] * k);
    [(screen[0] - dw) * 0.5, (screen[1] - dh) * 0.5, dw, dh]
}

/// Three box blurs each way: close to a Gaussian, and cheap on a picture this small. Edges repeat outward, as the
/// live blur's do at the screen's edge.
fn blur(rgba: &mut [u8], w: usize, h: usize) {
    let mut a: Vec<f32> = rgba.iter().map(|&v| f32::from(v)).collect();
    let mut b = a.clone();
    for _ in 0..3 {
        pass(&a, &mut b, w, h, 1, w * 4);
        pass(&b, &mut a, h, w, w, 4);
    }
    for (out, v) in rgba.iter_mut().zip(&a) {
        *out = v.round().clamp(0.0, 255.0) as u8;
    }
}

/// One box blur along lines of `len` pixels `step` apart (in pixels), `count` lines `stride` bytes apart.
fn pass(from: &[f32], to: &mut [f32], len: usize, count: usize, step: usize, stride: usize) {
    let r = BLUR_PX as isize;
    let n = (2 * r + 1) as f32;
    let step = step * 4;
    for line in 0..count {
        let base = line * stride;
        for c in 0..4 {
            let at = |i: isize| from[base + i.clamp(0, len as isize - 1) as usize * step + c];
            let mut sum: f32 = (-r..=r).map(at).sum();
            for i in 0..len as isize {
                to[base + i as usize * step + c] = sum / n;
                sum += at(i + r + 1) - at(i - r);
            }
        }
    }
}

fn saturate(rgba: &mut [u8], amount: f32) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b] = [px[0], px[1], px[2]].map(f32::from);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let alpha = f32::from(px[3]);
        for (out, v) in px.iter_mut().zip([r, g, b]) {
            *out = (luma + (v - luma) * amount).round().clamp(0.0, alpha) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_fills_the_screen_centred_or_fits_inside_it() {
        // A 2:1 picture on a 3:2 screen: filling crops its sides, fitting leaves bands above and below.
        let [x, y, w, h] = placed([1500.0, 1000.0], [4000.0, 2000.0], false);
        assert_eq!([x, y, w, h], [-250.0, 0.0, 2000.0, 1000.0]);
        let [x, y, w, h] = placed([1500.0, 1000.0], [4000.0, 2000.0], true);
        assert_eq!([x, y, w, h], [0.0, 125.0, 1500.0, 750.0]);
    }

    #[test]
    fn blurring_keeps_a_flat_colour_and_softens_an_edge() {
        let (w, h) = (64, 6);
        let mut rgba: Vec<u8> =
            (0..w * h).flat_map(|i| if i % w < w / 2 { [200, 100, 50, 255] } else { [0, 0, 0, 255] }).collect();
        blur(&mut rgba, w, h);
        let at = |x: usize| rgba[(2 * w + x) * 4];
        assert_eq!(at(0), 200, "far from the edge the colour stays");
        assert_eq!(rgba[3], 255, "and it stays opaque");
        assert!(at(w / 2 - 1) < 160 && at(w / 2) > 40, "the edge is soft: {} {}", at(w / 2 - 1), at(w / 2));
        assert!(at(w / 2 - 1) > at(w / 2), "and still runs the right way");
    }

    #[test]
    fn the_picture_is_built_again_only_once_it_has_changed() {
        let black = [0u8, 0, 0, 255].repeat(64);
        let grey = [40u8, 40, 40, 255].repeat(64);
        assert!(differs(&black, &grey), "another wallpaper");
        assert!(!differs(&black, &black), "the same one");
        let flicker = [1u8, 0, 1, 255].repeat(64);
        assert!(!differs(&black, &flicker), "a slow film's drift between two looks isn't worth a new picture");
        assert!(differs(&black, &black[4..]), "a different size always is");
        assert!(differs(&[], &[]), "and nothing to compare with never matches");
    }

    #[test]
    fn only_a_screen_that_never_worked_hands_over_to_the_file() {
        let mut never = Health::default();
        for _ in 0..GIVE_UP - 1 {
            assert_ne!(never.look(false), FILE, "a few failed looks are not a missing permission yet");
        }
        assert_eq!(never.look(false), FILE);
        assert_eq!(never.look(true), LIVE, "and the screen is back at the first look that works");
        let mut worked = Health::default();
        assert_eq!(worked.look(true), LIVE);
        for _ in 0..100 {
            assert_eq!(worked.look(false), LIVE, "after a full-screen app or a Space change the last picture stays");
        }
    }

    #[test]
    fn saturating_leaves_greys_alone() {
        let mut grey = vec![120, 120, 120, 255, 30, 200, 90, 255];
        saturate(&mut grey, 1.5);
        assert_eq!(&grey[..4], &[120, 120, 120, 255]);
        assert!(grey[5] > 200 && grey[4] < 30, "colours move away from their grey");
    }
}
