//! Measures a screen's hardware notch from its safe area and the menu bar strips on either side of the camera.

use objc2::runtime::NSObjectProtocol as _;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::NSScreen;
use winit::monitor::MonitorHandle;

use super::appkit::ns_screen;

const MAX_NOTCH_SHARE_OF_WIDTH: f64 = 0.5;
const LOWEST_BAR: f64 = 20.0;

/// With "Displays have separate Spaces" off, only the main screen has one.
pub fn every_screen_has_a_menu_bar() -> bool {
    MainThreadMarker::new().is_some_and(NSScreen::screensHaveSeparateSpaces)
}

/// Nothing while the menu bar hides itself.
pub fn menu_bar_height(monitor: &MonitorHandle) -> Option<f32> {
    let screen = ns_screen(monitor)?;
    let (frame, free) = (screen.frame(), screen.visibleFrame());
    let height = frame.origin.y + frame.size.height - free.origin.y - free.size.height;
    (height >= LOWEST_BAR).then_some(height as f32)
}

pub fn hardware_notch(monitor: &MonitorHandle) -> Option<egui::Vec2> {
    let screen = ns_screen(monitor)?;
    if !screen.respondsToSelector(sel!(safeAreaInsets)) || !screen.respondsToSelector(sel!(auxiliaryTopLeftArea)) {
        return None;
    }
    let top = screen.safeAreaInsets().top;
    if top <= 0.0 {
        return None;
    }
    let left = screen.auxiliaryTopLeftArea().size.width;
    let right = screen.auxiliaryTopRightArea().size.width;
    let screen_width = screen.frame().size.width;
    if left <= 0.0 || right <= 0.0 {
        return None;
    }
    let width = screen_width - left - right;
    (width > 0.0 && width < screen_width * MAX_NOTCH_SHARE_OF_WIDTH).then(|| egui::vec2(width as f32, top as f32))
}
