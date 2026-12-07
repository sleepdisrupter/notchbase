//! Cross-fades one child into the next when a `Swap` node's key changes, and glides to the new one's size.
//!
//! Same windows as the shelf's `Crossfade`: the old child is mostly gone by half way and the new one is
//! mostly there from a quarter on. It runs on the clock egui keeps rather than on springs stepped once a
//! frame, because the size is asked for while measuring and again while painting, and both must agree.
//! The fade lives in egui's memory, one per tool and swap id.

use egui::{Id, Rect, Vec2, vec2};
use notchbase_sdk::protocol::Node;

use super::{Measure, Scene};
use crate::bridge::ToolSlot;
use crate::ui::canvas::fade;
use crate::ui::spring::{lerp, smoothstep};

/// Seconds a swap takes, the same as the shelf's `SMOOTH` spring settles in.
pub(super) const TAKES: f64 = 0.36;
const GONE_BY: f32 = 0.5;
const SHOWN_FROM: f32 = 0.25;
/// How far past the swap's sides the fading children may paint before they are cut off.
const SIDE_ROOM: f32 = 4.0;

fn incoming(progress: f32) -> f32 {
    smoothstep(SHOWN_FROM, 1.0, progress)
}

fn outgoing(progress: f32) -> f32 {
    1.0 - smoothstep(0.0, GONE_BY, progress)
}

#[derive(Clone, Debug)]
struct Leaving {
    node: Node,
    since: f64,
    from: Vec2,
}

impl Leaving {
    fn progress(&self, now: f64) -> f32 {
        ((now - self.since) / TAKES).clamp(0.0, 1.0) as f32
    }
}

/// What a swap looks like at one moment.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Look {
    /// The child on its way out, with how much of it still shows.
    pub leaving: Option<(Node, f32)>,
    /// How much of the child that is arriving (or resting) shows.
    pub incoming: f32,
    /// Where the size is between where it was (0) and where it is going (1).
    pub glide: f32,
    /// The size it glides from.
    pub from: Vec2,
}

impl Look {
    pub(super) fn size(&self, natural: Vec2) -> Vec2 {
        if self.leaving.is_none() {
            return natural;
        }
        vec2(lerp(self.from.x, natural.x, self.glide), lerp(self.from.y, natural.y, self.glide))
    }
}

/// The memory of one swap: which key it shows, what it showed before and how far the fade has got.
#[derive(Clone, Debug)]
pub(super) struct Swapping {
    key: String,
    shown: Node,
    size: Vec2,
    seen: f64,
    leaving: Option<Leaving>,
}

impl Swapping {
    pub(super) fn new(key: &str, child: &Node) -> Self {
        Self { key: key.to_owned(), shown: child.clone(), size: Vec2::ZERO, seen: f64::NEG_INFINITY, leaving: None }
    }

    /// Looks at the swap `now`, starting a fade if its key changed since the last look. Asking again in the same
    /// frame changes nothing, so measuring and painting can both ask. `fresh` is false for those later asks.
    pub(super) fn observe(&mut self, key: &str, child: &Node, now: f64) -> (Look, bool) {
        let fresh = now > self.seen;
        if self.key != key {
            // Quick changes: while the old one still shows more than the new, it stays the one leaving.
            let keeps = self.leaving.as_ref().is_some_and(|leaving| {
                let progress = leaving.progress(now);
                progress < 1.0 && outgoing(progress) > incoming(progress)
            });
            if !keeps {
                self.leaving = Some(Leaving { node: self.shown.clone(), since: now, from: self.size });
            }
            key.clone_into(&mut self.key);
            self.shown = child.clone();
        } else if fresh {
            self.shown.clone_from(child);
        }
        self.seen = now;
        let progress = self.leaving.as_ref().map(|leaving| leaving.progress(now));
        if progress.is_some_and(|progress| progress >= 1.0) {
            self.leaving = None;
        }
        let look = match (&self.leaving, progress) {
            (Some(leaving), Some(progress)) => Look {
                leaving: Some((leaving.node.clone(), outgoing(progress))),
                incoming: incoming(progress),
                glide: smoothstep(0.0, 1.0, progress),
                from: leaving.from,
            },
            _ => Look { leaving: None, incoming: 1.0, glide: 1.0, from: Vec2::ZERO },
        };
        (look, fresh)
    }

