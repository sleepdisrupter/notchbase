//! The Settings page: a home of tiles with a search over every setting, a view behind each tile, and each tool's own
//! settings. A view slides in from the side it lies on.

mod app;
mod assistant;
mod catalog;
mod dock;
mod editing;
mod extras;
mod find;
mod group;
mod home;
mod item;
mod news;
mod notch;
pub(in crate::pages) mod rows;
mod search;
mod setting;
mod tool;

use egui::vec2;

use super::PageCtx;
use crate::bridge::{Action, PanelData};
use crate::ui::canvas::{Canvas, Mark, fade};
use crate::ui::motion;
use crate::ui::spring::{Spring, UNIT_PRECISION};
use catalog::Kind;
use editing::Editing;
use group::Group;
use item::Went;
pub(super) use rows::{BACK_H, INSET, ROW_H, SECTION_H, back, card, card_of, pill, section};
use search::Search;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Home,
    Group(Group),
    Tool(String),
}

impl View {
    fn depth(&self) -> u8 {
        match self {
            View::Home => 0,
            View::Group(_) => 1,
            View::Tool(_) => 2,
        }
    }
}

const SLIDE: f32 = 12.0;

struct Slide {
    enter: Spring,
    from: f32,
}

impl Default for Slide {
    fn default() -> Self {
        Self { enter: Spring::new(1.0, motion::SMOOTH, UNIT_PRECISION), from: 1.0 }
    }
}

impl Slide {
    fn start(&mut self, deeper: bool) {
        self.from = if deeper { 1.0 } else { -1.0 };
        self.enter.snap_to(0.0);
        self.enter.animate_to(1.0, motion::SMOOTH);
    }

    fn apply(&self, canvas: &mut Canvas, mark: Mark, entered: f32) {
        if entered >= 1.0 {
            return;
        }
        let offset = vec2(self.from * (1.0 - entered) * SLIDE, 0.0);
        for shape in canvas.since(mark) {
            shape.translate(offset);
            fade(shape, entered);
        }
    }
}

/// Where a tool's Back link leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackTo {
    Group,
    Search,
}

impl BackTo {
    fn label(self, kind: Kind) -> &'static str {
        match self {
            BackTo::Group => kind.title(),
            BackTo::Search => "Search",
        }
    }

    fn view(self, kind: Kind) -> View {
        match (self, kind) {
            (BackTo::Search, _) => View::Home,
            (BackTo::Group, Kind::Indicators) => View::Group(Group::Indicators),
            (BackTo::Group, _) => View::Group(Group::Tools),
        }
    }
}

/// Whether `next` is a tool picked from the search results.
fn opens_from_search(now: &View, searching: bool, next: &View) -> bool {
    *now == View::Home && searching && matches!(next, View::Tool(_))
}

#[derive(Default)]
pub struct SettingsPage {
    view: View,
    slide: Slide,
    editing: Editing,
    tool_rows: tool::Shown,
    search: Search,
    notifications: bool,
    /// "Add notchbase to your AIs" in Settings › Assistant.
    connect: assistant::Section,
    /// The Assistant view was opened from a search result for "Add notchbase to your AIs", so it shows unfolded.
    unfold_connect: bool,
    /// The open tool was picked from the search results, so Back returns there instead of to its group.
    from_search: bool,
}

impl SettingsPage {
    pub fn height(&self, data: &PanelData, width: f32, canvas: &Canvas) -> f32 {
        match &self.view {
            View::Home => home::height(&self.search, data, width, canvas),
            View::Group(group) => group::height(*group, data, (&self.connect, canvas, width)),
            View::Tool(id) => self.tool_rows.height(data.tools.iter().find(|tool| tool.id == *id)),
        }
    }

    /// Back home with the search emptied, as the page is left.
    pub fn rest(&mut self, actions: &mut Vec<Action>) {
        self.editing.finish(actions);
        self.view = View::Home;
        self.search.reset();
        self.from_search = false;
        self.slide.enter.snap_to(1.0);
        self.connect.opening();
    }

