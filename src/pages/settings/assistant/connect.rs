//! "Add notchbase to your AIs": one row with a count that unfolds into a line per AI client, and the one action that
//! adds notchbase to all of them. It only draws what the app gives it (`ConnectView`) and asks for work with
//! `Action::Connect`; the installer runs on a worker thread in the app.

mod words;

use std::time::Instant;

use egui::{Align2, Id, Pos2, Rect, Sense, Shape, pos2, vec2};

use super::super::rows::{INTERACTIVE_FROM, PILL_H, ROW_H, card_of, pill_width};
use crate::bridge::{Action, Connect, ConnectView};
use crate::pages::PageCtx;
use crate::ui::buttons;
use crate::ui::canvas::{Canvas, fade};
use crate::ui::color::{GREEN, RED, YELLOW, label, secondary_label, white};
use crate::ui::glass::{self, Glass};
use crate::ui::glyph::{self, Glyph};
use crate::ui::handover::Handover;
use crate::ui::list::{INSET, Lines, TEXT_GAP, two_lines};
use crate::ui::rows::{self, Rows};
use crate::ui::spring::{Spring, UNIT_PRECISION};
use crate::ui::{controls, font, motion};
pub(in crate::pages::settings) use words::TITLE;
use words::{Line, Mark};

/// Where a reason starts under a client's two lines, and what is left under it.
const REASON_TOP: f32 = 41.0;
const REASON_BOTTOM: f32 = 9.0;
const REASON_ROWS: usize = 3;
const FAILED_PAD: f32 = 11.0;
const FAILED_INDENT: f32 = 12.0;
const FOOTER_H: f32 = 38.0;
const MARK: f32 = 12.0;
const DOT: f32 = 3.0;
const CHEVRON: f32 = 10.0;
const CHEVRON_GAP: f32 = 10.0;
/// How far words slide as one line gives way to the next.
const SLIDE: f32 = 8.0;
const RING: f32 = 13.0;
const RING_W: f32 = 1.6;
const RING_ARC: f32 = 0.28;
const RING_STEPS: usize = 14;
const SPIN_SECONDS: f32 = 0.9;
/// Where the hover button of a client sits from its mark.
const OWN_GAP: f32 = 12.0;

/// How much of a row must show before it's painted, so what is painted has ink to measure.
const MIN_INK: f32 = 0.1;

const FAILED: &str = "~failed";
const REMOVE: &str = "~remove";

/// A line of the unfolded list, with the height it takes in full.
#[derive(Clone, Debug)]
struct Laid {
    what: What,
    height: f32,
}

#[derive(Clone, Debug)]
enum What {
    /// The whole run couldn't start, in a sentence.
    Failed(String),
    Client {
        id: &'static str,
        name: &'static str,
        line: Line,
    },
    /// The quiet Remove, when the main action is something else.
    Remove,
}

/// Words that give way to others by sliding and fading, so a changed line never swaps in one frame.
#[derive(Default)]
struct Words {
    shown: String,
    handover: Handover<String>,
}

impl Words {
    fn follow(&mut self, text: &str, now: Instant) {
        if self.shown == text {
            return;
        }
        let before = std::mem::replace(&mut self.shown, text.to_owned());
        if !before.is_empty() {
            self.handover.hand_over(before, 1.0, now);
        }
    }

    /// The words leaving and the words arriving, each with how much shows and how far it is from home, from -1 to 1.
    fn parts(&self, now: Instant) -> Vec<(&str, f32, f32)> {
        let mut parts = Vec::new();
        if let Some((old, part)) = self.handover.leaving(now) {
            parts.push((old.as_str(), part.alpha, part.shift));
        }
        let part = self.handover.arriving(now);
        parts.push((self.shown.as_str(), part.alpha, part.shift));
        parts
    }

    fn is_moving(&self, now: Instant) -> bool {
        self.handover.is_moving(now)
    }
}

