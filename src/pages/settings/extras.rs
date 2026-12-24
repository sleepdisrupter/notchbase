//! Which menu bar icons stay in the menu bar while menu bar mode is on: one switch for all of macOS's own, then one
//! per icon.

use egui::{Id, Rect};

use super::rows::{Row, Toggle, toggled};
use super::search::Said;
use crate::bridge::{Action, ExtraIcon, MenuBarView, MenuExtra};
use crate::pages::PageCtx;

pub(super) const TITLE: &str = "Keep in the menu bar";
pub(super) const HINT: &str = "Icons move when you close Settings";
const ALL_OF_MACOS: &str = "All macOS icons";
const WORDS: &str = "menubar menu bar icons show hide keep visible system status items";
const STAYS: &str = "In the menu bar";
const TUCKED: &str = "In notchbase's menu";
const WILL_STAY: &str = "Goes to the menu bar";
const WILL_TUCK: &str = "Goes to notchbase's menu";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ExtraRow {
    AllOfMacos,
    /// One icon, by its key.
    One(String),
}

fn from_macos(extra: &&MenuExtra) -> bool {
    matches!(extra.icon, ExtraIcon::System(_))
}

/// macOS's own first, as they are the ones people miss.
pub(super) fn rows(view: &MenuBarView) -> Vec<ExtraRow> {
    if !view.on || !view.allowed || !view.ready {
        return Vec::new();
    }
    let (own, apps): (Vec<&MenuExtra>, Vec<&MenuExtra>) = view.extras.iter().partition(from_macos);
    let all = (own.len() > 1).then_some(ExtraRow::AllOfMacos);
    all.into_iter().chain(own.into_iter().chain(apps).map(|extra| ExtraRow::One(extra.key.clone()))).collect()
}

impl ExtraRow {
    fn about<'a>(&self, view: &'a MenuBarView) -> Vec<&'a MenuExtra> {
        match self {
            ExtraRow::AllOfMacos => view.extras.iter().filter(from_macos).collect(),
            ExtraRow::One(key) => view.extras.iter().filter(|extra| extra.key == *key).collect(),
        }
    }

    /// Title, detail and whether it's on, or `None` once the icon is gone.
    fn state(&self, view: &MenuBarView) -> Option<(String, String, bool)> {
        let about = self.about(view);
        let staying = about.iter().filter(|extra| view.will_stay(extra)).count();
        let first = about.first()?;
        Some(match self {
            ExtraRow::AllOfMacos => {
                let names: Vec<&str> = about.iter().map(|extra| extra.name.as_str()).collect();
                (ALL_OF_MACOS.to_owned(), names.join(", "), staying == about.len())
            }
            ExtraRow::One(_) => {
                let detail = match (first.stays, staying > 0) {
                    (true, true) => STAYS,
                    (false, false) => TUCKED,
                    (false, true) => WILL_STAY,
                    (true, false) => WILL_TUCK,
                };
                (first.name.clone(), detail.to_owned(), staying > 0)
            }
        })
    }

    pub(super) fn said(&self, view: &MenuBarView) -> Option<Said> {
        let (title, detail, _) = self.state(view)?;
        Some(Said { title, detail, words: WORDS })
    }

    pub(super) fn paint(&self, ctx: &mut PageCtx<'_>, rect: Rect, view: &MenuBarView, live: bool) -> Option<Action> {
        let (title, detail, on) = self.state(view)?;
        let id = match self {
            ExtraRow::AllOfMacos => Id::new("notchbase.settings.keep-macos"),
            ExtraRow::One(key) => Id::new(("notchbase.settings.keep", key)),
        };
        let row = Row { rect, title: &title, detail: &detail };
        let keys = || self.about(view).into_iter().map(|extra| extra.key.clone()).collect();
        toggled(ctx, &row, &Toggle { id, on, enabled: live }).then(|| Action::KeepMenuExtras(keys(), !on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::menu_bar::sample;

    #[test]
    fn macos_icons_come_first_under_one_switch() {
        let view = sample::view();
        let one = |id: u64| ExtraRow::One(format!("key-{id}"));
        assert_eq!(rows(&view), [ExtraRow::AllOfMacos, one(3), one(4), one(2), one(1)]);
        assert!(rows(&MenuBarView { on: false, ..view.clone() }).is_empty());
        assert!(rows(&MenuBarView { ready: false, ..view }).is_empty(), "nothing to choose from yet");
    }

    #[test]
    fn a_row_says_where_its_icon_is_and_where_it_goes() {
        let mut view = sample::view();
        let battery = ExtraRow::One("key-3".into());
        let state = |view: &MenuBarView, row: &ExtraRow| row.state(view).map(|(_, detail, on)| (detail, on));
        assert_eq!(state(&view, &battery), Some((TUCKED.into(), false)));
        view.ask_to_keep("key-3", true);
        assert_eq!(state(&view, &battery), Some((WILL_STAY.into(), true)));
        assert!(!state(&view, &ExtraRow::AllOfMacos).expect("a row").1, "not all of them yet");
        view.ask_to_keep("key-4", true);
        assert_eq!(state(&view, &ExtraRow::AllOfMacos), Some(("Battery, Wi-Fi".into(), true)));
        view.ask_to_keep("key-3", false);
        assert_eq!(view.moves, [("key-4".to_owned(), true)], "back to how it is means nothing to move");
        assert_eq!(state(&view, &ExtraRow::One("gone".into())), None);
    }
}
