//! The volume and brightness indicator.

use std::time::{Duration, Instant};

use egui::{Align2, Id, Rect, pos2, vec2};

use crate::notch::geometry::Geometry;
use crate::notch::{Mode, Notch};
use crate::platform::Style;
use crate::ui::canvas::Canvas;
use crate::ui::color::{label, secondary_label, white};
use crate::ui::glyph::{self, Glyph};
use crate::ui::spring::smoothstep;
use crate::ui::{font, meter};

use super::ActivityKind;

const NOTCH_WING: f32 = 44.0;
const NOTCH_DROP: f32 = 18.0;
const ISLAND_W: f32 = 210.0;
const BAR_W: f32 = 160.0;
const ISLAND_H: f32 = 37.0;
const INSET: f32 = 14.0;
const GLYPH: f32 = 15.0;
const GAP: f32 = 10.0;
const WIDEST: &str = "100";
const TRACK_H: f32 = 6.0;
const DIGITS: f32 = 12.0;
const MUTED_FILL: f32 = 0.35;
const TRACK_ALPHA: f32 = 0.14;
const FILL_ALPHA: f32 = 0.92;
const DIM_SECS: f32 = 0.14;
const MUTE_ID: &str = "notchbase.indicator.muted";
const SAMPLE_VOLUME: f32 = 0.62;
const SAMPLE_BRIGHTNESS: f32 = 0.75;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::notch) enum Indicator {
    Volume { volume: f32, muted: bool },
    Brightness(f32),
}

impl Indicator {
    pub(in crate::notch) fn level(self) -> f32 {
        match self {
            Self::Volume { volume, .. } => volume,
            Self::Brightness(level) => level,
        }
    }

    pub(in crate::notch) fn duration(self) -> Duration {
        let notices = &crate::config::current().notices;
        match self {
            Self::Volume { .. } => notices.volume(),
            Self::Brightness(_) => notices.brightness(),
        }
    }

    pub(in crate::notch) fn continues(self, shown: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&shown)
    }

    fn muted(self) -> bool {
        matches!(self, Self::Volume { muted: true, .. })
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::Volume { volume, muted } if muted || volume <= 0.001 => Glyph::SpeakerMuted,
            Self::Volume { .. } => Glyph::Speaker,
            Self::Brightness(_) => Glyph::Sun,
        }
    }
}

impl Notch {
    pub fn show_volume(&mut self, volume: f32, muted: bool) {
        self.show_indicator(Indicator::Volume { volume, muted });
    }

    pub fn show_brightness(&mut self, level: f32) {
        self.show_indicator(Indicator::Brightness(level));
    }

    fn show_indicator(&mut self, indicator: Indicator) {
        if self.preview.is_some() {
            return;
        }
        let now = Instant::now();
        if self.carries_indicator() {
            self.show_indicator_on_music(indicator, now);
            return;
        }
        let kind = ActivityKind::Indicator(indicator);
        if let Some(shown) = self.shown_indicator() {
            if indicator.continues(shown) {
                self.level_meter.follow(indicator.level());
            } else {
                self.level_meter.snap(indicator.level());
            }
            self.activity.kind = Some(kind);
            self.activity.until = Some(now + indicator.duration());
            return;
        }
        self.level_meter.snap(indicator.level());
        self.start_activity(kind, now);
    }

    pub(in crate::notch) fn pin_sample_volume(&mut self) -> ActivityKind {
        self.level_meter.snap(SAMPLE_VOLUME);
        ActivityKind::Indicator(Indicator::Volume { volume: SAMPLE_VOLUME, muted: false })
    }

    pub(in crate::notch) fn pin_sample_brightness(&mut self) -> ActivityKind {
        self.level_meter.snap(SAMPLE_BRIGHTNESS);
        ActivityKind::Indicator(Indicator::Brightness(SAMPLE_BRIGHTNESS))
    }

    pub(super) fn shows_indicator(&self) -> bool {
        self.shown_indicator().is_some()
    }

    fn shown_indicator(&self) -> Option<Indicator> {
        let Some(ActivityKind::Indicator(shown)) = self.activity.kind else { return None };
        (self.activity.is_live() && matches!(self.mode, Mode::Activity | Mode::Peek)).then_some(shown)
    }

    pub(in crate::notch) fn indicator_is_moving(&self) -> bool {
        (self.shows_indicator() && self.level_meter.is_moving()) || self.strip_is_moving()
    }

    pub(super) fn indicator_geometry(&self) -> Geometry {
        match self.style {
            Style::Notch => {
                Geometry { w: self.notch.x + 2.0 * NOTCH_WING, h: self.notch.y + NOTCH_DROP, r: 12.0, ear: 6.0 }
            }
            Style::Island => {
                let (w, h) = self.bar_height().map_or((ISLAND_W, ISLAND_H), |h| (BAR_W, h));
                Geometry { w, h, r: h * 0.5, ear: 0.0 }
            }
        }
    }

