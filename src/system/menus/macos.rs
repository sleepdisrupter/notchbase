//! Reads the front app's menu bar items through Accessibility, keeping the last answer while notchbase is in front.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use egui::{Rect, pos2, vec2};
use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceDidActivateApplicationNotification,
};
use objc2_core_foundation::{CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes};
use objc2_foundation::{NSNotificationCenter, NSString};

use crate::poll::{Latest, Observation, Shift, Wake, lock};

const POINT: u32 = 1;
const SIZE: u32 = 2;
const PATIENCE: f32 = 0.25;
const FALLBACK: Duration = Duration::from_millis(700);
type ObserverCallback = unsafe extern "C" fn(*const AnyObject, *const AnyObject, *const NSString, *mut c_void);
static OBSERVERS: LazyLock<Mutex<HashMap<usize, Wake>>> = LazyLock::new(Mutex::default);

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: *const c_void, attribute: *const c_void, value: *mut *mut c_void) -> i32;
    fn AXObserverCreate(pid: i32, callback: ObserverCallback, observer: &mut *mut AnyObject) -> i32;
    fn AXObserverAddNotification(
        observer: &AnyObject,
        element: &AnyObject,
        name: &NSString,
        context: *mut c_void,
    ) -> i32;
    fn AXObserverGetRunLoopSource(observer: &AnyObject) -> *const CFRunLoopSource;
    fn AXValueGetValue(value: *const c_void, kind: u32, out: *mut c_void) -> u8;
}

pub(super) fn watch(shift: &Shift<Latest<Vec<Rect>>>) {
    let wake = shift.waker();
    let _notifications = autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let app = NSNotificationCenter::defaultCenter();
        unsafe {
            [
                Observation::new(&workspace, NSWorkspaceDidActivateApplicationNotification, wake.clone()),
                Observation::new(&workspace, NSWorkspaceActiveSpaceDidChangeNotification, wake.clone()),
                Observation::new(&app, NSApplicationDidChangeScreenParametersNotification, wake.clone()),
            ]
        }
    });
    let mut front = Front::default();
    while shift.on_duty() {
        let checkpoint = shift.checkpoint();
        let (items, use_timer) = autoreleasepool(|_| front.read(&wake));
        if let Some(items) = items {
            shift.state().publish(items);
        }
        shift.wait(checkpoint, next_check(Instant::now(), use_timer));
    }
}

fn next_check(now: Instant, use_timer: bool) -> Option<Instant> {
    use_timer.then(|| now + FALLBACK)
}

#[derive(Default)]
struct Front {
    current: Option<Menu>,
}

impl Front {
    /// None keeps the previous menu layout while notchbase itself is frontmost.
    fn read(&mut self, wake: &Wake) -> (Option<Vec<Rect>>, bool) {
        if !unsafe { AXIsProcessTrusted() } {
            self.current = None;
            return (Some(Vec::new()), true);
        }
        let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
            self.current = None;
            return (Some(Vec::new()), true);
        };
        let pid = app.processIdentifier();
        if pid == std::process::id() as i32 {
            self.current = None;
            return (None, false);
        }
        let Some((app, bar)) = application_menu(pid) else {
            self.current = None;
            return (Some(Vec::new()), true);
        };
        if self.current.as_ref().is_none_or(|menu| menu.pid != pid || !same_element(&menu.bar, &bar)) {
            self.current =
                Some(Menu { pid, observer: MenuObserver::open(pid, &app, &bar, wake.clone()), bar: bar.clone() });
        }
        let items = menu_items(&bar);
        let use_timer = self.current.as_ref().is_none_or(|menu| menu.observer.is_none())
            || items.as_ref().is_none_or(Vec::is_empty);
        (Some(items.unwrap_or_default()), use_timer)
    }
}

struct Menu {
    pid: i32,
    bar: Retained<AnyObject>,
    observer: Option<MenuObserver>,
}

struct MenuObserver {
    observer: Retained<AnyObject>,
}

