//! Which side of notchbase's own item an icon is on, and where to drop it to change that. Everything left of the item
//! is hidden, so an icon stays in the menu bar by being right of it.
//!
//! Distances are in points from a display's right edge, since every display's menu bar is laid out from there.

/// The place of notchbase's own item, the same on every display.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seat {
    /// How far its right edge is from the display's.
    pub right: f64,
    pub width: f64,
}

/// How wide the item gets while icons are moved. macOS then remembers how far from the right each icon was, so this
/// leaves a gap between the ones that stay and the rest, for the blanks to go in.
#[cfg(any(target_os = "macos", test))]
pub(super) const WIDE: f64 = 120.0;
/// How much less than the distance to the display's edge macOS 27 remembers: 46 to 58 points were measured.
#[cfg(any(target_os = "macos", test))]
pub(super) const REMEMBERED_LESS: f64 = 52.0;
#[cfg(any(target_os = "macos", test))]
const GAP: f64 = 3.0;
/// Past the item's edge, so the icon drops beside it.
#[cfg(any(target_os = "macos", test))]
const PAST: f64 = 3.0;

#[cfg(any(target_os = "macos", test))]
impl Seat {
    fn middle(self) -> f64 {
        self.right + self.width / 2.0
    }

    /// Whether an icon stays in the menu bar, by how far its middle is from the display's right edge.
    pub(super) fn keeps(self, middle: f64) -> bool {
        middle < self.middle()
    }

    /// Where it is once an icon this wide has come to its right to stay, or left it.
    pub(super) fn after(self, icon: f64, stay: bool) -> Self {
        Self { right: self.right + if stay { icon } else { -icon }, ..self }
    }

    /// Where to drop an icon for it to stay in the menu bar, or to be hidden.
    pub(super) fn drop_at(self, stay: bool) -> f64 {
        if stay { self.right - PAST } else { self.right + self.width + PAST }
    }

    /// The place to ask macOS for that's between the item and whatever is left of it, when what macOS remembers is
    /// this much `less` than the distance to the edge.
    pub(super) fn beside(self, less: f64) -> f64 {
        (self.middle() - less).max(1.0).round()
    }

    /// The place to ask for the item itself, between the icons that stay and the blanks, while it's wide.
    pub(super) fn its_own(self) -> f64 {
        self.beside(REMEMBERED_LESS) - GAP
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_right_of_the_item_stays() {
        let seat = Seat { right: 196.0, width: 40.0 };
        assert!(seat.keeps(180.0) && !seat.keeps(260.0));
        assert!(seat.drop_at(true) < seat.right && seat.drop_at(false) > seat.right + seat.width);
    }

    #[test]
    fn a_wide_icon_is_on_the_right_side_once_moved() {
        // An icon of 180 points, such as one with a graph and some text in it.
        let seat = Seat { right: 196.0, width: WIDE };
        let kept = seat.after(180.0, true);
        assert!(kept.keeps(196.0 + 90.0) && !seat.keeps(196.0 + 90.0), "it took the item's place");
        let hidden = kept.after(180.0, false);
        assert_eq!(hidden, seat);
        assert!(!hidden.keeps(hidden.right + hidden.width + 90.0));
    }

    #[test]
    fn blanks_go_between_the_item_and_the_hidden_icons() {
        // As measured: places from 140 to 170 were the first left of the icon that stays, 170 to 200 of the item, and
        // 300 to 350 of the next icon.
        let place = Seat { right: 234.0, width: WIDE }.beside(REMEMBERED_LESS);
        assert!((200.0..300.0 - 20.0).contains(&place), "{place}");
    }

    #[test]
    fn places_hold_whatever_macos_measures_from() {
        // Older versions remember the whole distance to the edge, macOS 27 some 52 points less.
        for less in [0.0, 46.0, 58.0] {
            let seat = Seat { right: 270.0, width: WIDE };
            let (stays, hidden) = (seat.right - less, seat.right + seat.width - less);
            let (own, blank) = (seat.its_own(), seat.beside(REMEMBERED_LESS));
            assert!(stays < own && own < blank && blank + 10.0 < hidden, "{stays} {own} {blank} {hidden}");
        }
    }
}
