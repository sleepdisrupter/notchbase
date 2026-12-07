//! FSEvents file notifications, using the same dispatch-queue lifecycle as Find.

use std::ffi::{CStr, c_char, c_void};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::ptr;

use super::{Change, Watch};

type Ref = *const c_void;
type Queue = *mut c_void;
type Callback = extern "C" fn(Ref, *mut c_void, usize, *mut c_void, *const u32, *const u64);

const UTF8: u32 = 0x0800_0100;
const FILE_EVENTS: u32 = 0x10;
const NO_DEFER: u32 = 0x02;
const WATCH_ROOT: u32 = 0x04;
const RESCAN: u32 = 0x01 | 0x02 | 0x04 | 0x08 | 0x20;

#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: Ref,
    release: Ref,
    describe: Ref,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(alloc: Ref, bytes: *const u8, len: isize, encoding: u32, external: u8) -> Ref;
    fn CFArrayCreate(alloc: Ref, values: *const Ref, len: isize, callbacks: Ref) -> Ref;
    fn CFRelease(value: Ref);
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventStreamCreate(
        alloc: Ref,
        callback: Callback,
        context: &Context,
        paths: Ref,
        since: u64,
        latency: f64,
        flags: u32,
    ) -> Ref;
    fn FSEventStreamSetDispatchQueue(stream: Ref, queue: Queue);
    fn FSEventStreamStart(stream: Ref) -> u8;
    fn FSEventStreamStop(stream: Ref);
    fn FSEventStreamInvalidate(stream: Ref);
    fn FSEventStreamRelease(stream: Ref);
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: Ref) -> Queue;
    fn dispatch_release(queue: Queue);
    fn dispatch_sync_f(queue: Queue, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

struct Stream {
    stream: Ref,
    queue: Queue,
    // The callback context stays pinned until the dispatch queue is drained.
    _change: Box<Change>,
    started: bool,
}

// FSEvents runs on its dispatch queue. Lifecycle operations run on the usage worker.
unsafe impl Send for Stream {}

pub(super) fn start(root: &Path, change: Change) -> Option<Watch> {
    let root = root.as_os_str().as_bytes();
    let change = Box::new(change);
    let context = Context {
        version: 0,
        info: ptr::from_ref(&*change).cast_mut().cast(),
        retain: ptr::null(),
        release: ptr::null(),
        describe: ptr::null(),
    };
    let stream = unsafe {
        let path = CFStringCreateWithBytes(ptr::null(), root.as_ptr(), root.len() as isize, UTF8, 0);
        if path.is_null() {
            return None;
        }
        let paths = CFArrayCreate(ptr::null(), &path, 1, ptr::null());
        let stream = if paths.is_null() {
            ptr::null()
        } else {
            let stream = FSEventStreamCreate(
                ptr::null(),
                fired,
                &context,
                paths,
                u64::MAX,
                0.1,
                FILE_EVENTS | NO_DEFER | WATCH_ROOT,
            );
            CFRelease(paths);
            stream
        };
        CFRelease(path);
        stream
    };
    if stream.is_null() {
        return None;
    }
    let queue = unsafe { dispatch_queue_create(c"notchbase-usage-files".as_ptr(), ptr::null()) };
    let mut owned = Stream { stream, queue, _change: change, started: false };
    if queue.is_null() {
        return None;
    }
    unsafe { FSEventStreamSetDispatchQueue(stream, queue) };
    owned.started = unsafe { FSEventStreamStart(stream) } != 0;
    owned.started.then(|| Watch(Box::new(move || drop(owned))))
}

impl Drop for Stream {
    fn drop(&mut self) {
        extern "C" fn drained(_: *mut c_void) {}
        unsafe {
            if self.started {
                FSEventStreamStop(self.stream);
            }
            FSEventStreamInvalidate(self.stream);
            if !self.queue.is_null() {
                dispatch_sync_f(self.queue, ptr::null_mut(), drained);
                dispatch_release(self.queue);
            }
            FSEventStreamRelease(self.stream);
        }
    }
}

extern "C" fn fired(_: Ref, info: *mut c_void, count: usize, paths: *mut c_void, flags: *const u32, _: *const u64) {
    if count == 0 || info.is_null() || paths.is_null() || flags.is_null() {
        return;
    }
    let change = unsafe { &*info.cast::<Change>() };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let paths = unsafe { std::slice::from_raw_parts(paths.cast::<*const c_char>(), count) };
        let flags = unsafe { std::slice::from_raw_parts(flags, count) };
        for (&path, &bits) in paths.iter().zip(flags) {
            if bits & RESCAN != 0 {
                change(None);
            } else if !path.is_null() {
                let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
                change(Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes))));
            }
        }
    }));
}
