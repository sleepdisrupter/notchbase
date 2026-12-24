//! The Menu Bar page: every hidden menu bar icon in one plain list. Its menus open beside it (`side.rs`).
//!
//! Under a menu bar item it is the menu that opens first, and goes on with notchbase's own pages.

mod side;

use std::collections::HashMap;
use std::sync::Arc;

use egui::epaint::RectShape;
use egui::{
    Align2, Color32, ColorImage, Id, ImageData, Rect, Response, Sense, TextureFilter, TextureHandle, TextureOptions,
    Vec2, pos2, vec2,
};

use super::PageCtx;
use crate::bridge::{Action, Charge, ExtraIcon, MenuBarView, MenuExtra, Page, SystemExtra, Tab};
use crate::ui::buttons::{self, Button, Tone};
use crate::ui::color::{self, GREEN, YELLOW, label, secondary_label, tertiary_label, white};
use crate::ui::element::style::glyph as icon_glyph;
use crate::ui::glyph::{self, Glyph};
use crate::ui::metrics::PAD;
use crate::ui::{controls, font};

use side::SideMenus;

pub(crate) const EXTRA_H: f32 = 32.0;
const DIVIDER_H: f32 = 11.0;
/// The panel's margin around it as a menu.
const MENU_PAD: f32 = 8.0;
const FOLD_PAD: f32 = 6.0;
const FOOT_H: f32 = 28.0;
const EMPTY_H: f32 = 76.0;
const ACCESS_H: f32 = 116.0;
pub(crate) const INSET: f32 = 8.0;
pub(crate) const ICON: f32 = 18.0;
const GLYPH: f32 = 14.4;
const ICON_RADIUS: f32 = 5.0;
pub(crate) const TEXT_LEFT: f32 = INSET + ICON + 10.0;
const CHEVRON: f32 = 10.0;
pub(crate) const TRAIL_GAP: f32 = 10.0;
const VALUE_GAP: f32 = 6.0;
const BOLT: f32 = 10.0;
const LOW_POWER: &str = "Low Power";
const BUTTON: Vec2 = vec2(96.0, 28.0);
const LINE_OFFSET: f32 = 9.0;
const LIVE_FROM: f32 = 0.5;

const LOOK_AGAIN: &str = "Look for new icons";
const READING: (&str, &str) = ("Reading your menu bar", "Its icons move in here in a moment");
const NOTHING: (&str, &str) = ("No menu bar icons", "The ones apps add show up here");
const ALL_STAY: (&str, &str) = ("All icons are in the menu bar", "Choose which in Settings, under Notch");
const ACCESS: &str = "Allow Accessibility";
const ACCESS_DETAIL: [&str; 2] = ["It lets notchbase read the icons' menus.", "Until then they stay where they are."];
const ALLOW: &str = "Allow";

#[derive(Default)]
pub struct MenuBarPage {
    side: SideMenus,
    /// Where each icon's row is, for its menu to open beside.
    rows: Vec<(u64, Rect)>,
    list: Option<Rect>,
    icons: HashMap<String, (Arc<ColorImage>, TextureHandle)>,
    /// The pages it leads to as a menu. Empty where the tabs above it do.
    pages: Vec<Tab>,
    chosen: Option<Page>,
    /// Room kept at the top for what's going on, which the notch draws.
    now: f32,
}

/// A row's icon.
enum Picture<'a> {
    Extra(&'a MenuExtra),
    Glyph(Glyph),
}

struct Row<'a> {
    id: Id,
    name: &'a str,
    charge: Option<Charge>,
    picture: Picture<'a>,
    /// Has a menu to open beside it.
    opens: bool,
    lit: bool,
}

/// The state of a page with something to list instead of a word about why it can't.
fn lists(view: &MenuBarView) -> bool {
    view.allowed && view.ready && view.hidden().next().is_some()
}

impl MenuBarPage {
    /// Makes it a menu that leads to these pages, or with none a page among them.
    pub fn lead_to(&mut self, tabs: &[Tab]) {
        let wanted = || tabs.iter().filter(|tab| tab.page != Page::MenuBar);
        if !self.pages.iter().eq(wanted()) {
            self.pages = wanted().cloned().collect();
        }
    }

    /// Keeps room for this many rows on what's going on.
    pub fn leave_room_for(&mut self, rows: usize) {
        self.now = if rows == 0 { 0.0 } else { rows as f32 * EXTRA_H + DIVIDER_H };
    }

