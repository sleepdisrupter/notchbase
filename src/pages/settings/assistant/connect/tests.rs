use std::time::{Duration, Instant};

use egui::{Event, Id, Pos2};

use super::*;
use crate::assistant::connect::{ApprovalChange, Approvals, Change, Outcome, State};
use crate::bridge::Report;
use crate::bridge::connect_sample::{client, mixed};
use crate::pages::harness::{Harness, press, release};

const WIDTH: f32 = 340.0;
const SETTLE: usize = 90;

struct Rig {
    harness: Harness,
    section: Section,
}

impl Rig {
    fn new() -> Self {
        Self { harness: Harness::new(), section: Section::default() }
    }

    fn frame(&mut self, view: &ConnectView, events: Vec<Event>) -> Vec<Action> {
        let Rig { harness, section } = self;
        harness.frame(events, |ctx| {
            let mut actions = Vec::new();
            let top = ctx.rect.top();
            section.ui(ctx, top, view, &mut actions);
            actions
        })
    }

    /// What the section says its height is now. It takes no frame of its own, and the page asks before each one.
    fn height(&mut self, view: &ConnectView) -> f32 {
        let Rig { harness, section } = self;
        harness.frame(Vec::new(), |ctx| section.height(view, ctx.canvas, WIDTH))
    }

    fn frames(&mut self, view: &ConnectView, count: usize) -> Vec<Action> {
        (0..count).flat_map(|_| self.frame(view, Vec::new())).collect()
    }

    fn click(&mut self, view: &ConnectView, at: Pos2) -> Vec<Action> {
        let mut actions = self.frame(view, vec![Event::PointerMoved(at)]);
        actions.extend(self.frame(view, press(at)));
        actions.extend(self.frame(view, release(at)));
        actions.extend(self.frames(view, SETTLE));
        actions
    }

    fn center(&self, id: Id) -> Pos2 {
        self.harness.rect_of(id).center()
    }

    /// The pointer over a client's row until its own button has faded in.
    fn hover(&mut self, view: &ConnectView, id: &'static str) -> Pos2 {
        let row = Id::new(("notchbase.settings.connect.client", id));
        let at = self.center(row);
        self.frame(view, vec![Event::PointerMoved(at)]);
        self.frames(view, SETTLE);
        at
    }

    fn connects(actions: &[Action]) -> Vec<Connect> {
        actions
            .iter()
            .filter_map(|action| match action {
                Action::Connect(job) => Some(*job),
                _ => None,
            })
            .collect()
    }
}

fn header() -> Id {
    Id::new("notchbase.settings.connect")
}

fn action() -> Id {
    header().with("action")
}

fn open(rig: &mut Rig, view: &ConnectView) {
    rig.frames(view, 3);
    let at = pos2(PAGE_LEFT + 60.0, rig.harness.rect_of(header()).center().y);
    rig.click(view, at);
    assert!(rig.section.open, "pressing the row unfolds it");
}

const PAGE_LEFT: f32 = 16.0;

fn broken_run(serial: u64) -> Report {
    let outcome = |id, name, result| Outcome { id, name, result, approvals: Ok(ApprovalChange::Skipped) };
    Report {
        serial,
        run: Connect::AddAll,
        failed: None,
        outcomes: vec![
            outcome("cursor", "Cursor", Ok(Change::Added)),
            outcome(
                "zed",
                "Zed",
                Err("Zed's settings file (/Users/test/zed.json) isn't valid JSON, so it was left untouched.".into()),
            ),
        ],
    }
}

#[test]
fn closed_it_is_one_row() {
    let mut rig = Rig::new();
    rig.frames(&mixed(), 5);
    assert_eq!(rig.height(&mixed()), ROW_H);
    assert!(rig.harness.drawn(header()) && rig.harness.drawn(action()));
    assert!(!rig.section.is_animating(), "nothing moves at rest");
}

#[test]
fn it_asks_for_one_look_each_time_the_page_opens_and_never_per_frame() {
    let mut rig = Rig::new();
    let view = ConnectView::default();
    let asked = rig.frames(&view, 120);
    assert_eq!(Rig::connects(&asked), [Connect::Scan], "many frames, one look");
    rig.section.opening();
    let again = rig.frames(&view, 120);
    assert_eq!(Rig::connects(&again), [Connect::Scan], "opening the page again looks again");
}