    pub(super) fn remember(&mut self, size: Vec2) {
        self.size = size;
    }

    pub(super) fn is_fading(&self) -> bool {
        self.leaving.is_some()
    }
}

fn memory(slot: ToolSlot, id: &str) -> Id {
    Id::new(("notchbase.swap", slot.0, id))
}

/// Looks at a swap, and notes the size it shows so the next fade can glide from there.
fn look(ctx: &egui::Context, state: Id, key: &str, child: &Node, natural: impl FnOnce() -> Vec2) -> (Look, Vec2) {
    let now = ctx.input(|input| input.time);
    let natural = natural();
    let (look, shown, fading) = ctx.data_mut(|data| {
        let swapping = data.get_temp_mut_or_insert_with(state, || Swapping::new(key, child));
        let (look, fresh) = swapping.observe(key, child, now);
        let shown = look.size(natural);
        if fresh {
            swapping.remember(shown);
        }
        (look, shown, swapping.is_fading())
    });
    if fading {
        ctx.request_repaint();
    }
    (look, shown)
}

pub(super) fn size(measure: &Measure, id: &str, key: &str, child: &Node, max: f32) -> Vec2 {
    let ctx = measure.canvas.painter().ctx();
    look(ctx, memory(measure.slot, id), key, child, || measure.size(child, max)).1
}

pub(super) fn paint(scene: &mut Scene, id: &str, key: &str, child: &Node, rect: Rect, at: Id) {
    let ctx = scene.ui.ctx().clone();
    let width = rect.width();
    let (look, _) = {
        let measure = scene.measure();
        look(&ctx, memory(scene.slot, id), key, child, || measure.size(child, width))
    };
    let Some((leaving, leaving_alpha)) = look.leaving else {
        scene.paint(child, rect, at);
        return;
    };
    let clip = rect.expand2(vec2(SIDE_ROOM, 0.0));
    let height_of = |scene: &Scene, node: &Node| scene.measure().size(node, width).y;
    // The old child is only a picture now: its handler ids belong to a view that has gone.
    let (was_live, mark) = (scene.live, scene.canvas.mark());
    scene.live = false;
    let leaving_rect = Rect::from_min_size(rect.min, vec2(width, height_of(scene, &leaving)));
    scene.paint(&leaving, leaving_rect, at.with("leaving"));
    scene.live = was_live;
    fade_since(scene, mark, leaving_alpha);
    scene.canvas.clip(mark, clip);
    let mark = scene.canvas.mark();
    let arriving_rect = Rect::from_min_size(rect.min, vec2(width, height_of(scene, child)));
    scene.paint(child, arriving_rect, at);
    fade_since(scene, mark, look.incoming);
    scene.canvas.clip(mark, clip);
}