    pub fn take_chosen(&mut self) -> Option<Page> {
        self.chosen.take()
    }

    pub fn height(&self, view: &MenuBarView) -> f32 {
        let own = if self.pages.is_empty() { 0.0 } else { (self.pages.len() + 2) as f32 * EXTRA_H + 2.0 * DIVIDER_H };
        self.now + own + self.extras_height(view)
    }

    /// Whether to offer another look for icons: in the menu only when none were found, to keep it to what's there.
    fn looks_again(&self, view: &MenuBarView) -> bool {
        view.ready && (self.pages.is_empty() || !lists(view))
    }

    fn extras_height(&self, view: &MenuBarView) -> f32 {
        if !view.allowed {
            return ACCESS_H;
        }
        let foot = if self.looks_again(view) { FOOT_H } else { 0.0 };
        foot + if lists(view) { view.hidden().count() as f32 * EXTRA_H } else { EMPTY_H }
    }

    pub fn is_animating(&self) -> bool {
        self.side.is_animating()
    }

    /// The panel closed: the next time, no menu is open.
    pub fn rest(&mut self) {
        self.side.close();
    }

    /// Opens a menu, then a submenu of it and so on, at once. For previews.
    #[cfg(test)]
    pub fn open(&mut self, path: &[u64]) {
        for (depth, id) in path.iter().enumerate() {
            self.side.open(depth, *id);
        }
    }

    /// Whether the pointer is on an open menu or on its way to one.
    pub fn holds(&self, at: egui::Pos2) -> bool {
        self.side.holds(at)
    }

    /// The shapes of the open menus, for what's behind them to be blurred.
    pub fn side_outlines(&self) -> impl Iterator<Item = Vec<egui::Pos2>> {
        self.side.outlines()
    }

    /// The menus open beside the list. They reach past the panel, so they are drawn on the whole window's `painter`.
    pub fn side_menus(&mut self, ui: &egui::Ui, painter: &egui::Painter, view: &MenuBarView, dt: f32) -> Vec<Action> {
        let Some(list) = self.list.take().filter(|_| lists(view)) else {
            self.side.close();
            return Vec::new();
        };
        let actions = self.side.ui(ui, painter, view, (list, &self.rows), dt);
        if !actions.is_empty() {
            self.side.close();
        }
        actions
    }

    pub fn ui(&mut self, ctx: &mut PageCtx<'_>, view: &MenuBarView) -> Vec<Action> {
        self.rows.clear();
        self.icons.retain(|key, _| view.extras.iter().any(|extra| &extra.key == key));
        let live = ctx.alpha > LIVE_FROM;
        let actions = self.extras(ctx, view, live);
        if !self.pages.is_empty() {
            self.own_pages(ctx, ctx.rect.top() + self.now + self.extras_height(view), live);
        }
        actions
    }

    /// notchbase's own pages, then Search and Settings.
    fn own_pages(&mut self, ctx: &mut PageCtx<'_>, mut top: f32, live: bool) {
        divider(ctx, top);
        top += DIVIDER_H;
        let tabs = std::mem::take(&mut self.pages);
        let pages = tabs.iter().map(|tab| (tab.page, tab.title.as_str(), icon_glyph(tab.icon)));
        for (page, name, glyph) in pages {
            self.page(ctx, top, (page, name, glyph), live);
            top += EXTRA_H;
        }
        self.pages = tabs;
        divider(ctx, top);
        top += DIVIDER_H;
        self.page(ctx, top, (Page::Find, Page::Find.core_title(), Glyph::Search), live);
        self.page(ctx, top + EXTRA_H, (Page::Settings, Page::Settings.core_title(), Glyph::Gear), live);
    }

    fn page(&mut self, ctx: &mut PageCtx<'_>, top: f32, (page, name, glyph): (Page, &str, Glyph), live: bool) {
        let id = Id::new(("notchbase.menu-bar.page", page));
        let row = Row { id, name, charge: None, picture: Picture::Glyph(glyph), opens: false, lit: false };
        let Some(response) = self.row(ctx, top, row, live) else { return };
        if response.hovered() {
            self.side.point_at(0, None, ctx.dt);
        }
        if response.clicked() {
            self.side.close();
            self.chosen = Some(page);
        }
    }