#[test]
fn nothing_is_offered_before_the_first_look_or_when_nothing_is_installed() {
    let mut rig = Rig::new();
    let unlooked = ConnectView::default();
    rig.frames(&unlooked, 60);
    assert!(!rig.harness.drawn(action()), "no button before anyone has looked");
    let empty = ConnectView { scanned: true, ..ConnectView::default() };
    let mut rig = Rig::new();
    rig.frames(&empty, 60);
    assert!(!rig.harness.drawn(action()));
    let clicked = rig.click(&empty, pos2(PAGE_LEFT + 60.0, rig.harness.rect_of(header()).center().y));
    assert!(!rig.section.open, "with nothing to list the row doesn't unfold");
    assert_eq!(Rig::connects(&clicked), []);
}

#[test]
fn the_main_action_adds_to_all() {
    let mut rig = Rig::new();
    let view = mixed();
    rig.frames(&view, 5);
    let clicked = rig.click(&view, rig.center(action()));
    assert_eq!(Rig::connects(&clicked), [Connect::AddAll]);
    assert!(!rig.section.open, "the button is not the row: pressing it doesn't unfold the list");
}

#[test]
fn with_everything_added_the_main_action_is_remove() {
    let mut rig = Rig::new();
    let view = ConnectView {
        clients: vec![
            client("a", "A", State::Added, Approvals::InPlace, None),
            client("b", "B", State::Added, Approvals::InPlace, None),
        ],
        scanned: true,
        ..ConnectView::default()
    };
    rig.frames(&view, 5);
    let clicked = rig.click(&view, rig.center(action()));
    assert_eq!(Rig::connects(&clicked), [Connect::RemoveAll]);
}

#[test]
fn while_a_call_runs_the_buttons_do_nothing_and_the_page_keeps_drawing() {
    let mut rig = Rig::new();
    let mut view = mixed();
    rig.frames(&view, 5);
    view.busy = Some(Connect::AddAll);
    rig.frames(&view, 30);
    assert!(rig.section.is_animating(), "a spinner needs frames");
    let clicked = rig.click(&view, rig.center(action()));
    assert_eq!(Rig::connects(&clicked), [], "disabled while it runs");
    view.busy = None;
    rig.frames(&view, 120);
    assert!(!rig.section.is_animating(), "and it comes to rest again");
}

#[test]
fn unfolding_lists_the_installed_clients_and_grows_the_card_to_fit() {
    let mut rig = Rig::new();
    let view = mixed();
    open(&mut rig, &view);
    let canvas_height = |rig: &mut Rig| {
        rig.harness.frame(Vec::new(), |ctx| {
            let mut full = ROW_H;
            for client in words::installed(&view) {
                let line = words::line(client, view.outcome(client.id));
                full += client_height(ctx.canvas, line.reason.as_deref(), WIDTH);
            }
            full + FOOTER_H
        })
    };
    rig.frames(&view, SETTLE);
    let shown: Vec<&str> = rig.section.rows.iter().map(|(key, _, _)| *key).collect();
    assert_eq!(shown, ["claude-code", "codex", "gemini-cli", "cursor", "claude-desktop", "zed", "windsurf", "~remove"]);
    assert!(!shown.contains(&"vscode"), "a client that isn't installed isn't listed");
    let expected = canvas_height(&mut rig);
    assert!((rig.height(&view) - expected).abs() < 0.5, "{} against {expected}", rig.height(&view));
    assert!(rig.height(&view) > 7.0 * ROW_H, "the long sentences take room");
}

#[test]
fn the_list_grows_and_folds_in_place_instead_of_jumping() {
    let mut rig = Rig::new();
    let view = mixed();
    rig.frames(&view, 3);
    let at = pos2(PAGE_LEFT + 60.0, rig.harness.rect_of(header()).center().y);
    rig.frame(&view, vec![Event::PointerMoved(at)]);
    rig.frame(&view, press(at));
    rig.frame(&view, release(at));
    let mut heights = Vec::new();
    for _ in 0..40 {
        rig.frame(&view, Vec::new());
        heights.push(rig.height(&view));
    }
    let first_taller = heights.iter().position(|h| *h > ROW_H + 1.0).expect("it grows");
    assert!(
        heights[first_taller] < heights[heights.len() - 1] * 0.8,
        "the first frame isn't the whole list: {heights:?}"
    );
    assert!(heights.windows(2).all(|pair| pair[1] >= pair[0] - 0.01), "it only grows while opening: {heights:?}");
    // And folding again leaves nothing behind.
    rig.click(&view, at);
    rig.frames(&view, 240);
    assert!(!rig.section.open && rig.height(&view) == ROW_H, "{}", rig.height(&view));
}

