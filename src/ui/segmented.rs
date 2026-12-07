//! A segmented control with a glass pill that slides to the chosen segment.

use egui::{Align2, Id, Rect, Sense, pos2, vec2};

use super::canvas::{Canvas, fade};
use super::color::{self, label, secondary_label};
use super::controls;
use super::font;
use super::glass::{self, Glass};
use super::spring::{lerp, smoothstep};

const SLIDE_SECONDS: f32 = 0.22;
const INSET: f32 = 2.0;
const TITLE_PAD: f32 = 6.0;
const DISABLED: f32 = 0.45;

/// A segmented control that takes input while `live`. When it can't, it dims like a switch does.
pub fn segmented(
    ui: &egui::Ui,
    canvas: &mut Canvas,
    rect: Rect,
    id: Id,
    titles: &[&str],
    selected: usize,
    live: bool,
) -> Option<usize> {
    segmented_as(ui, canvas, rect, id, titles, selected, (live, live))
}

/// Like [`segmented`], with the dimming apart from the input: `(live, enabled)`. A preview isn't live but
/// isn't disabled either, so it keeps its full brightness.
pub fn segmented_as(
    ui: &egui::Ui,
    canvas: &mut Canvas,
    rect: Rect,
    id: Id,
    titles: &[&str],
    selected: usize,
    (live, enabled): (bool, bool),
) -> Option<usize> {
    if titles.is_empty() {
        return None;
    }
    let mark = canvas.mark();
    let lit = controls::animate(ui, id.with("enabled"), enabled);
    let width = rect.width() / titles.len() as f32;
    let segment = |index: usize| {
        Rect::from_min_size(pos2(rect.left() + width * index as f32, rect.top()), vec2(width, rect.height()))
    };
    canvas.rect(rect, rect.height() * 0.5, color::quaternary_label());
    let slid = ui.ctx().animate_value_with_time(id.with("at"), selected as f32, SLIDE_SECONDS);
    let at = slid.floor() + smoothstep(0.0, 1.0, slid.fract());
    let pill =
        Rect::from_min_size(pos2(rect.left() + width * at, rect.top()), vec2(width, rect.height())).shrink(INSET);
    if selected < titles.len() {
        glass::paint(canvas, pill, pill.height() * 0.5, Glass::CONTROL);
    }

    let mut picked = None;
    for (index, title) in titles.iter().enumerate() {
        let slot = segment(index);
        let hovered = live && {
            let response = ui.interact(slot, id.with(index), Sense::click());
            if response.clicked() && index != selected {
                picked = Some(index);
            }
            response.hovered()
        };
        let hover = controls::animate(ui, id.with(("hover", index)), hovered);
        let emphasis = (1.0 - (at - index as f32).abs()).clamp(0.0, 1.0).max(0.5 * hover);
        let tint = color::mix(secondary_label(), label(), emphasis);
        let title = controls::truncate(canvas, title, font::section(), (width - 2.0 * TITLE_PAD).max(0.0));
        canvas.text(slot.center(), Align2::CENTER_CENTER, title, font::section(), tint);
    }
    if lit < 1.0 {
        for shape in canvas.since(mark) {
            fade(shape, lerp(DISABLED, 1.0, lit));
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use egui::Shape;

    use super::*;

    const RECT: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(186.0, 24.0));

    fn drawn(titles: &[&str], state: (bool, bool)) -> Vec<Shape> {
        let ctx = egui::Context::default();
        font::install(&ctx);
        let mut shapes = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut canvas = Canvas::new(ui.painter());
            segmented_as(ui, &mut canvas, RECT, Id::new("seg"), titles, 0, state);
            shapes = canvas.shapes;
        });
        output.textures_delta.clear();
        shapes
    }

    fn words(shapes: &[Shape]) -> Vec<String> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    fn track_alpha(shapes: &[Shape]) -> u8 {
        let Some(Shape::Rect(track)) = shapes.first() else { panic!("a track first") };
        track.fill.a()
    }

    #[test]
    fn long_titles_are_cut_to_their_segment() {
        let shapes = drawn(&["Automatic", "A rather long title", "Dark", "Light"], (true, true));
        let shown = words(&shapes);
        assert_eq!(shown.len(), 4);
        assert!(shown[1].ends_with('…'), "{shown:?}");
        assert_eq!(shown[2], "Dark");
        let ctx = egui::Context::default();
        font::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let canvas = Canvas::new(ui.painter());
            for title in &shown {
                let width = canvas.text_width(title.as_str(), font::section());
                assert!(width <= RECT.width() / 4.0 - 2.0 * TITLE_PAD + 0.5, "{title}: {width}");
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn short_titles_are_left_alone() {
        assert_eq!(words(&drawn(&["On", "Off"], (true, true))), ["On", "Off"]);
    }

    #[test]
    fn a_disabled_control_dims_and_a_preview_does_not() {
        let enabled = track_alpha(&drawn(&["On", "Off"], (true, true)));
        let disabled = track_alpha(&drawn(&["On", "Off"], (false, false)));
        let preview = track_alpha(&drawn(&["On", "Off"], (false, true)));
        assert!(disabled < enabled, "disabled {disabled} against {enabled}");
        assert_eq!(preview, enabled, "a preview isn't disabled, only not live");
    }
}
