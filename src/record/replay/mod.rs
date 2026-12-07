//! The host-owned Instant Replay session. Privacy transitions invalidate a generation before its worker exits.

mod export;
mod h264;
mod mp4;
mod policy;
mod ring;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as native;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as native;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod other;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use other as native;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use self::h264::{Format, Unit};
use self::policy::{Policy, Target};
use self::ring::{Push, Ring};
use super::Display;
use crate::platform::{self, LocalTime};
use crate::poll::{Wake, lock};

pub use export::Saved;

const REOPEN: &str = "Allow Screen Recording for notchbase in System Settings, then reopen it";
const BUSY: &str = "Replay is still starting";
const FILLING: &str = "Replay needs two seconds of screen history";
const OFF: &str = "Instant Replay is off";
const DEBOUNCE: Duration = Duration::from_millis(500);

struct Gate {
    wake: Wake,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    policy: Policy,
    generation: u64,
    error: Option<String>,
    retry_after_pause: bool,
    save: Option<Result<Saved, String>>,
    exporting: bool,
    worker: Option<Thread>,
}

impl Gate {
    fn unavailable(&self, reason: &str) {
        let mut state = lock(&self.state);
        state.generation += 1;
        state.error = Some(reason.into());
        state.retry_after_pause = false;
        if let Some(worker) = &state.worker {
            worker.unpark();
        }
        drop(state);
        (self.wake)();
    }

    fn update(&self, change: impl FnOnce(&mut Policy)) {
        let mut state = lock(&self.state);
        let prior = state.policy.target();
        change(&mut state.policy);
        let next = state.policy.target();
        if prior == next {
            return;
        }
        if next == Target::Capture && state.retry_after_pause {
            state.error = None;
            state.retry_after_pause = false;
        }
        state.generation += 1;
        if let Some(worker) = &state.worker {
            worker.unpark();
        }
        drop(state);
        (self.wake)();
    }
}

struct Shared {
    gate: Arc<Gate>,
    generation: u64,
    origin: Instant,
    ring: Mutex<Ring>,
    request: Mutex<Option<Request>>,
    ready: AtomicBool,
    cancel_export: AtomicBool,
}

struct Request {
    cutoff: Instant,
    time: LocalTime,
}

impl Shared {
    fn at(&self, instant: Instant) -> u64 {
        instant.saturating_duration_since(self.origin).as_millis() as u64
    }

    fn live(&self) -> bool {
        lock(&self.gate.state).generation == self.generation
    }

    fn publish<T>(&self, action: impl FnOnce() -> T) -> Result<T, String> {
        let state = lock(&self.gate.state);
        if state.generation != self.generation || self.cancel_export.load(Ordering::Acquire) || !native::safe() {
            return Err("Replay save cancelled".into());
        }
        Ok(action())
    }

    fn push(&self, at: u64, unit: Unit, format: Option<Format>) -> Result<(), String> {
        let ready = {
            let state = lock(&self.gate.state);
            if state.generation != self.generation {
                return Ok(());
            }
            let mut ring = lock(&self.ring);
            if ring.push(at, unit, format).map_err(str::to_owned)? == Push::CancelExport {
                self.cancel_export.store(true, Ordering::Release);
            }
            ring.ready(at)
        };
        if ready && !self.ready.swap(true, Ordering::Relaxed) {
            (self.gate.wake)();
        }
        Ok(())
    }

    #[cfg(windows)]
    fn pending_cutoff(&self) -> Option<u64> {
        lock(&self.request).as_ref().map(|request| self.at(request.cutoff))
    }

    fn service_save(self: &Arc<Self>) {
        let Some(Request { cutoff, time }) = lock(&self.request).take() else { return };
        let state = lock(&self.gate.state);
        if state.generation != self.generation {
            drop(state);
            self.complete(Err("Replay save cancelled".into()));
            return;
        }
        let clip = lock(&self.ring).clip(self.at(cutoff));
        let Some(clip) = clip else {
            drop(state);
            self.complete(Err(FILLING.into()));
            return;
        };
        let shared = self.clone();
        let spawned = thread::Builder::new().name("notchbase-replay-export".into()).spawn(move || {
            let saved = export::save(&shared, clip, time);
            shared.complete(saved);
        });
        drop(state);
        if let Err(error) = spawned {
            self.complete(Err(format!("Couldn't start replay export: {error}")));
        }
    }

    fn complete(&self, saved: Result<Saved, String>) {
        let mut state = lock(&self.gate.state);
        state.exporting = false;
        if state.generation == self.generation || saved.is_ok() {
            state.save = Some(saved);
        }
        drop(state);
        (self.gate.wake)();
    }

    fn fail(&self, error: String) {
        self.invalidate(error, false);
    }

    #[cfg(any(target_os = "macos", windows))]
    fn interrupted(&self, error: String) {
        self.invalidate(error, true);
    }

    fn invalidate(&self, error: String, retry_after_pause: bool) {
        let mut state = lock(&self.gate.state);
        if state.generation != self.generation {
            return;
        }
        state.generation += 1;
        state.error = Some(error);
        state.retry_after_pause = retry_after_pause;
        if let Some(worker) = &state.worker {
            worker.unpark();
        }
        drop(state);
        (self.gate.wake)();
    }
}

struct Capture {
    shared: Arc<Shared>,
    thread: JoinHandle<()>,
    done: Arc<AtomicBool>,
}

pub struct Replay {
    gate: Arc<Gate>,
    observer: Option<native::Observer>,
    capture: Option<Capture>,
    display: Option<Display>,
    window: u64,
    last_press: Option<Instant>,
}

