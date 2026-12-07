//! Reading and setting the built-in display's brightness, for the brightness keys, and hearing about changes made
//! elsewhere. A Mac catches its brightness keys and sets the level itself. Windows has no brightness key to catch (the
//! keys never reach a keyboard hook), so it only listens for changes, in `changes.rs`, and leaves the setting to
//! Windows.

mod changes;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use self::macos as imp;

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
use self::other as imp;

pub use changes::Changes;
pub use imp::Display;

pub const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "windows"));
