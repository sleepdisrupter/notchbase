//! Moves an icon to the other side of notchbase's own item. macOS lets nobody but the person do that, by dragging it
//! with Command held, so that's what this does with the pointer, which is back where it was a moment later. macOS
//! remembers the new place itself.

use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGAssociateMouseAndMouseCursorPosition, CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID,
    CGEventTapLocation, CGEventType, CGMouseButton, CGWarpMouseCursorPosition,
};

use super::ax::Element;
use super::read::find;
use super::rooms::displays;
use crate::platform::mouse_held;
use crate::system::menu_extras::Seat;

const STEPS: usize = 16;
const STEP: Duration = Duration::from_millis(12);
const HOLD: Duration = Duration::from_millis(80);
/// How long the menu bar takes to lay itself out again.
const SETTLES: Duration = Duration::from_millis(700);
/// How long to wait for a mouse button to be let go of.
const PATIENCE: Duration = Duration::from_secs(5);
/// Each try is slower than the one before: a menu bar that was still moving can miss the drop.
const TRIES: u32 = 3;
const REST: Duration = Duration::from_millis(150);

/// Whether the icon is on the right side afterwards. It fails without a press when the icon isn't there to be dragged,
/// as while a full-screen app has the menu bar away.
pub(super) fn go(key: &str, stay: bool, seat: Seat) -> bool {
    for pace in 1..=TRIES {
        let Some(item) = find(key) else { return false };
        let Some((from, right)) = spot(&item) else { return false };
        if seat.keeps(right - from.x) == stay {
            return true;
        }
        let since = Instant::now();
        while mouse_held() {
            if since.elapsed() > PATIENCE {
                return false;
            }
            sleep(HOLD);
        }
        let width = item.size().map_or(0.0, |(width, _)| width);
        if !drag(&item, from, CGPoint::new(right - seat.drop_at(stay), from.y), pace) {
            return false;
        }
        sleep(SETTLES);
        if find(key).and_then(|item| middle(&item)).is_some_and(|middle| seat.after(width, stay).keeps(middle) == stay)
        {
            return true;
        }
    }
    false
}

/// How far an icon's middle is from the right edge of the display it's on.
pub(super) fn middle(item: &Element) -> Option<f64> {
    spot(item).map(|(at, right)| right - at.x)
}

/// An icon's middle on screen, and the right edge of the display it's on.
fn spot(item: &Element) -> Option<(CGPoint, f64)> {
    let ((x, y), (width, height)) = (item.place()?, item.size()?);
    let at = CGPoint::new(x + width / 2.0, y + height / 2.0);
    let display = displays().into_iter().find(|display| {
        let (from, size) = (display.origin, display.size);
        (from.x..from.x + size.width).contains(&at.x) && (from.y..from.y + size.height).contains(&at.y)
    })?;
    Some((at, display.origin.x + display.size.width))
}

/// Whether pressing there presses this icon, and nothing that has come over it. Some versions of macOS answer for an
/// app's icon themselves.
fn is_under(item: &Element, at: CGPoint) -> bool {
    let Some(there) = Element::at(at.x, at.y) else { return false };
    there.text("AXRole") == "AXMenuBarItem" && (there.pid() == item.pid() || there.text("AXSubrole") == "AXMenuExtra")
}

/// Whether there was an icon to drag.
fn drag(item: &Element, from: CGPoint, to: CGPoint, pace: u32) -> bool {
    let was = CGEvent::location(CGEvent::new(None).as_deref());
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    let send = |kind: CGEventType, at: CGPoint| {
        let event = CGEvent::new_mouse_event(source.as_deref(), kind, at, CGMouseButton::Left);
        CGEvent::set_flags(event.as_deref(), CGEventFlags::MaskCommand);
        CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
    };
    // The hand on the mouse would pull the icon elsewhere.
    CGAssociateMouseAndMouseCursorPosition(false);
    send(CGEventType::MouseMoved, from);
    sleep(HOLD);
    let there = is_under(item, from);
    if there {
        press_and_pull(&send, from, to, pace);
    }
    CGWarpMouseCursorPosition(was);
    CGAssociateMouseAndMouseCursorPosition(true);
    there
}

fn press_and_pull(send: &impl Fn(CGEventType, CGPoint), from: CGPoint, to: CGPoint, pace: u32) {
    send(CGEventType::LeftMouseDown, from);
    sleep(HOLD);
    for step in 1..=STEPS {
        let far = step as f64 / STEPS as f64;
        send(CGEventType::LeftMouseDragged, CGPoint::new(from.x + (to.x - from.x) * far, from.y));
        sleep(STEP * pace);
    }
    sleep(REST * pace);
    send(CGEventType::LeftMouseUp, to);
    sleep(STEP);
}
