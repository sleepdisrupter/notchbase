//! The menus that open beside the list. Resting on an icon opens its menu, and resting on an entry with a submenu
//! opens that one beside the first, as in the menu bar.

use std::sync::Arc;

use egui::epaint::{Shadow, StrokeKind};
use egui::{Align2, Color32, Galley, Id, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2};

use crate::bridge::{Action, MenuBarView, MenuEntry, MenuItem, Tick};
use crate::ui::canvas::Canvas;
use crate::ui::color::{self, label, secondary_label, tertiary_label, white};
use crate::ui::glyph::{self, Glyph};
use crate::ui::spring::{Spring, SpringConfig, UNIT_PRECISION};
use crate::ui::{clearing, controls, erase, font, scroll, trace};

const ENTRY_H: f32 = 26.0;
/// What each line of a title after its first adds.
const TITLE_LINE_H: f32 = 16.0;
const TITLE_LINES: usize = 4;
const LINE_H: f32 = 9.0;
const PAD: f32 = 6.0;
const INSET: f32 = 10.0;
const TICK: f32 = 10.0;
const TICK_ROOM: f32 = 16.0;
const ARROW_ROOM: f32 = 12.0;
const CHEVRON: f32 = 9.0;
const TRAIL_GAP: f32 = 14.0;
const WIDTH: std::ops::RangeInclusive<f32> = 130.0..=190.0;
const RADIUS: f32 = 14.0;
/// Between the panel and a menu, and between a menu and its submenu.
const GAP: f32 = 4.0;
const EDGE: f32 = 8.0;
const OPENS: SpringConfig = SpringConfig::new(0.16, 1.0);
const SLIDE: f32 = 6.0;
const OPEN_ENOUGH: f32 = 0.3;
/// How long the pointer has to stay on another row before the open menu gives way to that row's: long enough to
/// cross a few rows on the way to the menu.
const GIVES_WAY_AFTER: f32 = 0.16;
const SCROLL_STEP: f32 = 1.0;

/// A row that has a menu to open, or none, and how far out it is: the list is 0, its menus are 1.
#[derive(Clone, Copy, PartialEq)]
struct Aim {
    depth: usize,
    id: Option<u64>,
}

struct Menu {
    id: u64,
    shown: Spring,
    scroll: f32,
    rect: Rect,
}

#[derive(Default)]
pub(super) struct SideMenus {
    /// The open menu, then its open submenu, and so on.
    open: Vec<Menu>,
    /// The row under the pointer that the open menus don't belong to, and for how long.
    aim: Option<(Aim, f32)>,
    pointed: bool,
}

impl SideMenus {
    pub(super) fn is_animating(&self) -> bool {
        self.aim.is_some() || self.open.iter().any(|menu| !menu.shown.is_settled())
    }

    pub(super) fn outlines(&self) -> impl Iterator<Item = Vec<Pos2>> {
        self.open.iter().filter(|menu| menu.rect.is_positive() && menu.shown.value > OPEN_ENOUGH).map(|menu| {
            let slid = vec2(SLIDE * (1.0 - menu.shown.value), 0.0);
            trace::rounded_rect_loop(menu.rect.translate(slid), RADIUS)
        })
    }

    pub(super) fn close(&mut self) {
        self.open.clear();
        self.aim = None;
    }

    pub(super) fn is_open(&self, id: u64) -> bool {
        self.open.iter().any(|menu| menu.id == id)
    }

    /// Where the open menus are, with the gap beside each so the pointer can cross it.
    pub(super) fn holds(&self, at: Pos2) -> bool {
        self.open.iter().any(|menu| menu.rect.expand(GAP + 2.0).contains(at))
    }

    /// Opens a row's menu, in place of whatever was open that far out.
    pub(super) fn open(&mut self, depth: usize, id: u64) {
        self.aim = None;
        if self.open.get(depth).is_some_and(|menu| menu.id == id) {
            return;
        }
        self.open.truncate(depth);
        let mut shown = Spring::new(0.0, OPENS, UNIT_PRECISION);
        shown.animate_to(1.0, OPENS);
        self.open.push(Menu { id, shown, scroll: 0.0, rect: Rect::NOTHING });
    }

    /// The pointer is on a row `depth` out, which has a menu if there is an `id`.
    pub(super) fn point_at(&mut self, depth: usize, id: Option<u64>, dt: f32) {
        self.pointed = true;
        let Some(open) = self.open.get(depth) else {
            if let Some(id) = id {
                self.open(depth, id);
            }
            self.aim = None;
            return;
        };
        if Some(open.id) == id {
            self.aim = None;
            return;
        }
        let aim = Aim { depth, id };
        let waited = self.aim.filter(|(before, _)| *before == aim).map_or(0.0, |(_, waited)| waited + dt);
        if waited < GIVES_WAY_AFTER {
            self.aim = Some((aim, waited));
            return;
        }
        self.aim = None;
        match id {
            Some(id) => self.open(depth, id),
            None => self.open.truncate(depth),
        }
    }