    fn extras(&mut self, ctx: &mut PageCtx<'_>, view: &MenuBarView, live: bool) -> Vec<Action> {
        if self.now > 0.0 {
            divider(ctx, ctx.rect.top() + self.now - DIVIDER_H);
        }
        if !view.allowed {
            return access(ctx, self.now, live).into_iter().collect();
        }
        let mut actions = Vec::new();
        let mut top = ctx.rect.top() + self.now;
        if lists(view) {
            let margin = if self.pages.is_empty() { PAD } else { MENU_PAD };
            self.list = Some(ctx.rect.expand2(vec2(margin, 0.0)));
            for extra in view.hidden() {
                if self.extra(ctx, top, extra, live) {
                    self.side.close();
                    actions.push(Action::OpenMenuExtra(extra.key.clone()));
                }
                top += EXTRA_H;
            }
        } else {
            let said = match (view.ready, view.extras.is_empty()) {
                (false, _) => READING,
                (true, true) => NOTHING,
                (true, false) => ALL_STAY,
            };
            words(ctx, top, said);
            top += EMPTY_H;
        }
        if self.looks_again(view) {
            let foot = Rect::from_min_size(
                pos2(ctx.rect.left() + INSET, top + FOLD_PAD),
                vec2(ctx.rect.width() - INSET, FOOT_H - FOLD_PAD),
            );
            let id = Id::new("notchbase.menu-bar.look");
            if buttons::link(ctx.ui, ctx.canvas, foot, id, LOOK_AGAIN, foot.right(), live) {
                actions.push(Action::LookAtMenuBar);
            }
        }
        actions
    }

    /// Whether the icon itself was asked for.
    fn extra(&mut self, ctx: &mut PageCtx<'_>, top: f32, extra: &MenuExtra, live: bool) -> bool {
        let opens = !extra.entries.is_empty();
        let id = Id::new(("notchbase.menu-bar.extra", extra.id));
        self.rows.push((extra.id, row_at(ctx, top)));
        let lit = self.side.is_open(extra.id);
        let row = Row { id, name: &extra.name, charge: extra.charge, picture: Picture::Extra(extra), opens, lit };
        let Some(response) = self.row(ctx, top, row, live) else { return false };
        if response.hovered() {
            self.side.point_at(0, opens.then_some(extra.id), ctx.dt);
        }
        if opens && response.clicked() {
            self.side.open(0, extra.id);
        }
        // A right click goes to the real one even where notchbase has its menu.
        response.secondary_clicked() || (!opens && response.clicked())
    }

    fn row(&mut self, ctx: &mut PageCtx<'_>, top: f32, row: Row<'_>, live: bool) -> Option<Response> {
        let rect = row_at(ctx, top);
        let response = live.then(|| ctx.ui.interact(rect, row.id, Sense::click()));
        let hovered = response.as_ref().is_some_and(Response::hovered);
        let hover = controls::animate(ctx.ui, row.id.with("hover"), hovered || row.lit);
        controls::row_highlight(ctx.canvas, rect.shrink2(vec2(0.0, 1.0)), hover);
        let icon = Rect::from_center_size(pos2(rect.left() + INSET + ICON * 0.5, rect.center().y), Vec2::splat(ICON));
        match row.picture {
            Picture::Extra(extra) => self.icon(ctx, icon, extra),
            Picture::Glyph(glyph) => glyph::paint(ctx.canvas, glyph, icon.center(), GLYPH, label()),
        }
        let mut right = rect.right() - INSET;
        if row.opens {
            let ink = color::mix(tertiary_label(), secondary_label(), hover);
            glyph::paint(ctx.canvas, Glyph::ChevronRight, pos2(right - CHEVRON * 0.5, rect.center().y), CHEVRON, ink);
            right -= CHEVRON + TRAIL_GAP;
        }
        let left = rect.left() + TEXT_LEFT;
        let name = controls::truncate(ctx.canvas, row.name, font::body(), right - left);
        let name = ctx.canvas.text(pos2(left, rect.center().y), Align2::LEFT_CENTER, name, font::body(), label());
        if let Some(charge) = row.charge {
            let at = pos2(name.right() + VALUE_GAP, rect.center().y);
            let value = format!("{}%", charge.percent);
            let ink = if charge.low_power { YELLOW } else { secondary_label() };
            let value = ctx.canvas.text(at, Align2::LEFT_CENTER, value, font::body(), ink);
            if charge.charging {
                let bolt = pos2(value.right() + VALUE_GAP * 0.5 + BOLT * 0.5, at.y);
                glyph::paint(ctx.canvas, Glyph::Bolt, bolt, BOLT, GREEN);
            }
            if charge.low_power {
                let at = pos2(right, rect.center().y);
                ctx.canvas.text(at, Align2::RIGHT_CENTER, LOW_POWER, font::subheadline(), secondary_label());
            }
        }
        response
    }

