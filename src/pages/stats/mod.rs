//! The Stats page: gauges for the CPU, GPU, memory and disk, then the temperature card, with a plan usage card for every
//! agent that has one below, and the week of the agent chosen for it.
//! Picking a gauge lists the apps or the storage behind it.

mod apps;
mod arc;
mod card;
mod format;
mod gauges;
mod heat;
mod storage;
mod tone;
mod week;

use egui::{Rect, vec2};

use super::PageCtx;
use crate::assistant::Provider;
use crate::bridge::Action;
use crate::stats::Snapshot;
use apps::AppList;
use card::UsageCards;
use gauges::{GAUGES_H, Gauges};
use heat::HeatCard;
use storage::StorageList;

#[derive(Default)]
pub struct StatsPage {
    gauges: Gauges,
    apps: AppList,
    storage: StorageList,
    heat: HeatCard,
    cards: UsageCards,
}

impl StatsPage {
    pub fn estimate() -> f32 {
        GAUGES_H
    }

    /// `assistant` is the agent whose week is charted under the cards, which list every agent that has a plan. It has
    /// no week while it has no card.
    pub fn height(&self, stats: &Snapshot, assistant: Option<Provider>) -> f32 {
        let top = GAUGES_H + self.lists_height() + self.heat.height();
        let week = charted(stats, assistant).map_or(0.0, |assistant| week::height(stats.history.week(assistant)));
        top + self.cards.height(stats) + week
    }

    pub fn ui(&mut self, ctx: &mut PageCtx<'_>, stats: &Snapshot, assistant: Option<Provider>) -> Vec<Action> {
        let rect = ctx.rect;
        let gauges = Rect::from_min_size(rect.min, vec2(rect.width(), GAUGES_H));
        let mut actions = Vec::new();
        if let Some(picked) = self.gauges.ui(ctx, stats, gauges) {
            actions.push(Action::ListApps(Some(picked).filter(|picked| stats.listing != Some(*picked))));
        }
        actions.extend(self.apps.ui(ctx, stats, gauges.left_bottom(), rect.width()));
        let under_apps = gauges.left_bottom() + vec2(0.0, self.apps.height());
        actions.extend(self.storage.ui(ctx, stats, under_apps, rect.width()));
        let heat_top = gauges.bottom() + self.lists_height();
        self.heat.paint(ctx, stats, heat_top);
        let cards_top = heat_top + self.heat.height();
        actions.extend(self.cards.ui(ctx, stats, cards_top));
        if let Some(assistant) = charted(stats, assistant) {
            week::paint(ctx, cards_top + self.cards.height(stats), stats.history.week(assistant), assistant);
        }
        actions
    }

    pub fn is_animating(&self) -> bool {
        self.cards.is_animating()
            || self.gauges.is_animating()
            || self.apps.is_animating()
            || self.storage.is_animating()
            || self.heat.is_animating()
    }

    fn lists_height(&self) -> f32 {
        self.apps.height() + self.storage.height()
    }
}

