//! The beads in the closed notch: one small dot for every agent that runs. Pearl while it works, honey when it needs
//! you, and jade for a few seconds after it finished, fading out last. Past four the rest are counted, like "+3".
//!
//! Each bead has a stable key, so a bead that changes colour eases into it, one that moves up the row glides there,
//! and one that arrives or leaves fades. Nothing here jumps.

use egui::{Align2, Color32, Pos2, pos2};

use crate::bridge::{AgentLive, Bead, BeadState, DONE_FADE_MS, DONE_FOR_MS};
use crate::ui::canvas::Canvas;
use crate::ui::color::{self, secondary_label};
use crate::ui::font;
use crate::ui::spring::{Spring, SpringConfig, UNIT_PRECISION, smoothstep};

const CAP: usize = 4;
const BEAD: f32 = 6.0;
const GAP: f32 = 5.0;
/// Between the mark and the first bead.
const AFTER_MARK: f32 = 7.0;
const MORE_GAP: f32 = 4.0;
const SLOT: SpringConfig = SpringConfig::new(0.34, 1.0);
const FADE: SpringConfig = SpringConfig::new(0.26, 1.0);
const SHIFT: SpringConfig = SpringConfig::new(0.3, 1.0);
const GONE: f32 = 0.01;

struct Item {
    key: String,
    slot: Spring,
    show: Spring,
    honey: Spring,
    jade: Spring,
    ended_ms: Option<u64>,
    here: bool,
}

impl Item {
    fn arriving(key: &str, slot: usize, bead: &Bead) -> Self {
        let unit = |value: f32, config| Spring::new(value, config, UNIT_PRECISION);
        let mut item = Self {
            key: key.to_owned(),
            slot: unit(slot as f32, SLOT),
            show: unit(0.0, FADE),
            honey: unit(0.0, SHIFT),
            jade: unit(0.0, SHIFT),
            ended_ms: None,
            here: true,
        };
        item.aim(slot, bead);
        // A bead that comes in already honey or jade is that colour from its first frame.
        item.honey.snap_to(item.honey.target);
        item.jade.snap_to(item.jade.target);
        item
    }

    fn aim(&mut self, slot: usize, bead: &Bead) {
        self.here = true;
        self.slot.animate_to(slot as f32, SLOT);
        self.show.animate_to(1.0, FADE);
        self.honey.animate_to(f32::from(u8::from(bead.state == BeadState::Needs)), SHIFT);
        self.ended_ms = match bead.state {
            BeadState::Done { ended_ms } => Some(ended_ms),
            _ => None,
        };
        self.jade.animate_to(f32::from(u8::from(self.ended_ms.is_some())), SHIFT);
    }

    fn springs(&mut self) -> [&mut Spring; 4] {
        [&mut self.slot, &mut self.show, &mut self.honey, &mut self.jade]
    }

    fn settled(&self) -> bool {
        [&self.slot, &self.show, &self.honey, &self.jade].into_iter().all(|spring| spring.is_settled())
    }

    fn tint(&self) -> Color32 {
        let warm = color::mix(color::PEARL, color::YELLOW, self.honey.value.clamp(0.0, 1.0));
        color::mix(warm, color::GREEN, self.jade.value.clamp(0.0, 1.0))
    }

    /// How much of the bead is left once its done time is running out.
    fn lasting(&self, now_ms: u64) -> f32 {
        let Some(ended) = self.ended_ms else { return 1.0 };
        let age = now_ms.saturating_sub(ended);
        1.0 - smoothstep((DONE_FOR_MS - DONE_FADE_MS) as f32, DONE_FOR_MS as f32, age as f32)
    }
}

/// "+3" for the beads past the fourth. The number changes by fading one into the other where it stands.
struct More {
    shown: usize,
    before: Option<usize>,
    show: Spring,
    swap: Spring,
}

impl Default for More {
    fn default() -> Self {
        Self {
            shown: 0,
            before: None,
            show: Spring::new(0.0, FADE, UNIT_PRECISION),
            swap: Spring::new(1.0, FADE, UNIT_PRECISION),
        }
    }
}

impl More {
    fn follow(&mut self, count: usize) {
        if count > 0 && self.shown != count {
            // A number that was already showing hands over to the new one, and one that wasn't just fades in.
            self.before = (self.show.value > GONE).then_some(self.shown);
            self.shown = count;
            self.swap.snap_to(f32::from(u8::from(self.before.is_none())));
            self.swap.animate_to(1.0, FADE);
        }
        self.show.animate_to(f32::from(u8::from(count > 0)), FADE);
    }

    fn step(&mut self, dt: f32) {
        self.show.step(dt);
        self.swap.step(dt);
        if self.swap.is_settled() {
            self.before = None;
        }
    }

    fn is_settled(&self) -> bool {
        self.show.is_settled() && self.swap.is_settled()
    }
}