    pub(super) fn paint_indicator(&self, canvas: &mut Canvas, body: Rect, indicator: Indicator) {
        let reading = self.level_meter.reading();
        match self.style {
            Style::Island => {
                let row = IndicatorRow {
                    left: body.left() + INSET,
                    right: body.right() - INSET,
                    y: body.center().y,
                    glyph: GLYPH,
                    column: GLYPH,
                    track: TRACK_H,
                    digits: DIGITS,
                };
                paint_indicator_row(canvas, &row, reading, indicator);
            }
            Style::Notch => {
                let lane_y = body.top() + self.notch.y * 0.5;
                let glyph_at = pos2(self.lead(body.left() + INSET) + GLYPH * 0.5, lane_y);
                glyph::paint(canvas, indicator.glyph(), glyph_at, GLYPH, label());
                let percent_at = pos2(body.right() - INSET, lane_y);
                let percent = percent(indicator.level());
                canvas.text(percent_at, Align2::RIGHT_CENTER, percent, font::figures(DIGITS), secondary_label());
                let y = body.top() + self.notch.y + NOTCH_DROP * 0.5 - 1.0;
                let track = Rect::from_min_max(
                    pos2(body.left() + INSET, y - TRACK_H * 0.5),
                    pos2(body.right() - INSET, y + TRACK_H * 0.5),
                );
                paint_bar(canvas, track, reading, indicator.muted());
            }
        }
    }
}

pub(in crate::notch) struct IndicatorRow {
    pub(in crate::notch) left: f32,
    pub(in crate::notch) right: f32,
    pub(in crate::notch) y: f32,
    pub(in crate::notch) glyph: f32,
    pub(in crate::notch) column: f32,
    pub(in crate::notch) track: f32,
    pub(in crate::notch) digits: f32,
}

pub(in crate::notch) fn paint_indicator_row(
    canvas: &mut Canvas,
    row: &IndicatorRow,
    reading: meter::Reading,
    shown: Indicator,
) {
    let glyph_at = pos2(row.left + row.column * 0.5, row.y);
    glyph::paint(canvas, shown.glyph(), glyph_at, row.glyph, label());
    let percent = percent(shown.level());
    canvas.text(pos2(row.right, row.y), Align2::RIGHT_CENTER, percent, font::figures(row.digits), secondary_label());
    let widest = canvas.text_width(WIDEST, font::figures(row.digits));
    let (left, right) = (row.left + row.column + GAP, row.right - widest - GAP);
    let track = Rect::from_min_max(pos2(left, row.y - row.track * 0.5), pos2(right, row.y + row.track * 0.5));
    paint_bar(canvas, track, reading, shown.muted());
}

fn percent(level: f32) -> String {
    format!("{}", (level * 100.0).round() as u32)
}

