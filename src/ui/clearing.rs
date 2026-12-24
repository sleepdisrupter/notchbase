//! How an open panel, and a menu beside it, goes from black at the top to glass at the bottom.

use egui::{Color32, Mesh, Pos2, Rect, pos2, vec2};

use super::erase;
use super::spring::smoothstep;

/// How black it still is at the very bottom.
const BLACK_AT_BOTTOM: f32 = 0.08;
pub const CLEAR: f32 = 1.0 - BLACK_AT_BOTTOM;
/// How far down it starts, as a share of the height.
pub const FROM: f32 = 0.32;
const ROWS: f32 = 24.0;
const CELL: f32 = 6.0;
const ROW: f32 = 1.0;
/// Past the shape's own edge, which is softened.
const SOFT: f32 = 0.5;

/// What to cut out of the black `rect`, from `from` down and `overhang` past its other sides. `clear` says how much at
/// a point there, before the fade.
pub fn mesh(rect: Rect, from: f32, overhang: f32, clear: impl Fn(Pos2) -> f32) -> Option<Mesh> {
    if rect.bottom() - from <= 1.0 {
        return None;
    }
    let area =
        Rect::from_min_max(pos2(rect.left() - overhang, from), pos2(rect.right() + overhang, rect.bottom() + overhang));
    let cell = vec2(CELL, ((rect.bottom() - from) / ROWS).max(CELL * 0.5));
    Some(erase::grid(area, cell, |at| clear(at) * smoothstep(from, rect.bottom(), at.y)))
}

/// The same for a rounded `rect`, keeping to its shape, so nothing around it is cut.
pub fn rounded(rect: Rect, radius: f32) -> Option<Mesh> {
    let from = rect.top() + rect.height() * FROM;
    if rect.bottom() - from <= 1.0 {
        return None;
    }
    let (rect, radius) = (rect.expand(SOFT), radius + SOFT);
    let length = rect.bottom() - from;
    let rows = (length / ROW).ceil();
    let mut mesh = Mesh::default();
    for row in 0..=rows as u32 {
        let y = from + length * row as f32 / rows;
        let into = (y - (rect.bottom() - radius)).max(rect.top() + radius - y).clamp(0.0, radius);
        let short = radius - (radius * radius - into * into).sqrt();
        let color = Color32::from_white_alpha((CLEAR * smoothstep(from, rect.bottom(), y) * 255.0).round() as u8);
        mesh.colored_vertex(pos2(rect.left() + short, y), color);
        mesh.colored_vertex(pos2(rect.right() - short, y), color);
        if row > 0 {
            let last = 2 * row;
            mesh.add_triangle(last - 2, last - 1, last);
            mesh.add_triangle(last - 1, last, last + 1);
        }
    }
    Some(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_one_stays_inside_its_shape() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(180.0, 90.0));
        let mesh = rounded(rect, 14.0).expect("tall enough");
        assert!(mesh.vertices.iter().all(|vertex| rect.expand(SOFT + 0.01).contains(vertex.pos)));
        let bottom: Vec<_> = mesh.vertices.iter().filter(|vertex| vertex.pos.y > rect.bottom()).collect();
        assert!(bottom.iter().all(|vertex| vertex.pos.x >= 23.9 && vertex.pos.x <= 176.1), "clear of the corners");
        assert_eq!(mesh.vertices[0].color.a(), 0, "it begins as nothing");
        assert!(bottom[0].color.a() > 230);
        assert!(rounded(Rect::from_min_size(rect.min, vec2(50.0, 1.0)), 14.0).is_none());
    }
}
