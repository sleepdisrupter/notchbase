//! The pieces every view is built from: cards, sections, rows, toggles, steppers and pills.

use egui::{Align2, Color32, Id, Rect, Sense, pos2, vec2};

use super::search;
use crate::pages::PageCtx;
use crate::ui::canvas::{Canvas, Mark, fade};
use crate::ui::color::{label, secondary_label};
use crate::ui::glass::{self, Glass};
use crate::ui::glyph::{self, Glyph};
use crate::ui::list::{self, Cut, Lines, TEXT_GAP};
use crate::ui::{controls, font};

pub(in crate::pages) use crate::ui::list::INSET;

pub(in crate::pages) const ROW_H: f32 = 50.0;
pub(in crate::pages) const BACK_H: f32 = 28.0;
const BACK_GLYPH: f32 = 10.0;
/// Room around the back link's chevron inside its hover pill.
const BACK_PAD: f32 = 6.0;
pub(in crate::pages) const SECTION_H: f32 = 26.0;
pub(super) const INTERACTIVE_FROM: f32 = 0.5;
const STEP: f32 = 24.0;
const STEP_GLYPH: f32 = 10.0;
const STEP_GAP: f32 = 6.0;
const STEP_VALUE_W: f32 = 58.0;
pub(super) const PILL_H: f32 = 24.0;
const PILL_PAD: f32 = 12.0;
const CHEVRON: f32 = 10.0;
const UNAVAILABLE: f32 = 0.45;
/// How close to its end a stepper counts as having reached it, as a share of one step.
const LIMIT_SLACK: f64 = 0.01;
pub(super) const CHOICE: egui::Vec2 = vec2(186.0, 24.0);

pub(super) struct Row<'a> {
    pub(super) rect: Rect,
    pub(super) title: &'a str,
    pub(super) detail: &'a str,
}

pub(super) struct Toggle {
    pub(super) id: Id,
    pub(super) on: bool,
    pub(super) enabled: bool,
}

pub(in crate::pages) fn card(ctx: &mut PageCtx<'_>, top: f32, rows: usize) -> Vec<Rect> {
    card_of(ctx, top, &vec![ROW_H; rows])
}

pub(in crate::pages) fn card_of(ctx: &mut PageCtx<'_>, top: f32, heights: &[f32]) -> Vec<Rect> {
    let card = Rect::from_min_size(pos2(ctx.rect.left(), top), vec2(ctx.rect.width(), heights.iter().sum()));
    list::card(ctx.canvas, card, heights)
}

pub(in crate::pages) fn section(ctx: &mut PageCtx<'_>, top: f32, title: &str) -> Rect {
    let header = Rect::from_min_size(pos2(ctx.rect.left(), top), vec2(ctx.rect.width(), SECTION_H));
    controls::section_header(ctx.canvas, pos2(header.left() + INSET, header.center().y), title);
    header
}

/// A row's two lines. Painted as a search result, its detail starts with where it lives and the match is lit.
fn spotted_lines<R>(ctx: &mut PageCtx<'_>, row: &Row, paint: impl FnOnce(&mut PageCtx<'_>, Lines<'_>) -> R) -> R {
    let Some(spot) = search::spot(ctx.ui) else { return paint(ctx, Lines::new(row.title, row.detail)) };
    let detail = search::crumbed(&spot.crumb, row.detail);
    let lit = search::lit(&spot.query, row.title, &detail);
    paint(ctx, Lines::new(row.title, &detail).lit(lit))
}

pub(super) fn toggled(ctx: &mut PageCtx<'_>, row: &Row, toggle: &Toggle) -> bool {
    spotted_lines(ctx, row, |ctx, lines| toggled_with(ctx, row, toggle, &lines))
}

fn toggled_with(ctx: &mut PageCtx<'_>, row: &Row, toggle: &Toggle, lines: &Lines<'_>) -> bool {
    let unavailable = !toggle.enabled && ctx.alpha > INTERACTIVE_FROM;
    let dim = controls::animate(ctx.ui, toggle.id.with("unavailable"), unavailable);
    let mark = ctx.canvas.mark();
    let flipped = list::switch_row(ctx.ui, ctx.canvas, row.rect, toggle.id, lines, toggle.on, toggle.enabled);
    dim_since(ctx.canvas, mark, dim);
    if flipped {
        crate::platform::haptic(crate::platform::Feel::Flip);
    }
    flipped
}