    fn icon(&mut self, ctx: &mut PageCtx<'_>, rect: Rect, extra: &MenuExtra) {
        match &extra.icon {
            ExtraIcon::System(system) => {
                let low = extra.charge.is_some_and(|charge| charge.low_power);
                let ink = if low { YELLOW } else { label() };
                glyph::paint(ctx.canvas, drawing(*system), rect.center(), GLYPH, ink);
            }
            ExtraIcon::App(Some(image)) => {
                if self.icons.get(&extra.key).is_none_or(|(from, _)| !Arc::ptr_eq(from, image)) {
                    let options = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
                    let name = format!("menu-bar-{}", extra.key);
                    let texture = ctx.ui.ctx().load_texture(name, ImageData::Color(Arc::clone(image)), options);
                    self.icons.insert(extra.key.clone(), (Arc::clone(image), texture));
                }
                if let Some((_, texture)) = self.icons.get(&extra.key) {
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    let shape = RectShape::filled(rect, ICON_RADIUS, Color32::WHITE);
                    ctx.canvas.add(shape.with_texture(texture.id(), uv));
                }
            }
            ExtraIcon::App(None) => {
                let letter = extra.name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?');
                ctx.canvas.circle(rect.center(), ICON * 0.5, white(0.14));
                let letter = letter.to_uppercase().to_string();
                ctx.canvas.text(rect.center(), Align2::CENTER_CENTER, letter, font::section(), label());
            }
        }
    }
}

fn row_at(ctx: &PageCtx<'_>, top: f32) -> Rect {
    Rect::from_min_size(pos2(ctx.rect.left(), top), vec2(ctx.rect.width(), EXTRA_H))
}

fn divider(ctx: &mut PageCtx<'_>, top: f32) {
    let y = top + DIVIDER_H * 0.5;
    let line = Rect::from_min_max(pos2(ctx.rect.left() + INSET, y - 0.5), pos2(ctx.rect.right() - INSET, y + 0.5));
    ctx.canvas.rect(line, 0.0, white(0.08));
}

fn words(ctx: &mut PageCtx<'_>, top: f32, (title, detail): (&str, &str)) {
    let center = pos2(ctx.rect.center().x, top + EMPTY_H * 0.5);
    let up = center - vec2(0.0, LINE_OFFSET);
    ctx.canvas.text(up, Align2::CENTER_CENTER, title, font::body(), label());
    let down = center + vec2(0.0, LINE_OFFSET);
    ctx.canvas.text(down, Align2::CENTER_CENTER, detail, font::subheadline(), secondary_label());
}

fn access(ctx: &mut PageCtx<'_>, down: f32, live: bool) -> Option<Action> {
    let top = ctx.rect.top() + down;
    let mut at = pos2(ctx.rect.center().x, top + 14.0);
    ctx.canvas.text(at, Align2::CENTER_CENTER, ACCESS, font::headline(), label());
    at.y += 20.0;
    for detail in ACCESS_DETAIL {
        ctx.canvas.text(at, Align2::CENTER_CENTER, detail, font::subheadline(), secondary_label());
        at.y += 15.0;
    }
    let rect = Rect::from_center_size(pos2(at.x, top + ACCESS_H - BUTTON.y * 0.5 - 4.0), BUTTON);
    let id = Id::new("notchbase.menu-bar.allow");
    let button = Button { rect, id, title: ALLOW, tone: Tone::Primary, enabled: true };
    buttons::button(ctx.ui, ctx.canvas, &button, live).then_some(Action::AllowMenuBar)
}

