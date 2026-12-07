//! Text with figures of one width: every digit takes the room of the widest one, so a number that ticks over
//! doesn't make the words around it shift. San Francisco's digits are proportional ("1" is narrower than "0")
//! and egui can't switch on tabular figures, so [`Canvas`] sets text in the [`figures`](crate::font::figures)
//! face one digit at a time in equal cells. The result is still a single galley, and measuring and painting
//! take the same path.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Galley};

use crate::font;

const DIGITS: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];

/// Lays `text` out on one line, with its digits centered in cells as wide as the widest digit of `font`.
pub(crate) fn layout(painter: &egui::Painter, text: String, font: FontId, color: Color32) -> Arc<Galley> {
    if !text.chars().any(|c| c.is_ascii_digit()) {
        return painter.layout_no_wrap(text, font, color);
    }
    let cell =
        painter.fonts_mut(|fonts| DIGITS.iter().map(|digit| fonts.glyph_width(&font, *digit)).fold(0.0, f32::max));
    let widths: Vec<f32> = painter.fonts_mut(|fonts| text.chars().map(|c| fonts.glyph_width(&font, c)).collect());
    painter.layout_job(job(&text, &widths, cell, font, color))
}

fn job(text: &str, widths: &[f32], cell: f32, font: FontId, color: Color32) -> LayoutJob {
    let format = TextFormat::simple(font, color);
    let mut job = LayoutJob { wrap: egui::text::TextWrapping::no_max_width(), ..LayoutJob::default() };
    let mut plain = String::new();
    for (c, width) in text.chars().zip(widths) {
        if !c.is_ascii_digit() {
            plain.push(c);
            continue;
        }
        if !plain.is_empty() {
            job.append(&std::mem::take(&mut plain), 0.0, format.clone());
        }
        // egui only spaces letters between glyphs of one section, so the room after a digit rides on the
        // empty section that follows it.
        let spare = ((cell - width) * 0.5).max(0.0);
        job.append(c.encode_utf8(&mut [0; 4]), spare, format.clone());
        job.append("", spare, format.clone());
    }
    if !plain.is_empty() {
        job.append(&plain, 0.0, format);
    }
    job
}

/// Whether text in `font` is set with figures of one width.
pub(crate) fn applies(font: &FontId) -> bool {
    font::is_figures(font)
}

#[cfg(test)]
mod tests {
    use egui::{Align2, pos2};

    use super::*;
    use crate::canvas::Canvas;

    /// Runs `check` on a canvas whose context has the system fonts.
    fn with_canvas(check: impl FnOnce(&mut Canvas)) {
        let ctx = egui::Context::default();
        font::install(&ctx);
        let mut check = Some(check);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut canvas = Canvas::new(ui.painter());
            if let Some(check) = check.take() {
                check(&mut canvas);
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn every_digit_takes_the_same_room() {
        with_canvas(|canvas| {
            let width = |text: &str| canvas.text_width(text, font::figures(12.0));
            let zero = width("0");
            for digit in DIGITS {
                assert!((width(&digit.to_string()) - zero).abs() < 0.01, "{digit} is as wide as 0");
            }
            let clocks = ["00:00", "11:11", "88:88", "12:34", "59:59"].map(width);
            assert!(clocks.iter().all(|w| (w - clocks[0]).abs() < 0.01), "clocks don't breathe: {clocks:?}");
            // The proportional face really does vary, which is why the cells are needed.
            let plain = |text: &str| canvas.text_width(text, font::regular(12.0));
            assert!(plain("11") < plain("00") - 0.5 || plain("1") < plain("0"), "regular digits differ");
        });
    }

    #[test]
    fn digits_are_never_narrower_than_their_cell() {
        with_canvas(|canvas| {
            let cell = canvas.text_width("0", font::figures(30.0));
            let widest =
                DIGITS.iter().map(|d| canvas.text_width(d.to_string(), font::regular(30.0))).fold(0.0, f32::max);
            assert!(cell >= widest - 0.01, "{cell} holds the widest digit {widest}");
        });
    }

    #[test]
    fn letters_and_punctuation_keep_their_own_widths() {
        with_canvas(|canvas| {
            for text in ["Hello", ":", "min", "%", "-"] {
                let figures = canvas.text_width(text, font::figures(12.0));
                let plain = canvas.text_width(text, font::regular(12.0));
                assert!((figures - plain).abs() < 0.01, "{text}: {figures} against {plain}");
            }
            let with_unit = canvas.text_width("5 min", font::figures(12.0));
            let cell = canvas.text_width("5", font::figures(12.0));
            let rest = canvas.text_width(" min", font::regular(12.0));
            assert!((with_unit - cell - rest).abs() < 0.5, "{with_unit} = {cell} + {rest}");
        });
    }

    #[test]
    fn painting_matches_measuring_in_one_shape() {
        with_canvas(|canvas| {
            let font = font::figures(18.0);
            let rect = canvas.text(pos2(10.0, 10.0), Align2::LEFT_CENTER, "10:41", font.clone(), Color32::WHITE);
            assert_eq!(canvas.shapes.len(), 1, "one galley, so shape counts don't change");
            assert!((rect.width() - canvas.text_width("10:41", font.clone())).abs() < 0.01);
            assert_eq!(canvas.text_size("10:41", font.clone()).y, canvas.text_size("hello", font).y);
        });
    }

    #[test]
    fn digits_sit_in_the_middle_of_their_cell() {
        with_canvas(|canvas| {
            let font = font::figures(30.0);
            let galley = crate::figures::layout(canvas.painter(), "1".into(), font.clone(), Color32::WHITE);
            let glyph = &galley.rows[0].glyphs[0];
            let cell = canvas.text_width("1", font);
            let (left, right) = (glyph.pos.x, cell - (glyph.pos.x + glyph.advance_width));
            assert!((left - right).abs() < 1.5, "centered (glyphs snap to whole pixels): {left} before, {right} after");
        });
    }
}
