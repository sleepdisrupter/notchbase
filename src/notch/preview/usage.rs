//! Sample plan usage cards for the `stats-usage` previews. Only the headless snapshots use them: a running notchbase
//! shows its real cards.

use std::time::{Duration, SystemTime};

use notchbase_usage::{Amount, FIVE_HOURS, State, UsageSource, WEEK, Window};

use super::Preview;
use crate::notch::Notch;

impl Notch {
    /// The plan usage cards of the `stats-usage` previews: one agent, four agents in different states, and four agents
    /// that have no numbers.
    pub fn previewed_sources(&self) -> Option<Vec<UsageSource>> {
        let now = SystemTime::now();
        Some(match self.preview? {
            Preview::StatsUsage => vec![claude(now, 0.34, 0.58)],
            Preview::StatsUsageMany => vec![claude(now, 0.87, 0.41), chatgpt(now), gemini(now), copilot(now)],
            Preview::StatsUsageStates => vec![
                UsageSource::new("claude", "Claude", false),
                state("codex", "ChatGPT", false, State::SignedOut),
                state("gemini", "Gemini", true, State::Expired),
                state("copilot", "Copilot", true, State::Error("Can't reach GitHub".into())),
            ],
            _ => return None,
        })
    }
}

fn after(now: SystemTime, minutes: u64) -> Option<SystemTime> {
    Some(now + Duration::from_secs(minutes * 60))
}

fn window(label: &str, used: f32, resets: Option<SystemTime>, minutes: Option<u64>) -> Window {
    Window { used: Some(used), resets_at: resets, minutes, ..Window::new(label) }
}

fn counted(label: &str, used: f64, limit: f64, resets: Option<SystemTime>) -> Window {
    Window { amount: Some(Amount { used, limit }), resets_at: resets, ..Window::new(label) }
}

fn state(id: &'static str, title: &'static str, fragile: bool, state: State) -> UsageSource {
    UsageSource { state, ..UsageSource::new(id, title, fragile) }
}

fn ready(id: &'static str, title: &'static str, fragile: bool, windows: Vec<Window>, read: SystemTime) -> UsageSource {
    UsageSource { windows, updated_at: Some(read), ..state(id, title, fragile, State::Ready) }
}

fn claude(now: SystemTime, session: f32, week: f32) -> UsageSource {
    let windows = vec![
        window(FIVE_HOURS, session, after(now, 2 * 60 + 14), Some(300)),
        window(WEEK, week, after(now, 3 * 24 * 60 + 4 * 60), Some(10_080)),
    ];
    ready("claude", "Claude", false, windows, now)
}

/// ChatGPT's numbers were read 25 minutes ago, so its card says how old they are.
fn chatgpt(now: SystemTime) -> UsageSource {
    let windows = vec![
        window(FIVE_HOURS, 0.12, after(now, 4 * 60 + 2), Some(300)),
        window(WEEK, 0.29, after(now, 5 * 24 * 60 + 9 * 60), Some(10_080)),
    ];
    ready("codex", "ChatGPT", false, windows, now - Duration::from_secs(25 * 60))
}

/// Five models, so the card lists the four fullest and says it left one out.
fn gemini(now: SystemTime) -> UsageSource {
    let resets = after(now, 9 * 60 + 30);
    let windows = vec![
        counted("gemini-2.5-flash", 880.0, 1000.0, resets),
        counted("gemini-2.5-flash-lite", 40.0, 1000.0, resets),
        counted("gemini-2.5-pro", 100.0, 100.0, resets),
        counted("gemini-3-pro-preview", 12.0, 100.0, resets),
        counted("gemini-3-flash-preview", 31.0, 500.0, resets),
    ];
    ready("gemini", "Gemini", true, windows, now)
}

/// A month's premium requests, spent beyond the allowance.
fn copilot(now: SystemTime) -> UsageSource {
    let windows = vec![counted("Premium requests", 312.0, 300.0, after(now, 23 * 24 * 60))];
    ready("copilot", "Copilot", true, windows, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Style;

    /// Draws every usage card of the previews as one tall page, which the open panel would have to scroll to show.
    #[test]
    #[ignore = "writes PNGs of the whole Stats page to target/snapshots; run it by name to look at a change"]
    fn whole_usage_pages() {
        use egui::{Pos2, Rect, vec2};

        use crate::pages::PageCtx;
        use crate::pages::stats::StatsPage;
        use crate::stats::Snapshot;
        use crate::ui::canvas::Canvas;
        use crate::ui::snapshot::{Atlas, folder, rasterize};

        const SCALE: f32 = 2.0;
        let screen = vec2(380.0, 1100.0);
        for (preview, name) in [
            (Preview::StatsUsage, "usage"),
            (Preview::StatsUsageMany, "usage-many"),
            (Preview::StatsUsageStates, "usage-states"),
        ] {
            let sources = Notch::with_preview(Style::Island, None, Some(preview)).previewed_sources().unwrap();
            let snapshot = Snapshot { sources, ..Snapshot::default() };
            let ctx = egui::Context::default();
            crate::ui::font::install(&ctx);
            ctx.set_pixels_per_point(SCALE);
            let (mut page, mut atlas, mut primitives) = (StatsPage::default(), Atlas::default(), Vec::new());
            let start = std::time::Instant::now();
            for frame in 0..60 {
                let input =
                    egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)), ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| {
                    let mut canvas = Canvas::new(ui.painter());
                    let rect = Rect::from_min_size(Pos2::new(20.0, 10.0), vec2(340.0, 1000.0));
                    let now = start + std::time::Duration::from_millis(frame * 16);
                    let mut ctx = PageCtx { ui, canvas: &mut canvas, rect, alpha: 1.0, dt: 1.0 / 60.0, now };
                    page.ui(&mut ctx, &snapshot, None);
                    for shape in canvas.shapes {
                        ui.painter().add(shape);
                    }
                });
                atlas.keep(&mut output);
                if frame == 59 {
                    primitives = ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
                }
            }
            rasterize(&primitives, &atlas, screen, SCALE)
                .over_desk()
                .save(folder().join(format!("stats-{name}-page.png")))
                .expect("a written snapshot");
        }
    }
}
