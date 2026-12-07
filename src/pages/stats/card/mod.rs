//! The usage cards: one for every agent that is switched on and has a plan to read. A card lists the agent's limits
//! with how much of each is used and when it resets, or says in one sentence why there are no numbers. Pressing a card
//! reads every agent's usage again.

mod layout;
mod model;
mod paint;

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::time::{Duration, Instant, SystemTime};

use egui::{Align2, Color32, Id, Pos2, Rect, Response, Sense, pos2, vec2};
use notchbase_usage::UsageSource;

use super::format::Wall;
use super::tone;
use crate::bridge::Action;
use crate::pages::PageCtx;
use crate::stats::Snapshot;
use crate::ui::canvas::{Canvas, scale_about};
use crate::ui::glass::{self, Glass};
use crate::ui::rows::{self, Rows};
use crate::ui::spring::{Spring, SpringConfig, UNIT_PRECISION};
use crate::ui::{color, controls, font, metrics, motion};
use layout::{GAP, LINE_H, MESSAGE_GAP, PAD, TITLE_H, TOP, more_y, note_y, row_rect};
use model::{Body, Line, View, shape, view};

const PLACEHOLDER_W: f32 = 92.0;
const PLACEHOLDER_H: f32 = 8.0;
const TEXT_GAP: f32 = 12.0;
const GLYPH_SIZE: f32 = 11.0;
const GLYPH_INSET: f32 = 5.0;
const GLYPH_SPACE: f32 = 17.0;

const PRESSED_SCALE: f32 = 0.98;
const SPIN_RATE: f32 = 1.2;
const SPIN_SETTLE: SpringConfig = SpringConfig::new(0.6, 1.0);
const PENDING_FOR: Duration = Duration::from_secs(10);
const SHIMMER_PERIOD: f32 = 1.6;
const SHIMMER_STAGGER: f32 = 0.12;
const INTERACTIVE_FROM: f32 = 0.5;
const CARD_INTERACTIVE_FROM: f32 = 0.9;
/// A page that wasn't drawn for this long shows the cards as they are now instead of growing them in.
const AWAY: Duration = Duration::from_millis(500);

pub(super) struct UsageCards {
    rows: Rows<&'static str, UsageSource>,
    /// What `rows` follows, so they are only told when something changed.
    followed: Vec<UsageSource>,
    /// Whether the cards have been drawn yet, until when their height is read from the snapshot.
    ready: bool,
    seen: Option<Instant>,
    bars: HashMap<(&'static str, String), Spring>,
    presses: HashMap<&'static str, Spring>,
    spin: Spring,
    /// The card whose refresh glyph is turning.
    clicked: Option<&'static str>,
    pending_since: Option<Instant>,
    shimmer: f32,
    shimmering: bool,
}

impl Default for UsageCards {
    fn default() -> Self {
        Self {
            rows: Rows::default(),
            followed: Vec::new(),
            ready: false,
            seen: None,
            bars: HashMap::new(),
            presses: HashMap::new(),
            spin: Spring::new(0.0, SPIN_SETTLE, UNIT_PRECISION),
            clicked: None,
            pending_since: None,
            shimmer: 0.0,
            shimmering: false,
        }
    }
}

/// The space above each card.
#[cfg(test)]
pub(super) const SPACE_ABOVE: f32 = GAP;

/// The height of one agent's card.
pub(super) fn height(source: &UsageSource) -> f32 {
    layout::height(shape(source))
}

/// One card, ready to draw: its words and where it is.
struct Prepared {
    id: &'static str,
    view: View,
    accent: Color32,
    height: f32,
    shown: f32,
}

impl UsageCards {
    /// The room the cards take now, with the gap above each. Before they have been drawn, the room they will take.
    pub(super) fn height(&self, stats: &Snapshot) -> f32 {
        if !self.ready {
            return stats.sources.iter().map(|source| GAP + height(source)).sum();
        }
        self.rows.iter().map(|(_, source, shown)| (GAP + height(source)) * shown).sum()
    }

    pub(super) fn is_animating(&self) -> bool {
        self.shimmering
            || self.pending_since.is_some()
            || self.rows.is_animating()
            || self.bars.values().any(|bar| !bar.is_settled())
            || self.presses.values().any(|press| !press.is_settled())
            || !self.spin.is_settled()
    }