/// The agent whose week is charted: the chosen one, once its card is on the page.
fn charted(stats: &Snapshot, assistant: Option<Provider>) -> Option<Provider> {
    assistant.filter(|assistant| stats.source(*assistant).is_some())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use notchbase_usage::{State, UsageSource, Window};

    use super::*;
    use crate::pages::harness::{Harness, PAGE, press, release};
    use crate::stats::{USAGE_STALE_AFTER, Week};
    use card::SPACE_ABOVE as GAP;

    fn window(label: &str, used: f32) -> Window {
        Window { used: Some(used), ..Window::new(label) }
    }

    fn claude() -> UsageSource {
        UsageSource {
            state: State::Ready,
            windows: vec![window("5 hours", 0.3), window("Week", 0.6)],
            updated_at: Some(SystemTime::now()),
            ..UsageSource::new("claude", "Claude", false)
        }
    }

    fn gemini() -> UsageSource {
        UsageSource { state: State::SignedOut, ..UsageSource::new("gemini", "Gemini", true) }
    }

    fn copilot() -> UsageSource {
        UsageSource {
            state: State::Ready,
            windows: vec![window("Premium requests", 0.5)],
            updated_at: Some(SystemTime::now()),
            ..UsageSource::new("copilot", "Copilot", true)
        }
    }

    fn with(sources: Vec<UsageSource>) -> Snapshot {
        Snapshot { sources, ..Snapshot::default() }
    }

    fn stack(sources: &[UsageSource]) -> f32 {
        GAUGES_H + sources.iter().map(|source| GAP + card::height(source)).sum::<f32>()
    }

    /// Draws one frame and returns what it said and did.
    fn frame(harness: &mut Harness, page: &mut StatsPage, stats: &Snapshot) -> (Vec<String>, Vec<Action>) {
        harness.frame(Vec::new(), |ctx| {
            let mark = ctx.canvas.mark();
            let actions = page.ui(ctx, stats, None);
            let texts = ctx
                .canvas
                .since(mark)
                .iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
            (texts, actions)
        })
    }

    fn settle(harness: &mut Harness, page: &mut StatsPage, stats: &Snapshot) {
        for _ in 0..600 {
            frame(harness, page, stats);
        }
    }

    #[test]
    fn page_stacks_gauges_over_a_card_for_each_agent() {
        let page = StatsPage::default();
        for sources in [vec![claude()], vec![claude(), gemini()], vec![claude(), gemini(), copilot()]] {
            assert_eq!(page.height(&with(sources.clone()), None), stack(&sources));
        }
        assert_eq!(page.height(&Snapshot::default(), None), GAUGES_H, "no agent with a plan, no cards");
        assert!(!page.is_animating());
    }

    #[test]
    fn fewer_limits_is_shorter() {
        let page = StatsPage::default();
        let loading = UsageSource::new("claude", "Claude", false);
        let weekly = UsageSource { windows: vec![window("Week", 0.4)], ..claude() };
        assert!(page.height(&with(vec![weekly]), None) < page.height(&with(vec![loading]), None));
    }

    #[test]
    fn week_only_for_the_chosen_agent() {
        let page = StatsPage::default();
        let codex_card = UsageSource { state: State::SignedOut, ..UsageSource::new("codex", "ChatGPT", false) };
        let mut snapshot = with(vec![claude(), codex_card]);
        let bare = page.height(&snapshot, Some(Provider::Claude));
        snapshot.history.chatgpt = Week::ending_today([None, None, None, None, None, None, Some(0.4)]);
        assert_eq!(page.height(&snapshot, Some(Provider::Claude)), bare, "no Claude samples, no strip");
        assert_eq!(page.height(&snapshot, None), bare);
        let codex = page.height(&snapshot, Some(Provider::Codex));
        assert_eq!(codex, bare + week::height(&snapshot.history.chatgpt));
        assert!(week::height(&snapshot.history.chatgpt) > 0.0);
        snapshot.sources.pop();
        assert_eq!(page.height(&snapshot, Some(Provider::Codex)), stack(&snapshot.sources), "no card, no week");
    }

    #[test]
    fn cards_come_and_go_with_their_agent_switch() {
        let (mut harness, mut page) = (Harness::new(), StatsPage::default());
        let both = with(vec![claude(), gemini()]);
        let (texts, _) = frame(&mut harness, &mut page, &both);
        assert_eq!(page.height(&both, None), stack(&both.sources), "the first frame is already as tall as it will be");
        assert!(texts.iter().any(|text| text == "Claude") && texts.iter().any(|text| text == "Gemini"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Sign in to the Gemini CLI to see usage"), "{texts:?}");

        let only_claude = with(vec![claude()]);
        frame(&mut harness, &mut page, &only_claude);
        let folding = page.height(&only_claude, None);
        assert!(
            stack(&only_claude.sources) < folding && folding < stack(&both.sources),
            "folds, doesn't jump: {folding}"
        );
        assert!(page.is_animating());
        let mut previous = folding;
        for _ in 0..600 {
            let (texts, _) = frame(&mut harness, &mut page, &only_claude);
            let height = page.height(&only_claude, None);
            assert!(height <= previous + 0.001, "only ever shrinks");
            previous = height;
            if !page.is_animating() {
                assert!(!texts.iter().any(|text| text == "Gemini"), "gone once folded: {texts:?}");
            }
        }
        assert_eq!(page.height(&only_claude, None), stack(&only_claude.sources));
        assert!(!page.is_animating());

        let three = with(vec![claude(), gemini(), copilot()]);
        frame(&mut harness, &mut page, &three);
        assert!(page.height(&three, None) < stack(&three.sources), "grows in, doesn't jump");
        settle(&mut harness, &mut page, &three);
        assert_eq!(page.height(&three, None), stack(&three.sources));

        let none = with(Vec::new());
        settle(&mut harness, &mut page, &none);
        assert_eq!(page.height(&none, None), GAUGES_H, "every agent off, nothing left");
    }

    #[test]
    fn a_page_that_was_away_shows_the_cards_as_they_are() {
        let (mut harness, mut page) = (Harness::new(), StatsPage::default());
        let both = with(vec![claude(), gemini()]);
        settle(&mut harness, &mut page, &both);
        harness.now += Duration::from_secs(5);
        let only_claude = with(vec![claude()]);
        frame(&mut harness, &mut page, &only_claude);
        assert_eq!(page.height(&only_claude, None), stack(&only_claude.sources), "no folding on opening");
    }

    #[test]
    fn stale_numbers_say_so_and_fresh_ones_stay_quiet() {
        let (mut harness, mut page) = (Harness::new(), StatsPage::default());
        let fresh = with(vec![claude()]);
        let (texts, _) = frame(&mut harness, &mut page, &fresh);
        assert!(!texts.iter().any(|text| text.starts_with("Updated")), "{texts:?}");
        let old = SystemTime::now() - USAGE_STALE_AFTER - Duration::from_secs(5 * 60);
        let stale = with(vec![UsageSource { updated_at: Some(old), ..claude() }]);
        let (texts, _) = frame(&mut harness, &mut page, &stale);
        assert!(texts.iter().any(|text| text == "Updated 25m ago"), "{texts:?}");
    }

    #[test]
    fn pressing_a_card_reads_every_agents_usage_again() {
        let (mut harness, mut page) = (Harness::new(), StatsPage::default());
        let stats = with(vec![claude(), copilot()]);
        settle(&mut harness, &mut page, &stats);
        let second = PAGE.top() + stack(&stats.sources[..1]) + GAP + 20.0;
        let at = egui::pos2(PAGE.center().x, second);
        let mut actions = Vec::new();
        for events in [vec![egui::Event::PointerMoved(at)], press(at), release(at)] {
            actions.extend(harness.frame(events, |ctx| page.ui(ctx, &stats, None)));
        }
        assert_eq!(actions, [Action::RefreshStats]);
        assert!(page.is_animating(), "the glyph turns while it reads");
    }
}