/// Fades what was painted since `mark` toward the dimness of something that can't be used, by `amount` from 0 to 1.
fn dim_since(canvas: &mut Canvas, mark: Mark, amount: f32) {
    if amount > 0.0 {
        for shape in canvas.since(mark) {
            fade(shape, 1.0 - (1.0 - UNAVAILABLE) * amount);
        }
    }
}

pub(super) fn paint_text(ctx: &mut PageCtx<'_>, row: &Row, control_left: f32) {
    paint_lines(ctx, row, control_left, secondary_label(), false);
}

pub(super) fn paint_lines(ctx: &mut PageCtx<'_>, row: &Row, control_left: f32, detail_tone: Color32, path: bool) {
    let cut = if path { Cut::Start } else { Cut::End };
    spotted_lines(ctx, row, |ctx, lines| {
        let lines = lines.tone(detail_tone).cut(cut);
        list::two_lines(ctx.canvas, row.rect.left() + INSET, control_left - TEXT_GAP, row.rect.center().y, &lines);
    });
}

pub(super) fn stepper(
    ctx: &mut PageCtx<'_>,
    row: &Row,
    id: Id,
    [value, min, max, step]: [f64; 4],
    unit: &str,
    live: bool,
) -> Option<f64> {
    let rect = row.rect;
    let plus =
        Rect::from_center_size(pos2(rect.right() - INSET - STEP * 0.5, rect.center().y), egui::Vec2::splat(STEP));
    let minus = plus.translate(vec2(-(STEP + STEP_GAP + STEP_VALUE_W + STEP_GAP), 0.0));
    // A stepper that can't be used dims like a toggle does; one at its end dims only the button that has nowhere to go.
    let unavailable = !live && ctx.alpha > INTERACTIVE_FROM;
    let dim = controls::animate(ctx.ui, id.with("unavailable"), unavailable);
    let whole = ctx.canvas.mark();
    paint_text(ctx, row, minus.left());
    let shown = if unit.is_empty() { trim(value) } else { format!("{} {unit}", trim(value)) };
    let center = pos2((minus.right() + plus.left()) * 0.5, rect.center().y);
    ctx.canvas.text(center, Align2::CENTER_CENTER, shown, font::value(), label());
    let slack = step * LIMIT_SLACK;
    let mut next = None;
    let buttons = [(minus, Glyph::Minus, -step, value <= min + slack), (plus, Glyph::Plus, step, value >= max - slack)];
    for (button, glyph, delta, ended) in buttons {
        let mark = ctx.canvas.mark();
        if round_button(ctx, button, id.with(glyph as u8), glyph, live && !ended) {
            next = Some((value + delta).clamp(min, max));
        }
        let ended = controls::animate(ctx.ui, id.with((glyph as u8, "ended")), live && ended);
        dim_since(ctx.canvas, mark, ended);
    }
    dim_since(ctx.canvas, whole, dim);
    next.filter(|next| (next - value).abs() > f64::EPSILON)
}

pub(super) fn round_button_left_of(right: f32, center_y: f32) -> Rect {
    Rect::from_center_size(pos2(right - STEP_GAP - STEP * 0.5, center_y), egui::Vec2::splat(STEP))
}

pub(in crate::pages) fn round_button(ctx: &mut PageCtx<'_>, rect: Rect, id: Id, glyph: Glyph, live: bool) -> bool {
    let response = ctx.ui.interact(rect, id, if live { Sense::click() } else { Sense::hover() });
    let hover = controls::animate(ctx.ui, id.with("hover"), live && response.hovered());
    glass::paint(ctx.canvas, rect, rect.height() * 0.5, Glass::lerp(Glass::CONTROL, Glass::TILE_HOVER, hover));
    glyph::paint(ctx.canvas, glyph, rect.center(), STEP_GLYPH, label());
    live && response.clicked()
}

pub(super) fn pill_width(canvas: &Canvas, text: &str) -> f32 {
    canvas.text_width(text, font::callout()) + 2.0 * PILL_PAD
}

