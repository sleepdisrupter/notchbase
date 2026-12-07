//! The small notices for throttling: one when the computer starts slowing itself down to cool off, one when it's back
//! at full speed. Each goes away by itself after 10 seconds. `stats.throttle_notices` turns them off.

use std::time::Duration;

use notchbase_sdk::prelude::*;
use notchbase_sdk::protocol::NoticeNode;

use crate::bridge::ToolSlot;
use crate::stats::{Heat, Limit, Pressure, Throttle};

pub const SLOT: ToolSlot = ToolSlot(u16::MAX - 9);
const SHOWN_FOR: Duration = Duration::from_secs(10);
const BADGE: f32 = 18.0;
const BACK: &str = "Full speed";

/// Honey while it's slowing down, garnet when macOS says it's holding the processor back hard (the Stats card shades
/// that stretch garnet too), jade once it's back.
fn tone(change: Throttle) -> Tone {
    match change {
        Throttle::Started(Heat { limit: Limit::Pressure(Pressure::Critical), .. }) => Tone::Red,
        Throttle::Started(_) => Tone::Orange,
        Throttle::Ended(_) => Tone::Green,
    }
}

/// Short beside a camera ("Throttled", "Full speed"), with how much and the CPU's temperature on an island.
pub fn notice(change: Throttle) -> NoticeNode {
    let (short, whole) = match change {
        Throttle::Started(heat) => {
            let words = heat.limit.throttled_words().unwrap_or_else(|| "Throttled".to_owned());
            ("Throttled".to_owned(), with_cpu(words, heat))
        }
        Throttle::Ended(heat) => (BACK.to_owned(), with_cpu(format!("Back to {}", BACK.to_lowercase()), heat)),
    };
    let words = adaptive(text(short).callout(), text(whole).callout());
    Notice::new(badge(Icon::Gauge, tone(change), BADGE), words).pop().duration(SHOWN_FOR).into_node()
}

fn with_cpu(words: String, heat: Heat) -> String {
    match heat.cpu {
        Some(cpu) => format!("{words}, CPU {cpu:.0}°"),
        None => words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::{Limit, Pressure};

    #[test]
    fn says_how_much_and_how_hot() {
        let heavy = Heat { cpu: Some(84.4), gpu: None, limit: Limit::Pressure(Pressure::Heavy) };
        assert_eq!(with_cpu("Throttled a lot".into(), heavy), "Throttled a lot, CPU 84°");
        assert_eq!(with_cpu("Back to full speed".into(), Heat::default()), "Back to full speed");
        for change in [Throttle::Started(heavy), Throttle::Ended(Heat::default())] {
            let node = notice(change);
            assert_eq!(node.duration_ms, SHOWN_FOR.as_millis() as u64, "goes away by itself");
        }
    }

    #[test]
    fn critical_is_garnet_the_rest_honey() {
        let at = |pressure: Pressure| Heat { cpu: None, gpu: None, limit: Limit::Pressure(pressure) };
        assert_eq!(tone(Throttle::Started(at(Pressure::Critical))), Tone::Red);
        for calmer in [Pressure::Moderate, Pressure::Heavy] {
            assert_eq!(tone(Throttle::Started(at(calmer))), Tone::Orange);
        }
        let windows = Heat { cpu: Some(90.0), gpu: None, limit: Limit::Speed(0.4) };
        assert_eq!(tone(Throttle::Started(windows)), Tone::Orange, "a speed limit has no critical level");
        assert_eq!(tone(Throttle::Ended(at(Pressure::Critical))), Tone::Green, "back is always jade");
    }

    #[test]
    fn slot_is_its_own() {
        let taken = [
            super::super::whats_new::SLOT,
            super::super::dock_intro::SLOT,
            ToolSlot(u16::MAX),
            ToolSlot(u16::MAX - 1),
            ToolSlot(u16::MAX - 2),
        ];
        assert!(!taken.contains(&SLOT));
    }
}
