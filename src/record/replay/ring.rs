//! Keep complete GOPs in memory. The export holds references to the same compressed bytes.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::h264::{Format, Unit};

pub(super) const MIN_CLIP: u64 = 2_000;
pub(super) const IDR_INTERVAL: u64 = 2_000;
pub(super) const STATIC_REFRESH: u64 = 750;
pub(super) const MAX_HOLD: u64 = 1_500;
const IDR_HEADROOM: u64 = 100;
const EXPORT_ALLOWANCE: usize = 8 * 1024 * 1024;
const MAX_SAMPLES: usize = 10_000;

#[derive(Clone)]
pub(super) struct Sample {
    pub at: u64,
    pub idr: bool,
    pub data: Arc<Payload>,
}

pub(super) struct Payload {
    pub bytes: Vec<u8>,
    used: Arc<AtomicUsize>,
}

impl Drop for Payload {
    fn drop(&mut self) {
        self.used.fetch_sub(self.bytes.capacity(), Ordering::Relaxed);
    }
}

pub(super) struct Clip {
    pub format: Format,
    pub samples: VecDeque<Sample>,
    pub end: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Push {
    Stored,
    Skipped,
    CancelExport,
}

pub(super) struct Ring {
    samples: VecDeque<Sample>,
    format: Option<Format>,
    window: u64,
    cap: usize,
    export_allowance: usize,
    awaiting_idr: bool,
    bytes: usize,
    used: Arc<AtomicUsize>,
}

impl Ring {
    pub fn new(window: u64) -> Self {
        let cap = ((window * 500 + 2_000_000) as usize).next_multiple_of(1024 * 1024);
        Self::with_cap(window, cap)
    }

    pub fn with_cap(window: u64, cap: usize) -> Self {
        Self {
            samples: VecDeque::new(),
            format: None,
            window,
            cap,
            export_allowance: EXPORT_ALLOWANCE,
            awaiting_idr: false,
            bytes: 0,
            used: Arc::default(),
        }
    }

    pub fn resize(&mut self, window: u64) {
        self.window = window;
        self.cap = ((window * 500 + 2_000_000) as usize).next_multiple_of(1024 * 1024);
        if let Some(sample) = self.samples.back() {
            self.trim(sample.at);
        }
    }

    pub fn push(&mut self, at: u64, unit: Unit, format: Option<Format>) -> Result<Push, &'static str> {
        if let Some(format) = format {
            if self.format.as_ref().is_some_and(|prior| prior != &format) {
                return Err("Replay display or encoding format changed");
            }
            self.format = Some(format);
        }
        if let Some(last) = self.samples.back() {
            if at <= last.at {
                return Err("Replay encoder reordered frames");
            }
            if at - last.at > MAX_HOLD {
                self.clear();
            }
        }
        if (self.awaiting_idr || self.samples.is_empty()) && (!unit.idr || self.format.is_none()) {
            return Ok(Push::Skipped);
        }
        let size = unit.bytes.capacity();
        if size > self.cap {
            return Err("Replay frame exceeded the memory budget");
        }
        self.trim(at);
        while self.bytes + size > self.cap || self.samples.len() >= MAX_SAMPLES {
            if !self.evict_gop() {
                if !unit.idr {
                    return Err("Replay encoder exceeded the memory budget for one group of frames");
                }
                self.clear();
            }
        }
        if self.awaiting_idr {
            self.clear();
        }
        if self.used.load(Ordering::Relaxed) + size > self.cap + self.export_allowance {
            self.awaiting_idr = true;
            return Ok(Push::CancelExport);
        }
        self.awaiting_idr = false;
        self.used.fetch_add(size, Ordering::Relaxed);
        let data = Arc::new(Payload { bytes: unit.bytes, used: self.used.clone() });
        self.samples.push_back(Sample { at, idr: unit.idr, data });
        self.bytes += size;
        Ok(Push::Stored)
    }

    #[cfg(test)]
    pub fn limit_export(&mut self, allowance: usize) {
        self.export_allowance = allowance;
    }

    fn trim(&mut self, at: u64) {
        let boundary = at.saturating_sub(self.window);
        while self.samples.iter().skip(1).find(|sample| sample.idr).is_some_and(|sample| sample.at <= boundary) {
            self.evict_gop();
        }
        while (self.bytes > self.cap || self.samples.len() > MAX_SAMPLES) && self.evict_gop() {}
        if self.bytes > self.cap {
            self.clear();
        }
    }

    fn evict_gop(&mut self) -> bool {
        let Some(index) = self.samples.iter().skip(1).position(|sample| sample.idr) else { return false };
        for sample in self.samples.drain(..=index) {
            self.bytes -= sample.data.bytes.capacity();
        }
        true
    }

    fn clear(&mut self) {
        self.samples.clear();
        self.bytes = 0;
    }

    pub fn ready(&self, end: u64) -> bool {
        self.samples.front().is_some_and(|start| end.saturating_sub(start.at) >= MIN_CLIP)
            && self.samples.back().is_some_and(|last| end.saturating_sub(last.at) <= MAX_HOLD)
    }

    pub fn clip(&self, end: u64) -> Option<Clip> {
        let boundary = end.saturating_sub(self.window);
        let first = self
            .samples
            .iter()
            .rposition(|s| s.idr && (boundary.saturating_sub(IDR_INTERVAL)..=boundary).contains(&s.at))
            .or_else(|| self.samples.iter().position(|s| s.idr && s.at >= boundary))?;
        let samples: VecDeque<_> = self.samples.iter().skip(first).take_while(|s| s.at < end).cloned().collect();
        let start = samples.front()?.at;
        let last = samples.back()?.at;
        if end - start < MIN_CLIP || end - last > MAX_HOLD {
            return None;
        }
        Some(Clip { format: self.format.clone()?, samples, end })
    }

    #[cfg(test)]
    pub fn span(&self) -> Option<(u64, u64)> {
        Some((self.samples.front()?.at, self.samples.back()?.at))
    }
}

#[derive(Default)]
pub(super) struct Cadence {
    last: Option<u64>,
    key: Option<u64>,
}

impl Cadence {
    pub fn refresh_in(&self, at: u64) -> u64 {
        let Some(last) = self.last else { return 0 };
        let key = self.key.unwrap_or(last);
        let refresh_at = (last + STATIC_REFRESH).min(key + IDR_INTERVAL - IDR_HEADROOM);
        refresh_at.saturating_sub(at)
    }

    pub fn next(&self, at: u64, changed: bool) -> Option<bool> {
        let elapsed = self.last.map_or(u64::MAX, |last| at.saturating_sub(last));
        let refresh = self.refresh_in(at) == 0;
        if elapsed < 33 || (!changed && !refresh) {
            return None;
        }
        Some(refresh)
    }

    pub fn accepted(&mut self, at: u64, idr: bool) -> Result<(), &'static str> {
        if self.key.is_none_or(|key| at.saturating_sub(key) > IDR_INTERVAL) && !idr {
            return Err("Replay hardware encoder did not produce a keyframe");
        }
        self.last = Some(at);
        if idr {
            self.key = Some(at);
        }
        Ok(())
    }
}
