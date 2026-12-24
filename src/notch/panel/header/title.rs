//! The header in the menu bar: the page's name, with the way back to the menu before it and the gear after it.

use egui::{Align2, Id, Painter, Rect, Sense, pos2, vec2};

use super::{Badges, GEAR_GLYPH, badge, paint_button};
use crate::bridge::Page;
use crate::notch::Notch;
use crate::notch::panel::pager;
use crate::ui::canvas::Canvas;
use crate::ui::color::{label, secondary_label};
use crate::ui::glyph::Glyph;
use crate::ui::{controls, font};

const MENU: &str = "Menu";
const TITLE_GAP: f32 = 4.0;
const CHEVRON: f32 = 12.0;
/// The buttons' faces are lighter than their round grounds, so they reach a little into the margin to look aligned.
const OUT: f32 = 6.0;

impl Notch {
    /// The header, and how much of it shows: the menu has none.
    pub(in crate::notch::panel) fn page_title_ui(
        &mut self,
        ui: &egui::Ui,
        painter: &Painter,
        interactive: bool,
        badges: Badges,
    ) -> (Canvas, f32) {
        let (page, from) = (self.pager.page, self.pager.from);
        let (progress, switching) = (self.pager.progress(), self.pager.switching());
        let (titled, shown) = match (page, from) {
            (Page::MenuBar, Page::MenuBar) => (page, 0.0),
            (Page::MenuBar, from) if switching => (from, pager::outgoing(progress)),
            (Page::MenuBar, _) => (page, 0.0),
            (page, Page::MenuBar) if switching => (page, pager::incoming(progress)),
            (page, _) => (page, 1.0),
        };
        let mut canvas = Canvas::new(painter);
        if shown <= 0.0 {
            return (canvas, 0.0);
        }
        let header = self.header_of(titled);
        let (back, gear) = (header.find.translate(vec2(-OUT, 0.0)), header.gear.translate(vec2(OUT, 0.0)));
        let unnamed = self.pages.has_own_heading(titled);
        let title = match titled {
            _ if unnamed => Some(MENU.to_owned()),
            Page::Tool(_) => self.tabs.iter().find(|tab| tab.page == titled).map(|tab| tab.title.clone()),
            page => Some(page.core_title().to_owned()),
        };
        let left = back.right() + TITLE_GAP;
        let title =
            controls::truncate(&canvas, title.as_deref().unwrap_or_default(), font::headline(), gear.left() - left);
        let width = canvas.text_width(title.as_str(), font::headline());
        let (mut back_hovered, mut gear_hovered) = (false, false);
        if interactive && page == titled {
            // The name is part of the button, as it's the easier thing to hit.
            let named = Rect::from_min_max(back.min, pos2(left + width, back.bottom()));
            let response = ui.interact(named, Id::new("notchbase.back"), Sense::click());
            back_hovered = response.hovered();
            if response.clicked() {
                self.switch_to(Page::MenuBar);
            }
            gear_hovered = self.settings_on_click(ui, gear);
        }
        let hover = controls::animate(ui, Id::new("notchbase.back.hover"), back_hovered);
        paint_button(&mut canvas, back, Glyph::ChevronLeft, CHEVRON, 0.0, hover);
        canvas.text(
            pos2(left, back.center().y),
            Align2::LEFT_CENTER,
            title,
            font::headline(),
            if unnamed { secondary_label() } else { label() },
        );
        if !matches!(titled, Page::Settings | Page::Notifications) {
            let hover = controls::animate(ui, Id::new("notchbase.settings.hover"), gear_hovered);
            paint_button(&mut canvas, gear, Glyph::Gear, GEAR_GLYPH, 0.0, hover);
            badge::paint(&mut canvas, badge::at(gear.center(), GEAR_GLYPH), badges.gear());
        }
        (canvas, shown)
    }
}
