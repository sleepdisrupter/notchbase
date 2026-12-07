//! ReadDirectoryChangesW with a completion port, as used by Find's recursive directory watcher.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use super::{Change, Watch};

type Handle = *mut c_void;
const INVALID: Handle = -1_isize as Handle;
const INFINITE: u32 = u32::MAX;
const STOP: usize = usize::MAX;
const BUFFER_BYTES: u32 = 64 * 1024;

#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: [u32; 2],
    event: Handle,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: Handle,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn CreateIoCompletionPort(file: Handle, port: Handle, key: usize, threads: u32) -> Handle;
    fn ReadDirectoryChangesW(
        file: Handle,
        buffer: *mut c_void,
        size: u32,
        subtree: i32,
        filter: u32,
        bytes: *mut u32,
        op: *mut Overlapped,
        completion: Handle,
    ) -> i32;
    fn GetQueuedCompletionStatus(
        port: Handle,
        count: *mut u32,
        key: *mut usize,
        op: *mut *mut Overlapped,
        timeout: u32,
    ) -> i32;
    fn PostQueuedCompletionStatus(port: Handle, count: u32, key: usize, op: *mut Overlapped) -> i32;
    fn CancelIoEx(file: Handle, op: *mut Overlapped) -> i32;
    fn GetOverlappedResult(file: Handle, op: *mut Overlapped, count: *mut u32, wait: i32) -> i32;
}

struct Owned(Handle);

// These handles refer to kernel objects and can be used from any process thread.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) fn start(root: &Path, change: Change) -> Option<Watch> {
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let handle = unsafe { CreateFileW(wide.as_ptr(), 1, 7, ptr::null_mut(), 3, 0x4200_0000, ptr::null_mut()) };
    if handle == INVALID {
        return None;
    }
    let file = Owned(handle);
    let port = unsafe { CreateIoCompletionPort(file.0, ptr::null_mut(), 0, 1) };
    if port.is_null() {
        return None;
    }
    let port = Arc::new(Owned(port));
    let source = Arc::clone(&port);
    let root = root.to_path_buf();
    // Arm before returning so the initial scan also covers everything written before the watch.
    let mut reader = Reader { file, op: Box::default(), buffer: vec![0; BUFFER_BYTES as usize / 4], pending: false };
    if !reader.arm() {
        return None;
    }
    let worker = std::thread::Builder::new()
        .name("notchbase-usage-files".into())
        .spawn(move || reader.read(&source, &root, &change))
        .ok()?;
    Some(Watch(Box::new(move || {
        unsafe { PostQueuedCompletionStatus(port.0, 0, STOP, ptr::null_mut()) };
        let _ = worker.join();
    })))
}

struct Reader {
    file: Owned,
    op: Box<Overlapped>,
    buffer: Vec<u32>,
    pending: bool,
}

unsafe impl Send for Reader {}

impl Reader {
    fn arm(&mut self) -> bool {
        // File or directory names, file size and last-write time.
        const FILTER: u32 = 0x01 | 0x02 | 0x08 | 0x10;
        *self.op = Overlapped::default();
        self.pending = unsafe {
            ReadDirectoryChangesW(
                self.file.0,
                self.buffer.as_mut_ptr().cast(),
                BUFFER_BYTES,
                1,
                FILTER,
                ptr::null_mut(),
                &mut *self.op,
                ptr::null_mut(),
            )
        } != 0;
        self.pending
    }

    fn read(&mut self, port: &Owned, root: &Path, change: &Change) {
        loop {
            let (mut size, mut key, mut op) = (0, 0, ptr::null_mut());
            let ok = unsafe { GetQueuedCompletionStatus(port.0, &mut size, &mut key, &mut op, INFINITE) };
            if key == STOP || op.is_null() {
                break;
            }
            self.pending = false;
            let bytes = unsafe {
                std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), size.min(BUFFER_BYTES) as usize)
            };
            if ok == 0 || !paths(bytes, |path| change(Some(root.join(path)))) {
                change(None);
            }
            if !self.arm() {
                change(None);
                break;
            }
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.pending {
            unsafe {
                CancelIoEx(self.file.0, &mut *self.op);
                GetOverlappedResult(self.file.0, &mut *self.op, &mut 0, 1);
            }
        }
    }
}

fn paths(mut bytes: &[u8], mut change: impl FnMut(PathBuf)) -> bool {
    fn word(bytes: &[u8], from: usize) -> Option<usize> {
        Some(u32::from_le_bytes(bytes.get(from..from + 4)?.try_into().ok()?) as usize)
    }
    loop {
        let (Some(next), Some(len)) = (word(bytes, 0), word(bytes, 8)) else { return false };
        let Some(name) = bytes.get(12..).and_then(|name| name.get(..len)) else { return false };
        if len == 0 || !len.is_multiple_of(2) {
            return false;
        }
        let name: Vec<_> = name.chunks_exact(2).map(|part| u16::from_le_bytes([part[0], part[1]])).collect();
        change(OsString::from_wide(&name).into());
        if next == 0 {
            return true;
        }
        let Some(rest) = bytes.get(next..) else { return false };
        if next < 12 + len {
            return false;
        }
        bytes = rest;
    }
}
