//! An agent's mark beside a running agent: Claude's spark, ChatGPT's knot, or a pearl initial in a turning ring for
//! the rest. It turns slowly while thinking, quickly while doing something, and stands still in yellow while it waits.

use std::f32::consts::TAU;

use egui::{Color32, Pos2, Shape, Stroke, vec2};

use crate::assistant::{Brand, Provider};
use crate::bridge::Mood;

use super::brand;
use super::canvas::Canvas;
use super::color;
use super::font;
use super::spring::{Spring, SpringConfig, UNIT_PRECISION};

pub const WAITING: Color32 = color::YELLOW;
pub const DONE: Color32 = color::GREEN;
const CODEX: Color32 = Color32::WHITE;
const THINKING_SPIN: f32 = 0.55;
const DOING_SPIN: f32 = 2.4;
const DOING_PULSE: f32 = 0.08;
const DOING_BREATH: f32 = 6.0;
const SECOND_MS: u64 = 1000;
const RING: f32 = 1.4;
const RING_GAP: f32 = 0.9;
const RING_STEPS: usize = 28;
const EASE: SpringConfig = SpringConfig::new(0.6, 1.0);

#[derive(Clone, Copy, Debug)]
pub struct Spin {
    turn: f32,
    breath: f32,
    rate: Spring,
    swell: Spring,
    driven: bool,
}

impl Default for Spin {
    fn default() -> Self {
        let eased = || Spring::new(0.0, EASE, UNIT_PRECISION);
        Self { turn: 0.0, breath: 0.0, rate: eased(), swell: eased(), driven: false }
    }
}

impl Spin {
    pub fn follow(&mut self, mood: Mood, dt: f32) {
        let (rate, swell) = match mood {
            Mood::Thinking => (THINKING_SPIN, 0.0),
            Mood::Doing(_) => (DOING_SPIN, 1.0),
            Mood::Waiting | Mood::Done => (0.0, 0.0),
        };
        self.rate.animate_to(rate, EASE);
        self.swell.animate_to(swell, EASE);
        // The first mood snaps into place. Only later changes ease.
        if !std::mem::replace(&mut self.driven, true) {
            self.rate.snap_to(rate);
            self.swell.snap_to(swell);
        }
        self.rate.step(dt);
        self.swell.step(dt);
        self.turn = (self.turn + self.rate.value * dt) % TAU;
        self.breath = (self.breath + DOING_BREATH * dt) % TAU;
    }

    pub fn is_settled(&self) -> bool {
        self.rate.is_settled() && self.swell.is_settled()
    }
}

pub fn mark(canvas: &mut Canvas, provider: Provider, mood: Mood, center: Pos2, size: f32, spin: &Spin) {
    let (turn, size) = (spin.turn, size * (1.0 + DOING_PULSE * spin.swell.value * spin.breath.sin()));
    let brand = provider.brand();
    let tint = match (mood, brand) {
        (Mood::Waiting, _) => WAITING,
        (Mood::Done, _) => DONE,
        (_, Brand::Claude) => color::CLAUDE,
        (_, Brand::ChatGpt) => CODEX,
        (_, Brand::Initial(_)) => color::PEARL,
    };
    match brand {
        Brand::Claude => brand::spark(canvas, center, size, tint, turn),
        Brand::ChatGpt => brand::knot(canvas, center, size, tint, turn),
        Brand::Initial(letter) => initial(canvas, letter, center, size, tint, turn),
    }
}

/// The colour an agent is known by: its own for Claude and ChatGPT, pearl for the rest.
pub fn tint(provider: Provider) -> Color32 {
    match provider.brand() {
        Brand::Claude => color::CLAUDE,
        Brand::ChatGpt => color::CHATGPT,
        Brand::Initial(_) => color::PEARL,
    }
}

/// A letter in a ring with a gap that turns, so an agent without a mark of its own still shows when it works.
fn initial(canvas: &mut Canvas, letter: char, center: Pos2, size: f32, tint: Color32, turn: f32) {
    let radius = size * 0.5 - RING * 0.5;
    let sweep = TAU - RING_GAP;
    let points: Vec<Pos2> = (0..=RING_STEPS)
        .map(|step| {
            let angle = turn + sweep * step as f32 / RING_STEPS as f32;
            center + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    canvas.add(Shape::line(points, Stroke::new(RING, tint)));
    let mut buffer = [0; 4];
    let text = letter.to_ascii_uppercase().encode_utf8(&mut buffer).to_owned();
    canvas.text(center, egui::Align2::CENTER_CENTER, text, font::semibold(size * 0.52), tint);
}

pub fn mood(waiting: bool, doing: Option<&'static str>) -> Mood {
    match (waiting, doing) {
        (true, _) => Mood::Waiting,
        (false, Some(verb)) => Mood::Doing(verb),
        (false, None) => Mood::Thinking,
    }
}

pub fn moves(mood: Mood) -> bool {
    !matches!(mood, Mood::Waiting | Mood::Done)
}

pub fn clock(elapsed_ms: u64) -> String {
    let seconds = elapsed_ms / SECOND_MS;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_reads_minutes_then_hours() {
        assert_eq!(clock(42_000), "0:42");
        assert_eq!(clock(192_000), "3:12");
        assert_eq!(clock(3_699_000), "1:01:39");
    }

    #[test]
    fn mood_change_eases_the_spin() {
        let mut spin = Spin::default();
        spin.follow(Mood::Thinking, 1.0 / 60.0);
        assert!((spin.rate.value - THINKING_SPIN).abs() < 1e-6, "a fresh mark spins at its mood's pace at once");
        for _ in 0..600 {
            spin.follow(Mood::Thinking, 1.0 / 60.0);
        }
        for mood in [Mood::Doing("Editing"), Mood::Thinking, Mood::Waiting, Mood::Doing("Reading")] {
            for _ in 0..120 {
                let (turn, swell) = (spin.turn, spin.swell.value);
                spin.follow(mood, 1.0 / 60.0);
                let turned = (spin.turn - turn).rem_euclid(TAU);
                assert!(turned < DOING_SPIN / 60.0 + 1e-3, "{mood:?} turned {turned} in one frame");
                assert!((spin.swell.value - swell).abs() < 0.08, "{mood:?} swelled in one frame");
            }
        }
        for _ in 0..120 {
            spin.follow(Mood::Waiting, 1.0 / 60.0);
        }
        assert!(spin.is_settled() && spin.rate.value.abs() < 1e-3, "waiting slows the mark to a stop");
    }

    #[test]
    fn waiting_wins_and_stands_still() {
        assert_eq!(mood(true, Some("Editing")), Mood::Waiting);
        assert_eq!(mood(false, Some("Editing")), Mood::Doing("Editing"));
        assert_eq!(mood(false, None), Mood::Thinking);
        assert!(moves(Mood::Thinking) && moves(Mood::Doing("Running")));
        assert!(!moves(Mood::Waiting));
    }
}