    pub fn is_animating(&self) -> bool {
        !self.slide.enter.is_settled()
            || self.tool_rows.is_animating()
            || self.search.is_fading()
            || self.connect.is_animating()
    }

    pub fn view_key(&self) -> String {
        match &self.view {
            View::Home if self.search.is_on() => "Search".to_owned(),
            view => format!("{view:?}"),
        }
    }

    fn go(&mut self, next: View) {
        if next != self.view {
            self.slide.start(next.depth() > self.view.depth());
            self.from_search = false;
            if next == View::Group(Group::Assistant) {
                self.connect.opening();
            }
            self.view = next;
        }
    }

    pub fn let_go(&mut self, actions: &mut Vec<Action>) {
        actions.extend(self.editing.let_go());
    }

    pub fn show_assistant(&mut self) {
        self.go(View::Group(Group::Assistant));
    }

    /// Unfolds "Add notchbase to your AIs", for a preview.
    pub fn unfold_connect(&mut self) {
        self.connect.unfold();
    }

    pub fn show_dock(&mut self) {
        self.go(View::Group(Group::Dock));
    }

    #[cfg(test)]
    pub fn show_notch(&mut self) {
        self.go(View::Group(Group::Notch));
    }

    pub fn show_tools(&mut self) {
        self.go(View::Group(Group::Tools));
    }

    pub fn show_tool(&mut self, id: &str) {
        self.go(View::Tool(id.to_owned()));
    }

    /// Home, with the search showing what it finds for `query`.
    pub fn search_for(&mut self, query: &str) {
        self.go(View::Home);
        self.search.set(query.to_owned());
    }

    pub fn take_notifications(&mut self) -> bool {
        std::mem::take(&mut self.notifications)
    }

    pub fn ui(&mut self, ctx: &mut PageCtx<'_>, data: &PanelData) -> Vec<Action> {
        self.slide.enter.step(ctx.dt);
        // In every view, so a fade left half done by going somewhere else still finishes.
        self.search.step(ctx.dt);
        let (mark, entered) = (ctx.canvas.mark(), self.slide.enter.value.clamp(0.0, 1.0));
        let actions = self.view_ui(ctx, data);
        self.slide.apply(ctx.canvas, mark, entered);
        actions
    }

    fn view_ui(&mut self, ctx: &mut PageCtx<'_>, data: &PanelData) -> Vec<Action> {
        let mut actions = Vec::new();
        let went = match &self.view {
            View::Home => match home::ui(ctx, data, &mut self.search, &mut self.editing, &mut actions) {
                Some(home::Go::Group(group)) => Some(View::Group(group)),
                Some(home::Go::Went(went)) => self.went(went),
                None => None,
            },
            View::Group(group) => {
                match group::ui(ctx, *group, data, (&mut self.editing, &mut self.connect), &mut actions) {
                    group::Outcome::Stay => None,
                    group::Outcome::Back => Some(View::Home),
                    group::Outcome::Went(went) => self.went(went),
                }
            }
            View::Tool(id) => {
                let shown = data.tools.iter().find(|tool| tool.id == *id);
                let kind = data.catalog.iter().find(|info| info.id == *id).map_or(Kind::Tools, Kind::of);
                let editing = (&mut self.editing, &mut self.tool_rows);
                let back_to = if self.from_search { BackTo::Search } else { BackTo::Group };
                match tool::ui(ctx, shown, back_to.label(kind), editing, &mut actions) {
                    tool::Outcome::Stay => None,
                    tool::Outcome::Back => Some(back_to.view(kind)),
                }
            }
        };
        let unfold = std::mem::take(&mut self.unfold_connect);
        if let Some(next) = went.filter(|next| *next != self.view) {
            let from_search = opens_from_search(&self.view, self.search.is_on(), &next);
            self.editing.finish(&mut actions);
            self.go(next);
            self.from_search = from_search;
            if unfold {
                self.connect.unfold();
            }
        }
        self.editing.end_frame(ctx.ui, &mut actions);
        actions
    }