impl MenuObserver {
    fn open(pid: i32, app: &AnyObject, bar: &AnyObject, wake: Wake) -> Option<Self> {
        let mut observer = null_mut();
        if unsafe { AXObserverCreate(pid, menu_changed, &mut observer) } != 0 {
            return None;
        }
        let observer = unsafe { Retained::from_raw(observer) }?;
        let loop_ = CFRunLoop::main()?;
        let source = unsafe { AXObserverGetRunLoopSource(&observer).as_ref() }?;
        let add = |element: &AnyObject, name: &str| {
            let name = NSString::from_str(name);
            unsafe { AXObserverAddNotification(&observer, element, &name, null_mut()) == 0 }
        };
        // Remote applications choose which AX notifications they support.
        if !add(bar, "AXLayoutChanged") {
            return None;
        }
        add(bar, "AXUIElementDestroyed");
        add(app, "AXFocusedWindowChanged");
        add(app, "AXMainWindowChanged");
        lock(&OBSERVERS).insert(Retained::as_ptr(&observer) as usize, wake);
        loop_.add_source(Some(source), unsafe { kCFRunLoopCommonModes });
        Some(Self { observer })
    }
}

impl Drop for MenuObserver {
    fn drop(&mut self) {
        lock(&OBSERVERS).remove(&(Retained::as_ptr(&self.observer) as usize));
        if let (Some(loop_), Some(source)) =
            (CFRunLoop::main(), unsafe { AXObserverGetRunLoopSource(&self.observer).as_ref() })
        {
            loop_.remove_source(Some(source), unsafe { kCFRunLoopCommonModes });
        }
    }
}

unsafe extern "C" fn menu_changed(observer: *const AnyObject, _: *const AnyObject, _: *const NSString, _: *mut c_void) {
    let wake = lock(&OBSERVERS).get(&(observer as usize)).cloned();
    if let Some(wake) = wake {
        wake();
    }
}

fn same_element(a: &AnyObject, b: &AnyObject) -> bool {
    unsafe { msg_send![a, isEqual: b] }
}

fn application_menu(pid: i32) -> Option<(Retained<AnyObject>, Retained<AnyObject>)> {
    let app = unsafe { Retained::from_raw(AXUIElementCreateApplication(pid).cast::<AnyObject>()) }?;
    unsafe { AXUIElementSetMessagingTimeout(Retained::as_ptr(&app).cast(), PATIENCE) };
    let bar = attribute(&app, "AXMenuBar")?;
    Some((app, bar))
}

fn menu_items(bar: &AnyObject) -> Option<Vec<Rect>> {
    let children = attribute(bar, "AXChildren")?;
    let count: usize = unsafe { msg_send![&*children, count] };
    let items = (0..count).filter_map(|index| {
        let item: *mut AnyObject = unsafe { msg_send![&*children, objectAtIndex: index] };
        let item = unsafe { item.as_ref() }?;
        let [x, y] = value(item, "AXPosition", POINT)?;
        let [width, height] = value(item, "AXSize", SIZE)?;
        Some(Rect::from_min_size(pos2(x as f32, y as f32), vec2(width as f32, height as f32)))
    });
    Some(items.collect())
}

fn attribute(element: &AnyObject, name: &str) -> Option<Retained<AnyObject>> {
    let name = NSString::from_str(name);
    let mut value: *mut c_void = null_mut();
    let element = (element as *const AnyObject).cast::<c_void>();
    let status = unsafe { AXUIElementCopyAttributeValue(element, Retained::as_ptr(&name).cast(), &mut value) };
    if status != 0 {
        return None;
    }
    unsafe { Retained::from_raw(value.cast::<AnyObject>()) }
}

fn value(element: &AnyObject, name: &str, kind: u32) -> Option<[f64; 2]> {
    let wrapped = attribute(element, name)?;
    let mut pair = [0.0f64; 2];
    let read = unsafe { AXValueGetValue(Retained::as_ptr(&wrapped).cast(), kind, pair.as_mut_ptr().cast()) };
    (read != 0).then_some(pair)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_notifications_when_the_layout_is_observed() {
        let now = Instant::now();
        assert_eq!(next_check(now, false), None);
        assert_eq!(next_check(now, true), Some(now + FALLBACK));
    }

    #[test]
    #[ignore = "reads the menu bar of the app in front, which needs Accessibility"]
    fn front_apps_menus_can_be_read() {
        let wake: Wake = std::sync::Arc::new(|| {});
        let (items, _) = Front::default().read(&wake);
        eprintln!("{items:?}");
    }
}
