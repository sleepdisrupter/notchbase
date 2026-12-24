//! The menu bar on a Mac. `items` puts notchbase's own item in it, with blank ones beside it that push the rest out
//! of the bar; `rooms` finds how wide those have to be; `cover` hides what's left over beside a camera notch; `read`
//! finds the others through Accessibility; `moves` drags an icon to the other
//! side of notchbase's own; `own` has the menus of macOS's own; `ax` is the little of that API it takes.

mod ax;
mod cover;
mod items;
mod moves;
mod own;
mod read;
mod rooms;

pub use items::BarItems;
pub(super) use read::work;

pub const SUPPORTED: bool = true;