    /// The view a row's request leads to, if it stays in Settings.
    fn went(&mut self, went: Went) -> Option<View> {
        match went {
            Went::Tool(id) => Some(View::Tool(id)),
            Went::Notifications => {
                self.notifications = true;
                None
            }
            Went::Connect => {
                self.unfold_connect = true;
                Some(View::Group(Group::Assistant))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_view_slides_from_its_side() {
        let mut page = SettingsPage::default();
        assert!(!page.is_animating());
        page.show_tools();
        assert!(page.is_animating() && page.slide.from > 0.0, "a deeper view comes in from the right");
        page.slide.enter.snap_to(1.0);
        page.show_tool("timer");
        assert!(page.slide.from > 0.0);
        page.go(View::Group(Group::Tools));
        assert!(page.slide.from < 0.0, "going back comes in from the left");
        page.go(View::Group(Group::Tools));
        assert_eq!(page.slide.enter.value, 0.0, "staying put starts nothing new");
        page.rest(&mut Vec::new());
        assert!(!page.is_animating() && page.view == View::Home);
    }

    #[test]
    fn tool_from_search_goes_back_to_search() {
        let tool = View::Tool("timer".into());
        assert!(opens_from_search(&View::Home, true, &tool));
        assert!(!opens_from_search(&View::Home, false, &tool), "a tool from the tiles has no search to return to");
        assert!(!opens_from_search(&View::Group(Group::Tools), true, &tool), "nor one from its group's own view");
        assert!(!opens_from_search(&View::Home, true, &View::Group(Group::Dock)));
        assert_eq!(BackTo::Search.view(Kind::Tools), View::Home);
        assert_eq!(BackTo::Search.view(Kind::Indicators), View::Home);
        assert_eq!(BackTo::Search.label(Kind::Tools), "Search");
        assert_eq!(BackTo::Group.view(Kind::Tools), View::Group(Group::Tools));
        assert_eq!(BackTo::Group.view(Kind::Indicators), View::Group(Group::Indicators));
        assert_eq!(BackTo::Group.label(Kind::Indicators), Kind::Indicators.title());
    }

    #[test]
    fn search_fade_finishes_out_of_sight() {
        let mut page = SettingsPage::default();
        page.search.set("dock".into());
        for _ in 0..8 {
            page.search.step(1.0 / 60.0);
        }
        assert!(page.is_animating(), "the results are still coming in");
        page.go(View::Group(Group::Dock));
        page.search.set(String::new());
        for _ in 0..180 {
            page.search.step(1.0 / 60.0);
            page.slide.enter.step(1.0 / 60.0);
        }
        assert!(!page.is_animating(), "nothing keeps animating in a view that has no search");
        assert_eq!(page.search.blend.value, 0.0);
    }

    #[test]
    fn going_elsewhere_forgets_search_return() {
        let mut page = SettingsPage::default();
        page.search.set("timer".into());
        page.go(View::Tool("timer".into()));
        page.from_search = true;
        page.go(View::Group(Group::Tools));
        assert!(!page.from_search, "any other way out clears it");
        page.from_search = true;
        page.rest(&mut Vec::new());
        assert!(!page.from_search && !page.search.is_on());
    }

    #[test]
    fn leaving_forgets_search() {
        let mut page = SettingsPage::default();
        page.show_assistant();
        page.search.set("dock".into());
        assert_eq!(page.view_key(), "Group(Assistant)");
        page.view = View::Home;
        assert_eq!(page.view_key(), "Search", "results keep a scroll of their own");
        page.rest(&mut Vec::new());
        assert_eq!(page.view, View::Home);
        assert!(!page.search.is_on());
        assert_eq!(page.view_key(), "Home");
    }
}
