//! The volume thread. It reads the output, applies key presses and publishes the level,
//! and keeps the key tap installed while the setting is on.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use crate::system::brightness::Display;

use super::detector::Detector;
use super::imp::{KeyTap, Output, STEPS};
use super::steps::{Steps, after, apply, brighten};
use super::tap::TapState;
use super::{BrightnessPress, Key, KeyPress, Level, MediaKey, Reading};

const FALLBACK_EVERY: Duration = Duration::from_millis(30);
const RETRY_KEYS: Duration = Duration::from_secs(3);
const BRIGHTNESS_STEPS: Steps = Steps { coarse: 16.0, fine: 64.0 };

#[derive(Default)]
struct Shared {
    enabled: AtomicBool,
    brightness_enabled: AtomicBool,
    seq: AtomicU64,
    latest: Mutex<Option<Level>>,
    brightness: Mutex<Option<f32>>,
    media: Mutex<Vec<MediaKey>>,
    tap: Arc<TapState>,
}

impl Shared {
    fn publish(&self, level: Level) {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(level);
        self.seq.fetch_add(1, Ordering::Release);
    }
}

pub struct Volume {
    shared: Arc<Shared>,
    seen: u64,
    events: mpsc::Sender<Event>,
}

impl Volume {
    pub fn start(enabled: bool) -> Self {
        let shared = Arc::new(Shared::default());
        shared.enabled.store(enabled, Ordering::Relaxed);
        let watching = shared.clone();
        let (events, incoming) = mpsc::channel();
        let sender = events.clone();
        let _ = std::thread::Builder::new().name("notchbase-volume".into()).spawn(move || {
            watch(&watching, &sender, incoming);
        });
        Self { shared, seen: 0, events }
    }

    pub fn set_enabled(&self, on: bool) {
        self.set(&self.shared.enabled, on);
    }

    pub fn set_brightness_enabled(&self, on: bool) {
        self.set(&self.shared.brightness_enabled, on);
    }

    fn set(&self, setting: &AtomicBool, on: bool) {
        if setting.swap(on, Ordering::AcqRel) != on {
            let _ = self.events.send(Event::Settings);
        }
    }

    pub fn claim_media(&self, on: bool) {
        self.shared.tap.claim_media(on);
    }

