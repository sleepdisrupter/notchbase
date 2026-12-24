//! How wide the blank items have to be, worked out from what the menu bar of macOS 27 was seen to do:
//!
//! - An item wider than half the display is passed over.
//! - Items are placed from the right until one doesn't fit, and that one and the rest are dropped.
//! - An arrow and the live activities then go in the room left over, and an item makes way if that isn't enough. But
//!   when the first one dropped is as wide as the one before it, and little room is left, they are left out.
//!
//! So each display gets a pair of blanks that just fit beside its menus: one takes the room, its twin is dropped. The
//! pair has to be wide, so nothing else goes before it on a narrow display.
//!
//! Beside a camera notch a twin isn't enough: what's dropped there has to be nearly half the display wide.

/// One display's menu bar, in points.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    /// The display's left edge among the others.
    pub left: f64,
    pub width: f64,
    /// Where the app's own menus end, from the display's left edge.
    pub menus: f64,
    /// Icons have only the room right of a camera notch.
    pub notched: bool,
}

/// Room left beside a blank. 15 to 72 points were seen to work.
#[cfg(any(target_os = "macos", test))]
const SLACK: f64 = 30.0;
/// The most room that may be left beside a blank of nearly half the display.
#[cfg(any(target_os = "macos", test))]
const LOOSE: f64 = 350.0;
#[cfg(any(target_os = "macos", test))]
const UNDER_HALF: f64 = 10.0;
#[cfg(any(target_os = "macos", test))]
const NARROWEST: f64 = 60.0;
/// The same beside a notch, where 26 to 66 points were seen to work.
#[cfg(any(target_os = "macos", test))]
const NOTCH_SLACK: f64 = 46.0;
#[cfg(any(target_os = "macos", test))]
const NOTCH_FITS: std::ops::RangeInclusive<f64> = 30.0..=62.0;
#[cfg(any(target_os = "macos", test))]
const FITS: std::ops::RangeInclusive<f64> = 16.0..=68.0;

/// The room beside a blank that's fine to leave as it is: changing one makes the menu bar lay itself out again.
#[cfg(any(target_os = "macos", test))]
fn still_fits(blank: f64, free: f64) -> bool {
    let most = if blank >= 900.0 { LOOSE } else { *FITS.end() };
    (*FITS.start()..=most).contains(&(free - blank))
}

#[cfg(any(target_os = "macos", test))]
fn most(room: &Room) -> f64 {
    room.width / 2.0 - UNDER_HALF
}

/// The blanks from right to left, when notchbase's item and what's right of it take up this much. Ones there are `now`
/// stay where they do.
#[cfg(any(target_os = "macos", test))]
pub(super) fn widths(rooms: &[Room], taken: f64, now: &[f64]) -> Vec<f64> {
    let free = |room: &Room| room.width - room.menus - taken;
    let Some(notched) = rooms.iter().find(|room| room.notched && free(room) - NOTCH_SLACK >= NARROWEST) else {
        return pairs(rooms, taken, now);
    };
    // Pairs too wide for the notched display are passed over there. The other displays share its own blank.
    let (wide, narrow): (Vec<Room>, Vec<Room>) = rooms
        .iter()
        .filter(|room| !room.notched)
        .cloned()
        .partition(|room| most(room).min(free(room) - SLACK) > notched.width / 2.0);
    let tightest = narrow.iter().map(free).fold(f64::INFINITY, f64::min);
    let beside = |blank: f64| NOTCH_FITS.contains(&(free(notched) - blank)) && tightest - blank >= *FITS.start();
    let best = || (free(notched) - NOTCH_SLACK).min(tightest - SLACK).floor();
    let own = now.iter().copied().find(|blank| beside(*blank)).unwrap_or_else(best);
    if own < NARROWEST {
        return pairs(rooms, taken, now);
    }
    // Past the one that settles the notched display, there's a place to fill up a narrow one with shorter menus. It's
    // there even when it's not needed, as a change in their number makes all of them go for a moment.
    let left = tightest - own;
    let kept = |blank: &f64| *blank < own && FITS.contains(&(left - *blank));
    let more = if left.is_finite() && left > *FITS.end() {
        now.iter().copied().find(kept).unwrap_or((left - SLACK).floor()).min(own)
    } else {
        own
    };
    let mut all = pairs(&wide, taken, now);
    all.extend([own, most(notched).floor(), more, own, own]);
    all
}

