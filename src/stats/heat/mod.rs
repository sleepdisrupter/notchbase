//! How hot the CPU and GPU run and whether the computer is slowing itself down to cool off, kept for the last two
//! minutes. The `notchbase-heat` thread takes a reading every 2 seconds, whether or not the page is open, so the graph
//! already has a past when it appears. A computer with nothing to report ends the thread after its first look.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod other;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use other as imp;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::Duration;

use super::lock;

/// How often a reading is taken.
pub const HEAT_EVERY: Duration = Duration::from_secs(2);
/// Two minutes of readings.
pub const HEAT_KEPT: usize = 60;
/// Running below this share of full speed counts as throttled.
const FULL_SPEED: f32 = 0.97;
/// Readings outside this range are a sensor that isn't wired up.
const PLAUSIBLE: std::ops::RangeInclusive<f32> = 5.0..=130.0;

/// How hard the system is holding the processor back to keep it cool.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only macOS reports a pressure level"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    #[default]
    Nominal,
    Moderate,
    Heavy,
    Critical,
}

/// What the computer says about its speed limit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Limit {
    /// Nothing reported.
    #[default]
    Unknown,
    /// The share of full speed the processor is allowed to run at, 0..1 (Windows).
    #[cfg_attr(not(target_os = "windows"), allow(dead_code, reason = "only Windows reports a speed limit"))]
    Speed(f32),
    /// The system's thermal pressure level (macOS).
    Pressure(Pressure),
}

impl Limit {
    pub fn is_known(self) -> bool {
        self != Limit::Unknown
    }

    pub fn throttled(self) -> bool {
        match self {
            Limit::Speed(speed) => speed < FULL_SPEED,
            Limit::Pressure(pressure) => pressure > Pressure::Nominal,
            Limit::Unknown => false,
        }
    }
}

/// One reading: temperatures in °C and the speed limit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heat {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub limit: Limit,
}

impl Heat {
    fn is_empty(&self) -> bool {
        self.cpu.is_none() && self.gpu.is_none() && !self.limit.is_known()
    }
}

fn plausible(celsius: f32) -> Option<f32> {
    (celsius.is_finite() && PLAUSIBLE.contains(&celsius)).then_some(celsius)
}

/// The average of the plausible readings, or nothing.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "macOS averages its sensors"))]
fn average(readings: impl IntoIterator<Item = f32>) -> Option<f32> {
    let (sum, count) = readings.into_iter().filter_map(plausible).fold((0.0, 0u32), |(s, n), c| (s + c, n + 1));
    (count > 0).then(|| sum / count as f32)
}

#[derive(Default)]
struct Log {
    readings: VecDeque<Heat>,
    version: u64,
}

pub(super) struct HeatLog {
    shared: Arc<Mutex<Log>>,
    seen: u64,
}

impl HeatLog {
    pub(super) fn spawn() -> Self {
        let shared = Arc::new(Mutex::new(Log::default()));
        let log = Arc::downgrade(&shared);
        let _ = thread::Builder::new().name("notchbase-heat".into()).spawn(move || run(&log));
        Self { shared, seen: 0 }
    }

    /// A log nobody writes to, for previews.
    pub(super) fn pinned() -> Self {
        Self { shared: Arc::default(), seen: 0 }
    }

    /// The readings, oldest first, when there are new ones since the last call.
    pub(super) fn take(&mut self) -> Option<Vec<Heat>> {
        let log = lock(&self.shared);
        if log.version == self.seen {
            return None;
        }
        self.seen = log.version;
        Some(log.readings.iter().copied().collect())
    }
}

fn run(log: &Weak<Mutex<Log>>) {
    let Some(mut reader) = imp::Reader::open() else { return };
    loop {
        let heat = reader.read();
        let Some(log) = log.upgrade() else { return };
        if heat.is_empty() && lock(&log).readings.is_empty() {
            // Nothing to report on this computer.
            return;
        }
        push(&mut lock(&log), heat);
        drop(log);
        thread::sleep(HEAT_EVERY);
    }
}

fn push(log: &mut Log, heat: Heat) {
    if log.readings.len() == HEAT_KEPT {
        log.readings.pop_front();
    }
    log.readings.push_back(heat);
    log.version += 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_keeps_two_minutes() {
        let mut log = Log::default();
        for i in 0..HEAT_KEPT + 5 {
            push(&mut log, Heat { cpu: Some(i as f32), ..Heat::default() });
        }
        assert_eq!(log.readings.len(), HEAT_KEPT);
        assert_eq!(log.readings.front().and_then(|h| h.cpu), Some(5.0), "the oldest readings drop off");
        assert_eq!(HEAT_EVERY * HEAT_KEPT as u32, Duration::from_secs(120));
    }

    #[test]
    fn heat_log_reports_only_news() {
        let mut heat = HeatLog::pinned();
        assert_eq!(heat.take(), None);
        push(&mut lock(&heat.shared), Heat { cpu: Some(50.0), ..Heat::default() });
        assert_eq!(heat.take().map(|r| r.len()), Some(1));
        assert_eq!(heat.take(), None);
    }

    #[test]
    fn throttled_means_held_back() {
        assert!(!Limit::Unknown.throttled());
        assert!(!Limit::Speed(1.0).throttled());
        assert!(!Limit::Speed(0.98).throttled());
        assert!(Limit::Speed(0.78).throttled());
        assert!(!Limit::Pressure(Pressure::Nominal).throttled());
        assert!(Limit::Pressure(Pressure::Moderate).throttled());
    }

    #[test]
    fn average_skips_dead_sensors() {
        assert_eq!(average([60.0, 70.0, 0.0, -1.0, f32::NAN, 400.0]), Some(65.0));
        assert_eq!(average([0.0]), None);
        assert_eq!(average([]), None);
    }

    #[test]
    fn reader_answers_sanely() {
        let Some(mut reader) = imp::Reader::open() else { return };
        let heat = reader.read();
        assert!(heat.cpu.is_none_or(|c| PLAUSIBLE.contains(&c)), "cpu: {:?}", heat.cpu);
        assert!(heat.gpu.is_none_or(|c| PLAUSIBLE.contains(&c)), "gpu: {:?}", heat.gpu);
        if let Limit::Speed(speed) = heat.limit {
            assert!((0.0..=2.0).contains(&speed), "speed: {speed}");
        }
        eprintln!("heat on this computer: {heat:?}");
    }
}
