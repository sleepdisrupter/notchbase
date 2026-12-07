//! The previous, play/pause and next buttons.

use egui::{Id, Pos2, Rect, Sense, Vec2, pos2, vec2};

use crate::media::Control;
use crate::pages::PageCtx;
use crate::ui::color::{label, white};
use crate::ui::controls;
use crate::ui::glyph::{self, Glyph};
use crate::ui::spring::lerp;

const SPACING: f32 = 62.0;
const BUTTON: Vec2 = vec2(48.0, 36.0);
const MAIN_GLYPH: f32 = 23.0;
const SIDE_GLYPH: f32 = 19.0;
const PRESSED: f32 = 0.88;
const SWAP_FROM: f32 = 0.8;

pub(super) fn ui(ctx: &mut PageCtx<'_>, center: Pos2, playing: bool, interactive: bool) -> Option<Control> {
    let pause = controls::animate(ctx.ui, Id::new("notchbase.media.transport.playing"), playing);
    let buttons = [
        (Control::Previous, vec![(Glyph::Backward, 1.0)], -SPACING, SIDE_GLYPH),
        (Control::PlayPause, vec![(Glyph::Play, 1.0 - pause), (Glyph::Pause, pause)], 0.0, MAIN_GLYPH),
        (Control::Next, vec![(Glyph::Forward, 1.0)], SPACING, SIDE_GLYPH),
    ];
    let mut chosen = None;
    for (i, (control, glyphs, offset, size)) in buttons.into_iter().enumerate() {
        let rect = Rect::from_center_size(pos2(center.x + offset, center.y), BUTTON);
        let id = Id::new(("notchbase.media.transport", i));
        let sense = if interactive { Sense::click() } else { Sense::hover() };
        let response = ctx.ui.interact(rect, id, sense);
        let hover = controls::animate(ctx.ui, id.with("hover"), interactive && response.hovered());
        let pressed = controls::animate(ctx.ui, id.with("press"), interactive && response.is_pointer_button_down_on());
        if hover > 0.001 {
            let halo = Rect::from_center_size(rect.center(), Vec2::splat(BUTTON.y));
            ctx.canvas.rect(halo, BUTTON.y * 0.5, white(0.1 * hover));
        }
        let scale = 1.0 - (1.0 - PRESSED) * pressed;
        for (glyph, shown) in glyphs.into_iter().filter(|(_, shown)| *shown > 0.01) {
            let size = size * scale * lerp(SWAP_FROM, 1.0, shown);
            glyph::paint(ctx.canvas, glyph, rect.center(), size, label().gamma_multiply(shown));
        }
        if response.clicked() && interactive {
            chosen = Some(control);
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::harness::{Harness, PAGE};

    fn shapes(harness: &mut Harness, playing: bool) -> usize {
        harness.frame(Vec::new(), |ctx| {
            let mark = ctx.canvas.mark();
            ui(ctx, PAGE.center(), playing, true);
            ctx.canvas.since(mark).len()
        })
    }

    fn settled(harness: &mut Harness, playing: bool) -> usize {
        let mut last = 0;
        for _ in 0..90 {
            last = shapes(harness, playing);
        }
        last
    }

    #[test]
    fn play_and_pause_cross_fade() {
        let mut harness = Harness::new();
        let play = settled(&mut harness, false);
        let swapping = shapes(&mut harness, true);
        let pause = settled(&mut harness, true);
        assert!(swapping > play.max(pause), "both glyphs are drawn mid-swap: {swapping} against {play} and {pause}");
        assert!(pause != swapping && play != swapping);
    }
}