pub(in crate::pages) fn pill(
    ctx: &mut PageCtx<'_>,
    right: f32,
    center_y: f32,
    id: Id,
    text: &str,
    live: bool,
) -> (Rect, bool) {
    let width = pill_width(ctx.canvas, text);
    let rect = Rect::from_min_size(pos2(right - width, center_y - PILL_H * 0.5), vec2(width, PILL_H));
    let response = ctx.ui.interact(rect, id, if live { Sense::click() } else { Sense::hover() });
    let hover = controls::animate(ctx.ui, id.with("hover"), live && response.hovered());
    glass::paint(ctx.canvas, rect, PILL_H * 0.5, Glass::lerp(Glass::CONTROL, Glass::TILE_HOVER, hover));
    ctx.canvas.text(rect.center(), Align2::CENTER_CENTER, text, font::callout(), label());
    (rect, live && response.clicked())
}

pub(super) fn nav_row(ctx: &mut PageCtx<'_>, row: &Row, id: Id, glyph: Glyph, live: bool) -> bool {
    let response = ctx.ui.interact(row.rect, id, if live { Sense::click() } else { Sense::hover() });
    let hover = controls::animate(ctx.ui, id.with("hover"), live && response.hovered());
    controls::row_highlight(ctx.canvas, row.rect.shrink(3.0), hover);
    let at = pos2(row.rect.right() - INSET - CHEVRON * 0.5, row.rect.center().y);
    glyph::paint(ctx.canvas, glyph, at, CHEVRON, secondary_label());
    paint_text(ctx, row, at.x - CHEVRON * 0.5);
    live && response.clicked()
}

pub(in crate::pages) fn back(ctx: &mut PageCtx<'_>, top: f32, to: &str, live: bool) -> bool {
    let id = Id::new(("notchbase.settings.back", to));
    let font = font::section();
    let width = BACK_GLYPH + 6.0 + ctx.canvas.text_width(to, font.clone()) + 12.0;
    // The chevron lines up with the section headings under it, so the hover pill starts a little left of them.
    let rect = Rect::from_min_size(pos2(ctx.rect.left() + INSET - BACK_PAD, top), vec2(width, BACK_H));
    let response = ctx.ui.interact(rect, id, if live { Sense::click() } else { Sense::hover() });
    let hover = controls::animate(ctx.ui, id.with("hover"), live && response.hovered());
    controls::row_highlight(ctx.canvas, rect, hover);
    let tint = crate::ui::color::mix(secondary_label(), label(), hover);
    let glyph_at = pos2(rect.left() + BACK_PAD + BACK_GLYPH * 0.5, rect.center().y);
    glyph::paint(ctx.canvas, Glyph::ChevronLeft, glyph_at, BACK_GLYPH, tint);
    let text_at = pos2(glyph_at.x + BACK_GLYPH * 0.5 + 4.0, rect.center().y);
    ctx.canvas.text(text_at, Align2::LEFT_CENTER, to, font, tint);
    live && response.clicked()
}