/// A pair for each display.
#[cfg(any(target_os = "macos", test))]
fn pairs(rooms: &[Room], taken: f64, now: &[f64]) -> Vec<f64> {
    let free = |room: &Room| room.width - room.menus - taken;
    // With more room than a pair can cover, one more goes first. On a narrower display it would be in the way.
    let short = rooms.iter().map(|room| free(room) - LOOSE - most(room)).fold(f64::INFINITY, f64::min);
    let filler = if short.is_finite() && short > 0.0 { short.max(NARROWEST).floor() } else { 0.0 };

    let fits = |room: &Room| {
        let kept = |blank: &&f64| **blank <= most(room) && still_fits(**blank, free(room) - filler);
        let best = || most(room).min(free(room) - filler - SLACK).floor();
        now.iter().find(kept).copied().unwrap_or_else(best)
    };
    let mut pairs: Vec<f64> = rooms.iter().map(fits).filter(|width| *width >= NARROWEST).collect();
    // One that's too wide for another display, but not so wide that it's passed over there, would be in the way.
    for room in rooms {
        let own = fits(room);
        for width in &mut pairs {
            if own >= NARROWEST && *width > own && *width <= room.width / 2.0 {
                *width = own;
            }
        }
    }
    pairs.sort_by(|a, b| b.total_cmp(a));
    pairs.dedup();
    let first = (filler > 0.0).then_some(filler);
    first.into_iter().chain(pairs.into_iter().flat_map(|width| [width, width])).collect()
}

/// A part of a display's menu bar, from its left edge.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stretch {
    pub start: f64,
    pub width: f64,
}

/// How far a cover reaches under notchbase's own item, which is empty beside a notch.
#[cfg(any(target_os = "macos", test))]
const OVERLAP: f64 = 6.0;