    pub fn take_media_keys(&self) -> Vec<MediaKey> {
        std::mem::take(&mut *self.shared.media.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn take_change(&mut self) -> Option<Level> {
        let seq = self.shared.seq.load(Ordering::Acquire);
        if seq == self.seen {
            return None;
        }
        self.seen = seq;
        *self.shared.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn take_brightness(&self) -> Option<f32> {
        self.shared.brightness.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Stop);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Event {
    Key(Key),
    Output,
    Settings,
    Stop,
}

#[derive(Default)]
struct Batch {
    output: bool,
    stop: bool,
    keys: Vec<Key>,
}

impl Batch {
    fn new(events: impl Iterator<Item = Event>) -> Self {
        let mut batch = Self::default();
        for event in events {
            match event {
                Event::Key(key) => batch.keys.push(key),
                Event::Output => batch.output = true,
                Event::Settings => {}
                Event::Stop => {
                    batch.stop = true;
                    break;
                }
            }
        }
        batch
    }
}

fn watch(shared: &Shared, sender: &mpsc::Sender<Event>, incoming: mpsc::Receiver<Event>) {
    let mut output = None;
    let mut display = Display::open();
    let mut detector = Detector::default();
    let mut tap: Option<KeyTap> = None;
    let mut retry_at = Instant::now();
    let mut fallback_at = None;
    let mut next = None;
    loop {
        let batch = Batch::new(next.into_iter().chain(incoming.try_iter()));
        if batch.stop {
            return;
        }
        let volume_on = shared.enabled.load(Ordering::Acquire);
        let brightness_on = shared.brightness_enabled.load(Ordering::Acquire) && display.is_adjustable();
        shared.tap.claim_volume(volume_on);
        shared.tap.claim_brightness(brightness_on);
        let now = Instant::now();
        let wants_tap = volume_on || brightness_on;
        if !wants_tap {
            tap = None;
            retry_at = now;
        } else if tap.is_none() && now >= retry_at {
            retry_at = now + RETRY_KEYS;
            tap = KeyTap::install(sender.clone(), shared.tap.clone()).ok();
        }

        let (mut volume, mut brightness) = (Vec::new(), Vec::new());
        for key in batch.keys {
            match key {
                Key::Volume(press) if volume_on => volume.push(press),
                Key::Brightness(press) if brightness_on => brightness.push(press),
                Key::Media(media) if wants_tap => {
                    shared.media.lock().unwrap_or_else(PoisonError::into_inner).push(media)
                }
                _ => {}
            }
        }
        if let Some(level) = dim(&mut display, &brightness) {
            *shared.brightness.lock().unwrap_or_else(PoisonError::into_inner) = Some(level);
        }

        if volume_on {
            let read =
                output.is_none() || batch.output || fallback_at.is_some_and(|at| now >= at) || !volume.is_empty();
            let output = output.get_or_insert_with(|| Output::open(sender.clone()));
            if read {
                if let Some(level) = press(output, &mut detector, &volume) {
                    shared.publish(level);
                }
                if let Some(level) = detector.observe(output.read()) {
                    shared.publish(level);
                }
                fallback_at = (!output.event_driven()).then(|| Instant::now() + FALLBACK_EVERY);
            }
        } else {
            output = None;
            fallback_at = None;
            detector.settle(None);
        }

        let key_retry = (wants_tap && tap.is_none()).then_some(retry_at);
        let until = next_deadline(key_retry, fallback_at);
        next = match until {
            Some(at) => incoming.recv_timeout(at.saturating_duration_since(Instant::now())).ok(),
            None => incoming.recv().ok(),
        };
    }
}

fn next_deadline(key_retry: Option<Instant>, fallback_at: Option<Instant>) -> Option<Instant> {
    [key_retry, fallback_at].into_iter().flatten().min()
}

fn press(output: &mut Output, detector: &mut Detector, presses: &[KeyPress]) -> Option<Level> {
    if presses.is_empty() {
        return None;
    }
    let reading = output.read()?;
    let mut level = reading.level;
    for &key in presses {
        let change = apply(key, level, STEPS);
        output.apply(change);
        level = after(level, change);
    }
    detector.settle(Some(Reading { device: reading.device, level }));
    Some(level)
}

fn dim(display: &mut Display, presses: &[BrightnessPress]) -> Option<f32> {
    if presses.is_empty() {
        return None;
    }
    let level = presses.iter().fold(display.read()?, |level, &key| brighten(key, level, BRIGHTNESS_STEPS));
    display.set(level);
    Some(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_healthy_registration_and_key_hook_need_no_timer() {
        let now = Instant::now();
        let retry = now + RETRY_KEYS;
        let fallback = now + FALLBACK_EVERY;
        assert_eq!(next_deadline(None, None), None);
        assert_eq!(next_deadline(Some(retry), None), Some(retry));
        assert_eq!(next_deadline(Some(retry), Some(fallback)), Some(fallback));
    }

    #[test]
    fn callback_bursts_are_coalesced_and_key_order_is_kept() {
        let first = Key::Media(MediaKey::Next);
        let second = Key::Media(MediaKey::Previous);
        let batch = Batch::new(
            [Event::Settings, Event::Output, Event::Key(first), Event::Output, Event::Key(second)].into_iter(),
        );
        assert!(batch.output);
        assert!(!batch.stop);
        assert_eq!(batch.keys, [first, second]);
    }

    #[test]
    fn stop_is_seen_even_with_output_notifications_queued() {
        let batch = Batch::new([Event::Output, Event::Stop, Event::Key(Key::Media(MediaKey::Next))].into_iter());
        assert!(batch.stop);
        assert!(batch.keys.is_empty());
    }

    #[test]
    fn settings_wake_only_when_changed_and_drop_sends_stop() {
        let (events, received) = mpsc::channel();
        let volume = Volume { shared: Arc::default(), seen: 0, events };
        volume.set_enabled(false);
        assert!(matches!(received.try_recv(), Err(mpsc::TryRecvError::Empty)));
        volume.set_enabled(true);
        assert_eq!(received.try_recv(), Ok(Event::Settings));
        volume.set_enabled(true);
        assert!(matches!(received.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(volume);
        assert_eq!(received.try_recv(), Ok(Event::Stop));
    }
}