pub(in crate::pages::settings) struct Section {
    open: bool,
    /// Whether the look at the clients was asked for since Settings › Assistant opened.
    asked: bool,
    /// The last report seen, so only a new one opens the list.
    seen: u64,
    laid_once: bool,
    rows: Rows<&'static str, Laid>,
    /// 0 folded, 1 unfolded.
    unfolded: Spring,
    pill_width: Spring,
    detail: Words,
    action: Words,
    spin: f32,
    /// Whether the last frame had something running, so the page keeps drawing while it does.
    working: bool,
    moving: bool,
}

impl Default for Section {
    fn default() -> Self {
        Self {
            open: false,
            asked: false,
            seen: 0,
            laid_once: false,
            rows: Rows::default(),
            unfolded: Spring::new(0.0, motion::SMOOTH, UNIT_PRECISION),
            pill_width: Spring::new(0.0, motion::SMOOTH, 0.05),
            detail: Words::default(),
            action: Words::default(),
            spin: 0.0,
            working: false,
            moving: false,
        }
    }
}

impl Section {
    /// Settings › Assistant is opening: look at the clients again when it draws, and start folded.
    pub(in crate::pages::settings) fn opening(&mut self) {
        *self = Self::default();
    }

    /// Unfolds the list, for a preview.
    pub(in crate::pages::settings) fn unfold(&mut self) {
        self.open = true;
        self.unfolded.snap_to(1.0);
    }

    pub(in crate::pages::settings) fn is_animating(&self) -> bool {
        self.working || self.moving || self.rows.is_animating() || !self.unfolded.is_settled()
    }

    /// The card's height now: the row and whatever of the list is showing. Before the first frame has laid the list
    /// out, a list that starts unfolded counts in full, so a page that scrolls to its end knows how far that is.
    pub(in crate::pages::settings) fn height(&self, view: &ConnectView, canvas: &Canvas, width: f32) -> f32 {
        if self.laid_once {
            return ROW_H + self.rows.iter().map(|(_, laid, shown)| laid.height * shown).sum::<f32>();
        }
        ROW_H + self.items(view, canvas, width).iter().map(|(_, laid)| laid.height).sum::<f32>()
    }

