//! The temperature card: the CPU and GPU over the last two minutes, with the stretches the computer slowed itself down
//! to cool off shaded, and a line saying how throttled it is now. A computer that reports no temperatures but does
//! report its speed limit gets the speed graphed instead; one that reports neither gets no card.

use std::time::{Duration, Instant};

use egui::{Align2, Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::pages::PageCtx;
use crate::stats::{HEAT_EVERY, HEAT_KEPT, Heat, Limit, Pressure, Snapshot};
use crate::ui::canvas::{Canvas, fade};
use crate::ui::glass::{self, Glass};
use crate::ui::spring::{POINT_PRECISION, Spring, smoothstep};
use crate::ui::{color, controls, font, metrics, motion};

const PAD: f32 = metrics::CARD_RADIUS;
const TOP: f32 = 12.0;
const TITLE_H: f32 = 16.0;
const CHART_GAP: f32 = 12.0;
const CHART_H: f32 = 58.0;
const FOOT_GAP: f32 = 8.0;
const FOOT_H: f32 = 14.0;
const BOTTOM: f32 = 12.0;
const BARE_BOTTOM: f32 = 14.0;
const READING_GAP: f32 = 12.0;
const DOT: f32 = 3.0;
const BAND_RADIUS: f32 = 4.0;
const BAND_ALPHA: f32 = 0.12;
const BAND_EDGE: f32 = 2.0;
const GRID: [f32; 2] = [60.0, 80.0];
const COOLEST: f32 = 40.0;
const HOTTEST: f32 = 100.0;
const ROOM: f32 = 5.0;
/// The graph starts this far right of the card's edge, so the lines never run through the 60° and 80° labels.
const LABEL_W: f32 = 26.0;
/// Room above and below the speed graph's 100% and 0% lines, so the line and its label sit inside the chart.
const SPEED_ABOVE: f32 = 8.0;
const SPEED_BELOW: f32 = 2.0;
/// A page that wasn't drawn for this long shows the card as it is now instead of growing it.
const AWAY: Duration = Duration::from_millis(500);
const SHOWN_FROM: f32 = 0.3;

/// Green while cool, yellow when warm, red when hot.
pub(super) fn heat_color(celsius: f32) -> Color32 {
    let warm = color::mix(color::GREEN, color::YELLOW, smoothstep(55.0, 72.0, celsius));
    color::mix(warm, color::RED, smoothstep(80.0, 95.0, celsius))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Graph {
    Temperature,
    Speed,
}

fn graph(readings: &[Heat]) -> Option<Graph> {
    if readings.iter().any(|h| h.cpu.is_some() || h.gpu.is_some()) {
        Some(Graph::Temperature)
    } else if readings.iter().any(|h| matches!(h.limit, Limit::Speed(_))) {
        Some(Graph::Speed)
    } else {
        None
    }
}

fn has_footer(readings: &[Heat]) -> bool {
    readings.iter().any(|h| h.limit.is_known())
}

fn card_height(readings: &[Heat]) -> f32 {
    let top = TOP + TITLE_H + CHART_GAP + CHART_H;
    if has_footer(readings) { top + FOOT_GAP + FOOT_H + BOTTOM } else { top + BARE_BOTTOM }
}

/// The room the card takes, with the gap above it, or nothing.
pub(super) fn height(stats: &Snapshot) -> f32 {
    match graph(&stats.heat) {
        Some(_) => metrics::SECTION_GAP + card_height(&stats.heat),
        None => 0.0,
    }
}

/// The card's room, which opens and closes smoothly, so the first reading doesn't push what is below it down in a
/// single frame.
pub(super) struct HeatCard {
    room: Spring,
    seen: Option<Instant>,
}

impl Default for HeatCard {
    fn default() -> Self {
        Self { room: Spring::new(0.0, motion::SMOOTH, POINT_PRECISION), seen: None }
    }
}

impl HeatCard {
    /// The room the card takes now, with the gap above it.
    pub(super) fn height(&self) -> f32 {
        self.room.value.max(0.0)
    }

    pub(super) fn is_animating(&self) -> bool {
        !self.room.is_settled()
    }

    fn follow(&mut self, stats: &Snapshot, now: Instant, dt: f32) {
        let wanted = height(stats);
        if self.seen.is_none_or(|seen| now.saturating_duration_since(seen) > AWAY) {
            self.room.snap_to(wanted);
        }
        self.seen = Some(now);
        self.room.animate_to(wanted, motion::SMOOTH);
        self.room.step(dt);
    }

    pub(super) fn paint(&mut self, ctx: &mut PageCtx<'_>, stats: &Snapshot, top: f32) {
        self.follow(stats, ctx.now, ctx.dt);
        let readings = &stats.heat[..];
        let Some(graph) = graph(readings) else { return };
        let (full, bare) = (card_height(readings), card_height(&[]));
        let room = (self.height() - metrics::SECTION_GAP).clamp(2.0 * metrics::CARD_RADIUS, full);
        let shown = smoothstep(SHOWN_FROM, 1.0, (room / full).min(1.0));
        let footer = if has_footer(readings) { ((room - bare) / (full - bare)).clamp(0.0, 1.0) } else { 0.0 };
        let card = Rect::from_min_size(pos2(ctx.rect.left(), top + metrics::SECTION_GAP), vec2(ctx.rect.width(), room));
        let c = &mut *ctx.canvas;
        let mark = c.mark();
        paint_card(c, readings, graph, card, footer);
        c.since(mark).iter_mut().for_each(|shape| fade(shape, shown));
    }
}

fn paint_card(c: &mut Canvas, readings: &[Heat], graph: Graph, card: Rect, footer: f32) {
    glass::paint(c, card, metrics::CARD_RADIUS, Glass::TILE);
    let (left, right) = (card.left() + PAD, card.right() - PAD);
    let title_y = card.top() + TOP + TITLE_H * 0.5;
    let title = match graph {
        Graph::Temperature => "Temperature",
        Graph::Speed => "Speed",
    };
    c.text(pos2(left, title_y), Align2::LEFT_CENTER, title, font::headline(), color::label());
    paint_now(c, readings, graph, pos2(right, title_y));
    let chart = Rect::from_min_size(pos2(left, title_y + TITLE_H * 0.5 + CHART_GAP), vec2(right - left, CHART_H));
    let plot = Rect::from_min_max(pos2(chart.left() + LABEL_W, chart.top()), chart.right_bottom());
    paint_bands(c, readings, plot);
    match graph {
        Graph::Temperature => paint_temperatures(c, readings, chart, plot),
        Graph::Speed => paint_speed(c, readings, chart, plot),
    }
    if footer > 0.0 {
        let mark = c.mark();
        let y = chart.bottom() + FOOT_GAP + FOOT_H * 0.5;
        let (text, tint) = summary(readings);
        c.circle(pos2(left + DOT, y), DOT, tint);
        let room = right - (left + 4.0 * DOT);
        let text = controls::truncate(c, &text, font::caption(), room);
        c.text(pos2(left + 4.0 * DOT, y), Align2::LEFT_CENTER, text, font::caption(), color::secondary_label());
        c.since(mark).iter_mut().for_each(|shape| fade(shape, footer));
    }
}

/// The latest readings, right-aligned in the title row.
fn paint_now(c: &mut Canvas, readings: &[Heat], graph: Graph, right_center: Pos2) {
    let latest = |pick: fn(&Heat) -> Option<f32>| readings.iter().rev().find_map(pick);
    match graph {
        Graph::Temperature => {
            let mut x = right_center.x;
            if let Some(gpu) = latest(|h| h.gpu) {
                let at = pos2(x, right_center.y);
                let gpu = c.text(
                    at,
                    Align2::RIGHT_CENTER,
                    format!("GPU {gpu:.0}°"),
                    font::subheadline(),
                    color::tertiary_label(),
                );
                x = gpu.left() - READING_GAP;
            }
            if let Some(cpu) = latest(|h| h.cpu) {
                let value = c.text(
                    pos2(x, right_center.y),
                    Align2::RIGHT_CENTER,
                    format!("{cpu:.0}°"),
                    font::subheadline(),
                    heat_color(cpu),
                );
                let at = pos2(value.left() - 3.0, right_center.y);
                c.text(at, Align2::RIGHT_CENTER, "CPU", font::subheadline(), color::secondary_label());
            }
        }
        Graph::Speed => {
            if let Some(speed) = latest(speed) {
                let text = format!("{:.0}%", speed * 100.0);
                c.text(right_center, Align2::RIGHT_CENTER, text, font::subheadline(), color::secondary_label());
            }
        }
    }
}

fn speed(heat: &Heat) -> Option<f32> {
    match heat.limit {
        Limit::Speed(speed) => Some(speed),
        _ => None,
    }
}

/// Where reading `i` of `count` sits: the newest at the right edge, two minutes back at the left.
fn x_of(chart: Rect, count: usize, i: usize) -> f32 {
    let step = chart.width() / (HEAT_KEPT - 1) as f32;
    chart.right() - (count - 1 - i) as f32 * step
}

/// Shades each throttled stretch, yellow, or red where the system is in serious trouble.
fn paint_bands(c: &mut Canvas, readings: &[Heat], chart: Rect) {
    let count = readings.len();
    let half = chart.width() / (HEAT_KEPT - 1) as f32 * 0.5;
    let mut i = 0;
    while i < count {
        if !readings[i].limit.throttled() {
            i += 1;
            continue;
        }
        let start = i;
        let mut critical = false;
        while i < count && readings[i].limit.throttled() {
            critical |= readings[i].limit == Limit::Pressure(Pressure::Critical);
            i += 1;
        }
        let tint = if critical { color::RED } else { color::YELLOW };
        let (x0, x1) = (x_of(chart, count, start) - half, x_of(chart, count, i - 1) + half);
        let band =
            Rect::from_min_max(pos2(x0.max(chart.left()), chart.top()), pos2(x1.min(chart.right()), chart.bottom()));
        c.rect(band, BAND_RADIUS, tint.gamma_multiply(BAND_ALPHA));
        let edge = Rect::from_min_max(pos2(band.left(), chart.bottom() - BAND_EDGE), band.right_bottom());
        c.rect(edge, BAND_EDGE * 0.5, tint.gamma_multiply(0.7));
    }
}

fn paint_grid(c: &mut Canvas, chart: Rect, y: f32, label: String) {
    let line = Stroke::new(1.0, color::white(0.06));
    c.add(Shape::line_segment([pos2(chart.left(), y), pos2(chart.right(), y)], line));
    c.text(pos2(chart.left(), y - 6.0), Align2::LEFT_CENTER, label, font::caption(), color::tertiary_label());
}

fn paint_temperatures(c: &mut Canvas, readings: &[Heat], chart: Rect, plot: Rect) {
    let all = readings.iter().flat_map(|h| [h.cpu, h.gpu]).flatten();
    let (lo, hi) = all.fold((COOLEST, HOTTEST), |(lo, hi), t| (lo.min(t - ROOM), hi.max(t + ROOM)));
    let y = |celsius: f32| chart.bottom() - chart.height() * ((celsius - lo) / (hi - lo)).clamp(0.0, 1.0);
    for celsius in GRID {
        paint_grid(c, chart, y(celsius), format!("{celsius:.0}°"));
    }
    let count = readings.len();
    let point = |i: usize, celsius: f32| pos2(x_of(plot, count, i), y(celsius));
    // The GPU first and quietly, then the CPU in its own heat color on top.
    // Opaque, so the dots that join its segments don't show through where they overlap.
    let quiet = color::over(color::tertiary_label(), color::SURFACE);
    paint_line(c, readings, |h| h.gpu, &|_| quiet, 1.5, &point);
    paint_line(c, readings, |h| h.cpu, &heat_color, 2.0, &point);
}

/// Where a share of full speed sits: 0% a little above the chart's floor and 100% far enough below its top for the line
/// and the label above it.
fn speed_y(chart: Rect, speed: f32) -> f32 {
    chart.bottom() - SPEED_BELOW - (chart.height() - SPEED_ABOVE - SPEED_BELOW) * speed.clamp(0.0, 1.0)
}

fn paint_speed(c: &mut Canvas, readings: &[Heat], chart: Rect, plot: Rect) {
    let y = |speed: f32| speed_y(chart, speed);
    for share in [0.5, 1.0] {
        paint_grid(c, chart, y(share), format!("{:.0}%", share * 100.0));
    }
    let count = readings.len();
    let point = |i: usize, speed: f32| pos2(x_of(plot, count, i), y(speed));
    let tint = |s: f32| color::mix(color::PEARL, color::YELLOW, smoothstep(0.97, 0.9, s));
    paint_line(c, readings, speed, &tint, 2.0, &point);
}

/// One series, broken where a reading is missing. A lone reading is a dot, and a dot of the line's own width sits on
/// every bend so the segments meet without a notch.
fn paint_line(
    c: &mut Canvas,
    readings: &[Heat],
    pick: fn(&Heat) -> Option<f32>,
    tint: &dyn Fn(f32) -> Color32,
    width: f32,
    point: &dyn Fn(usize, f32) -> Pos2,
) {
    let values: Vec<Option<f32>> = readings.iter().map(pick).collect();
    for (i, value) in values.iter().enumerate() {
        let Some(value) = *value else { continue };
        let next = values.get(i + 1).copied().flatten();
        let previous = i.checked_sub(1).and_then(|p| values[p]);
        match next {
            Some(next) => {
                let stroke = Stroke::new(width, tint((value + next) * 0.5));
                c.add(Shape::line_segment([point(i, value), point(i + 1, next)], stroke));
                if previous.is_some() {
                    c.circle(point(i, value), width * 0.5, tint(value));
                }
            }
            None if previous.is_none() => c.circle(point(i, value), width, tint(value)),
            None => c.circle(point(i, value), width * 0.5, tint(value)),
        }
    }
}

/// The line under the graph: how throttled it is now, and for how long in the last two minutes.
fn summary(readings: &[Heat]) -> (String, Color32) {
    let now = readings.iter().rev().map(|h| h.limit).find(|l| l.is_known()).unwrap_or_default();
    let slowed = HEAT_EVERY * readings.iter().filter(|h| h.limit.throttled()).count() as u32;
    let lead = match now.throttled_words() {
        Some(words) => format!("{words} now"),
        None if slowed.is_zero() && readings.len() >= HEAT_KEPT => {
            return ("Full speed for the last 2 min".into(), color::GREEN);
        }
        None if slowed.is_zero() => return ("Full speed".into(), color::GREEN),
        None => "Full speed now".into(),
    };
    let tint = if now == Limit::Pressure(Pressure::Critical) {
        color::RED
    } else if now.throttled() {
        color::YELLOW
    } else {
        color::GREEN
    };
    let whole = HEAT_EVERY * HEAT_KEPT as u32;
    let rest = if slowed >= whole {
        "slowed the whole 2 min".to_owned()
    } else if readings.len() < HEAT_KEPT {
        format!("slowed {} so far", span(slowed.as_secs()))
    } else {
        format!("slowed {} of the last 2 min", span(slowed.as_secs()))
    };
    (format!("{lead} · {rest}"), tint)
}

fn span(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temps(cpu: f32, limit: Limit) -> Heat {
        Heat { cpu: Some(cpu), gpu: Some(cpu - 10.0), limit }
    }

    #[test]
    fn card_only_when_something_is_reported() {
        let mut stats = Snapshot::default();
        assert_eq!(height(&stats), 0.0);
        stats.heat = vec![Heat::default(); 3];
        assert_eq!(height(&stats), 0.0, "readings with nothing in them make no card");
        stats.heat = vec![Heat { limit: Limit::Speed(1.0), ..Heat::default() }];
        assert_eq!(graph(&stats.heat), Some(Graph::Speed));
        stats.heat = vec![temps(60.0, Limit::Unknown)];
        assert_eq!(graph(&stats.heat), Some(Graph::Temperature));
        let bare = height(&stats);
        stats.heat = vec![temps(60.0, Limit::Pressure(Pressure::Nominal))];
        assert!(height(&stats) > bare, "a known speed limit adds the line under the graph");
    }

    #[test]
    fn summary_says_how_throttled() {
        let calm = vec![temps(60.0, Limit::Speed(1.0)); HEAT_KEPT];
        assert_eq!(summary(&calm).0, "Full speed for the last 2 min");
        assert_eq!(summary(&calm[..3]).0, "Full speed");
        let mut hot = calm.clone();
        for h in &mut hot[30..53] {
            h.limit = Limit::Speed(0.78);
        }
        assert_eq!(summary(&hot), ("Full speed now · slowed 46 s of the last 2 min".into(), color::GREEN));
        hot[HEAT_KEPT - 1].limit = Limit::Speed(0.78);
        assert_eq!(summary(&hot), ("Throttled 22% now · slowed 48 s of the last 2 min".into(), color::YELLOW));
        let mac = vec![temps(90.0, Limit::Pressure(Pressure::Heavy)); HEAT_KEPT];
        assert_eq!(summary(&mac).0, "Throttled a lot now · slowed the whole 2 min");
    }

    #[test]
    fn early_summary_does_not_claim_two_minutes() {
        let mut early = vec![temps(60.0, Limit::Speed(1.0)); 5];
        early[1].limit = Limit::Speed(0.7);
        early[4].limit = Limit::Speed(0.7);
        assert_eq!(summary(&early).0, "Throttled 30% now · slowed 4 s so far");
        early[4].limit = Limit::Speed(1.0);
        assert_eq!(summary(&early).0, "Full speed now · slowed 2 s so far");
        let all = vec![temps(90.0, Limit::Pressure(Pressure::Heavy)); 3];
        assert_eq!(summary(&all).0, "Throttled a lot now · slowed 6 s so far");
        assert!(!summary(&all).0.contains("  "), "one space around the dot");
    }

    #[test]
    fn card_opens_and_closes_without_a_jump() {
        let now = Instant::now();
        let mut stats = Snapshot::default();
        let mut card = HeatCard::default();
        card.follow(&stats, now, 1.0 / 60.0);
        assert_eq!((card.height(), card.is_animating()), (0.0, false));
        stats.heat = vec![temps(60.0, Limit::Unknown)];
        let wanted = height(&stats);
        let mut seen = vec![];
        for frame in 1..=240u32 {
            card.follow(&stats, now + Duration::from_millis(16 * u64::from(frame)), 1.0 / 60.0);
            seen.push(card.height());
        }
        assert!(seen[0] > 0.0 && seen[0] < wanted * 0.5, "the first frame only starts to open: {}", seen[0]);
        assert!(seen.windows(2).all(|pair| pair[1] >= pair[0]), "it only grows");
        assert!((card.height() - wanted).abs() < 0.5 && !card.is_animating(), "and settles on the card's room");
        // The speed limit arrives: the line under the graph glides in instead of jumping 14 pt.
        stats.heat = vec![temps(60.0, Limit::Speed(1.0))];
        let taller = height(&stats);
        assert!(taller > wanted);
        card.follow(&stats, now + Duration::from_millis(16 * 241), 1.0 / 60.0);
        assert!(card.height() < taller && card.height() >= wanted, "{}", card.height());
    }

    #[test]
    fn card_seen_again_after_a_while_shows_as_it_is() {
        let now = Instant::now();
        let mut card = HeatCard::default();
        card.follow(&Snapshot::default(), now, 1.0 / 60.0);
        let stats = Snapshot { heat: vec![temps(60.0, Limit::Unknown)], ..Snapshot::default() };
        card.follow(&stats, now + Duration::from_secs(30), 1.0 / 60.0);
        assert_eq!(card.height(), height(&stats), "the page was not on screen, so there is nothing to animate");
        assert!(!card.is_animating());
    }

    #[test]
    fn speed_graph_keeps_its_line_and_label_inside() {
        let chart = Rect::from_min_size(Pos2::ZERO, vec2(300.0, CHART_H));
        let full = speed_y(chart, 1.0);
        assert!(full >= chart.top() + SPEED_ABOVE - 0.01, "the 100% line is below the top edge, not on it");
        assert!(full - 6.0 - 6.0 >= chart.top() - 6.0, "so its label, 6 pt above the line, stays inside the chart");
        assert!(speed_y(chart, 0.0) <= chart.bottom() - SPEED_BELOW + 0.01);
        assert_eq!((speed_y(chart, 2.0), speed_y(chart, -1.0)), (full, speed_y(chart, 0.0)), "clamped");
    }

    #[test]
    fn spans_read_naturally() {
        assert_eq!(span(46), "46 s");
        assert_eq!(span(60), "1 min");
        assert_eq!(span(84), "1 min 24 s");
    }

    #[test]
    fn newest_reading_sits_at_the_right_edge() {
        let chart = Rect::from_min_size(Pos2::ZERO, vec2(118.0, 10.0));
        assert_eq!(x_of(chart, 1, 0), 118.0);
        assert_eq!(x_of(chart, HEAT_KEPT, 0), 0.0);
        assert_eq!(x_of(chart, 3, 1), 116.0);
    }

    #[test]
    fn heat_warms_from_green_to_red() {
        assert_eq!(heat_color(40.0), color::GREEN);
        assert_eq!(heat_color(75.0), color::YELLOW);
        assert_eq!(heat_color(100.0), color::RED);
    }
}
