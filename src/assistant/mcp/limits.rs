//! Rate limits, so a looping model can't flood the notch: a sliding window per kind of call.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub(super) struct Rate {
    pub(super) max: usize,
    pub(super) per: Duration,
}

pub(super) struct Window {
    rate: Rate,
    stamps: VecDeque<Instant>,
}

impl Window {
    pub(super) fn new(rate: Rate) -> Self {
        Self { rate, stamps: VecDeque::new() }
    }

    /// Takes one slot, or says how long until one frees up.
    pub(super) fn take(&mut self, now: Instant) -> Result<(), Duration> {
        while self.stamps.front().is_some_and(|first| now.duration_since(*first) >= self.rate.per) {
            self.stamps.pop_front();
        }
        if self.stamps.len() < self.rate.max {
            self.stamps.push_back(now);
            return Ok(());
        }
        let first = self.stamps.front().copied().unwrap_or(now);
        Err((first + self.rate.per).saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_allows_up_to_max_then_frees_up() {
        let start = Instant::now();
        let mut window = Window::new(Rate { max: 2, per: Duration::from_secs(10) });
        assert!(window.take(start).is_ok());
        assert!(window.take(start + Duration::from_secs(1)).is_ok());
        assert_eq!(window.take(start + Duration::from_secs(2)), Err(Duration::from_secs(8)));
        assert!(window.take(start + Duration::from_secs(10)).is_ok());
        assert_eq!(window.take(start + Duration::from_secs(10)), Err(Duration::from_secs(1)));
    }

    #[test]
    fn zero_max_never_allows() {
        let mut window = Window::new(Rate { max: 0, per: Duration::from_secs(1) });
        assert!(window.take(Instant::now()).is_err());
    }
}