#[test]
fn a_client_offers_its_own_button_on_hover() {
    let mut rig = Rig::new();
    let view = mixed();
    open(&mut rig, &view);
    rig.frames(&view, SETTLE);
    let own = |id: &'static str| Id::new(("notchbase.settings.connect.client", id)).with("own");
    rig.hover(&view, "cursor");
    let button = rig.center(own("cursor"));
    let clicked = rig.click(&view, button);
    assert_eq!(Rig::connects(&clicked), [Connect::Add("cursor")]);
    rig.hover(&view, "claude-code");
    let clicked = rig.click(&view, rig.center(own("claude-code")));
    assert_eq!(Rig::connects(&clicked), [Connect::Remove("claude-code")]);
    rig.hover(&view, "claude-desktop");
    let clicked = rig.click(&view, rig.center(own("claude-desktop")));
    assert_eq!(Rig::connects(&clicked), [Connect::Add("claude-desktop")], "an old path is updated");
}

#[test]
fn clients_that_cannot_be_fixed_by_adding_have_no_button() {
    let mut rig = Rig::new();
    let view = mixed();
    open(&mut rig, &view);
    rig.hover(&view, "zed");
    assert!(!rig.harness.drawn(Id::new(("notchbase.settings.connect.client", "zed")).with("own")));
    rig.hover(&view, "windsurf");
    assert!(!rig.harness.drawn(Id::new(("notchbase.settings.connect.client", "windsurf")).with("own")));
}

#[test]
fn remove_is_a_quiet_line_under_the_list_when_the_main_action_is_adding() {
    let mut rig = Rig::new();
    let view = mixed();
    open(&mut rig, &view);
    rig.frames(&view, SETTLE);
    let footer = Id::new("notchbase.settings.connect.remove");
    let clicked = rig.click(&view, rig.center(footer));
    assert_eq!(Rig::connects(&clicked), [Connect::RemoveAll]);
    let mut all_added = view.clone();
    for client in &mut all_added.clients {
        if matches!(client.state, State::NotAdded | State::OldPath(_)) {
            client.state = State::Added;
            client.approvals = Approvals::InPlace;
        }
    }
    rig.frames(&all_added, SETTLE);
    assert!(
        rig.section.rows.iter().all(|(key, _, _)| *key != "~remove"),
        "the big button is Remove now, so no second one"
    );
}

#[test]
fn a_run_with_a_problem_opens_the_list_once_and_a_second_look_does_not_reopen_it() {
    let mut rig = Rig::new();
    let mut view = mixed();
    rig.frames(&view, 5);
    assert!(!rig.section.open);
    view.report = Some(broken_run(1));
    rig.frames(&view, 5);
    assert!(rig.section.open, "the problem shows where it is");
    let at = pos2(PAGE_LEFT + 60.0, rig.harness.rect_of(header()).center().y);
    rig.click(&view, at);
    assert!(!rig.section.open);
    rig.frames(&view, 30);
    assert!(!rig.section.open, "the same report doesn't pull it open again");
    view.report = Some(broken_run(2));
    rig.frames(&view, 5);
    assert!(rig.section.open, "a new one does");
}

#[test]
fn a_run_that_went_well_leaves_the_list_as_it_was() {
    let mut rig = Rig::new();
    let mut view = mixed();
    let mut report = broken_run(1);
    report.outcomes.truncate(1);
    view.report = Some(report);
    rig.frames(&view, 30);
    assert!(!rig.section.open);
}

#[test]
fn a_run_that_could_not_start_says_why_under_the_row_even_when_folded() {
    let mut rig = Rig::new();
    let mut view = mixed();
    rig.frames(&view, 5);
    view.report = Some(Report {
        serial: 1,
        run: Connect::AddAll,
        failed: Some("Move notchbase to your Applications folder first, then try again.".into()),
        outcomes: Vec::new(),
    });
    rig.frames(&view, SETTLE);
    assert!(!rig.section.open);
    assert!(rig.height(&view) > ROW_H, "the sentence is a line of its own");
    assert!(rig.section.rows.iter().any(|(key, _, _)| *key == "~failed"));
    view.report = None;
    rig.frames(&view, 240);
    assert_eq!(rig.height(&view), ROW_H, "and it folds away when there's nothing to say");
}

#[test]
fn a_long_reason_wraps_inside_the_row_and_the_row_is_as_tall_as_what_it_says() {
    let mut harness = Harness::new();
    harness.frame(Vec::new(), |ctx| {
        let short = client_height(ctx.canvas, None, WIDTH);
        let one = client_height(ctx.canvas, Some("It runs a copy of notchbase."), WIDTH);
        let long = "Cursor's settings file (/Users/test/.cursor/mcp.json) isn't valid JSON (expected a comma or a closing brace at line 4, column 5), so it was left untouched.";
        let many = client_height(ctx.canvas, Some(long), WIDTH);
        assert_eq!(short, ROW_H);
        assert!(one > short && many > one, "{short} {one} {many}");
        let ridiculous = client_height(ctx.canvas, Some(&long.repeat(8)), WIDTH);
        assert_eq!(ridiculous, client_height(ctx.canvas, Some(&long.repeat(9)), WIDTH), "it stops at {REASON_ROWS} lines");
    });
}

