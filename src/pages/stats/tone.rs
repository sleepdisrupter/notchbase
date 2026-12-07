//! The usage color: the agent's own, which turns honey as a limit nears and garnet as it is hit.

use egui::Color32;

use crate::assistant::Provider;
use crate::ui::spring::smoothstep;
use crate::ui::{agent_mark, color};

const HONEY_FROM: f32 = 0.70;
const HONEY_FULL: f32 = 0.85;
const GARNET_FROM: f32 = 0.90;
const GARNET_FULL: f32 = 1.0;

pub(super) fn usage(assistant: Provider, used: f32) -> Color32 {
    warm(agent_mark::tint(assistant), used)
}

/// The color of the agent with this registry key: Claude's and ChatGPT's own, pearl for every other.
pub(super) fn accent(id: &str) -> Color32 {
    Provider::from_key(id).map_or(color::PEARL, agent_mark::tint)
}

/// `base` while there is room, honey as the limit comes close and garnet when it is reached.
pub(super) fn warm(base: Color32, used: f32) -> Color32 {
    let honey = color::mix(base, color::YELLOW, smoothstep(HONEY_FROM, HONEY_FULL, used));
    color::mix(honey, color::RED, smoothstep(GARNET_FROM, GARNET_FULL, used))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_warms_to_honey_then_garnet() {
        for assistant in Provider::all() {
            let own = accent(assistant.key());
            assert_eq!(usage(assistant, 0.2), own);
            assert_eq!(usage(assistant, HONEY_FROM), own);
            assert_eq!(usage(assistant, HONEY_FULL), color::YELLOW);
            assert_eq!(usage(assistant, GARNET_FROM), color::YELLOW);
            assert_eq!(usage(assistant, 1.0), color::RED);
        }
    }

    #[test]
    fn only_claude_and_chatgpt_keep_a_brand_color() {
        assert_eq!(accent("claude"), color::CLAUDE);
        assert_eq!(accent("codex"), color::CHATGPT);
        for id in ["gemini", "copilot", "nobody-knows-this"] {
            assert_eq!(accent(id), color::PEARL, "{id}");
        }
    }
}