    /// Draws the cards from `top` down.
    pub(super) fn ui(&mut self, ctx: &mut PageCtx<'_>, stats: &Snapshot, top: f32) -> Vec<Action> {
        self.follow(stats, ctx.now, ctx.dt);
        if self.pending_since.is_some_and(|t| !stats.sources_refreshing || ctx.now.duration_since(t) >= PENDING_FOR) {
            self.pending_since = None;
        }
        self.spin_step(ctx.dt);
        if self.pending_since.is_none() && self.spin.is_settled() {
            self.clicked = None;
        }

        let now = SystemTime::now();
        let wall = Wall::here(now);
        let cards: Vec<Prepared> = self
            .rows
            .iter()
            .map(|(id, source, shown)| Prepared {
                id,
                view: view(source, now, wall),
                accent: tone::accent(source.id),
                height: height(source),
                shown,
            })
            .collect();
        self.shimmering = cards.iter().any(|card| matches!(card.view.body, Body::Placeholder(_)));
        if self.shimmering {
            self.shimmer = (self.shimmer + ctx.dt) % (SHIMMER_PERIOD * 64.0);
        }

        let (left, width) = (ctx.rect.left(), ctx.rect.width());
        let mut y = top;
        let mut actions = Vec::new();
        for card in &cards {
            let rect = Rect::from_min_size(pos2(left, y + GAP * card.shown), vec2(width, card.height));
            y += (GAP + card.height) * card.shown;
            if rows::alpha(card.shown) <= 0.001 {
                continue;
            }
            let mark = ctx.canvas.mark();
            if self.paint_card(ctx, rect, card) {
                actions.push(Action::RefreshStats);
            }
            let visible = Rect::from_min_size(rect.min, vec2(width, card.height * card.shown));
            rows::reveal(ctx.canvas, mark, visible, card.shown);
        }
        actions
    }

    fn follow(&mut self, stats: &Snapshot, now: Instant, dt: f32) {
        let away = self.seen.is_none_or(|seen| now.saturating_duration_since(seen) > AWAY);
        self.seen = Some(now);
        if away || self.followed != stats.sources {
            let items = stats.sources.iter().map(|source| (source.id, source.clone()));
            self.rows.follow(items, self.ready && !away);
            self.followed.clone_from(&stats.sources);
            let on = |id: &str| stats.sources.iter().any(|source| source.id == id);
            self.bars.retain(|(id, _), _| on(id));
            self.presses.retain(|id, _| on(id));
        }
        if away {
            self.rows.snap();
        }
        self.ready = true;
        self.rows.step(dt);
    }

    fn paint_card(&mut self, ctx: &mut PageCtx<'_>, card: Rect, prepared: &Prepared) -> bool {
        let id = Id::new(("notchbase.stats.usage", prepared.id));
        let live = ctx.alpha >= INTERACTIVE_FROM && prepared.shown >= CARD_INTERACTIVE_FROM;
        let response = live.then(|| ctx.ui.interact(card, id, Sense::click()));
        let hovered = response.as_ref().is_some_and(Response::hovered);
        let down = response.as_ref().is_some_and(Response::is_pointer_button_down_on);
        let clicked = response.as_ref().is_some_and(Response::clicked);
        if clicked {
            self.pending_since = Some(ctx.now);
            self.clicked = Some(prepared.id);
        }
        let hover = controls::animate(ctx.ui, id.with("hover"), hovered);
        let press = self.presses.entry(prepared.id).or_insert_with(|| Spring::new(1.0, motion::PRESS, UNIT_PRECISION));
        press.animate_to(if down { PRESSED_SCALE } else { 1.0 }, motion::PRESS);
        press.step(ctx.dt);
        let press = press.value;
        let spinning = self.clicked == Some(prepared.id) && (self.pending_since.is_some() || !self.spin.is_settled());
        let glyph = controls::animate(ctx.ui, id.with("glyph"), hovered || spinning);

        let mut c = Canvas::new(ctx.ui.painter());
        glass::paint(&mut c, card, metrics::CARD_RADIUS, Glass::lerp(Glass::TILE, Glass::TILE_HOVER, hover));
        self.paint_header(&mut c, card, &prepared.view, glyph);
        match &prepared.view.body {
            Body::Placeholder(rows) => self.paint_placeholders(&mut c, card, *rows),
            Body::Lines { lines, more } => self.paint_lines(&mut c, card, prepared, lines, *more, ctx.dt),
            Body::Message { text, note } => paint_message(&mut c, card, text, *note),
        }
        present(ctx.canvas, c, card.center(), press);
        clicked
    }

