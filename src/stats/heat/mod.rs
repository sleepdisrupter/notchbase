//! Samples temperatures while Stats is visible and tracks throttling while notices are enabled.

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
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::poll::{Shift, Worker};

use super::{Wake, lock};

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

impl Pressure {
    fn how_much(self) -> &'static str {
        match self {
            Pressure::Nominal | Pressure::Moderate => "a little",
            Pressure::Heavy => "a lot",
            Pressure::Critical => "hard",
        }
    }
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

    /// "Throttled 22%" or "Throttled a lot", while throttled.
    pub fn throttled_words(self) -> Option<String> {
        match self {
            Limit::Speed(speed) if self.throttled() => Some(format!("Throttled {:.0}%", (1.0 - speed) * 100.0)),
            Limit::Pressure(pressure) if self.throttled() => Some(format!("Throttled {}", pressure.how_much())),
            _ => None,
        }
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

/// The computer started or stopped slowing itself down, with the reading that said so.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Throttle {
    Started(Heat),
    Ended(Heat),
}

/// Time at full speed needed to finish a throttling spell.
const CALM_FOR: Duration = Duration::from_secs(20);
const WARMUP_READS: usize = 3;

#[derive(Default)]
struct Tracker {
    throttled: bool,
    calm_since: Option<Instant>,
}

impl Tracker {
    fn observe(&mut self, heat: Heat, now: Instant) -> Option<Throttle> {
        if heat.limit.throttled() {
            self.calm_since = None;
            return (!std::mem::replace(&mut self.throttled, true)).then_some(Throttle::Started(heat));
        }
        if !heat.limit.is_known() {
            self.calm_since = None;
            return None;
        }
        if !self.throttled || now.duration_since(*self.calm_since.get_or_insert(now)) < CALM_FOR {
            return None;
        }
        *self = Self::default();
        Some(Throttle::Ended(heat))
    }

    fn deadline(&self) -> Option<Instant> {
        self.calm_since.map(|since| since + CALM_FOR)
    }
}

#[derive(Default)]
struct Warmup {
    empty: usize,
    supported: bool,
}

impl Warmup {
    fn ready(&mut self, heat: Heat) -> bool {
        if !heat.is_empty() {
            self.supported = true;
        } else if !self.supported {
            self.empty += 1;
        }
        self.supported
    }

