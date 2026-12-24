//! An element of another app's interface, as Accessibility hands it out.

use std::ffi::c_void;
use std::ptr::null_mut;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSNumber, NSString};

/// How long an app may take to answer, in seconds, so a hung one can't hold the rest up.
const PATIENCE: f32 = 0.5;
/// `kAXErrorCannotComplete`: no answer in time. A press that opens a menu always ends so, since the app is busy with
/// the menu until it closes.
const NO_ANSWER: i32 = -25204;
const POINT: u32 = 1;
const SIZE: u32 = 2;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
    fn AXUIElementCreateSystemWide() -> *mut c_void;
    fn AXUIElementCopyElementAtPosition(everything: *const c_void, x: f32, y: f32, found: *mut *mut c_void) -> i32;
    fn AXUIElementGetPid(element: *const c_void, pid: *mut i32) -> i32;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: *const c_void, attribute: *const c_void, value: *mut *mut c_void) -> i32;
    fn AXValueGetValue(value: *const c_void, kind: u32, out: *mut c_void) -> u8;
    fn AXUIElementPerformAction(element: *const c_void, action: *const c_void) -> i32;
}

#[derive(Clone)]
pub(super) struct Element(Retained<AnyObject>);

impl Element {
    pub(super) fn app(pid: i32) -> Option<Self> {
        let app = unsafe { Retained::from_raw(AXUIElementCreateApplication(pid).cast::<AnyObject>()) }?;
        Some(Self::patient(app))
    }

    /// Whatever is at this point of the screen.
    pub(super) fn at(x: f64, y: f64) -> Option<Self> {
        let everything = unsafe { Retained::from_raw(AXUIElementCreateSystemWide().cast::<AnyObject>()) }?;
        let everything = Self::patient(everything);
        let mut found: *mut c_void = null_mut();
        let status = unsafe { AXUIElementCopyElementAtPosition(everything.raw(), x as f32, y as f32, &mut found) };
        let found = unsafe { Retained::from_raw(found.cast::<AnyObject>()) };
        found.filter(|_| status == 0).map(Self::patient)
    }

    pub(super) fn pid(&self) -> Option<i32> {
        let mut pid = 0;
        (unsafe { AXUIElementGetPid(self.raw(), &mut pid) } == 0).then_some(pid)
    }

    fn patient(element: Retained<AnyObject>) -> Self {
        let element = Self(element);
        unsafe { AXUIElementSetMessagingTimeout(element.raw(), PATIENCE) };
        element
    }

    fn raw(&self) -> *const c_void {
        Retained::as_ptr(&self.0).cast()
    }

    fn attribute(&self, name: &str) -> Option<Retained<AnyObject>> {
        let name = NSString::from_str(name);
        let mut value: *mut c_void = null_mut();
        let status = unsafe { AXUIElementCopyAttributeValue(self.raw(), Retained::as_ptr(&name).cast(), &mut value) };
        // Owned whatever the status says, though a failure leaves it null.
        let value = unsafe { Retained::from_raw(value.cast::<AnyObject>()) };
        value.filter(|_| status == 0)
    }

    /// Where its top left corner is on screen.
    pub(super) fn place(&self) -> Option<(f64, f64)> {
        self.pair("AXPosition", POINT)
    }

    pub(super) fn size(&self) -> Option<(f64, f64)> {
        self.pair("AXSize", SIZE)
    }

    fn pair(&self, name: &str, kind: u32) -> Option<(f64, f64)> {
        let value = self.attribute(name)?;
        let mut pair = [0.0f64; 2];
        let read = unsafe { AXValueGetValue(Retained::as_ptr(&value).cast(), kind, pair.as_mut_ptr().cast()) };
        (read != 0).then_some((pair[0], pair[1]))
    }

    pub(super) fn text(&self, name: &str) -> String {
        let text = self.attribute(name).and_then(|value| value.downcast::<NSString>().ok());
        text.map(|text| text.to_string()).unwrap_or_default()
    }

    pub(super) fn number(&self, name: &str) -> Option<i64> {
        Some(self.attribute(name)?.downcast_ref::<NSNumber>()?.as_i64())
    }

    /// Whether the attribute names an element other than this one.
    pub(super) fn points_elsewhere(&self, name: &str) -> bool {
        self.attribute(name).is_some_and(|other| {
            let same: bool = unsafe { msg_send![&*other, isEqual: &*self.0] };
            !same
        })
    }

    pub(super) fn element(&self, name: &str) -> Option<Self> {
        self.attribute(name).map(Self::patient)
    }

    /// What's inside it, or `None` when it doesn't say.
    pub(super) fn children(&self) -> Option<Vec<Self>> {
        let children = self.attribute("AXChildren")?;
        let count: usize = unsafe { msg_send![&*children, count] };
        let child = |index: usize| {
            let child: Option<Retained<AnyObject>> = unsafe { msg_send![&*children, objectAtIndex: index] };
            child.map(Self::patient)
        };
        Some((0..count).filter_map(child).collect())
    }

    /// Whether the app took the press.
    pub(super) fn press(&self) -> bool {
        let press = NSString::from_str("AXPress");
        let status = unsafe { AXUIElementPerformAction(self.raw(), Retained::as_ptr(&press).cast()) };
        status == 0 || status == NO_ANSWER
    }
}