/// What's between a camera notch, which ends at `notch`, and notchbase's item. Nothing when the app's menus don't fit
/// in the room `left` of the notch, as the rest of them go there.
#[cfg(any(target_os = "macos", test))]
pub(super) fn left_over(room: &Room, notch: f64, left: f64, taken: f64) -> Option<Stretch> {
    let width = room.width - taken + OVERLAP - notch;
    (room.notched && room.menus <= left && width > OVERLAP).then_some(Stretch { start: notch, width })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAKEN: f64 = 232.0;

    fn room(width: f64, menus: f64) -> Room {
        Room { left: 0.0, width, menus, notched: false }
    }

    #[test]
    fn each_display_gets_a_pair_that_just_fits() {
        assert_eq!(widths(&[room(1080.0, 436.0)], TAKEN, &[]), [382.0, 382.0]);
        let both = widths(&[room(1920.0, 612.0), room(1080.0, 436.0)], TAKEN, &[]);
        assert_eq!(both, [950.0, 950.0, 382.0, 382.0], "wider than half the narrow display, so passed over there");
    }

    /// The MacBook this was measured on, with the room its notch leaves.
    fn notched() -> Room {
        Room { left: 0.0, width: 1470.0, menus: 1470.0 - 645.5, notched: true }
    }

    #[test]
    fn short_menus_leave_room_for_one_more() {
        let all = widths(&[room(1920.0, 200.0)], TAKEN, &[]);
        assert_eq!(all.len(), 3);
        let left = 1920.0 - 200.0 - TAKEN - all[0] - all[1];
        assert!((SLACK..=LOOSE).contains(&left), "{left}");
        assert_eq!(all[1], all[2]);
    }

    #[test]
    fn a_narrow_display_never_gets_one_before_its_pair() {
        let all = widths(&[room(1920.0, 200.0), room(1080.0, 436.0)], TAKEN, &[]);
        assert_eq!(all, [950.0, 950.0, 382.0, 382.0]);
    }

    #[test]
    fn a_notched_display_drops_one_of_nearly_half_its_width() {
        let alone = widths(&[notched()], TAKEN, &[]);
        assert_eq!(alone, [367.0, 725.0, 367.0, 367.0, 367.0]);
        let all = widths(&[notched(), room(1920.0, 429.0), room(1080.0, 436.0)], TAKEN, &[]);
        assert_eq!(all, [950.0, 950.0, 367.0, 725.0, 367.0, 367.0, 367.0], "all three at once");
    }

    #[test]
    fn a_narrow_display_beside_a_notched_one_is_filled_up() {
        for menus in [330.0, 380.0, 400.0, 430.0, 450.0] {
            let all = widths(&[notched(), room(1080.0, menus)], TAKEN, &[]);
            let free = 1080.0 - menus - TAKEN;
            let placed = if all[2] == all[0] { all[0] } else { all[0] + all[2] };
            assert!(FITS.contains(&(free - placed)), "{all:?} with menus of {menus}");
            assert!(NOTCH_FITS.contains(&(645.5 - TAKEN - all[0])), "{all:?}");
            assert_eq!(all.len(), 5, "their number stays the same");
            assert_eq!(widths(&[notched(), room(1080.0, menus)], TAKEN, &all), all, "and nothing moves again");
        }
    }

    #[test]
    fn a_cover_goes_from_the_notch_to_the_item() {
        let finder = Room { menus: 392.0, ..notched() };
        let cover = left_over(&finder, 824.5, 645.5, TAKEN).expect("something to cover");
        assert_eq!(cover.start, 824.5);
        assert_eq!(cover.start + cover.width, 1470.0 - TAKEN + OVERLAP);
    }

    #[test]
    fn a_cover_never_hides_menus() {
        let long = Room { menus: 700.0, ..notched() };
        assert_eq!(left_over(&long, 824.5, 645.5, TAKEN), None, "the rest of them are right of the notch");
        assert_eq!(left_over(&room(1470.0, 392.0), 0.0, 0.0, TAKEN), None, "and none without a notch");
    }

    #[test]
    fn icons_that_stay_leave_less_room_and_the_blanks_still_fit() {
        for taken in [260.0, 300.0, 350.0, 400.0, 450.0] {
            let rooms = [room(1920.0, 612.0), room(1080.0, 436.0)];
            let all = widths(&rooms, taken, &[]);
            for room in &rooms {
                let first = all.iter().copied().find(|width| *width <= room.width / 2.0).expect("a blank");
                assert!(still_fits(first, room.width - room.menus - taken), "{all:?} on {room:?} with {taken}");
            }
            let all = widths(&[notched()], taken, &[]);
            assert!(NOTCH_FITS.contains(&(645.5 - taken - all[0])), "{all:?} with {taken}");
            assert_eq!(all[1], 725.0, "the one that's dropped");
        }
        assert!(widths(&[room(1080.0, 436.0)], 620.0, &[]).is_empty(), "no room left, so nothing is hidden");
    }

    #[test]
    fn no_blank_gets_in_the_way_on_another_display() {
        let rooms = [room(1920.0, 500.0), room(1920.0, 900.0), room(2560.0, 700.0)];
        let all = widths(&rooms, TAKEN, &[]);
        for room in &rooms {
            let considered: Vec<f64> = all.iter().copied().filter(|width| *width <= room.width / 2.0).collect();
            let free = room.width - room.menus - TAKEN;
            assert!(considered[0] <= free - SLACK, "{all:?} on {room:?}");
        }
    }

    #[test]
    fn a_blank_that_still_fits_stays() {
        let before = widths(&[room(1080.0, 436.0)], TAKEN, &[]);
        assert_eq!(widths(&[room(1080.0, 450.0)], TAKEN, &before), before, "menus a little wider");
        assert_eq!(widths(&[room(1080.0, 415.0)], TAKEN, &before), before, "or narrower");
        assert_ne!(widths(&[room(1080.0, 520.0)], TAKEN, &before), before);
        assert_ne!(widths(&[room(1080.0, 350.0)], TAKEN, &before), before);
    }

    #[test]
    fn a_full_menu_bar_or_none_gets_no_blanks() {
        assert!(widths(&[], TAKEN, &[]).is_empty());
        assert!(widths(&[room(1080.0, 820.0)], TAKEN, &[]).is_empty());
    }
}