pub(in crate::notch) struct Beads {
    items: Vec<Item>,
    /// 1 once there are beads to tell apart, so the first one doesn't show beside the mark on its own.
    master: Spring,
    more: More,
}

impl Default for Beads {
    fn default() -> Self {
        Self { items: Vec::new(), master: Spring::new(0.0, FADE, UNIT_PRECISION), more: More::default() }
    }
}

impl Beads {
    /// Points every bead at where the agents are now and moves them on by `dt`.
    pub(in crate::notch) fn follow(&mut self, agent: &AgentLive, dt: f32) {
        let beads = &agent.beads;
        for item in &mut self.items {
            item.here = false;
        }
        for (slot, bead) in beads.iter().take(CAP).enumerate() {
            match self.items.iter_mut().find(|item| item.key == bead.key) {
                Some(item) => item.aim(slot, bead),
                None => self.items.push(Item::arriving(&bead.key, slot, bead)),
            }
        }
        for item in self.items.iter_mut().filter(|item| !item.here) {
            item.show.animate_to(0.0, FADE);
        }
        self.master.animate_to(f32::from(u8::from(beads.len() > 1)), FADE);
        self.more.follow(beads.len().saturating_sub(CAP));
        self.master.step(dt);
        self.more.step(dt);
        for item in &mut self.items {
            item.springs().into_iter().for_each(|spring| spring.step(dt));
        }
        self.items.retain(|item| item.here || item.show.value > GONE);
    }

    /// Forgets every bead, for when no agent is showing.
    pub(in crate::notch) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(in crate::notch) fn is_settled(&self) -> bool {
        self.master.is_settled() && self.more.is_settled() && self.items.iter().all(Item::settled)
    }

    /// Draws the row to the right of the mark, which takes `mark` of room from `left_center`.
    pub(in crate::notch) fn paint(&self, canvas: &mut Canvas, left_center: Pos2, mark: f32, now_ms: u64) {
        let start = left_center.x + mark + AFTER_MARK;
        let alpha = self.master.value.clamp(0.0, 1.0);
        if alpha <= GONE {
            return;
        }
        for item in &self.items {
            let shown = item.show.value.clamp(0.0, 1.0) * item.lasting(now_ms) * alpha;
            if shown > GONE {
                let at = pos2(start + BEAD * 0.5 + item.slot.value * (BEAD + GAP), left_center.y);
                canvas.circle(at, BEAD * 0.5, item.tint().gamma_multiply(shown));
            }
        }
        let more = self.more.show.value.clamp(0.0, 1.0) * alpha;
        if more > GONE {
            let at = pos2(start + CAP as f32 * (BEAD + GAP) - GAP + MORE_GAP, left_center.y);
            let swap = self.more.swap.value.clamp(0.0, 1.0);
            let mut say = |count: usize, share: f32| {
                let tint = secondary_label().gamma_multiply(share * more);
                canvas.text(at, Align2::LEFT_CENTER, label(count), font::section(), tint);
            };
            if let Some(before) = self.more.before {
                say(before, 1.0 - smoothstep(0.0, 0.5, swap));
            }
            say(self.more.shown, if self.more.before.is_some() { smoothstep(0.3, 1.0, swap) } else { swap });
        }
    }
}

fn label(count: usize) -> String {
    format!("+{count}")
}

/// The room the leading side takes: the mark alone, or the mark and the row of beads once there are several.
pub(in crate::notch) fn width(canvas: &Canvas, agent: &AgentLive, mark: f32) -> f32 {
    room(agent.beads.len(), mark, |over| canvas.text_width(label(over), font::section()))
}

fn room(count: usize, mark: f32, counted: impl Fn(usize) -> f32) -> f32 {
    if count < 2 {
        return mark;
    }
    let beads = count.min(CAP);
    let row = beads as f32 * BEAD + (beads - 1) as f32 * GAP;
    let more = match count.saturating_sub(CAP) {
        0 => 0.0,
        over => MORE_GAP + counted(over),
    };
    mark + AFTER_MARK + row + more
}

