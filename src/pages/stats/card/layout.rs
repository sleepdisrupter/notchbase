//! Where each row of a provider's card goes and how tall the card is.

use egui::{Rect, pos2, vec2};

use super::model::Shape;
use crate::ui::metrics;

pub(super) const PAD: f32 = metrics::CARD_RADIUS;
pub(super) const TOP: f32 = 12.0;
pub(super) const TITLE_H: f32 = 16.0;
pub(super) const LINE_H: f32 = 14.0;
pub(super) const MESSAGE_GAP: f32 = 8.0;
/// The space above each card: cards stack like the page's other sections.
pub(super) const GAP: f32 = metrics::SECTION_GAP;
const TITLE_GAP: f32 = 10.0;
const BAR_GAP: f32 = 6.0;
const BAR_H: f32 = 6.0;
const ROW_H: f32 = LINE_H + BAR_GAP + BAR_H;
const ROW_GAP: f32 = 12.0;
const BOTTOM: f32 = 14.0;
const NOTE_GAP: f32 = 4.0;
const MORE_GAP: f32 = 10.0;
const MESSAGE_H: f32 = TOP + TITLE_H + MESSAGE_GAP + LINE_H + BOTTOM;

pub(super) fn height(shape: Shape) -> f32 {
    match shape {
        Shape::Placeholder(rows) => rows_height(rows),
        Shape::Lines { shown, more } => rows_height(shown) + if more > 0 { MORE_GAP + LINE_H } else { 0.0 },
        Shape::Message { note } => MESSAGE_H + if note { NOTE_GAP + LINE_H } else { 0.0 },
    }
}

fn rows_height(rows: usize) -> f32 {
    TOP + TITLE_H + TITLE_GAP + rows as f32 * (ROW_H + ROW_GAP) - ROW_GAP + BOTTOM
}

pub(super) struct RowRect {
    pub(super) line_y: f32,
    pub(super) bar: Rect,
}

pub(super) fn row_rect(card: Rect, slot: usize) -> RowRect {
    let top = card.top() + TOP + TITLE_H + TITLE_GAP + slot as f32 * (ROW_H + ROW_GAP);
    let bar =
        Rect::from_min_size(pos2(card.left() + PAD, top + LINE_H + BAR_GAP), vec2(card.width() - 2.0 * PAD, BAR_H));
    RowRect { line_y: top + LINE_H * 0.5, bar }
}

/// The line under the last row that says how many limits were left out.
pub(super) fn more_y(card: Rect, rows: usize) -> f32 {
    row_rect(card, rows.saturating_sub(1)).bar.bottom() + MORE_GAP + LINE_H * 0.5
}

/// The line under a message that says where it comes from.
pub(super) fn note_y(card: Rect) -> f32 {
    card.top() + TOP + TITLE_H + MESSAGE_GAP + LINE_H + NOTE_GAP + LINE_H * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_follows_the_rows_shown() {
        let one = height(Shape::Lines { shown: 1, more: 0 });
        let two = height(Shape::Lines { shown: 2, more: 0 });
        assert_eq!(two, TOP + TITLE_H + TITLE_GAP + 2.0 * ROW_H + ROW_GAP + BOTTOM);
        assert_eq!(two - one, ROW_H + ROW_GAP);
        assert_eq!(height(Shape::Placeholder(2)), two, "loading keeps room for the rows to come");
        assert_eq!(height(Shape::Message { note: false }), MESSAGE_H);
        assert_eq!(height(Shape::Message { note: true }), MESSAGE_H + NOTE_GAP + LINE_H);
    }

    #[test]
    fn rows_end_at_the_card_bottom() {
        for rows in [1, 2, 4] {
            let card = Rect::from_min_size(pos2(0.0, 0.0), vec2(340.0, height(Shape::Lines { shown: rows, more: 0 })));
            assert_eq!(row_rect(card, rows - 1).bar.bottom() + BOTTOM, card.bottom());
        }
    }

    #[test]
    fn the_left_out_line_sits_inside_the_card() {
        let shape = Shape::Lines { shown: 4, more: 2 };
        let card = Rect::from_min_size(pos2(0.0, 0.0), vec2(340.0, height(shape)));
        let line = Rect::from_center_size(pos2(100.0, more_y(card, 4)), vec2(10.0, LINE_H));
        assert!(card.contains_rect(line) && line.top() > row_rect(card, 3).bar.bottom());
        assert!(height(shape) > height(Shape::Lines { shown: 4, more: 0 }));
    }

    #[test]
    fn a_note_sits_inside_the_card() {
        let card = Rect::from_min_size(pos2(0.0, 0.0), vec2(340.0, height(Shape::Message { note: true })));
        let line = Rect::from_center_size(pos2(100.0, note_y(card)), vec2(10.0, LINE_H));
        assert!(card.contains_rect(line));
    }
}
