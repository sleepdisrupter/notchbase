//! A recursive OS notification source. `None` means the OS lost paths and the caller should rescan.

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;

pub(crate) type Change = Arc<dyn Fn(Option<PathBuf>) + Send + Sync>;

pub(crate) struct Watch(Box<dyn FnOnce() + Send>);

impl Drop for Watch {
    fn drop(&mut self) {
        let stop = std::mem::replace(&mut self.0, Box::new(|| {}));
        stop();
    }
}

pub(crate) fn start(root: &Path, change: Change) -> Option<Watch> {
    #[cfg(any(target_os = "macos", windows))]
    {
        os::start(root, change)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (root, change);
        None
    }
}
