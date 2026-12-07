//! Screen recording on macOS with ScreenCaptureKit, which captures, encodes and writes the movie itself.

mod delegate;
mod session;
mod shared;
pub(in crate::record) mod stream;

pub(super) use session::Session;
pub(super) use stream::available;

pub(super) const EXTENSION: &str = "mov";