fn drawing(system: SystemExtra) -> Glyph {
    match system {
        SystemExtra::Wifi => Glyph::Wifi,
        SystemExtra::Battery => Glyph::Battery,
        SystemExtra::Bluetooth => Glyph::Bluetooth,
        SystemExtra::Sound => Glyph::Speaker,
        SystemExtra::Focus => Glyph::Moon,
        SystemExtra::Display => Glyph::Display,
        SystemExtra::Playing => Glyph::Play,
        SystemExtra::Other => Glyph::AppIcon,
    }
}

/// A menu bar with two apps with menus and two of macOS's own icons.
#[cfg(test)]
pub(crate) mod sample {
    use super::*;
    use crate::bridge::{MenuEntry, MenuItem, Tick};

    pub(crate) const MOUSE: u64 = 1;
    pub(crate) const BATTERY: u64 = 3;
    pub(crate) const CONFIG: u64 = 12;
    pub(crate) const LONG: u64 = 123;

    fn item(id: u64, title: &str) -> MenuItem {
        MenuItem { id, title: title.into(), enabled: true, ..MenuItem::default() }
    }

    fn extra(id: u64, name: &str, icon: ExtraIcon, entries: Vec<MenuEntry>) -> MenuExtra {
        MenuExtra { id, key: format!("key-{id}"), name: name.into(), icon, charge: None, stays: false, entries }
    }

