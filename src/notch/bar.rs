//! The menu bar item: a button whose icon is whatever goes first of what's going on, or notchbase's mark. Its menu
//! begins with a row on each of those things.

use std::time::Instant;

use egui::{Align2, Color32, Id, Painter, Pos2, Rect, Sense, Vec2, pos2, vec2};
use notchbase_sdk::protocol::Surface;

use super::Notch;
use super::live::{agents, paint_lane, paint_parts};
use crate::bridge::{Action, Activity, Page, ToolView};
use crate::pages::menu_bar::{EXTRA_H, ICON, INSET, TEXT_LEFT, TRAIL_GAP};
use crate::ui::canvas::Canvas;
use crate::ui::color::{label, white};
use crate::ui::element::{Env, Measure};
use crate::ui::{controls, font};

/// The mark's height, about that of the other menu bar icons.
const MARK: f32 = 14.0;
const COVER: f32 = 16.0;
const COVER_RADIUS: f32 = 4.0;
const SHOWN: f32 = 0.01;

/// The most rows on what's going on.
const MOST: usize = 4;
const CONTROLS_GAP: f32 = 8.0;
const TITLE_LEAST: f32 = 40.0;

/// Something going on, with a row of its own in the menu.
#[derive(Clone)]
pub(super) enum GoingOn {
    Activity(Box<Activity>),
    Song(String),
}

impl Notch {
    /// What the menu says is going on. A download isn't in it, having a card at the foot of every page. The closed
    /// button has room for the first one's icon only.
    pub(super) fn going_on(&self) -> Vec<GoingOn> {
        if self.bar.is_none() {
            return Vec::new();
        }
        let song = self.music.as_ref().filter(|_| self.music_playing()).map(|music| GoingOn::Song(music.title()));
        let activities =
            self.activities.iter().filter(|activity| !matches!(activity, Activity::Lock(_) | Activity::Video(_)));
        activities.cloned().map(Box::new).map(GoingOn::Activity).chain(song).take(MOST).collect()
    }

    pub(super) fn now_ui(
        &mut self,
        ui: &egui::Ui,
        painter: &Painter,
        tools: &[ToolView],
        env: &Env,
        live: bool,
    ) -> (Canvas, Vec<Action>) {
        let mut canvas = Canvas::new(painter);
        let mut actions = Vec::new();
        let list = self.overflow(Page::MenuBar).map_or(self.content_rect(Page::MenuBar), |overflow| overflow.content());
        for (index, going) in self.going_on().into_iter().enumerate() {
            let at = list.min + vec2(0.0, index as f32 * EXTRA_H);
            let row = Rect::from_min_size(at, vec2(list.width(), EXTRA_H));
            let id = Id::new(("notchbase.menu-bar.now", index));
            let page = self.page_of(&going, tools);
            let response = page.filter(|_| live).map(|_| ui.interact(row, id, Sense::click()));
            let hovered = response.as_ref().is_some_and(egui::Response::hovered);
            let hover = controls::animate(ui, id.with("hover"), hovered);
            controls::row_highlight(&mut canvas, row.shrink2(vec2(0.0, 1.0)), hover);
            let (title, right, pressed) = self.now_detail(ui, env, &mut canvas, &going, (row, tools), live);
            actions.extend(pressed);
            let icon = pos2(row.left() + INSET + ICON * 0.5, row.center().y);
            match &going {
                GoingOn::Activity(activity) => self.paint_as_icon(ui, env, &mut canvas, activity, icon),
                GoingOn::Song(_) => {
                    self.paint_cover_as_icon(&mut canvas, icon);
                }
            }
            let left = row.left() + TEXT_LEFT;
            let title = controls::truncate(&canvas, &title, font::body(), (right - left).max(0.0));
            canvas.text(pos2(left, row.center().y), Align2::LEFT_CENTER, title, font::body(), label());
            if let (true, Some(page)) = (response.is_some_and(|response| response.clicked()), page) {
                self.switch_to(page);
            }
        }
        (canvas, actions)
    }

    fn page_of(&self, going: &GoingOn, tools: &[ToolView]) -> Option<Page> {
        let page = match going {
            GoingOn::Song(_) => Page::Media,
            GoingOn::Activity(activity) => match activity.as_ref() {
                Activity::Agent(_) => Page::Agents,
                Activity::Tool(slot, _) => {
                    let paged = tools.iter().any(|tool| tool.slot == *slot && tool.page.is_some());
                    return paged.then_some(Page::Tool(*slot));
                }
                Activity::Lock(_) | Activity::Video(_) => return None,
            },
        };
        self.has_tab(page).then_some(page)
    }