    fn exhausted(&self) -> bool {
        self.empty >= WARMUP_READS
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Demand {
    visible: bool,
    notices: bool,
}

#[derive(Default)]
struct Log {
    demand: Demand,
    readings: VecDeque<Heat>,
    version: u64,
    /// The latest start or end nobody has taken yet.
    change: Option<Throttle>,
}

pub(super) struct HeatLog {
    worker: Option<Worker<Mutex<Log>>>,
    seen: u64,
}

impl HeatLog {
    pub(super) fn spawn(wake: Wake) -> Self {
        let demand = Demand { visible: false, notices: crate::config::current().stats.throttle_notices };
        let worker = Worker::start("notchbase-heat", Mutex::new(Log { demand, ..Log::default() }), move |shift| {
            run(shift, &wake);
        });
        Self { worker: Some(worker), seen: 0 }
    }

    /// A log nobody writes to, for previews.
    pub(super) fn pinned() -> Self {
        Self { worker: None, seen: 0 }
    }

    pub(super) fn set_demand(&self, visible: bool, notices: bool) {
        let Some(worker) = &self.worker else { return };
        let changed = {
            let mut log = lock(worker.state());
            let demand = Demand { visible, notices };
            let changed = log.demand != demand;
            if log.demand.visible && !visible {
                // The chart's evenly spaced samples cannot represent a break in sampling.
                log.readings.clear();
                log.version += 1;
            }
            if !notices {
                log.change = None;
            }
            log.demand = demand;
            changed
        };
        if changed {
            worker.wake();
        }
    }

    /// The readings, oldest first, when there are new ones since the last call.
    pub(super) fn take(&mut self) -> Option<Vec<Heat>> {
        let log = lock(self.worker.as_ref()?.state());
        if log.version == self.seen {
            return None;
        }
        self.seen = log.version;
        Some(log.readings.iter().copied().collect())
    }

    /// The latest start or end of throttling, once.
    pub(super) fn take_change(&mut self) -> Option<Throttle> {
        lock(self.worker.as_ref()?.state()).change.take()
    }
}

fn run(shift: &Shift<Mutex<Log>>, wake: &Wake) {
    let mut previous = Demand::default();
    let mut reader = None;
    let mut tracker = Tracker::default();
    let mut warmup = Warmup::default();
    let mut next_graph = Instant::now();
    while shift.on_duty() {
        let checkpoint = shift.checkpoint();
        let demand = lock(shift.state()).demand;
        let changed = demand != previous;
        if changed {
            warmup = Warmup::default();
            if previous.visible != demand.visible {
                next_graph = Instant::now();
                if cfg!(target_os = "windows") {
                    // Register temperature counters only when the graph needs them.
                    reader = None;
                }
            }
            previous = demand;
        }
        if !demand.notices {
            tracker = Tracker::default();
        }
        if !demand.visible && !demand.notices {
            reader = None;
            shift.wait(checkpoint, None);
            continue;
        }
        if changed && reader.is_none() {
            reader = imp::Reader::open(shift.waker(), demand.visible);
        }
        let Some(reader) = reader.as_mut().filter(|_| !warmup.exhausted()) else {
            shift.wait(checkpoint, None);
            continue;
        };

        let now = Instant::now();
        let graph_due = demand.visible && now >= next_graph;
        let heat = reader.read(graph_due);
        let ready = warmup.ready(heat);
        let change = if demand.notices { tracker.observe(heat, now) } else { None };
        let change = change.map(|change| {
            if graph_due {
                return change;
            }
            // Keep the temperature in notices without collecting it between transitions.
            match change {
                Throttle::Started(heat) => Throttle::Started(reader.for_notice(heat)),
                Throttle::Ended(heat) => Throttle::Ended(reader.for_notice(heat)),
            }
        });
        if graph_due {
            next_graph = now + HEAT_EVERY;
        }
        let notify = {
            let mut log = lock(shift.state());
            let first = graph_due && ready && log.demand.visible && log.readings.is_empty();
            if graph_due && ready && log.demand.visible {
                push(&mut log, heat);
            }
            if change.is_some() && log.demand.notices {
                log.change = change;
            }
            first || (change.is_some() && log.demand.notices)
        };
        if notify {
            wake();
        }
        let until = if warmup.exhausted() {
            None
        } else {
            deadline(now, demand, reader.event_driven(), ready, next_graph, tracker.deadline())
        };
        shift.wait(checkpoint, until);
    }
}

fn deadline(
    now: Instant,
    demand: Demand,
    event_driven: bool,
    ready: bool,
    next_graph: Instant,
    calm: Option<Instant>,
) -> Option<Instant> {
    if !event_driven || !ready {
        return Some(if demand.visible { next_graph } else { now + HEAT_EVERY });
    }
    [demand.visible.then_some(next_graph), calm].into_iter().flatten().min()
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

    fn fake_log() -> HeatLog {
        HeatLog { worker: Some(Worker::start("notchbase-test-heat", Mutex::default(), |_| {})), seen: 0 }
    }

    #[test]
    fn heat_log_reports_only_news_and_closing_clears_the_graph() {
        let mut heat = fake_log();
        heat.set_demand(true, false);
        assert_eq!(heat.take(), None);
        push(&mut lock(heat.worker.as_ref().unwrap().state()), Heat { cpu: Some(50.0), ..Heat::default() });
        assert_eq!(heat.take().map(|r| r.len()), Some(1));
        assert_eq!(heat.take(), None);
        heat.set_demand(false, false);
        assert_eq!(heat.take(), Some(Vec::new()));
        assert_eq!(heat.take(), None);
        HeatLog::pinned().set_demand(true, true);
    }

    #[test]
    fn throttling_starts_at_once_and_ends_after_a_calm_spell() {
        let mut tracker = Tracker::default();
        let now = Instant::now();
        let full = Heat { limit: Limit::Pressure(Pressure::Nominal), ..Heat::default() };
        let heavy = Heat { limit: Limit::Pressure(Pressure::Heavy), ..Heat::default() };
        assert_eq!(tracker.observe(full, now), None);
        assert_eq!(tracker.observe(heavy, now), Some(Throttle::Started(heavy)));
        assert_eq!(tracker.observe(full, now), None);
        assert_eq!(tracker.deadline(), Some(now + CALM_FOR));
        let almost = now + CALM_FOR - Duration::from_millis(1);
        assert_eq!(tracker.observe(heavy, almost), None, "a short calm doesn't end it");
        assert_eq!(tracker.deadline(), None);
        assert_eq!(tracker.observe(full, almost), None);
        assert_eq!(tracker.observe(full, almost + CALM_FOR), Some(Throttle::Ended(full)));
        assert_eq!(tracker.deadline(), None);
    }

    #[test]
    fn empty_first_sample_is_retried_and_only_unsupported_counters_park() {
        let mut warmup = Warmup::default();
        assert!(!warmup.ready(Heat::default()));
        assert!(!warmup.exhausted());
        assert!(warmup.ready(Heat { limit: Limit::Speed(0.8), ..Heat::default() }));
        for _ in 0..WARMUP_READS {
            assert!(warmup.ready(Heat::default()));
        }
        assert!(!warmup.exhausted());

        let mut unsupported = Warmup::default();
        for _ in 1..WARMUP_READS {
            assert!(!unsupported.ready(Heat::default()));
            assert!(!unsupported.exhausted());
        }
        assert!(!unsupported.ready(Heat::default()));
        assert!(unsupported.exhausted());
    }

    #[test]
    fn native_notices_sleep_until_an_event_or_the_calm_deadline() {
        let now = Instant::now();
        let sample = now + HEAT_EVERY;
        let calm = now + CALM_FOR;
        let hidden = Demand { visible: false, notices: true };
        let visible = Demand { visible: true, notices: true };
        assert_eq!(deadline(now, hidden, true, true, sample, None), None);
        assert_eq!(deadline(now, hidden, true, true, sample, Some(calm)), Some(calm));
        assert_eq!(deadline(now, visible, true, true, sample, Some(calm)), Some(sample));
        assert_eq!(deadline(now, hidden, false, true, sample, None), Some(sample));
        assert_eq!(deadline(now, hidden, true, false, sample, None), Some(sample));
    }

    #[test]
    fn changes_are_taken_once_and_cleared_when_disabled() {
        let mut heat = fake_log();
        heat.set_demand(false, true);
        let end = Throttle::Ended(Heat::default());
        lock(heat.worker.as_ref().unwrap().state()).change = Some(end);
        assert_eq!(heat.take_change(), Some(end));
        assert_eq!(heat.take_change(), None);
        lock(heat.worker.as_ref().unwrap().state()).change = Some(end);
        heat.set_demand(false, false);
        assert_eq!(heat.take_change(), None);
    }

    #[test]
    fn throttled_means_held_back() {
        assert!(!Limit::Unknown.throttled());
        assert!(!Limit::Speed(1.0).throttled());
        assert!(!Limit::Speed(0.98).throttled());
        assert!(Limit::Speed(0.78).throttled());
        assert!(!Limit::Pressure(Pressure::Nominal).throttled());
        assert!(Limit::Pressure(Pressure::Moderate).throttled());
        assert_eq!(Limit::Speed(0.78).throttled_words().as_deref(), Some("Throttled 22%"));
        assert_eq!(Limit::Pressure(Pressure::Heavy).throttled_words().as_deref(), Some("Throttled a lot"));
        assert_eq!(Limit::Pressure(Pressure::Nominal).throttled_words(), None);
    }

    #[test]
    fn average_skips_dead_sensors() {
        assert_eq!(average([60.0, 70.0, 0.0, -1.0, f32::NAN, 400.0]), Some(65.0));
        assert_eq!(average([0.0]), None);
        assert_eq!(average([]), None);
    }

    #[test]
    fn reader_answers_sanely() {
        let Some(mut reader) = imp::Reader::open(std::sync::Arc::new(|| {}), true) else { return };
        let heat = reader.read(true);
        assert!(heat.cpu.is_none_or(|c| PLAUSIBLE.contains(&c)), "cpu: {:?}", heat.cpu);
        assert!(heat.gpu.is_none_or(|c| PLAUSIBLE.contains(&c)), "gpu: {:?}", heat.gpu);
        if let Limit::Speed(speed) = heat.limit {
            assert!((0.0..=2.0).contains(&speed), "speed: {speed}");
        }
        eprintln!("heat on this computer: {heat:?}");
    }
}