    /// Draws the open menus to the left of `list`, each level with the row it belongs to in `rows`.
    pub(super) fn ui(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        view: &MenuBarView,
        (list, rows): (Rect, &[(u64, Rect)]),
        dt: f32,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut row =
            self.open.first().and_then(|menu| rows.iter().find(|(id, _)| *id == menu.id)).map(|(_, row)| *row);
        let mut entries = self.open.first().and_then(|menu| view.extras.iter().find(|extra| extra.id == menu.id));
        let mut listed: Option<&[MenuEntry]> = entries.take().map(|extra| extra.entries.as_slice());
        let (mut beside, mut depth) = (list, 0);
        while depth < self.open.len() {
            // An icon that went, or a menu that changed, takes its open menus with it.
            let (Some(from), Some(here)) = (row, listed.filter(|entries| !entries.is_empty())) else {
                self.open.truncate(depth);
                break;
            };
            let sheet = Sheet::new(painter, here);
            let rect = sheet.beside(beside, from.top(), painter.clip_rect());
            self.open[depth].rect = rect;
            self.open[depth].shown.step(dt);
            let (under, pressed) = self.menu(ui, painter, &sheet, depth, dt);
            actions.extend(pressed.map(Action::PressMenuEntry));
            row = under;
            listed = self.open.get(depth + 1).and_then(|menu| submenu(here, menu.id));
            beside = rect;
            depth += 1;
        }
        if !std::mem::take(&mut self.pointed) {
            self.aim = None;
        }
        actions
    }

    /// One menu. Says where the entry whose submenu is open is, and which entry was pressed.
    fn menu(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        sheet: &Sheet<'_>,
        depth: usize,
        dt: f32,
    ) -> (Option<Rect>, Option<u64>) {
        let (id, rect) = (self.open[depth].id, self.open[depth].rect);
        let shown = self.open[depth].shown.value.clamp(0.0, 1.0);
        let next = self.open.get(depth + 1).map(|menu| menu.id);
        let live = shown > OPEN_ENOUGH;
        // Takes the pointer from whatever is under the menu.
        ui.interact(rect, Id::new(("notchbase.menu-bar.menu", id)), Sense::click());
        let spare = (sheet.height - rect.height()).max(0.0);
        if spare > 0.0 && ui.rect_contains_pointer(rect) {
            let moved = scroll::read(ui).down() * SCROLL_STEP;
            self.open[depth].scroll = (self.open[depth].scroll - moved).clamp(0.0, spare);
        }
        let scrolled = self.open[depth].scroll.min(spare);

        let mut back = Canvas::new(painter);
        back.rect(rect, RADIUS, Color32::BLACK);
        if crate::platform::BLURS_BEHIND {
            back.shapes.extend(clearing::rounded(rect, RADIUS).map(erase::hole));
        }
        // Over the glass too, as the panel's is, so both are as dark.
        let shade = Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(115) };
        back.add(shade.as_shape(rect, RADIUS));
        let edge = Stroke::new(1.0, white(0.1));
        back.add(Shape::Rect(egui::epaint::RectShape::stroke(rect, RADIUS, edge, StrokeKind::Inside)));

        let mut canvas = Canvas::new(painter);
        let mut top = rect.top() + PAD - scrolled;
        let (mut under, mut pressed) = (None, None);
        for line in &sheet.lines {
            let row = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), line.height));
            top += line.height;
            let Some((item, title)) = &line.item else {
                let (from, to) = (row.left() + INSET, row.right() - INSET);
                let y = row.center().y;
                canvas.rect(Rect::from_min_max(pos2(from, y - 0.5), pos2(to, y + 0.5)), 0.0, white(0.08));
                continue;
            };
            let seen = row.intersect(rect.shrink2(vec2(0.0, 1.0)));
            let folds = !item.entries.is_empty();
            let id = Id::new(("notchbase.menu-bar.entry", item.id));
            let on = live && seen.is_positive();
            let response = (on && item.enabled).then(|| ui.interact(seen, id, Sense::click()));
            let hovered = response.as_ref().is_some_and(Response::hovered);
            let greyed = || on && !item.enabled && ui.interact(seen, id.with("greyed"), Sense::hover()).hovered();
            if hovered || greyed() {
                self.point_at(depth + 1, folds.then_some(item.id), dt);
            }
            let lit = if next == Some(item.id) { 1.0 } else { controls::animate(ui, id.with("hover"), hovered) };
            entry(&mut canvas, row, item, title, (sheet.ticks, lit));
            if response.is_some_and(|response| response.clicked()) {
                if folds {
                    self.open(depth + 1, item.id);
                } else {
                    pressed = Some(item.id);
                }
            }
            // Asked last, as the pointer may just have opened it.
            if self.open.get(depth + 1).is_some_and(|menu| menu.id == item.id) {
                under = Some(row);
            }
        }
        for (glyph, more, y) in [
            (Glyph::ChevronUp, scrolled > 1.0, rect.top() + PAD),
            (Glyph::ChevronDown, scrolled < spare - 1.0, rect.bottom() - PAD),
        ] {
            if more {
                glyph::paint(&mut back, glyph, pos2(rect.center().x, y), CHEVRON, secondary_label());
            }
        }
        let offset = vec2(SLIDE * (1.0 - shown), 0.0);
        back.paint(painter, rect.right_top(), 1.0, offset, shown);
        // The entries stop short of an arrow that says there are more.
        let mut window = rect.shrink(1.0);
        window.min.y += if scrolled > 1.0 { ARROW_ROOM } else { 0.0 };
        window.max.y -= if scrolled < spare - 1.0 { ARROW_ROOM } else { 0.0 };
        canvas.paint(&painter.with_clip_rect(window), rect.right_top(), 1.0, offset, shown);
        (under, pressed)
    }
}

