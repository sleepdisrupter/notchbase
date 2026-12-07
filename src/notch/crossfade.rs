//! Fades one state of a painted word or glyph into the next. The painters only name the state they show this
//! frame, so the one that was shown before is kept in egui's memory under an id and fades out beside the new one.
//! A state that comes back after the painter had been away is simply there.

use egui::Id;

use crate::ui::spring::smoothstep;

const TAKES: f64 = 0.22;
const GONE_BY: f32 = 0.5;
const SHOWN_FROM: f32 = 0.25;
/// A painter that skipped this long starts over from the state it comes back with.
const AWAY: f64 = 0.5;

#[derive(Clone)]
struct Held<T> {
    shown: T,
    previous: Option<T>,
    since: f64,
    seen: f64,
}

/// What to paint for a state that may have just changed: the new state at `incoming`, and the one it replaces,
/// if it is still leaving, at its `outgoing` opacity.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::notch) struct Swap<T> {
    pub(in crate::notch) incoming: f32,
    pub(in crate::notch) leaving: Option<(T, f32)>,
}

impl<T> Swap<T> {
    pub(in crate::notch) fn settled() -> Self {
        Self { incoming: 1.0, leaving: None }
    }
}

/// Names the `state` this frame shows under `id`. The first time, after a long gap, or when nothing changed,
/// the state is simply there. While a change is under way another repaint is asked for.
pub(in crate::notch) fn swap<T>(ctx: &egui::Context, id: Id, state: &T) -> Swap<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    let now = ctx.input(|input| input.time);
    let mut held = ctx.data(|data| data.get_temp::<Held<T>>(id));
    let fresh = held.as_ref().is_none_or(|held| now - held.seen > AWAY);
    let held = match held.take() {
        Some(mut held) if !fresh => {
            if held.shown != *state {
                let started = progress(&held, now);
                let keeps_old = held.previous.is_some() && outgoing(started) > incoming(started);
                if !keeps_old {
                    held.previous = Some(held.shown.clone());
                }
                held.shown = state.clone();
                held.since = now;
            }
            held.seen = now;
            held
        }
        _ => Held { shown: state.clone(), previous: None, since: now, seen: now },
    };
    let p = progress(&held, now);
    let swap = match (&held.previous, p < 1.0) {
        (Some(previous), true) => {
            ctx.request_repaint();
            Swap { incoming: incoming(p), leaving: Some((previous.clone(), outgoing(p))) }
        }
        _ => Swap::settled(),
    };
    let held = Held { previous: held.previous.filter(|_| p < 1.0), ..held };
    ctx.data_mut(|data| data.insert_temp(id, held));
    swap
}

fn progress<T>(held: &Held<T>, now: f64) -> f32 {
    (((now - held.since) / TAKES) as f32).clamp(0.0, 1.0)
}

fn incoming(p: f32) -> f32 {
    smoothstep(SHOWN_FROM, 1.0, p)
}

fn outgoing(p: f32) -> f32 {
    1.0 - smoothstep(0.0, GONE_BY, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ctx: &egui::Context, time: f64, state: &'static str) -> Swap<&'static str> {
        let mut seen = Swap::settled();
        let input = egui::RawInput { time: Some(time), ..Default::default() };
        let mut output = ctx.run_ui(input, |_| seen = swap(ctx, Id::new("fade"), &state));
        output.textures_delta.clear();
        seen
    }

    #[test]
    fn first_state_is_simply_there() {
        let ctx = egui::Context::default();
        assert_eq!(at(&ctx, 1.0, "a"), Swap::settled());
        assert_eq!(at(&ctx, 1.1, "a"), Swap::settled(), "and it stays");
    }

    #[test]
    fn change_fades_old_out_and_new_in() {
        let ctx = egui::Context::default();
        at(&ctx, 1.0, "a");
        let start = at(&ctx, 1.1, "b");
        assert_eq!(start.leaving, Some(("a", 1.0)), "the old one leaves from where it was");
        assert!(start.incoming < 0.01, "the new one is not there yet");
        let middle = at(&ctx, 1.1 + TAKES * 0.5, "b");
        let (old, fading) = middle.leaving.expect("still leaving");
        assert!(old == "a" && fading < 0.5 && middle.incoming > 0.0 && middle.incoming < 1.0, "{middle:?}");
        assert_eq!(at(&ctx, 1.1 + TAKES + 0.01, "b"), Swap::settled());
    }

    #[test]
    fn coming_back_after_a_gap_is_not_a_fade() {
        let ctx = egui::Context::default();
        at(&ctx, 1.0, "a");
        assert_eq!(at(&ctx, 1.0 + 2.0 * AWAY, "b"), Swap::settled());
    }

    #[test]
    fn quick_change_keeps_the_state_that_was_seen() {
        let ctx = egui::Context::default();
        at(&ctx, 1.0, "a");
        at(&ctx, 1.1, "b");
        let soon = at(&ctx, 1.11, "c");
        assert_eq!(soon.leaving.map(|(old, _)| old), Some("a"), "b was never really seen");
    }
}