    /// Draws a row's right side, how it's going and any buttons. Says what to call it and where its name has to end.
    fn now_detail(
        &mut self,
        ui: &egui::Ui,
        env: &Env,
        canvas: &mut Canvas,
        going: &GoingOn,
        (row, tools): (Rect, &[ToolView]),
        live: bool,
    ) -> (String, f32, Vec<Action>) {
        let (y, mut right) = (row.center().y, row.right() - INSET);
        let activity = match going {
            GoingOn::Song(title) => return (title.clone(), right, Vec::new()),
            GoingOn::Activity(activity) => activity,
        };
        match activity.as_ref() {
            Activity::Agent(agent) => {
                agents::paint_trailing(canvas, agent, pos2(right, y), env.now_ms);
                let width = agents::trailing_width(canvas, agent, env.now_ms);
                (agent.provider.title().to_owned(), right - width - TRAIL_GAP, Vec::new())
            }
            Activity::Tool(slot, node) => {
                let measure = Measure { canvas, env, slot: *slot };
                let buttons = node.controls.as_ref().map(|node| (node, measure.size(node, row.width())));
                let start = row.left() + TEXT_LEFT;
                let room = right - start - buttons.map_or(0.0, |(_, size)| size.x + CONTROLS_GAP);
                let words = measure.size(&node.trailing, room.max(TITLE_LEAST));
                let mut actions = Vec::new();
                if let Some((node, size)) = buttons {
                    let rect = Rect::from_min_size(pos2(right - size.x, y - size.y * 0.5), size);
                    let takes = live.then_some(Surface::Live);
                    actions = paint_parts(ui, env, canvas, &mut self.textures, *slot, &[(node, rect)], takes);
                    right -= size.x + CONTROLS_GAP;
                }
                let name = tools.iter().find(|tool| tool.slot == *slot).map(|tool| tool.name.clone());
                // With no name to go before it, what it says takes the name's place.
                let left = if name.is_some() { right - words.x } else { start };
                let rect = Rect::from_min_size(pos2(left, y - words.y * 0.5), words);
                paint_lane(ui, env, canvas, &mut self.textures, *slot, &[(&node.trailing, rect)]);
                (name.unwrap_or_default(), left - TRAIL_GAP, actions)
            }
            Activity::Lock(_) | Activity::Video(_) => (String::new(), right, Vec::new()),
        }
    }

    pub(super) fn bar_icon_ui(&mut self, ui: &egui::Ui, env: &Env, body: Rect) {
        let Some(height) = self.bar_height() else { return };
        let covers = [&self.panel_fade, &self.activity_fade, &self.drop_fade, &self.ask_fade];
        let covered = covers.into_iter().map(|fade| fade.value.clamp(0.0, 1.0)).fold(0.0, f32::max);
        let alpha = (1.0 - 2.0 * covered).max(0.0);
        if alpha <= SHOWN {
            return;
        }
        let center = pos2(body.right() - self.idle_geometry().w * 0.5, body.top() + height * 0.5);
        let mut canvas = Canvas::new(ui.painter());
        if let Some(live) = self.live.clone() {
            self.paint_as_icon(ui, env, &mut canvas, &live.activity, center);
        } else if !(self.music_revealed() && self.paint_cover_as_icon(&mut canvas, center)) {
            paint_mark(&mut canvas, center, MARK, white(0.95));
        }
        canvas.paint(&ui.painter().with_clip_rect(body), center, 1.0, Vec2::ZERO, alpha);
    }

    fn paint_cover_as_icon(&self, canvas: &mut Canvas, center: Pos2) -> bool {
        let Some(music) = &self.music else { return false };
        music.paint_icon(canvas, Rect::from_center_size(center, Vec2::splat(COVER)), COVER_RADIUS, Instant::now());
        true
    }
}

/// The app icon in one colour: an island with a drop on a thread under it.
fn paint_mark(canvas: &mut Canvas, center: Pos2, size: f32, color: Color32) {
    let top = center.y - size * 0.5;
    let island = Rect::from_center_size(pos2(center.x, top + size * 0.19), vec2(size * 1.05, size * 0.38));
    canvas.rect(island, island.height() * 0.5, color);
    let drop = size * 0.17;
    let thread = Rect::from_min_max(
        pos2(center.x - size * 0.04, island.bottom()),
        pos2(center.x + size * 0.04, center.y + size * 0.5 - drop),
    );
    canvas.rect(thread, 0.0, color);
    canvas.circle(pos2(center.x, center.y + size * 0.5 - drop), drop, color);
}