impl Replay {
    pub fn new(wake: Wake) -> Self {
        Self {
            gate: Arc::new(Gate { wake, state: Mutex::default() }),
            observer: None,
            capture: None,
            display: None,
            window: 60_000,
            last_press: None,
        }
    }

    pub fn armed(&self) -> bool {
        lock(&self.gate.state).policy.armed
    }

    pub fn status(&self) -> String {
        let state = lock(&self.gate.state);
        match state.policy.target() {
            Target::Off => OFF.into(),
            Target::Pause(reason) => reason.message().into(),
            Target::Capture => {
                if let Some(error) = &state.error {
                    return error.clone();
                }
                let capture = self.capture.as_ref().filter(|capture| capture.shared.generation == state.generation);
                if let Some(capture) = capture {
                    let shared = &capture.shared;
                    if lock(&shared.ring).ready(shared.at(Instant::now())) {
                        return "Replay armed".into();
                    }
                    return "Replay filling".into();
                }
                BUSY.into()
            }
        }
    }

    pub fn arm(&mut self, display: Display) -> Result<(), String> {
        if self.armed() {
            return Ok(());
        }
        if !platform::screen_capture_access(true) {
            return Err(REOPEN.into());
        }
        self.observer = Some(native::Observer::start(self.gate.clone())?);
        self.display = Some(display);
        lock(&self.gate.state).error = None;
        self.gate.update(|policy| policy.armed = true);
        self.maintain();
        Ok(())
    }

    pub fn disarm(&mut self) {
        self.gate.update(|policy| policy.armed = false);
        self.display = None;
        self.observer = None;
        if let Some(capture) = &self.capture {
            *lock(&capture.shared.ring) = Ring::new(self.window);
        }
        lock(&self.gate.state).error = None;
    }

    pub fn set_length(&mut self, window: u64) {
        let window = match window {
            30 | 120 | 300 => window * 1_000,
            _ => 60_000,
        };
        if self.window != window {
            self.window = window;
            if let Some(capture) = &self.capture {
                lock(&capture.shared.ring).resize(window);
            }
        }
    }

    /// A manual start waits for the replay source and encoder to be released.
    pub fn manual(&mut self, active: bool) {
        self.gate.update(|policy| policy.manual = active);
        self.maintain();
    }

    pub fn released(&self) -> bool {
        self.capture.is_none()
    }

    pub fn maintain(&mut self) {
        if self.capture.as_ref().is_some_and(|capture| capture.done.load(Ordering::Acquire))
            && let Some(capture) = self.capture.take()
        {
            let _ = capture.thread.join();
        }
        if self.capture.is_some() {
            return;
        }
        let Some(display) = self.display else { return };
        let generation = {
            let state = lock(&self.gate.state);
            if state.policy.target() != Target::Capture || state.error.is_some() || state.exporting {
                return;
            }
            state.generation
        };
        if !platform::screen_capture_access(false) {
            lock(&self.gate.state).error = Some(REOPEN.into());
            return;
        }
        let shared = Arc::new(Shared {
            gate: self.gate.clone(),
            generation,
            origin: Instant::now(),
            ring: Mutex::new(Ring::new(self.window)),
            request: Mutex::default(),
            ready: AtomicBool::new(false),
            cancel_export: AtomicBool::new(false),
        });
        let capture = shared.clone();
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        match thread::Builder::new().name("notchbase-replay-capture".into()).spawn(move || {
            {
                let mut state = lock(&capture.gate.state);
                state.worker = Some(thread::current());
            }
            if capture.live()
                && let Err(error) = native::run(&capture, display)
            {
                capture.fail(error);
            }
            if lock(&capture.request).take().is_some() {
                capture.complete(Err("Replay save cancelled".into()));
            }
            lock(&capture.gate.state).worker = None;
            finished.store(true, Ordering::Release);
            (capture.gate.wake)();
        }) {
            Ok(thread) => {
                self.capture = Some(Capture { shared, thread, done });
            }
            Err(error) => lock(&self.gate.state).error = Some(format!("Couldn't start replay: {error}")),
        }
    }

    pub fn save(&mut self, at: Instant) -> Result<(), String> {
        if self.last_press.is_some_and(|last| at.saturating_duration_since(last) < DEBOUNCE) {
            return Ok(());
        }
        self.last_press = Some(at);
        let mut state = lock(&self.gate.state);
        if state.exporting || state.save.is_some() {
            return Ok(());
        }
        match state.policy.target() {
            Target::Off => return Err(OFF.into()),
            Target::Pause(reason) => return Err(reason.message().into()),
            Target::Capture => {}
        }
        if !native::safe() {
            return Err("Replay paused while the display is unavailable".into());
        }
        let capture = self.capture.as_ref().filter(|capture| capture.shared.generation == state.generation);
        let capture = capture.ok_or_else(|| state.error.clone().unwrap_or_else(|| BUSY.into()))?;
        capture.shared.cancel_export.store(false, Ordering::Release);
        *lock(&capture.shared.request) = Some(Request { cutoff: at, time: platform::local_time() });
        state.exporting = true;
        capture.thread.thread().unpark();
        Ok(())
    }

    pub fn outcome(&mut self) -> Option<Result<Saved, String>> {
        lock(&self.gate.state).save.take()
    }
}

impl Drop for Replay {
    fn drop(&mut self) {
        self.disarm();
    }
}

fn dimensions([w, h]: [u32; 2], alignment: u32) -> [u16; 2] {
    let (long, short) = (w.max(h).max(1), w.min(h).max(1));
    let scale = (1920.0 / f64::from(long)).min(1080.0 / f64::from(short)).min(1.0);
    [w, h].map(|x| ((f64::from(x) * scale).round() as u32 / alignment * alignment).max(alignment) as u16)
}