    pub(in crate::pages::settings) fn ui(
        &mut self,
        ctx: &mut PageCtx<'_>,
        top: f32,
        view: &ConnectView,
        actions: &mut Vec<Action>,
    ) {
        let live = ctx.alpha > INTERACTIVE_FROM;
        self.unfolded.step(ctx.dt);
        self.pill_width.step(ctx.dt);
        self.watch(view, actions);
        self.follow(view, ctx.canvas, ctx.rect.width(), live, ctx.dt);
        let listed: Vec<(&'static str, Laid, f32)> =
            self.rows.iter().map(|(key, laid, shown)| (*key, laid.clone(), shown)).collect();
        let mut heights = vec![ROW_H];
        heights.extend(listed.iter().map(|(_, laid, shown)| laid.height * shown));
        let rects = card_of(ctx, top, &heights);
        self.header(ctx, rects[0], view, live, actions);
        for ((_, laid, shown), rect) in listed.iter().zip(rects.iter().skip(1)) {
            // A row that hasn't grown enough to show draws nothing, rather than shapes with no ink to measure.
            if rows::alpha(*shown) < MIN_INK {
                continue;
            }
            let whole = Rect::from_min_size(rect.min, vec2(rect.width(), laid.height));
            let mark = ctx.canvas.mark();
            let ready = live && *shown > 0.99 && view.busy.is_none();
            match &laid.what {
                What::Failed(why) => failed(ctx, whole, why),
                What::Client { id, name, line } => client(ctx, whole, (id, name, line), ready, actions),
                What::Remove => footer(ctx, whole, ready, actions),
            }
            rows::reveal(ctx.canvas, mark, *rect, *shown);
        }
    }

    /// Asks for the first look, and opens the list for a run that left something to read.
    fn watch(&mut self, view: &ConnectView, actions: &mut Vec<Action>) {
        if !self.asked {
            self.asked = true;
            actions.push(Action::Connect(Connect::Scan));
        }
        let Some(report) = view.report.as_ref().filter(|report| report.serial != self.seen) else { return };
        self.seen = report.serial;
        let told = report.outcomes.iter().any(|outcome| outcome.result.is_err() || outcome.approvals.is_err());
        if told && !self.open {
            self.open = true;
            self.unfolded.animate_to(1.0, motion::SMOOTH);
        }
    }

    /// Takes the lines the list is made of now, so the ones that come and go grow and fold in place.
    fn follow(&mut self, view: &ConnectView, canvas: &Canvas, width: f32, live: bool, dt: f32) {
        let items = self.items(view, canvas, width);
        self.rows.follow(items, live && self.laid_once);
        self.laid_once = true;
        self.rows.step(dt);
    }

    /// The lines under the row, with the height each takes in full.
    fn items(&self, view: &ConnectView, canvas: &Canvas, width: f32) -> Vec<(&'static str, Laid)> {
        let mut items: Vec<(&'static str, Laid)> = Vec::new();
        if let Some(why) = view.report.as_ref().and_then(|report| report.failed.clone()) {
            let height = failed_height(canvas, &why, width);
            items.push((FAILED, Laid { what: What::Failed(why), height }));
        }
        if self.open {
            for client in words::installed(view) {
                let line = words::line(client, view.outcome(client.id));
                let height = client_height(canvas, line.reason.as_deref(), width);
                let what = What::Client { id: client.id, name: client.name, line };
                items.push((client.id, Laid { what, height }));
            }
            if words::plan(view).quiet_remove {
                items.push((REMOVE, Laid { what: What::Remove, height: FOOTER_H }));
            }
        }
        items
    }

    fn header(&mut self, ctx: &mut PageCtx<'_>, rect: Rect, view: &ConnectView, live: bool, actions: &mut Vec<Action>) {
        let plan = words::plan(view);
        let busy = view.busy.is_some();
        let openable = words::installed(view).next().is_some();
        let center_y = rect.center().y;
        let id = Id::new("notchbase.settings.connect");
        let response = ctx.ui.interact(rect, id, if live && openable { Sense::click() } else { Sense::hover() });
        let hover = controls::animate(ctx.ui, id.with("hover"), live && openable && response.hovered());
        controls::row_highlight(ctx.canvas, rect.shrink(3.0), hover);

        // The chevron turns over as the list unfolds, so it is one glyph fading into the other.
        let mut right = rect.right() - INSET;
        if openable {
            let at = pos2(right - CHEVRON * 0.5, center_y);
            let open = self.unfolded.value.clamp(0.0, 1.0);
            for (glyph, alpha) in [(Glyph::ChevronDown, 1.0 - open), (Glyph::ChevronUp, open)] {
                if inked(alpha) {
                    glyph::paint(ctx.canvas, glyph, at, CHEVRON, secondary_label().gamma_multiply(alpha));
                }
            }
            right -= CHEVRON + CHEVRON_GAP;
        }

        // The pill keeps the words of the action that was last on offer while it fades, so it never goes blank.
        if let Some(offer) = plan.primary {
            self.action.follow(offer.label(), ctx.now);
        }
        let offered = controls::animate(ctx.ui, id.with("offered"), plan.primary.is_some());
        let working = controls::animate(ctx.ui, id.with("working"), busy);
        self.working = busy || working > 0.0;
        if self.working {
            self.spin = (self.spin + ctx.dt / SPIN_SECONDS).fract();
        }
        let pill = self.pill(ctx, (right, center_y), (offered, working), (live && !busy && plan.primary.is_some(), id));
        if pill.clicked {
            if let Some(offer) = plan.primary {
                actions.push(Action::Connect(offer.ask()));
            }
        } else if response.clicked() && openable && !pill.over {
            self.open = !self.open;
            self.unfolded.animate_to(if self.open { 1.0 } else { 0.0 }, motion::SMOOTH);
        }

        // The words, with the count handing over to what is happening and to what was done.
        self.detail.follow(&words::detail(view), ctx.now);
        self.moving = self.detail.is_moving(ctx.now) || self.action.is_moving(ctx.now);
        let left = rect.left() + INSET;
        let room = (pill.left.unwrap_or(right) - TEXT_GAP - left).max(0.0);
        ctx.canvas.text(pos2(left, center_y - 8.0), Align2::LEFT_CENTER, words::TITLE, font::body(), label());
        for (text, alpha, shift) in self.detail.parts(ctx.now).into_iter().filter(|(_, alpha, _)| inked(*alpha)) {
            let said = controls::truncate(ctx.canvas, text, font::caption(), room);
            let at = pos2(left + shift * SLIDE, center_y + 8.0);
            ctx.canvas.text(at, Align2::LEFT_CENTER, said, font::caption(), secondary_label().gamma_multiply(alpha));
        }
    }

    /// The main action, as a glass pill that turns into a spinner while it runs.
    fn pill(
        &mut self,
        ctx: &mut PageCtx<'_>,
        (right, center_y): (f32, f32),
        (offered, working): (f32, f32),
        (live, id): (bool, Id),
    ) -> Pill {
        let id = id.with("action");
        let target = pill_width(ctx.canvas, &self.action.shown);
        if self.pill_width.value <= 0.0 {
            self.pill_width.snap_to(target);
        }
        self.pill_width.animate_to(target, motion::SMOOTH);
        if !inked(offered) {
            return Pill { left: None, clicked: false, over: false };
        }
        let width = self.pill_width.value;
        let rect = Rect::from_min_size(pos2(right - width, center_y - PILL_H * 0.5), vec2(width, PILL_H));
        let response = ctx.ui.interact(rect, id, if live { Sense::click() } else { Sense::hover() });
        let hover = controls::animate(ctx.ui, id.with("hover"), live && response.hovered());
        let mark = ctx.canvas.mark();
        glass::paint(ctx.canvas, rect, PILL_H * 0.5, Glass::lerp(Glass::CONTROL, Glass::TILE_HOVER, hover));
        for (text, alpha, shift) in self.action.parts(ctx.now) {
            let shown = alpha * (1.0 - working);
            if !inked(shown) {
                continue;
            }
            let tint = label().gamma_multiply(shown);
            ctx.canvas.text(
                rect.center() + vec2(shift * SLIDE, 0.0),
                Align2::CENTER_CENTER,
                text,
                font::callout(),
                tint,
            );
        }
        if inked(working) {
            spinner(ctx.canvas, rect.center(), self.spin, working);
        }
        for shape in ctx.canvas.since(mark) {
            fade(shape, offered);
        }
        Pill { left: Some(rect.left()), clicked: live && response.clicked(), over: response.hovered() }
    }
}

struct Pill {
    left: Option<f32>,
    clicked: bool,
    /// The pointer is on it, so the click isn't the row's.
    over: bool,
}

fn spinner(canvas: &mut Canvas, center: Pos2, phase: f32, shown: f32) {
    let radius = (RING - RING_W) * 0.5;
    canvas.ring(center, radius, egui::Stroke::new(RING_W, white(0.2 * shown)));
    let tau = std::f32::consts::TAU;
    let start = -std::f32::consts::FRAC_PI_2 + phase * tau;
    let arc = (0..=RING_STEPS).map(|step| {
        let angle = start + RING_ARC * tau * step as f32 / RING_STEPS as f32;
        center + vec2(angle.cos(), angle.sin()) * radius
    });
    canvas.add(Shape::line(arc.collect(), egui::Stroke::new(RING_W, label().gamma_multiply(shown))));
}

/// Whether something faded to `alpha` leaves any ink. Shapes with none have no bounds, which the panel's edge fade
/// can't measure, so they aren't painted.
fn inked(alpha: f32) -> bool {
    alpha > 0.02
}

/// The room a line's text has, either side of the row's inset.
fn text_width(width: f32) -> f32 {
    (width - 2.0 * INSET).max(1.0)
}

/// A client's row: two lines, plus its reason when it has one. One function for both the height and the paint, so
/// the list is always as tall as what is in it.
fn client_height(canvas: &Canvas, reason: Option<&str>, width: f32) -> f32 {
    match reason {
        None => ROW_H,
        Some(reason) => {
            let galley = canvas.clamped(reason, font::caption(), secondary_label(), text_width(width), REASON_ROWS);
            REASON_TOP + galley.size().y + REASON_BOTTOM
        }
    }
}

fn failed_height(canvas: &Canvas, why: &str, width: f32) -> f32 {
    let galley =
        canvas.clamped(why, font::caption(), secondary_label(), text_width(width) - FAILED_INDENT, REASON_ROWS);
    (galley.size().y + 2.0 * FAILED_PAD).max(FOOTER_H)
}

fn failed(ctx: &mut PageCtx<'_>, rect: Rect, why: &str) {
    let left = rect.left() + INSET;
    let galley = ctx.canvas.clamped(
        why,
        font::caption(),
        secondary_label(),
        text_width(rect.width()) - FAILED_INDENT,
        REASON_ROWS,
    );
    let top = rect.top() + FAILED_PAD;
    ctx.canvas.circle(pos2(left + DOT, top + galley.rows.first().map_or(6.0, |row| row.height()) * 0.5), DOT, RED);
    ctx.canvas.add(Shape::galley(pos2(left + FAILED_INDENT, top), galley, secondary_label()));
}

fn footer(ctx: &mut PageCtx<'_>, rect: Rect, live: bool, actions: &mut Vec<Action>) {
    let id = Id::new("notchbase.settings.connect.remove");
    let row = Rect::from_min_max(pos2(rect.left() + INSET, rect.top()), pos2(rect.right(), rect.top() + FOOTER_H));
    if buttons::link(ctx.ui, ctx.canvas, row, id, "Remove from all", rect.right() - INSET, live) {
        actions.push(Action::Connect(Connect::RemoveAll));
    }
}

fn client(
    ctx: &mut PageCtx<'_>,
    rect: Rect,
    (id, name, line): (&'static str, &'static str, &Line),
    live: bool,
    actions: &mut Vec<Action>,
) {
    let top_row = Rect::from_min_size(rect.min, vec2(rect.width(), ROW_H));
    let center_y = top_row.center().y;
    let row_id = Id::new(("notchbase.settings.connect.client", id));
    let hover = controls::animate(
        ctx.ui,
        row_id.with("hover"),
        live && ctx.ui.interact(top_row, row_id, Sense::hover()).hovered(),
    );
    let at = pos2(rect.right() - INSET - MARK * 0.5, center_y);
    match line.mark {
        Mark::Added => glyph::paint(ctx.canvas, Glyph::Checkmark, at, MARK, GREEN),
        Mark::Off => ctx.canvas.circle(at, DOT, white(0.28)),
        Mark::Old => ctx.canvas.circle(at, DOT, YELLOW),
        Mark::Problem => ctx.canvas.circle(at, DOT, RED),
    }
    let mut text_right = at.x - MARK * 0.5 - TEXT_GAP;
    if let Some((title, ask)) = line.own.filter(|_| inked(hover)) {
        let right = at.x - MARK * 0.5 - OWN_GAP;
        let width = ctx.canvas.text_width(title, font::callout());
        let mark = ctx.canvas.mark();
        let button = Rect::from_min_size(pos2(right - width, rect.top()), vec2(width, ROW_H));
        if buttons::link(ctx.ui, ctx.canvas, button, row_id.with("own"), title, right, live && hover > 0.5) {
            actions.push(Action::Connect(ask));
        }
        for shape in ctx.canvas.since(mark) {
            fade(shape, hover);
        }
        text_right = right - width - TEXT_GAP;
    }
    two_lines(ctx.canvas, rect.left() + INSET, text_right, center_y, &Lines::new(name, &line.status));
    if let Some(reason) = &line.reason {
        let galley =
            ctx.canvas.clamped(reason, font::caption(), secondary_label(), text_width(rect.width()), REASON_ROWS);
        ctx.canvas.add(Shape::galley(pos2(rect.left() + INSET, rect.top() + REASON_TOP), galley, secondary_label()));
    }
}

#[cfg(test)]
mod tests;
