//! Watch the names of Downloads entries via a native directory change handle.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Threading::{
    CloseThreadpoolWait, CreateThreadpoolWait, PTP_CALLBACK_INSTANCE, PTP_WAIT, SetThreadpoolWait,
    WaitForThreadpoolWaitCallbacks,
};
use windows::core::PCWSTR;

use crate::poll::Wake;

struct Callback {
    pending: AtomicBool,
    wake: Wake,
}

pub(super) struct Directory {
    entries: ChangeWatch,
    parent: Option<ChangeWatch>,
}

impl Directory {
    pub(super) fn start(folder: &Path, wake: Wake) -> Option<Self> {
        // The directory handle reports changes to its children. Watch directory-name changes
        // in the parent too so a moved or replaced Downloads directory gets a new handle.
        let parent = match folder.parent().filter(|path| !path.as_os_str().is_empty()) {
            Some(path) => Some(ChangeWatch::start(path, FILE_NOTIFY_CHANGE_DIR_NAME, wake.clone())?),
            None => None,
        };
        let entries = ChangeWatch::start(folder, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME, wake)?;
        Some(Self { entries, parent })
    }

    pub(super) fn ready(&self) -> bool {
        self.parent.as_ref().is_none_or(|parent| parent.rearm() == Some(false)) && self.entries.rearm().is_some()
    }
}

struct ChangeWatch {
    handle: HANDLE,
    wait: PTP_WAIT,
    callback: *mut Callback,
}

impl ChangeWatch {
    fn start(folder: &Path, filter: FILE_NOTIFY_CHANGE, wake: Wake) -> Option<Self> {
        let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let handle = unsafe { FindFirstChangeNotificationW(PCWSTR(path.as_ptr()), false, filter) }.ok()?;
        let callback = Box::into_raw(Box::new(Callback { pending: AtomicBool::new(false), wake }));
        let wait = match unsafe { CreateThreadpoolWait(Some(changed), Some(callback.cast()), None) } {
            Ok(wait) => wait,
            Err(_) => {
                unsafe {
                    drop(Box::from_raw(callback));
                    let _ = FindCloseChangeNotification(handle);
                }
                return None;
            }
        };
        unsafe { SetThreadpoolWait(wait, Some(handle), None) };
        Some(Self { handle, wait, callback })
    }

    /// Whether a notification arrived, or None if the handle needs replacement.
    fn rearm(&self) -> Option<bool> {
        let callback = unsafe { &*self.callback };
        if !callback.pending.swap(false, Ordering::AcqRel) {
            return Some(false);
        }
        unsafe { FindNextChangeNotification(self.handle) }.ok()?;
        unsafe { SetThreadpoolWait(self.wait, Some(self.handle), None) };
        Some(true)
    }
}

unsafe extern "system" fn changed(_: PTP_CALLBACK_INSTANCE, context: *mut c_void, _: PTP_WAIT, _: u32) {
    // ChangeWatch stops the wait and drains callbacks before freeing the context.
    let callback = unsafe { &*context.cast::<Callback>() };
    callback.pending.store(true, Ordering::Release);
    (callback.wake)();
}

impl Drop for ChangeWatch {
    fn drop(&mut self) {
        unsafe {
            SetThreadpoolWait(self.wait, None, None);
            WaitForThreadpoolWaitCallbacks(self.wait, true);
            CloseThreadpoolWait(self.wait);
            let _ = FindCloseChangeNotification(self.handle);
            drop(Box::from_raw(self.callback));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use super::*;

    #[test]
    fn replacing_the_watched_directory_invalidates_the_old_handle() {
        let parent = std::env::temp_dir().join(format!("notchbase-watch-replace-{}", std::process::id()));
        let folder = parent.join("Downloads");
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&folder).unwrap();
        let (event, received) = mpsc::channel();
        let directory = Directory::start(
            &folder,
            Arc::new(move || {
                let _ = event.send(());
            }),
        )
        .unwrap();
        std::fs::rename(&folder, parent.join("old")).unwrap();
        received.recv_timeout(Duration::from_secs(5)).expect("a directory was renamed");
        assert!(!directory.ready());
        drop(directory);
        std::fs::remove_dir_all(parent).unwrap();
    }
}
