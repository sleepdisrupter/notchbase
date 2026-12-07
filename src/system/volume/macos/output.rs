//! The default output device's volume and mute on macOS, with Core Audio property notifications.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use block2::{DynBlock, RcBlock};
use objc2::rc::autoreleasepool;

use crate::audio::master::{output_state, set_output_muted, set_output_volume};
use crate::audio::{PropertyAddress, has_property, read_property};
use crate::system::volume::steps::Change;
use crate::system::volume::watch::Event;
use crate::system::volume::{Level, Reading};

const SYSTEM: u32 = 1;
const RETRY: Duration = Duration::from_secs(3);
const DEFAULT: PropertyAddress = PropertyAddress::global(u32::from_be_bytes(*b"dOut"));
const CONTROLS: [PropertyAddress; 5] =
    [output(*b"vmvc", 0), output(*b"volm", 0), output(*b"volm", 1), output(*b"volm", 2), output(*b"mute", 0)];

const fn output(selector: [u8; 4], element: u32) -> PropertyAddress {
    PropertyAddress::element(u32::from_be_bytes(selector), u32::from_be_bytes(*b"outp"), element)
}

type Listener = DynBlock<dyn Fn(u32, *const c_void)>;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectAddPropertyListenerBlock(
        object: u32,
        address: &PropertyAddress,
        queue: *mut c_void,
        block: &Listener,
    ) -> i32;
    fn AudioObjectRemovePropertyListenerBlock(
        object: u32,
        address: &PropertyAddress,
        queue: *mut c_void,
        block: &Listener,
    ) -> i32;
}

unsafe extern "C" {
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
}

struct Subscription {
    object: u32,
    address: PropertyAddress,
    queue: NonNull<c_void>,
    block: RcBlock<dyn Fn(u32, *const c_void)>,
}

impl Subscription {
    fn new(object: u32, address: PropertyAddress, sender: Sender<Event>) -> Option<Self> {
        let queue = NonNull::new(unsafe { dispatch_get_global_queue(0, 0) })?;
        let block = RcBlock::new(move |_: u32, _: *const c_void| {
            let _ = sender.send(Event::Output);
        });
        (unsafe { AudioObjectAddPropertyListenerBlock(object, &address, queue.as_ptr(), &block) } == 0).then(|| Self {
            object,
            address,
            queue,
            block,
        })
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        unsafe { AudioObjectRemovePropertyListenerBlock(self.object, &self.address, self.queue.as_ptr(), &self.block) };
    }
}

pub struct Output {
    sender: Sender<Event>,
    default: Option<Subscription>,
    current: Option<u32>,
    controls: Vec<Subscription>,
    complete: bool,
    retry_at: Instant,
}

impl Output {
    pub fn open(sender: Sender<Event>) -> Self {
        Self { sender, default: None, current: None, controls: Vec::new(), complete: false, retry_at: Instant::now() }
    }

    pub fn read(&mut self) -> Option<Reading> {
        self.follow();
        autoreleasepool(|_| {
            let state = output_state()?;
            Some(Reading { device: state.device, level: Level { volume: state.volume, muted: state.muted } })
        })
    }

    pub fn event_driven(&self) -> bool {
        self.default.is_some() && self.complete
    }

    fn follow(&mut self) {
        let now = Instant::now();
        let may_retry = now >= self.retry_at;
        // Subscribe before reading the default so a switch during setup is noticed.
        if may_retry {
            self.retry_at = now + RETRY;
            if self.default.is_none() {
                self.default = Subscription::new(SYSTEM, DEFAULT, self.sender.clone());
            }
        }
        let device = read_property::<u32>(SYSTEM, DEFAULT);
        if self.current == device && (self.complete || !may_retry) {
            return;
        }
        self.current = device;
        self.controls.clear();
        self.complete = device.is_some();
        let Some(device) = device.filter(|device| *device != 0) else { return };
        for address in CONTROLS {
            if has_property(device, address) {
                if let Some(subscription) = Subscription::new(device, address, self.sender.clone()) {
                    self.controls.push(subscription);
                } else {
                    self.complete = false;
                }
            }
        }
    }

    pub fn apply(&mut self, change: Change) {
        if let Some(volume) = change.volume {
            set_output_volume(volume);
        }
        if let Some(muted) = change.muted {
            set_output_muted(muted);
        }
    }
}