#[test]
fn the_title_and_the_main_action_fit_the_panel_without_cutting_either() {
    let mut harness = Harness::new();
    harness.frame(Vec::new(), |ctx| {
        let title = ctx.canvas.text_width(words::TITLE, font::body());
        for label in ["Add to all", "Update", "Remove"] {
            let pill = pill_width(ctx.canvas, label);
            let used = INSET + title + TEXT_GAP + pill + CHEVRON_GAP + CHEVRON + INSET;
            assert!(used <= WIDTH, "{label}: {used} of {WIDTH}");
        }
        // The longest count still has room for its words beside the pill.
        let room =
            WIDTH - INSET - TEXT_GAP - pill_width(ctx.canvas, "Add to all") - CHEVRON_GAP - CHEVRON - INSET - TEXT_GAP;
        for said in ["Added to 4 of 6, 1 out of date", "Added to 4 AIs, 1 needs a look", "6 AIs found, none added yet"]
        {
            assert!(ctx.canvas.text_width(said, font::caption()) <= room, "{said} against {room}");
        }
    });
}

#[test]
fn words_give_way_to_new_words_by_sliding_not_in_one_frame() {
    let t0 = Instant::now();
    let mut words = Words::default();
    words.follow("Added to 3 of 5", t0);
    assert_eq!(words.parts(t0).len(), 1, "the first words are simply there");
    words.follow("Adding\u{2026}", t0);
    let parts = words.parts(t0);
    assert_eq!(parts.len(), 2, "the old ones stay until they've gone");
    assert_eq!((parts[0].0, parts[0].1), ("Added to 3 of 5", 1.0));
    assert!(parts[1].1 < 0.01, "and the new ones wait their turn");
    assert!(words.is_moving(t0 + Duration::from_millis(100)));
    assert_eq!(words.parts(t0 + Duration::from_secs(2)).len(), 1);
    assert!(!words.is_moving(t0 + Duration::from_secs(2)));
}

#[test]
fn the_row_hands_the_count_over_to_what_is_happening() {
    let mut rig = Rig::new();
    let mut view = mixed();
    rig.frames(&view, 5);
    assert!(!rig.section.is_animating());
    view.busy = Some(Connect::AddAll);
    rig.frame(&view, Vec::new());
    assert!(rig.section.moving, "the count is on its way out, not gone");
}

/// The panel fades what is near its edge by each shape's bounds, so a shape with none that can be measured breaks it.
fn unmeasurable(rig: &mut Rig, view: &ConnectView) -> Vec<String> {
    let Rig { harness, section } = rig;
    harness.frame(Vec::new(), |ctx| {
        let top = ctx.rect.top();
        section.ui(ctx, top, view, &mut Vec::new());
        ctx.canvas
            .shapes
            .iter()
            .filter(|shape| {
                let center = shape.visual_bounding_rect().center();
                !center.x.is_finite() || !center.y.is_finite()
            })
            .map(|shape| format!("{shape:?}"))
            .collect()
    })
}

#[test]
fn every_shape_it_paints_can_be_measured() {
    let mut rig = Rig::new();
    let mut view = mixed();
    for frame in 0..3 {
        assert_eq!(unmeasurable(&mut rig, &view), Vec::<String>::new(), "frame {frame}");
    }
    view.busy = Some(Connect::AddAll);
    for frame in 0..20 {
        assert_eq!(unmeasurable(&mut rig, &view), Vec::<String>::new(), "busy, frame {frame}");
    }
    view.busy = None;
    view.report = Some(broken_run(1));
    for frame in 0..40 {
        assert_eq!(unmeasurable(&mut rig, &view), Vec::<String>::new(), "open, frame {frame}");
    }
}

#[test]
fn a_list_that_starts_unfolded_counts_in_full_before_its_first_frame() {
    let mut rig = Rig::new();
    let view = mixed();
    rig.section.unfold();
    let before = rig.height(&view);
    rig.frames(&view, SETTLE);
    assert!((before - rig.height(&view)).abs() < 0.5, "{before} then {}", rig.height(&view));
    assert!(before > 7.0 * ROW_H, "a page that scrolls to its end needs to know how far that is");
}