    fn spin_step(&mut self, dt: f32) {
        if self.pending_since.is_some() {
            self.spin.value += SPIN_RATE * dt;
            self.spin.velocity = SPIN_RATE;
            self.spin.target = self.spin.value.ceil();
        } else {
            self.spin.step(dt);
        }
    }

    fn paint_header(&self, c: &mut Canvas, card: Rect, view: &View, glyph: f32) {
        let (left, right) = (card.left() + PAD, card.right() - PAD);
        let title_y = card.top() + TOP + TITLE_H * 0.5;
        let title = c.text(pos2(left, title_y), Align2::LEFT_CENTER, view.title, font::headline(), color::label());
        if glyph > 0.01 {
            let color = color::secondary_label().gamma_multiply(glyph);
            paint::refresh_glyph(c, pos2(right - GLYPH_INSET, title_y), GLYPH_SIZE, self.spin.value * TAU, color);
        }
        if let Some(stale) = &view.stale {
            let text_right = right - glyph * GLYPH_SPACE;
            let text = controls::truncate(c, stale, font::caption(), text_right - title.right() - TEXT_GAP);
            c.text(pos2(text_right, title_y), Align2::RIGHT_CENTER, text, font::caption(), color::secondary_label());
        }
    }

    fn paint_placeholders(&self, c: &mut Canvas, card: Rect, rows: usize) {
        let right = card.right() - PAD;
        for slot in 0..rows {
            let row = row_rect(card, slot);
            paint::capsule_track(c, row.bar);
            let phase = ((self.shimmer - SHIMMER_STAGGER * slot as f32) / SHIMMER_PERIOD).rem_euclid(1.0);
            let placeholder = Rect::from_min_size(
                pos2(right - PLACEHOLDER_W, row.line_y - PLACEHOLDER_H * 0.5),
                vec2(PLACEHOLDER_W, PLACEHOLDER_H),
            );
            paint::placeholder(c, placeholder, phase);
            paint::shimmer_band(c, row.bar, phase);
        }
    }

    fn paint_lines(&mut self, c: &mut Canvas, card: Rect, prepared: &Prepared, lines: &[Line], more: usize, dt: f32) {
        let right = card.right() - PAD;
        for (slot, line) in lines.iter().enumerate() {
            let row = row_rect(card, slot);
            let label = c.text(
                pos2(card.left() + PAD, row.line_y),
                Align2::LEFT_CENTER,
                &line.label,
                font::callout(),
                color::label(),
            );
            paint::capsule_track(c, row.bar);
            let bar = self
                .bars
                .entry((prepared.id, line.key.clone()))
                .or_insert_with(|| Spring::new(0.0, motion::VALUE, UNIT_PRECISION));
            bar.animate_to(line.share, motion::VALUE);
            bar.step(dt);
            let caption = controls::truncate(c, &line.caption, font::figures(11.0), right - label.right() - TEXT_GAP);
            c.text(
                pos2(right, row.line_y),
                Align2::RIGHT_CENTER,
                caption,
                font::figures(11.0),
                color::secondary_label(),
            );
            let used = bar.value.clamp(0.0, 1.0);
            paint::capsule_fill(c, row.bar, used, tone::warm(prepared.accent, used));
        }
        if more > 0 {
            let y = more_y(card, lines.len());
            c.text(
                pos2(card.left() + PAD, y),
                Align2::LEFT_CENTER,
                format!("and {more} more"),
                font::caption(),
                color::tertiary_label(),
            );
        }
    }
}

fn paint_message(c: &mut Canvas, card: Rect, message: &str, note: Option<&str>) {
    let (left, right) = (card.left() + PAD, card.right() - PAD);
    let y = card.top() + TOP + TITLE_H + MESSAGE_GAP + LINE_H * 0.5;
    let message = controls::truncate(c, message, font::callout(), right - left);
    c.text(pos2(left, y), Align2::LEFT_CENTER, message, font::callout(), color::secondary_label());
    if let Some(note) = note {
        let note = controls::truncate(c, note, font::caption(), right - left);
        c.text(pos2(left, note_y(card)), Align2::LEFT_CENTER, note, font::caption(), color::tertiary_label());
    }
}

fn present(canvas: &mut Canvas, card: Canvas, center: Pos2, press: f32) {
    let transform = scale_about(center, press);
    for mut shape in card.shapes {
        if press != 1.0 {
            shape.transform(transform);
        }
        canvas.add(shape);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_cards_are_still() {
        assert!(!UsageCards::default().is_animating());
    }
}