fn submenu(entries: &[MenuEntry], id: u64) -> Option<&[MenuEntry]> {
    entries.iter().find_map(|entry| match entry {
        MenuEntry::Item(item) if item.id == id => Some(item.entries.as_slice()),
        _ => None,
    })
}

/// A menu laid out: how wide it is, and how tall each line.
struct Sheet<'a> {
    lines: Vec<Line<'a>>,
    width: f32,
    height: f32,
    ticks: bool,
}

struct Line<'a> {
    /// `None` for a separator.
    item: Option<(&'a MenuItem, Arc<Galley>)>,
    height: f32,
}

impl<'a> Sheet<'a> {
    fn new(painter: &Painter, entries: &'a [MenuEntry]) -> Self {
        let canvas = Canvas::new(painter);
        let items = || {
            entries.iter().filter_map(|entry| match entry {
                MenuEntry::Item(item) => Some(item),
                MenuEntry::Separator => None,
            })
        };
        let ticks = items().any(|item| item.ticked != Tick::No);
        let beside = |item: &MenuItem| 2.0 * INSET + if ticks { TICK_ROOM } else { 0.0 } + trailing(&canvas, item);
        let wanted = |item: &MenuItem| canvas.text_width(item.title.as_str(), font::body()).ceil() + beside(item);
        let width = items().map(wanted).fold(0.0, f32::max).clamp(*WIDTH.start(), *WIDTH.end());
        let lines: Vec<Line<'_>> = entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Separator => Line { item: None, height: LINE_H },
                MenuEntry::Item(item) => {
                    let ink = if item.enabled { label() } else { tertiary_label() };
                    // Cut short, a title might not say which one it is, so it takes the lines it needs.
                    let title =
                        canvas.clamped(item.title.as_str(), font::body(), ink, width - beside(item) + 0.5, TITLE_LINES);
                    let height = ENTRY_H + title.rows.len().saturating_sub(1) as f32 * TITLE_LINE_H;
                    Line { item: Some((item, title)), height }
                }
            })
            .collect();
        let height = lines.iter().map(|line| line.height).sum::<f32>() + 2.0 * PAD;
        Self { lines, width, height, ticks }
    }

    /// To the left of `parent`, its first entry level with `top`, within `bounds`. With no room left on that side it
    /// covers what is on the other.
    fn beside(&self, parent: Rect, top: f32, bounds: Rect) -> Rect {
        let height = self.height.min(bounds.height() - 2.0 * EDGE);
        let top = (top - PAD).min(bounds.bottom() - EDGE - height).max(bounds.top() + EDGE);
        let left = parent.left() - GAP - self.width;
        let left = if left < bounds.left() + EDGE { parent.right() + GAP } else { left };
        Rect::from_min_size(pos2(left.min(bounds.right() - EDGE - self.width), top), vec2(self.width, height))
    }
}

fn trailing(canvas: &Canvas, item: &MenuItem) -> f32 {
    if !item.entries.is_empty() {
        CHEVRON + TRAIL_GAP
    } else if item.keys.is_empty() {
        0.0
    } else {
        canvas.text_width(item.keys.as_str(), font::callout()) + TRAIL_GAP
    }
}

fn entry(canvas: &mut Canvas, row: Rect, item: &MenuItem, title: &Arc<Galley>, (ticks, lit): (bool, f32)) {
    controls::row_highlight(canvas, row.shrink2(vec2(5.0, 0.0)), 1.4 * lit);
    let ink = if item.enabled { label() } else { tertiary_label() };
    let y = row.center().y;
    let left = row.left() + INSET + if ticks { TICK_ROOM } else { 0.0 };
    let tick = match item.ticked {
        Tick::No => None,
        Tick::Yes => Some(Glyph::Checkmark),
        Tick::Partly => Some(Glyph::Minus),
    };
    if let Some(tick) = tick {
        glyph::paint(canvas, tick, pos2(row.left() + INSET + TICK * 0.5, y), TICK, ink);
    }
    let right = row.right() - INSET;
    if !item.entries.is_empty() {
        let ink = color::mix(tertiary_label(), secondary_label(), lit);
        glyph::paint(canvas, Glyph::ChevronRight, pos2(right - CHEVRON * 0.5, y), CHEVRON, ink);
    } else if !item.keys.is_empty() {
        canvas.text(pos2(right, y), Align2::RIGHT_CENTER, item.keys.as_str(), font::callout(), tertiary_label());
    }
    canvas.add(Shape::galley(pos2(left, y - title.size().y * 0.5), Arc::clone(title), ink));
}