/// A number as a stepper shows it: whole numbers plain, others to the hundredth with no trailing zeros, so every
/// step of 0.05 reads differently.
pub(super) fn trim(value: f64) -> String {
    let text = format!("{:.2}", (value * 100.0).round() / 100.0);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::harness::Harness;

    #[test]
    fn unusable_toggle_dims() {
        let mut harness = Harness::new();
        let knob = |enabled: bool, harness: &mut Harness| {
            harness.frame(Vec::new(), |ctx| {
                let rect = Rect::from_min_size(ctx.rect.min, vec2(ctx.rect.width(), ROW_H));
                let row = Row { rect, title: "Automatic updates", detail: "" };
                let toggle = Toggle { id: Id::new("toggle"), on: true, enabled };
                toggled(ctx, &row, &toggle);
                let circles = ctx.canvas.shapes.iter().filter_map(|shape| match shape {
                    egui::Shape::Circle(circle) => Some(circle.fill.a()),
                    _ => None,
                });
                circles.max().unwrap_or(0)
            })
        };
        assert_eq!(knob(true, &mut harness), 255);
        let mut dimmed = 255;
        for _ in 0..30 {
            dimmed = knob(false, &mut harness);
        }
        assert!(dimmed < 140, "{dimmed}");
    }

    #[test]
    fn numbers_drop_needless_decimals() {
        assert_eq!(trim(25.0), "25");
        assert_eq!(trim(2.5), "2.5");
        assert_eq!(trim(100.0), "100");
        assert_eq!(trim(0.0), "0");
    }

    #[test]
    fn every_step_of_five_hundredths_reads_differently() {
        let shown: Vec<String> = (0..12).map(|i| trim(0.25 + 0.05 * f64::from(i))).collect();
        let expected = ["0.25", "0.3", "0.35", "0.4", "0.45", "0.5", "0.55", "0.6", "0.65", "0.7", "0.75", "0.8"];
        assert_eq!(shown, expected);
        assert_eq!(trim(0.300_000_000_000_000_04), "0.3", "float dust is rounded away");
        assert_eq!(trim(f64::from(0.35_f32)), "0.35", "so is an f32's");
    }

    #[test]
    fn stepper_values_fit_between_the_buttons() {
        let mut harness = Harness::new();
        harness.frame(Vec::new(), |ctx| {
            for shown in ["0.25 s", "0.35 s", "0.8 s", "96 pt", "16 pt", "100 pt"] {
                let width = ctx.canvas.text_width(shown, font::value());
                assert!(width <= STEP_VALUE_W, "{shown} is {width} wide in {STEP_VALUE_W}");
            }
        });
    }

    /// The sum of every fill's alpha painted inside `area`: how much of it shows.
    fn ink(shapes: &[egui::Shape], area: Rect) -> u32 {
        shapes
            .iter()
            .map(|shape| match shape {
                egui::Shape::Vec(inner) => ink(inner, area),
                shape if !area.contains_rect(shape.visual_bounding_rect()) => 0,
                egui::Shape::Circle(circle) => u32::from(circle.fill.a()),
                egui::Shape::Rect(rect) => u32::from(rect.fill.a()),
                egui::Shape::Path(path) => u32::from(path.fill.a()),
                egui::Shape::Mesh(mesh) => mesh.vertices.iter().map(|vertex| u32::from(vertex.color.a())).sum(),
                _ => 0,
            })
            .sum()
    }

    fn stepper_frame(harness: &mut Harness, value: f64, live: bool) -> (u32, u32, u32) {
        harness.frame(Vec::new(), |ctx| {
            let rect = Rect::from_min_size(ctx.rect.min, vec2(ctx.rect.width(), ROW_H));
            let row = Row { rect, title: "Minimize time", detail: "" };
            stepper(ctx, &row, Id::new("stepper"), [value, 0.25, 0.8, 0.05], "s", live);
            let plus = Rect::from_center_size(
                pos2(rect.right() - INSET - STEP * 0.5, rect.center().y),
                egui::Vec2::splat(STEP),
            );
            let minus = plus.translate(vec2(-(STEP + STEP_GAP + STEP_VALUE_W + STEP_GAP), 0.0));
            let (minus, plus) = (minus.expand(2.0), plus.expand(2.0));
            (ink(&ctx.canvas.shapes, minus), ink(&ctx.canvas.shapes, plus), ink(&ctx.canvas.shapes, rect))
        })
    }

    #[test]
    fn stepper_that_cannot_be_used_dims() {
        let mut harness = Harness::new();
        let (_, _, bright) = stepper_frame(&mut harness, 0.5, true);
        let (_, _, first) = stepper_frame(&mut harness, 0.5, false);
        let (_, _, second) = stepper_frame(&mut harness, 0.5, false);
        assert!(bright > 0);
        assert!(first < bright && second < first, "it dims over a few frames: {bright} {first} {second}");
        let mut settled = second;
        for _ in 0..30 {
            settled = stepper_frame(&mut harness, 0.5, false).2;
        }
        assert!(f64::from(settled) < f64::from(bright) * 0.6, "{settled} of {bright}");
    }

    #[test]
    fn button_at_its_end_dims_alone() {
        let mut harness = Harness::new();
        let (minus, plus, _) = stepper_frame(&mut harness, 0.5, true);
        assert_eq!(minus, plus, "both buttons start alike");
        let mut dimmed = (minus, plus);
        for _ in 0..30 {
            let (minus, plus, _) = stepper_frame(&mut harness, 0.25, true);
            dimmed = (minus, plus);
        }
        assert!(f64::from(dimmed.0) < f64::from(dimmed.1) * 0.7, "minus at the least: {dimmed:?}");
        for _ in 0..30 {
            let (minus, plus, _) = stepper_frame(&mut harness, 0.8, true);
            dimmed = (minus, plus);
        }
        assert!(f64::from(dimmed.1) < f64::from(dimmed.0) * 0.7, "plus at the most: {dimmed:?}");
    }
}