    pub(crate) fn view() -> MenuBarView {
        use MenuEntry::{Item, Separator};
        let config = MenuItem {
            entries: vec![
                Item(MenuItem { keys: "\u{2318}R".into(), ..item(121, "Reload") }),
                Item(MenuItem { keys: "\u{2325}\u{2318}R".into(), ..item(122, "Reveal in Finder") }),
                Item(MenuItem {
                    keys: "\u{21e7}\u{2318}E".into(),
                    ..item(LONG, "Use the same settings for every mouse")
                }),
            ],
            ..item(CONFIG, "Config")
        };
        let mouse = vec![
            Item(MenuItem { keys: "\u{2318},".into(), ..item(11, "LinearMouse Settings\u{2026}") }),
            Separator,
            Item(config),
            Item(MenuItem { ticked: Tick::Yes, ..item(13, "Start at login") }),
            Separator,
            Item(MenuItem { enabled: false, ..item(14, "Configure for Zen\u{2026}") }),
            Item(MenuItem { keys: "\u{2318}Q".into(), ..item(15, "Quit LinearMouse") }),
        ];
        let keys = vec![Item(item(21, "Settings\u{2026}")), Item(item(22, "Quit Karabiner-Elements"))];
        let battery = vec![
            Item(MenuItem { enabled: false, ..item(31, "Charging") }),
            Item(item(32, "Low Power Mode")),
            Separator,
            Item(item(33, "Battery Settings\u{2026}")),
        ];
        MenuBarView {
            on: true,
            allowed: true,
            ready: true,
            moves: Vec::new(),
            extras: vec![
                extra(2, "Karabiner-Elements", ExtraIcon::App(None), keys),
                extra(MOUSE, "LinearMouse", ExtraIcon::App(None), mouse),
                MenuExtra {
                    charge: Some(Charge { percent: 82, charging: true, low_power: false }),
                    ..extra(BATTERY, "Battery", ExtraIcon::System(SystemExtra::Battery), battery)
                },
                extra(4, "Wi-Fi", ExtraIcon::System(SystemExtra::Wifi), Vec::new()),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{Event, Pos2};

    use super::sample::{CONFIG, MOUSE, view};
    use super::*;
    use crate::pages::harness::{Harness, away, press, release};

    fn extra(id: u64) -> Id {
        Id::new(("notchbase.menu-bar.extra", id))
    }

    fn listed(id: u64) -> Id {
        Id::new(("notchbase.menu-bar.entry", id))
    }

    fn frame(harness: &mut Harness, page: &mut MenuBarPage, events: Vec<Event>) -> Vec<Action> {
        let view = view();
        harness.frame(events, |ctx| {
            let mut actions = page.ui(ctx, &view);
            let painter = ctx.ui.painter().clone();
            actions.extend(page.side_menus(ctx.ui, &painter, &view, ctx.dt));
            actions
        })
    }

    fn rest_at(harness: &mut Harness, page: &mut MenuBarPage, at: Pos2) {
        for _ in 0..30 {
            assert!(frame(harness, page, vec![Event::PointerMoved(at)]).is_empty());
        }
    }

    fn rest_on(harness: &mut Harness, page: &mut MenuBarPage, id: Id) {
        let at = harness.rect_of(id).center();
        rest_at(harness, page, at);
    }

    fn click(harness: &mut Harness, page: &mut MenuBarPage, id: Id) -> Vec<Action> {
        let at = harness.rect_of(id).center();
        let mut actions = frame(harness, page, press(at));
        actions.extend(frame(harness, page, release(at)));
        actions
    }

    fn started() -> (Harness, MenuBarPage) {
        let (mut harness, mut page) = (Harness::new(), MenuBarPage::default());
        frame(&mut harness, &mut page, Vec::new());
        (harness, page)
    }

    #[test]
    fn resting_on_an_icon_opens_its_menu_beside_the_list() {
        let (mut harness, mut page) = started();
        let height = page.height(&view());
        assert!(!harness.drawn(listed(13)), "the list is only the icons");
        rest_on(&mut harness, &mut page, extra(MOUSE));
        assert!(harness.drawn(listed(13)));
        assert_eq!(page.height(&view()), height, "the panel stays as it is");
        assert_eq!(click(&mut harness, &mut page, listed(13)), [Action::PressMenuEntry(13)]);
        assert!(!page.side.is_open(MOUSE), "it closes once something in it is picked");
    }

    #[test]
    fn a_submenu_opens_from_its_entry() {
        let (mut harness, mut page) = started();
        rest_on(&mut harness, &mut page, extra(MOUSE));
        rest_on(&mut harness, &mut page, listed(CONFIG));
        assert!(page.side.is_open(MOUSE) && page.side.is_open(CONFIG));
        let reload = harness.rect_of(listed(121)).center();
        assert!(page.holds(reload), "the panel stays open under the pointer");
        assert_eq!(click(&mut harness, &mut page, listed(122)), [Action::PressMenuEntry(122)]);
    }

    #[test]
    fn crossing_a_row_keeps_the_menu() {
        let (mut harness, mut page) = started();
        rest_on(&mut harness, &mut page, extra(MOUSE));
        let passing = harness.rect_of(extra(2)).center();
        for _ in 0..4 {
            frame(&mut harness, &mut page, vec![Event::PointerMoved(passing)]);
        }
        assert!(page.side.is_open(MOUSE), "on the way to the menu");
        rest_at(&mut harness, &mut page, passing);
        assert!(page.side.is_open(2) && !page.side.is_open(MOUSE), "one menu at a time");
        rest_at(&mut harness, &mut page, away());
        assert!(page.side.is_open(2), "leaving the rows doesn't close it");
    }

    #[test]
    fn an_icon_without_a_menu_opens_its_own_popup() {
        let (mut harness, mut page) = started();
        assert_eq!(click(&mut harness, &mut page, extra(4)), [Action::OpenMenuExtra("key-4".into())]);
    }

    #[test]
    fn an_icon_that_stays_in_the_menu_bar_isnt_listed() {
        let (mut harness, page, mut view) = (Harness::new(), &mut MenuBarPage::default(), view());
        let all = page.height(&view);
        view.extras[1].stays = true;
        harness.frame(Vec::new(), |ctx| page.ui(ctx, &view));
        assert!(!harness.drawn(extra(MOUSE)) && harness.drawn(extra(2)));
        assert_eq!(page.height(&view), all - EXTRA_H);
        view.extras.iter_mut().for_each(|extra| extra.stays = true);
        assert!(page.height(&view) > 0.0 && !lists(&view), "with all of them there, it says so");
    }

    #[test]
    fn a_greyed_entry_takes_no_press() {
        let (mut harness, mut page) = started();
        rest_on(&mut harness, &mut page, extra(MOUSE));
        assert!(harness.drawn(listed(13)) && !harness.drawn(listed(14)));
    }

    #[test]
    fn asks_for_access_first() {
        let (mut harness, mut page) = (Harness::new(), MenuBarPage::default());
        let view = MenuBarView { on: true, ..MenuBarView::default() };
        harness.frame(Vec::new(), |ctx| page.ui(ctx, &view));
        let at = harness.rect_of(Id::new("notchbase.menu-bar.allow")).center();
        harness.frame(press(at), |ctx| page.ui(ctx, &view));
        assert_eq!(harness.frame(release(at), |ctx| page.ui(ctx, &view)), [Action::AllowMenuBar]);
    }
}