/// The closed bar is flat: a pale track on the black notch, never glass. Its fill dims on a mute and gives way to
/// nothing as the level reaches zero, so 0% reads as an empty bar.
fn paint_bar(canvas: &mut Canvas, track: Rect, reading: meter::Reading, muted: bool) {
    if track.width() <= track.height() {
        return;
    }
    let h = track.height();
    canvas.rect(track, h * 0.5, white(TRACK_ALPHA));
    let ctx = canvas.painter().ctx().clone();
    let dim = ctx.animate_bool_with_time(Id::new(MUTE_ID), muted, DIM_SECS);
    let width = track.width() * reading.level.clamp(0.0, 1.0);
    let present = smoothstep(0.0, 1.0, width / h);
    let alpha = FILL_ALPHA * present * (1.0 - dim * (1.0 - MUTED_FILL));
    if alpha > 0.002 {
        canvas.rect(Rect::from_min_size(track.min, vec2(width.max(h), h)), h * 0.5, white(alpha));
    }
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;
    use crate::notch::tests::fixtures::{AWAY, island, ms, settle};

    #[test]
    fn changes_update_one_indicator() {
        let mut n = island();
        n.show_volume(0.4, false);
        assert!(n.shows_indicator());
        let first_until = n.activity.until.expect("live");
        settle(&mut n);
        assert_eq!(n.silhouette().rect(), n.body_rect(n.indicator_geometry()));
        std::thread::sleep(ms(5));
        n.show_volume(0.42, false);
        assert!(n.activity.until.expect("live") > first_until);
        assert_eq!(n.activity.kind, Some(ActivityKind::Indicator(Indicator::Volume { volume: 0.42, muted: false })));
        let later = n.activity.until.expect("live") + ms(10);
        n.tick(later, Some(AWAY));
        assert!(!n.shows_indicator());
        assert_eq!(n.mode, Mode::Idle);
    }

    #[test]
    fn brightness_takes_over() {
        let mut n = island();
        n.show_volume(0.4, false);
        settle(&mut n);
        let shape = n.silhouette().rect();
        n.show_brightness(0.75);
        assert_eq!(n.activity.kind, Some(ActivityKind::Indicator(Indicator::Brightness(0.75))));
        assert_eq!(n.level_meter.reading().level, 0.75, "the meter jumps to the other level instead of sliding");
        assert_eq!(n.silhouette().rect(), shape);
        n.show_brightness(0.8125);
        assert!(n.level_meter.is_moving());
        let later = n.activity.until.expect("live") + ms(10);
        n.tick(later, Some(AWAY));
        assert_eq!(n.mode, Mode::Idle);
    }

    #[test]
    fn indicator_clears_camera() {
        let n = Notch::with_preview(Style::Notch, Some(vec2(185.0, 32.0)), None);
        let g = n.indicator_geometry();
        let wing = (g.w - 185.0) * 0.5;
        assert!(INSET + GLYPH + 8.0 <= wing);
        assert!(g.h > 32.0);
    }

    const TRACK: Rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(150.0, 16.0));

    /// Paints the bar for one frame at `time` and gives back its shapes.
    fn bar(ctx: &egui::Context, time: f64, level: f32, muted: bool) -> Vec<egui::Shape> {
        let mut shapes = Vec::new();
        let input = egui::RawInput { time: Some(time), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            let mut canvas = Canvas::new(ui.painter());
            paint_bar(&mut canvas, TRACK, meter::Reading { level, ..meter::Reading::default() }, muted);
            shapes = canvas.shapes;
        });
        output.textures_delta.clear();
        shapes
    }

    fn fill_alpha(shapes: &[egui::Shape]) -> Option<u8> {
        match shapes.get(1)? {
            egui::Shape::Rect(fill) => Some(fill.fill.a()),
            _ => None,
        }
    }

    #[test]
    fn closed_bar_is_flat_not_glass() {
        let ctx = egui::Context::default();
        let shapes = bar(&ctx, 1.0, 0.5, false);
        assert!(shapes.iter().all(|shape| matches!(shape, egui::Shape::Rect(_))), "only flat fills: {shapes:?}");
        let egui::Shape::Rect(track) = &shapes[0] else { panic!("a track") };
        assert_eq!(track.fill, white(TRACK_ALPHA), "a pale track on the black notch");
    }

    #[test]
    fn zero_level_is_an_empty_bar() {
        let ctx = egui::Context::default();
        assert_eq!(bar(&ctx, 1.0, 0.0, false).len(), 1, "no dot is left at the end of an empty bar");
        assert_eq!(bar(&ctx, 1.1, 0.5, false).len(), 2);
        let tiny = fill_alpha(&bar(&ctx, 1.2, 0.01, false)).unwrap_or(0);
        let full = fill_alpha(&bar(&ctx, 1.3, 0.5, false)).expect("a fill");
        assert!(tiny < full, "a sliver of level is dimmer than a dot, not a full dot: {tiny} against {full}");
    }

    #[test]
    fn mute_dims_the_fill_over_a_few_frames() {
        let ctx = egui::Context::default();
        let loud = fill_alpha(&bar(&ctx, 1.0, 0.5, false)).expect("a fill");
        bar(&ctx, 1.01, 0.5, false);
        let first = fill_alpha(&bar(&ctx, 1.02, 0.5, true)).expect("a fill");
        let middle = fill_alpha(&bar(&ctx, 1.09, 0.5, true)).expect("a fill");
        let end = fill_alpha(&bar(&ctx, 1.4, 0.5, true)).expect("a fill");
        assert!(first > middle && middle > end, "it eases: {first} {middle} {end}");
        assert!(first >= loud - 40, "the first frame hasn't already snapped to the dim fill: {first} from {loud}");
        let dim = (f32::from(loud) * MUTED_FILL).round() as u8;
        assert!(end.abs_diff(dim) <= 2, "and settles on the muted fill: {end} against {dim}");
    }

    #[test]
    fn bar_length_ignores_digits() {
        let ctx = egui::Context::default();
        crate::ui::font::install(&ctx);
        let row = IndicatorRow {
            left: 20.0,
            right: 260.0,
            y: 20.0,
            glyph: GLYPH,
            column: GLYPH,
            track: TRACK_H,
            digits: DIGITS,
        };
        let mut ends = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for level in [0.04, 0.4, 1.0] {
                let mut canvas = Canvas::new(ui.painter());
                let reading = meter::Reading { level, ..meter::Reading::default() };
                paint_indicator_row(&mut canvas, &row, reading, Indicator::Volume { volume: level, muted: false });
                let bars = canvas.shapes.iter().filter(|shape| !matches!(shape, egui::Shape::Text(_)));
                ends.push(bars.map(|shape| shape.visual_bounding_rect().right()).fold(0.0, f32::max));
            }
        });
        output.textures_delta.clear();
        assert!(ends.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.01), "{ends:?}");
    }
}
