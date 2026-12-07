//! Watch the Downloads directory's entries via a GCD vnode source.

use std::ffi::c_void;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::{DynBlock, RcBlock};

use crate::poll::Wake;

const WRITE: usize = 0x02;
const INVALIDATED: usize = 0x01 | 0x20 | 0x40; // Delete, rename, revoke.

type DispatchObject = *mut c_void;
type Handler = DynBlock<dyn Fn()>;

unsafe extern "C" {
    static _dispatch_source_type_vnode: u8;
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> DispatchObject;
    fn dispatch_source_create(kind: *const u8, handle: usize, mask: usize, queue: DispatchObject) -> DispatchObject;
    fn dispatch_source_get_data(source: DispatchObject) -> usize;
    fn dispatch_source_set_event_handler(source: DispatchObject, handler: &Handler);
    fn dispatch_source_set_cancel_handler(source: DispatchObject, handler: &Handler);
    fn dispatch_source_set_registration_handler(source: DispatchObject, handler: &Handler);
    fn dispatch_activate(source: DispatchObject);
    fn dispatch_source_cancel(source: DispatchObject);
    fn dispatch_release(object: DispatchObject);
}

pub(super) struct Directory {
    source: DispatchObject,
    valid: Arc<AtomicBool>,
}

impl Directory {
    pub(super) fn start(folder: &Path, wake: Wake) -> Option<Self> {
        let file = File::open(folder).ok()?;
        let source = unsafe {
            dispatch_source_create(
                &_dispatch_source_type_vnode,
                file.as_raw_fd() as usize,
                WRITE | INVALIDATED,
                dispatch_get_global_queue(0, 0),
            )
        };
        if source.is_null() {
            return None;
        }
        let valid = Arc::new(AtomicBool::new(true));
        let showing = Arc::clone(&valid);
        let changed = Arc::clone(&wake);
        let event = RcBlock::new(move || {
            if unsafe { dispatch_source_get_data(source) } & INVALIDATED != 0 {
                showing.store(false, Ordering::Release);
            }
            changed();
        });
        let registered = RcBlock::new(move || wake());
        // The dispatch source keeps this block and its descriptor until callbacks have finished.
        let cancelled = RcBlock::new(move || {
            let _ = file.as_raw_fd();
        });
        unsafe {
            dispatch_source_set_event_handler(source, &event);
            dispatch_source_set_registration_handler(source, &registered);
            dispatch_source_set_cancel_handler(source, &cancelled);
            dispatch_activate(source);
        }
        Some(Self { source, valid })
    }

    pub(super) fn ready(&self) -> bool {
        self.valid.load(Ordering::Acquire)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        unsafe {
            dispatch_source_cancel(self.source);
            dispatch_release(self.source);
        }
    }
}