/// Whether a done bead is fading out, which needs a frame at a time.
pub(in crate::notch) fn fading(agent: &AgentLive, now_ms: u64) -> bool {
    agent.beads.iter().any(|bead| match bead.state {
        BeadState::Done { ended_ms } => {
            let age = now_ms.saturating_sub(ended_ms);
            (DONE_FOR_MS - DONE_FADE_MS..DONE_FOR_MS).contains(&age)
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::Provider;
    use crate::bridge::Mood;

    fn bead(key: &str, state: BeadState) -> Bead {
        Bead { key: key.into(), state }
    }

    fn agent(beads: Vec<Bead>) -> AgentLive {
        AgentLive { beads, ..AgentLive::new(Provider::Claude, Mood::Thinking, 0, 1) }
    }

    fn run(beads: &mut Beads, agent: &AgentLive, frames: usize) {
        for _ in 0..frames {
            beads.follow(agent, 1.0 / 60.0);
        }
    }

    #[test]
    fn beads_make_room_only_for_several_agents() {
        let counted = |over: usize| 6.0 * label(over).len() as f32;
        let mark = 15.0;
        assert_eq!(room(0, mark, counted), mark);
        assert_eq!(room(1, mark, counted), mark, "one agent is the mark alone");
        let [two, three, four, five, nine] = [2, 3, 4, 5, 9].map(|count| room(count, mark, counted));
        assert_eq!(two, mark + AFTER_MARK + 2.0 * BEAD + GAP);
        assert!(two < three && three < four && four < five, "{two} {three} {four} {five}");
        assert_eq!(five, four + MORE_GAP + counted(1));
        assert_eq!(nine, four + MORE_GAP + counted(5), "past four only the count grows");
    }

    #[test]
    fn a_lone_agent_shows_no_beads() {
        let mut beads = Beads::default();
        run(&mut beads, &agent(vec![bead("a", BeadState::Working)]), 90);
        assert!(beads.master.value < GONE, "the mark alone says it");
        run(&mut beads, &agent(vec![bead("a", BeadState::Working), bead("b", BeadState::Working)]), 90);
        assert!(beads.master.value > 0.99);
    }

    #[test]
    fn a_bead_turns_honey_by_easing() {
        let mut beads = Beads::default();
        let two = |state| agent(vec![bead("a", state), bead("b", BeadState::Working)]);
        run(&mut beads, &two(BeadState::Working), 90);
        assert!(beads.is_settled());
        beads.follow(&two(BeadState::Needs), 1.0 / 60.0);
        let first = beads.items[0].honey.value;
        assert!(first > 0.0 && first < 0.5, "it starts turning, not at once: {first}");
        run(&mut beads, &two(BeadState::Needs), 90);
        assert!((beads.items[0].honey.value - 1.0).abs() < 0.01);
        assert!(beads.is_settled());
    }

    #[test]
    fn a_bead_that_moves_up_glides_and_one_that_leaves_fades() {
        let mut beads = Beads::default();
        let before = agent(vec![bead("a", BeadState::Working), bead("b", BeadState::Working)]);
        run(&mut beads, &before, 90);
        let after = agent(vec![bead("b", BeadState::Needs), bead("a", BeadState::Working)]);
        beads.follow(&after, 1.0 / 60.0);
        let by_key = |beads: &Beads, key: &str| beads.items.iter().position(|item| item.key == key).unwrap();
        let (a, b) = (by_key(&beads, "a"), by_key(&beads, "b"));
        assert!(beads.items[a].slot.value > 0.0 && beads.items[a].slot.value < 1.0, "a slides over");
        assert!(beads.items[b].slot.value > 0.0 && beads.items[b].slot.value < 1.0, "b slides up");
        run(&mut beads, &after, 90);
        let gone = agent(vec![bead("b", BeadState::Needs)]);
        beads.follow(&gone, 1.0 / 60.0);
        assert_eq!(beads.items.len(), 2, "the leaving bead is still there, fading");
        run(&mut beads, &gone, 90);
        assert_eq!(beads.items.len(), 1);
    }

    #[test]
    fn past_four_the_rest_are_counted() {
        let many: Vec<Bead> = (0..7).map(|n| bead(&format!("a{n}"), BeadState::Working)).collect();
        let mut beads = Beads::default();
        run(&mut beads, &agent(many.clone()), 90);
        assert_eq!(beads.items.len(), CAP);
        assert_eq!(beads.more.shown, 3);
        assert!(beads.more.show.value > 0.99);
        run(&mut beads, &agent(many[..5].to_vec()), 3);
        assert_eq!(beads.more.before, Some(3), "3 hands over to 1 instead of swapping");
        assert_eq!(beads.more.shown, 1);
        run(&mut beads, &agent(many[..4].to_vec()), 90);
        assert!(beads.more.show.value < GONE);
    }

    #[test]
    fn done_beads_fade_out_after_their_time() {
        let ended = 10_000;
        let done = Item::arriving("a", 0, &bead("a", BeadState::Done { ended_ms: ended }));
        assert_eq!(done.lasting(ended + 1_000), 1.0);
        assert!(done.lasting(ended + DONE_FOR_MS - DONE_FADE_MS / 2) < 0.6);
        assert_eq!(done.lasting(ended + DONE_FOR_MS), 0.0);
        let live = agent(vec![bead("a", BeadState::Done { ended_ms: ended })]);
        assert!(!fading(&live, ended + 1_000));
        assert!(fading(&live, ended + DONE_FOR_MS - 100));
        assert!(!fading(&live, ended + DONE_FOR_MS));
        let working = Item::arriving("b", 0, &bead("b", BeadState::Working));
        assert_eq!(working.lasting(ended + DONE_FOR_MS * 4), 1.0);
    }
}
