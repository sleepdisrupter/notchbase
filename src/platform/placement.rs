//! Which screens get a notch and in which style. A screen with a hardware notch gets the Notch style and any other
//! the Island. NOTCHBASE_NOTCH=200x32 pretends the main screen has one.

use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;

use super::imp::{self, hardware_notch};

const SIMULATED_NOTCH: &str = "NOTCHBASE_NOTCH";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Notch,
    Island,
}

#[derive(PartialEq)]
pub struct Placement {
    pub monitor: MonitorHandle,
    pub style: Style,
    pub notch_size: Option<egui::Vec2>,
    /// In menu bar mode, where notchbase's own menu bar item is on this screen.
    pub bar: Option<BarSeat>,
}

/// The id macOS knows the display by. Elsewhere nothing goes by it.
#[cfg(target_os = "macos")]
pub fn display_id(monitor: &MonitorHandle) -> u32 {
    use winit::platform::macos::MonitorHandleExtMacOS as _;
    monitor.native_id()
}

#[cfg(not(target_os = "macos"))]
pub fn display_id(_monitor: &MonitorHandle) -> u32 {
    0
}

/// Room kept between the menu bar item's right end and the window's, for the open panel's shadow.
pub const BAR_ROOM: f32 = 36.0;

/// A seat in the menu bar: how tall the bar is, and how far the item's right end is from the screen's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarSeat {
    pub height: f32,
    pub from_right: f32,
}

/// Every notch's placement. With a `seat`, in menu bar mode, it's a menu bar item on every screen that has a menu bar,
/// since the icons it holds are gone from all of them, but stays the notch around a camera.
pub fn placements(event_loop: &ActiveEventLoop, everywhere: bool, seat: Option<BarSeat>) -> Vec<Placement> {
    let Some(seat) = seat else { return found(event_loop, everywhere) };
    let (primary, every_bar) = (event_loop.primary_monitor(), imp::every_screen_has_a_menu_bar());
    let mut all = found(event_loop, true);
    all.retain_mut(|placement| {
        let has_bar = every_bar || primary.as_ref() == Some(&placement.monitor);
        match spot(placement.style, has_bar, everywhere) {
            Spot::Top => true,
            Spot::Bar => {
                let height = imp::menu_bar_height(&placement.monitor).unwrap_or(seat.height);
                placement.bar = Some(BarSeat { height, ..seat });
                true
            }
            Spot::Nowhere => false,
        }
    });
    all
}

/// Where notchbase goes on a screen in menu bar mode.
#[derive(Debug, PartialEq)]
enum Spot {
    Top,
    Bar,
    Nowhere,
}

fn spot(style: Style, has_bar: bool, everywhere: bool) -> Spot {
    match style {
        Style::Notch => Spot::Top,
        Style::Island if has_bar => Spot::Bar,
        Style::Island if everywhere => Spot::Top,
        Style::Island => Spot::Nowhere,
    }
}

fn found(event_loop: &ActiveEventLoop, everywhere: bool) -> Vec<Placement> {
    let main = placement(event_loop);
    if !everywhere {
        return main.into_iter().collect();
    }
    let mut all: Vec<Placement> = event_loop.available_monitors().map(place_on).collect();
    if let Some(main) = main
        && let Some(i) = all.iter().position(|placement| placement.monitor == main.monitor)
    {
        all[i] = main;
        all.swap(0, i);
    }
    all
}

fn place_on(monitor: MonitorHandle) -> Placement {
    match hardware_notch(&monitor) {
        Some(size) => Placement { monitor, style: Style::Notch, notch_size: Some(size), bar: None },
        None => Placement { monitor, style: Style::Island, notch_size: None, bar: None },
    }
}

fn simulated() -> Option<egui::Vec2> {
    let text = std::env::var(SIMULATED_NOTCH).ok()?;
    let (width, height) = text.trim().split_once(['x', 'X'])?;
    let size = egui::vec2(width.trim().parse().ok()?, height.trim().parse().ok()?);
    (size.x > 0.0 && size.y > 0.0).then_some(size)
}

fn placement(event_loop: &ActiveEventLoop) -> Option<Placement> {
    if let Some(size) = simulated() {
        let monitor = event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next())?;
        return Some(Placement { monitor, style: Style::Notch, notch_size: Some(size), bar: None });
    }
    for monitor in event_loop.available_monitors() {
        if let Some(size) = hardware_notch(&monitor) {
            return Some(Placement { monitor, style: Style::Notch, notch_size: Some(size), bar: None });
        }
    }
    let monitor = event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next())?;
    Some(Placement { monitor, style: Style::Island, notch_size: None, bar: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_keeps_its_notch_in_menu_bar_mode() {
        for (has_bar, everywhere) in [(true, true), (true, false), (false, true), (false, false)] {
            assert_eq!(spot(Style::Notch, has_bar, everywhere), Spot::Top);
        }
    }

    #[test]
    fn other_screens_get_the_item_wherever_there_is_a_menu_bar() {
        assert_eq!(spot(Style::Island, true, false), Spot::Bar);
        assert_eq!(spot(Style::Island, true, true), Spot::Bar);
        assert_eq!(spot(Style::Island, false, true), Spot::Top, "no menu bar to sit in, so the island stays");
        assert_eq!(spot(Style::Island, false, false), Spot::Nowhere);
    }
}