fn fade_since(scene: &mut Scene, mark: crate::ui::canvas::Mark, alpha: f32) {
    for shape in scene.canvas.since(mark) {
        fade(shape, alpha);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(words: &str) -> Node {
        Node::Text(notchbase_sdk::protocol::TextNode {
            text: words.into(),
            style: Default::default(),
            tone: Default::default(),
            wrap: false,
            align: notchbase_sdk::protocol::Align::Start,
        })
    }

    const FRAME: f64 = 1.0 / 60.0;

    fn settle(swapping: &mut Swapping, key: &str, child: &Node, from: f64) -> f64 {
        let mut now = from;
        while now < from + TAKES + 0.1 {
            now += FRAME;
            swapping.observe(key, child, now);
        }
        now
    }

    #[test]
    fn the_first_look_is_simply_there() {
        let mut swapping = Swapping::new("a", &text("one"));
        let (look, _) = swapping.observe("a", &text("one"), 0.0);
        assert_eq!((look.leaving, look.incoming, look.glide), (None, 1.0, 1.0));
        assert!(!swapping.is_fading());
    }

    #[test]
    fn the_same_key_never_fades() {
        let mut swapping = Swapping::new("a", &text("one"));
        for frame in 1..30 {
            let (look, _) = swapping.observe("a", &text(&format!("changing {frame}")), f64::from(frame) * FRAME);
            assert!(look.leaving.is_none() && look.incoming == 1.0, "a child that changes under one key doesn't fade");
        }
    }

    #[test]
    fn a_new_key_starts_a_fade_from_the_old_child() {
        let mut swapping = Swapping::new("days", &text("week"));
        swapping.observe("days", &text("week"), 0.1);
        swapping.remember(vec2(100.0, 200.0));
        let (look, _) = swapping.observe("month", &text("grid"), 0.2);
        let (old, alpha) = look.leaving.expect("the week is on its way out");
        assert_eq!((old, alpha), (text("week"), 1.0), "it leaves from fully shown");
        assert!(look.incoming < 0.01 && look.glide < 0.01, "the grid has only just begun");
        assert_eq!(look.from, vec2(100.0, 200.0), "and the size glides from what was showing");
        assert!(swapping.is_fading());
        let mid = swapping.observe("month", &text("grid"), 0.2 + TAKES * 0.5).0;
        assert!(mid.leaving.as_ref().is_some_and(|(_, alpha)| *alpha < 0.05), "half way the old one is gone");
        assert!(mid.incoming > 0.1 && mid.incoming < 0.5, "the new one is still coming: {}", mid.incoming);
        let done = settle(&mut swapping, "month", &text("grid"), 0.2);
        let (look, _) = swapping.observe("month", &text("grid"), done);
        assert_eq!((look.leaving, look.incoming, look.glide), (None, 1.0, 1.0));
        assert!(!swapping.is_fading());
    }

    #[test]
    fn asking_twice_in_a_frame_changes_nothing() {
        let mut swapping = Swapping::new("a", &text("one"));
        let (first, fresh) = swapping.observe("b", &text("two"), 1.0);
        assert!(fresh);
        let (again, fresh) = swapping.observe("b", &text("two"), 1.0);
        assert!(!fresh, "measuring then painting is one look");
        assert_eq!(first, again);
        assert_eq!(first.leaving.map(|(node, _)| node), Some(text("one")));
    }

    #[test]
    fn quick_changes_keep_the_child_that_was_really_seen() {
        let mut swapping = Swapping::new("a", &text("one"));
        swapping.observe("b", &text("two"), 1.0);
        let (look, _) = swapping.observe("c", &text("three"), 1.0 + FRAME);
        assert_eq!(look.leaving.map(|(node, _)| node), Some(text("one")), "two was never really seen");
        let (back, _) = swapping.observe("a", &text("one"), 1.0 + 2.0 * FRAME);
        assert_eq!(
            back.leaving.map(|(node, _)| node),
            Some(text("one")),
            "going back at once doesn't flash the middle"
        );
    }

    #[test]
    fn a_change_late_in_a_fade_hands_over_the_child_that_arrived() {
        let mut swapping = Swapping::new("a", &text("one"));
        swapping.observe("b", &text("two"), 1.0);
        let late = 1.0 + TAKES * 0.8;
        let (look, _) = swapping.observe("c", &text("three"), late);
        assert_eq!(look.leaving.map(|(node, _)| node), Some(text("two")), "two had mostly arrived");
        assert!(look.incoming < 0.01, "and three starts from nothing");
    }

    #[test]
    fn rapid_flipping_settles() {
        let mut swapping = Swapping::new("a", &text("one"));
        let mut now = 0.0;
        for flip in 0..40 {
            now += FRAME;
            let key = if flip % 2 == 0 { "b" } else { "a" };
            swapping.observe(key, &text(key), now);
        }
        assert!(swapping.is_fading());
        settle(&mut swapping, "a", &text("a"), now);
        assert!(!swapping.is_fading(), "it ends at rest on the last key, with nothing left behind");
        let (look, _) = swapping.observe("a", &text("a"), now + 1.0);
        assert_eq!((look.leaving, look.incoming), (None, 1.0));
    }

    #[test]
    fn the_size_glides_without_a_jump_on_the_frame_the_key_flips() {
        let mut swapping = Swapping::new("a", &text("tall"));
        let (look, fresh) = swapping.observe("a", &text("tall"), 0.5);
        let tall = vec2(300.0, 400.0);
        swapping.remember(look.size(tall));
        assert!(fresh);
        let short = vec2(300.0, 100.0);
        let mut shown = Vec::new();
        for step in 0..=((TAKES / FRAME) as u32 + 2) {
            let now = 1.0 + f64::from(step) * FRAME;
            let (look, _) = swapping.observe("b", &text("short"), now);
            let size = look.size(short);
            swapping.remember(size);
            shown.push(size.y);
        }
        assert!((shown[0] - 400.0).abs() < 1.0, "on the flip frame it still reads as tall: {}", shown[0]);
        assert!(shown.windows(2).all(|pair| pair[1] <= pair[0] + 1e-3), "it only ever shrinks: {shown:?}");
        assert!((shown.last().unwrap() - 100.0).abs() < 1e-3);
        let biggest_step = shown.windows(2).map(|pair| pair[0] - pair[1]).fold(0.0, f32::max);
        assert!(biggest_step < 60.0, "no frame covers more than a fraction of the way: {biggest_step}");
    }

    mod stage {
        use egui::{Color32, Shape, pos2};
        use notchbase_sdk::protocol::{Align, Color};

        use super::super::super::fixture::Stage;
        use super::*;

        const RED: Color = Color { r: 255, g: 0, b: 0, a: 255 };
        const BLUE: Color = Color { r: 0, g: 0, b: 255, a: 255 };

        fn framed(color: Color, height: f32) -> Node {
            Node::Frame {
                child: Box::new(Node::Dot { color, size: 10.0 }),
                width: None,
                height: Some(height),
                align: Align::Start,
            }
        }

        fn swapped(key: &str, child: Node) -> Node {
            Node::Swap { id: "body".into(), key: key.into(), child: Box::new(child) }
        }

        fn height(stage: &mut Stage, node: &Node) -> f32 {
            let mut height = 0.0;
            stage.with(|scene| height = scene.measure().size(node, 200.0).y);
            height
        }

        fn dots(stage: &mut Stage, node: &Node) -> Vec<Color32> {
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 400.0));
            stage
                .paint(node, rect)
                .shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Circle(circle) => Some(circle.fill),
                    _ => None,
                })
                .collect()
        }

        #[test]
        fn height_glides_from_the_old_child_to_the_new_one() {
            let mut stage = Stage::new();
            let short = swapped("a", framed(RED, 100.0));
            let tall = swapped("b", framed(BLUE, 300.0));
            for _ in 0..3 {
                assert_eq!(height(&mut stage, &short), 100.0);
            }
            let mut seen = vec![height(&mut stage, &tall)];
            for _ in 0..40 {
                seen.push(height(&mut stage, &tall));
            }
            assert!((seen[0] - 100.0).abs() < 5.0, "the frame the key flips doesn't jump: {}", seen[0]);
            assert!(seen.windows(2).all(|pair| pair[1] >= pair[0] - 1e-3), "it only grows: {seen:?}");
            assert!(seen.iter().any(|height| *height > 120.0 && *height < 280.0), "it passes through the middle");
            assert_eq!(*seen.last().unwrap(), 300.0, "and lands on the new height");
        }

        #[test]
        fn both_children_show_part_way_and_one_settles() {
            let mut stage = Stage::new();
            let before = swapped("a", framed(RED, 100.0));
            let after = swapped("b", framed(BLUE, 100.0));
            let rested = dots(&mut stage, &before);
            assert_eq!(rested.len(), 1);
            assert_eq!(rested[0].a(), 255, "a swap at rest is just its child");
            let mut midway = Vec::new();
            for _ in 0..8 {
                midway = dots(&mut stage, &after);
            }
            assert_eq!(midway.len(), 2, "the old and the new, on top of each other: {midway:?}");
            let (old, new) = (midway[0], midway[1]);
            assert!(old.r() > 0 && old.a() < 255, "the old one is red and fading: {old:?}");
            assert!(new.b() > 0 && new.a() > 0 && new.a() < 255, "the new one is blue and arriving: {new:?}");
            let mut last = Vec::new();
            for _ in 0..40 {
                last = dots(&mut stage, &after);
            }
            assert_eq!(last.len(), 1, "once it has settled the old one is gone");
            assert!(last[0].b() > 200 && last[0].a() == 255, "fully there: {:?}", last[0]);
        }

        #[test]
        fn the_same_key_paints_the_child_alone() {
            let mut stage = Stage::new();
            for height in [100.0, 150.0, 200.0] {
                let dots = dots(&mut stage, &swapped("a", framed(RED, height)));
                assert_eq!(dots.len(), 1, "a child that changes under one key doesn't fade");
            }
        }
    }

    /// Pictures of the real Timer and Calendar pages half way through a swap, for looking at.
    mod pictures {
        use egui::{Color32, Context, Pos2, RawInput, pos2};
        use notchbase_sdk::protocol::{Event, HandlerId, Surface, UiValue};
        use notchbase_sdk::{Driver, Runtime, Tool, Waker};

        use super::*;
        use crate::bridge::ToolSlot;
        use crate::platform::Style;
        use crate::tools::ImageStore;
        use crate::ui::canvas::Canvas;
        use crate::ui::element::{Env, Prompt, Scene, SurfaceState, Textures, surface_id};
        use crate::ui::font;
        use crate::ui::snapshot::{Atlas, folder, rasterize};

        const SCALE: f32 = 2.0;
        const WIDTH: f32 = 340.0;
        const HEIGHT: f32 = 300.0;
        const PAD: f32 = 12.0;
        const SHOTS: [usize; 5] = [0, 4, 9, 15, 40];

        fn page_of<T: Tool>(runtime: &mut Runtime<T>) -> Node {
            runtime.views().page.expect("a page")
        }

        fn handler(node: &Node, wanted: &impl Fn(&Node) -> Option<HandlerId>) -> HandlerId {
            fn walk(node: &Node, wanted: &impl Fn(&Node) -> Option<HandlerId>) -> Option<HandlerId> {
                wanted(node).or_else(|| node.children().into_iter().find_map(|child| walk(child, wanted)))
            }
            walk(node, wanted).expect("the control is on the page")
        }

        fn press<T: Tool>(runtime: &mut Runtime<T>, handler: HandlerId, value: UiValue) {
            runtime.handle(vec![Event::Ui { surface: Surface::Page, handler, value }]);
        }

        struct Film {
            ctx: Context,
            images: ImageStore,
            textures: Textures,
            state: SurfaceState,
            atlas: Atlas,
        }

        impl Film {
            fn new() -> Self {
                let ctx = Context::default();
                font::install(&ctx);
                ctx.set_pixels_per_point(SCALE);
                Self {
                    ctx,
                    images: ImageStore::default(),
                    textures: Textures::default(),
                    state: SurfaceState::default(),
                    atlas: Atlas::default(),
                }
            }

            fn frame(&mut self, node: &Node, shoot: bool) -> Option<image::RgbImage> {
                let env = Env {
                    style: Style::Island,
                    images: &self.images,
                    shortcuts: &[],
                    prompt: Prompt::default(),
                    now_ms: 0,
                };
                let screen = vec2(WIDTH + 2.0 * PAD, HEIGHT);
                let input =
                    RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)), ..Default::default() };
                let mut output = self.ctx.run_ui(input, |ui| {
                    let mut canvas = Canvas::new(ui.painter());
                    canvas.rect(Rect::from_min_size(Pos2::ZERO, screen), 0.0, Color32::from_rgb(18, 18, 18));
                    let mut actions = Vec::new();
                    let mut keys = Vec::new();
                    let mut scene = Scene {
                        ui,
                        canvas: &mut canvas,
                        env: &env,
                        state: &mut self.state,
                        textures: &mut self.textures,
                        actions: &mut actions,
                        keys: &mut keys,
                        slot: ToolSlot(7),
                        surface: Surface::Page,
                        live: false,
                    };
                    let height = scene.measure().size(node, WIDTH).y;
                    let rect = Rect::from_min_size(pos2(PAD, PAD), vec2(WIDTH, height));
                    scene.paint(node, rect, surface_id(ToolSlot(7), Surface::Page));
                    canvas.paint(ui.painter(), Pos2::ZERO, 1.0, vec2(0.0, 0.0), 1.0);
                });
                self.atlas.keep(&mut output);
                shoot.then(|| {
                    let primitives = self.ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
                    rasterize(&primitives, &self.atlas, screen, SCALE).over_desk()
                })
            }

            /// Rests on `before`, then cuts to `after` and takes a picture at each of SHOTS frames after it.
            fn strip(&mut self, name: &str, before: &Node, after: &Node) {
                for _ in 0..4 {
                    self.frame(before, false);
                }
                let mut shots = Vec::new();
                for frame in 0..=SHOTS[SHOTS.len() - 1] {
                    if let Some(shot) = self.frame(after, SHOTS.contains(&frame)) {
                        shots.push(shot);
                    }
                }
                let (width, height) = shots[0].dimensions();
                let mut strip = image::RgbImage::new(width * shots.len() as u32, height);
                for (index, shot) in shots.iter().enumerate() {
                    image::imageops::replace(&mut strip, shot, i64::from(width) * index as i64, 0);
                }
                strip.save(folder().join(format!("{name}.png"))).expect("a written picture");
            }
        }

        #[test]
        #[ignore = "writes PNGs of the Timer and Calendar mid-swap to target/snapshots; run it by name to look"]
        fn pictures_of_the_swaps() {
            let mut timer = Runtime::<::timer::Timer>::new(Waker::noop());
            timer.start(Default::default());
            let idle = page_of(&mut timer);
            let start = handler(&idle, &|node| match node {
                Node::RoundButton { label, on_press, .. } if label == "Start" => *on_press,
                _ => None,
            });
            press(&mut timer, start, UiValue::Press);
            let running = page_of(&mut timer);
            Film::new().strip("swap-timer-start", &idle, &running);
            Film::new().strip("swap-timer-cancel", &running, &idle);
            let pause = handler(&running, &|node| match node {
                Node::RoundButton { label, on_press, .. } if label == "Pause" => *on_press,
                _ => None,
            });
            press(&mut timer, pause, UiValue::Press);
            Film::new().strip("swap-timer-pause", &running, &page_of(&mut timer));

            let mut calendar = Runtime::<::calendar::Calendar>::new(Waker::noop());
            calendar.start(Default::default());
            let days = page_of(&mut calendar);
            let view = handler(&days, &|node| match node {
                Node::Segmented { on_select, .. } => *on_select,
                _ => None,
            });
            press(&mut calendar, view, UiValue::Index(1));
            let month = page_of(&mut calendar);
            Film::new().strip("swap-calendar-month", &days, &month);
            Film::new().strip("swap-calendar-days", &month, &days);
        }
    }

    #[test]
    fn an_interrupted_glide_carries_on_from_where_it_was() {
        let mut swapping = Swapping::new("a", &text("tall"));
        swapping.observe("a", &text("tall"), 0.5);
        swapping.remember(vec2(300.0, 400.0));
        swapping.observe("b", &text("short"), 1.0);
        let (look, _) = swapping.observe("b", &text("short"), 1.0 + TAKES * 0.5);
        let middle = look.size(vec2(300.0, 100.0));
        swapping.remember(middle);
        assert!(middle.y > 100.0 && middle.y < 400.0);
        let (look, _) = swapping.observe("c", &text("tall again"), 1.0 + TAKES * 0.5 + FRAME);
        let next = look.size(vec2(300.0, 400.0));
        assert!((next.y - middle.y).abs() < 15.0, "turning round mid glide doesn't jump: {} to {}", middle.y, next.y);
    }
}
