use egui::Shape;

use super::row;
use crate::bridge::{FindState, FindView};
use crate::pages::find::field::{self, Look};
use crate::pages::find::icons::Icons;
use crate::pages::harness::{Harness, PAGE};

fn view() -> FindView {
    FindView { state: FindState::Ready, entries: 500, ..FindView::default() }
}

fn frame(
    harness: &mut Harness,
    look: &mut Look,
    draft: &str,
    view: &FindView,
    hit: Option<&crate::bridge::FindRow>,
) -> Vec<Shape> {
    harness.frame(Vec::new(), |ctx| {
        let mark = ctx.canvas.mark();
        let mut icons = Icons::default();
        field::paint(ctx, look, &mut None, (draft, view), (hit, &mut icons), true);
        ctx.canvas.since(mark).to_vec()
    })
}

#[test]
fn unfocused_query_stops_before_the_right_side() {
    let (mut harness, mut look) = (Harness::new(), Look::default());
    let long = "w".repeat(200);
    let hit = row("a");
    for _ in 0..60 {
        frame(&mut harness, &mut look, &long, &view(), Some(&hit));
    }
    let shapes = frame(&mut harness, &mut look, &long, &view(), Some(&hit));
    let texts: Vec<_> =
        shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
    assert!(!texts.is_empty());
    for text in texts {
        let right = text.pos.x + text.galley.rect.right();
        assert!(right <= PAGE.right(), "a query of {} letters ends at {right}, past {}", 200, PAGE.right());
    }
}

#[test]
fn top_hit_emblem_fades_in_and_out() {
    let (mut harness, mut look) = (Harness::new(), Look::default());
    let hit = row("a");
    frame(&mut harness, &mut look, "a", &view(), Some(&hit));
    let first = look.hit_shown();
    assert!(first < 0.5, "the emblem starts faint, not whole: {first}");
    for _ in 0..60 {
        frame(&mut harness, &mut look, "a", &view(), Some(&hit));
    }
    assert!(look.hit_shown() > 0.99 && look.holds(&hit));
    frame(&mut harness, &mut look, "", &view(), None);
    assert!(look.holds(&hit), "the emblem is still there while it fades out");
    assert!(look.hit_shown() < 1.0 && look.is_animating());
    for _ in 0..60 {
        frame(&mut harness, &mut look, "", &view(), None);
    }
    assert!(!look.is_animating() && look.hit_shown() < 0.01);
}

#[test]
fn spinner_grows_in_while_indexing() {
    let (mut harness, mut look) = (Harness::new(), Look::default());
    let busy = FindView { indexing: Some(10), ..view() };
    frame(&mut harness, &mut look, "", &busy, None);
    let first = look.ring_shown();
    assert!(first > 0.0 && first < 0.5, "{first}");
    for _ in 0..60 {
        frame(&mut harness, &mut look, "", &busy, None);
    }
    assert!(look.ring_shown() > 0.99);
    frame(&mut harness, &mut look, "", &view(), None);
    assert!(look.ring_shown() < 1.0 && look.is_animating(), "it leaves smoothly");
}
