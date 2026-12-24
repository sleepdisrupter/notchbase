//! The notch sitting in the menu bar: pinned by its right end, always out, and still taking files.

use std::time::Instant;

use egui::{Id, Pos2, Rect, pos2, vec2};

use notchbase_sdk::protocol::Icon;

use crate::bridge::{Activity, Charge, ExtraIcon, MenuEntry, Page, Tab, Tick, ToolSlot};
use crate::notch::geometry::{BAR_IDLE_W, CANVAS};
use crate::notch::preview::Preview;
use crate::notch::{Mode, Notch};
use crate::pages::menu_bar::sample;
use crate::platform::{BAR_ROOM, Style};
use crate::ui::snapshot::folder;

use super::fixtures::{REST, Rig, island, settle, shortcuts, song, tool_view};

const BAR: f32 = 30.0;
const CALENDAR: ToolSlot = ToolSlot(5);
const RIGHT: f32 = CANVAS.x - BAR_ROOM;

fn seated() -> Notch {
    let mut n = island();
    n.tabs.insert(0, Tab::core(Page::MenuBar));
    n.sit_in_bar(Some(BAR));
    n
}

fn shape(n: &Notch) -> Rect {
    n.silhouette().rect()
}

fn in_bar(n: &Notch) -> Pos2 {
    shape(n).center()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.6
}

#[test]
fn rests_as_a_pill_inside_the_menu_bar() {
    let n = seated();
    let rest = shape(&n);
    assert!(rest.top() > 0.0 && rest.bottom() < BAR, "{rest:?} fits a bar {BAR} tall");
    assert!(near(rest.right(), RIGHT) && near(rest.width(), BAR_IDLE_W), "{rest:?}");
}

#[test]
fn every_shape_keeps_its_right_end_on_the_item() {
    let rig = Rig::new();
    let keys = shortcuts(None);
    let mut n = seated();
    let steady = |n: &mut Notch, what: &str| {
        for _ in 0..150 {
            rig.frame(n, &keys, Vec::new());
            let at = shape(n);
            assert!(near(at.right(), RIGHT), "{what}: {at:?}");
            assert!(at.left() >= 0.0 && at.bottom() <= CANVAS.y, "{what} fits the window: {at:?}");
        }
    };
    n.set_now_playing(Some(&song(true, 1.0)));
    steady(&mut n, "a song");
    n.show_message("Copied");
    steady(&mut n, "a notice");
    for page in Page::CORE {
        n.open_page(page);
        steady(&mut n, "the panel");
    }
    n.set_drop_hover(Some(1));
    steady(&mut n, "a drop");
    n.set_drop_hover(None);
    n.collapse();
    steady(&mut n, "closing");
}

#[test]
fn the_menu_is_slim_and_its_pages_have_room() {
    let (n, island) = (seated(), island());
    assert!(n.page_width(Page::MenuBar) < n.page_width(Page::Tools));
    assert!(n.page_width(Page::Tools) < island.page_width(Page::Tools));
    assert_eq!(island.page_width(Page::MenuBar), island.page_width(Page::Tools));
}

#[test]
fn stays_a_small_button_whatever_is_going_on() {
    let mut n = seated();
    let rest = shape(&n);
    n.set_now_playing(Some(&song(true, 1.0)));
    settle(&mut n);
    assert_eq!(shape(&n), rest, "a song");
    n.set_activities(vec![crate::notch::live::tests::claude(), Activity::Lock(false)]);
    settle(&mut n);
    assert_eq!(shape(&n), rest, "an agent and the lock");
    assert!(n.sides.is_empty(), "nothing buds off it");
}

#[test]
fn resting_on_it_does_nothing() {
    let mut n = seated();
    let (at, start) = (in_bar(&n), Instant::now());
    for beat in 0..8 {
        n.tick(start + REST * beat, Some(at));
        settle(&mut n);
    }
    assert_eq!(n.mode, Mode::Idle, "it's a button, so it takes a press");
}

#[test]
fn takes_clicks_on_itself_and_none_beside() {
    let n = seated();
    let at = in_bar(&n);
    assert!(n.wants_input(at));
    assert!(!n.wants_input(pos2(at.x - 40.0, at.y)), "the icon left of it, or the app's menus");
    assert!(!n.wants_input(pos2(RIGHT + 10.0, at.y)), "Control Center");
    assert!(!n.wants_input(pos2(CANVAS.x * 0.5, at.y)), "where the island would be");
}

#[test]
fn a_click_opens_it_and_leaving_closes_it() {
    let mut rig = Rig::new();
    rig.tabs.insert(0, Tab::core(Page::MenuBar));
    let mut n = seated();
    let at = in_bar(&n);
    let start = Instant::now();
    n.tick(start, Some(at));
    super::fixtures::click(&rig, &mut n, at);
    settle(&mut n);
    assert_eq!((n.mode, n.pager.page), (Mode::Expanded, Page::MenuBar), "the menu comes first");
    let away = pos2(20.0, 580.0);
    n.tick(start, Some(away));
    n.tick(start + REST * 8, Some(away));
    assert_eq!(n.mode, Mode::Idle);
}

#[test]
fn a_row_of_the_menu_leads_to_its_page_and_the_title_back() {
    let (mut rig, keys) = (Rig::new(), shortcuts(None));
    rig.tabs.insert(0, Tab::core(Page::MenuBar));
    let mut n = seated();
    n.open_page(Page::MenuBar);
    for _ in 0..3 {
        rig.frame(&mut n, &keys, Vec::new());
        settle(&mut n);
    }
    let press = |n: &mut Notch, id: Id| {
        for _ in 0..3 {
            rig.frame(n, &keys, Vec::new());
            settle(n);
        }
        let at = rig.ctx.read_response(id).expect("something to press").rect.center();
        super::fixtures::click(&rig, n, at);
        settle(n);
    };
    press(&mut n, Id::new(("notchbase.menu-bar.page", Page::Stats)));
    assert_eq!(n.pager.page, Page::Stats);
    assert!(near(shape(&n).width(), n.page_width(Page::Stats)), "the panel makes room for it");
    press(&mut n, Id::new("notchbase.back"));
    assert_eq!(n.pager.page, Page::MenuBar);
    assert!(near(shape(&n).width(), n.page_width(Page::MenuBar)));
}

#[test]
fn the_volume_pops_up_beside_a_song_too() {
    for playing in [false, true] {
        let mut n = seated();
        n.set_now_playing(Some(&song(playing, 1.0)));
        settle(&mut n);
        n.show_volume(0.5, false);
        settle(&mut n);
        assert!(n.shows_activity(), "playing {playing}: a popup of its own, not a strip behind the icon");
        assert!(shape(&n).width() > 100.0 && near(shape(&n).right(), RIGHT), "{:?}", shape(&n));
    }
}

#[test]
fn it_goes_with_the_menu_bar_in_mission_control() {
    let (rig, keys) = (Rig::new(), shortcuts(None));
    let seen = |n: &mut Notch| {
        let (_, mut output) = rig.run(n, &keys, Vec::new(), 1.0 / 60.0);
        output.textures_delta.clear();
        let drawn = rig.ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        drawn.iter().any(|clipped| match &clipped.primitive {
            egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.iter().any(|vertex| vertex.color.a() > 0),
            egui::epaint::Primitive::Callback(_) => false,
        })
    };
    for (mut n, stays) in [(seated(), false), (island(), true)] {
        settle(&mut n);
        assert!(seen(&mut n));
        n.set_mission_control(true);
        settle(&mut n);
        assert_eq!(seen(&mut n), stays);
        n.show_volume(0.5, false);
        settle(&mut n);
        assert_eq!(seen(&mut n), stays, "nor does anything pop up over it");
        n.set_mission_control(false);
        settle(&mut n);
        assert!(seen(&mut n), "and back");
    }
}

#[test]
fn its_button_goes_with_the_menu_bar_in_a_full_screen_app() {
    let mut n = seated();
    let at = in_bar(&n);
    n.set_bar_away(true);
    settle(&mut n);
    assert!(near(n.presence.value, 0.0), "gone");
    assert!(!n.wants_input(at), "clicks there are the app's");
    assert!(!n.drop_catch_zone().contains(at), "and so are files");
    n.show_volume(0.5, false);
    settle(&mut n);
    assert!(n.shows_activity() && near(n.presence.value, 1.0), "the volume still pops up");
    n.collapse();
    n.open_page(Page::Find);
    settle(&mut n);
    assert!(near(n.presence.value, 1.0), "and a shortcut still opens it");
    n.collapse();
    settle(&mut n);
    assert!(near(n.presence.value, 0.0), "gone again after");
    n.tick(Instant::now(), Some(at));
    n.set_bar_away(false);
    settle(&mut n);
    assert!(near(n.presence.value, 1.0) && n.wants_input(at), "back with the menu bar");
    n.set_bar_away(true);
    settle(&mut n);
    n.sit_in_bar(None);
    assert!(near(n.presence.value, 1.0), "switched off meanwhile, the island is there");
    let mut island = island();
    island.set_bar_away(true);
    settle(&mut island);
    assert!(near(island.presence.value, 1.0), "an island isn't in it");
}

#[test]
fn popups_are_as_big_as_what_they_say() {
    use crate::notch::activity::{ActivityKind, LANE_INSET};
    use notchbase_sdk::prelude::{Icon, Notice, Tone, badge, text};
    let (rig, keys) = (Rig::new(), shortcuts(None));
    for mut n in [seated(), island()] {
        let mut widths = Vec::new();
        for words in ["Saved", "Throttled a lot, CPU 84°"] {
            let node = Notice::new(badge(Icon::Gauge, Tone::Orange, 18.0), text(words).callout()).into_node();
            n.show_notice(crate::bridge::ToolSlot(0), node);
            rig.frame(&mut n, &keys, Vec::new());
            settle(&mut n);
            let Some(ActivityKind::Tool(notice)) = &n.activity.kind else { panic!("a notice") };
            let [icon, said] = notice.widths.expect("measured");
            let snug = (2.0 * LANE_INSET + icon + 12.0 + said).max(n.idle_geometry().w);
            assert!(near(shape(&n).width(), snug), "{words}: {:?}, not {snug}", shape(&n));
            widths.push(shape(&n).width());
        }
        assert!(widths[1] > widths[0] + 40.0, "{widths:?}");
        if n.bar.is_some() {
            assert!(shape(&n).height() < 28.0, "within the menu bar: {:?}", shape(&n));
        }
    }
}

#[test]
fn whats_going_on_has_rows_in_the_menu() {
    use crate::notch::live::tests::{claude, download, recording};
    let (mut rig, keys) = (Rig::new(), shortcuts(None));
    rig.tabs.insert(0, Tab::core(Page::MenuBar));
    let mut n = seated();
    n.open_page(Page::MenuBar);
    let height = |n: &mut Notch| {
        for _ in 0..3 {
            rig.frame(n, &keys, Vec::new());
            settle(n);
        }
        shape(n).height()
    };
    let quiet = height(&mut n);
    n.set_activities(vec![claude(), recording(0), download()]);
    n.set_now_playing(Some(&song(true, 1.0)));
    assert_eq!(n.going_on().len(), 3, "the download has its card instead");
    let busy = height(&mut n);
    assert!(busy > quiet + 3.0 * 30.0, "{quiet} to {busy}");
    let mut island = island();
    island.set_activities(vec![claude()]);
    assert!(island.going_on().is_empty(), "the island shows them itself");
}

#[test]
fn files_are_caught_as_they_near_it_and_dropped_into_the_well() {
    let mut n = seated();
    let near_it = in_bar(&n) - vec2(80.0, -60.0);
    assert!(n.drop_catch_zone().contains(in_bar(&n)) && n.drop_catch_zone().contains(near_it));
    assert!(!n.drop_catch_zone().contains(pos2(CANVAS.x * 0.25, 20.0)), "not where the island would be");
    n.set_drop_hover(Some(2));
    settle(&mut n);
    assert_eq!(n.mode, Mode::Drop);
    let well = shape(&n);
    assert!(near(well.right(), RIGHT) && n.drop_catch_zone().contains_rect(well));
}

#[test]
fn goes_back_to_the_middle_when_switched_off() {
    let mut n = seated();
    n.sit_in_bar(None);
    let fresh = island();
    assert_eq!(shape(&n), shape(&fresh));
    assert_eq!(n.panel_width(), fresh.panel_width());
}

#[test]
#[ignore = "writes PNGs of menu bar mode to target/snapshots"]
fn menu_bar_snapshots() {
    let shots: [(&str, Preview, Option<Page>); 63] = [
        ("device", Preview::Device, None),
        ("message", Preview::Message, None),
        ("working", Preview::Working, None),
        ("media", Preview::Media, None),
        ("mixer", Preview::MediaMixer, None),
        ("shelf", Preview::Shelf, None),
        ("agents", Preview::AgentsMixed, None),
        ("stats", Preview::Stats, None),
        ("usage", Preview::StatsUsage, None),
        ("find", Preview::FindResults, None),
        ("dock", Preview::DockSettings, None),
        ("question", Preview::Question, None),
        ("idle", Preview::Idle, None),
        ("playing", Preview::Playing, None),
        ("volume", Preview::Volume, None),
        ("drop", Preview::Drop, None),
        ("tools", Preview::Expanded, None),
        ("folded", Preview::Expanded, Some(Page::MenuBar)),
        ("menu", Preview::Expanded, Some(Page::MenuBar)),
        ("keep", Preview::Settings, None),
        ("all-stay", Preview::Expanded, Some(Page::MenuBar)),
        ("low-power", Preview::Expanded, Some(Page::MenuBar)),
        ("menu-in-a-notch", Preview::Expanded, Some(Page::MenuBar)),
        ("now", Preview::Expanded, Some(Page::MenuBar)),
        ("copied", Preview::Copied, None),
        ("throttled", Preview::Throttled, None),
        ("shot", Preview::Shot, None),
        ("recording", Preview::Recording, None),
        ("brightness", Preview::Brightness, None),
        ("device-gone", Preview::DeviceGone, None),
        ("updated", Preview::Updated, None),
        ("dock-notice", Preview::DockIntro, None),
        ("waiting", Preview::Waiting, None),
        ("video-saved", Preview::VideoSaved, None),
        ("video-drop", Preview::VideoDrop, None),
        ("alert-panel", Preview::WelcomeReady, None),
        ("access", Preview::Expanded, Some(Page::MenuBar)),
        ("settings", Preview::Settings, None),
        ("crowded", Preview::Expanded, None),
        ("files", Preview::Shelf, None),
        ("calendar", Preview::Expanded, Some(Page::Tool(CALENDAR))),
        ("tool-settings", Preview::Settings, None),
        ("notifications", Preview::Notifications, None),
        ("search", Preview::SettingsSearch, None),
        ("assistant", Preview::AssistantSettings, None),
        ("catalog", Preview::Catalog, None),
        ("expanded-agent", Preview::AgentsExpanded, None),
        ("permission", Preview::Permission, None),
        ("choices", Preview::Choices, None),
        ("done", Preview::AgentDone, None),
        ("whats-new", Preview::WhatsNew, None),
        ("welcome", Preview::Welcome, None),
        ("welcome-step", Preview::WelcomeStep, None),
        ("layouts", Preview::LayoutsStacked, None),
        ("video-layouts", Preview::VideoLayouts, None),
        ("video-panel", Preview::VideoPanel, None),
        ("convert", Preview::ShelfConvert, None),
        ("alert", Preview::Alert, None),
        ("recorded", Preview::Recorded, None),
        ("beads", Preview::BeadsMany, None),
        ("apps", Preview::StatsApps, None),
        ("disk", Preview::StatsDisk, None),
        ("dock-intro", Preview::DockIntroOpen, None),
    ];
    let only = std::env::var("NOTCHBASE_SNAPSHOT").ok();
    let shots: Vec<_> =
        shots.into_iter().filter(|(name, ..)| only.as_ref().is_none_or(|o| o.split(',').any(|o| o == *name))).collect();
    std::thread::scope(|scope| {
        for shots in shots.chunks(shots.len().div_ceil(6)) {
            scope.spawn(move || shots.iter().for_each(|(name, preview, page)| shoot(name, *preview, *page)));
        }
    });
}

fn shoot(name: &str, preview: Preview, page: Option<Page>) {
    let keys = shortcuts(None);
    let mut rig = Rig::with_every_tile();
    rig.tabs.insert(0, Tab::core(Page::MenuBar));
    if matches!(name, "crowded" | "calendar") {
        rig.tools.push(tool_view::<calendar::Calendar>(CALENDAR.0));
        let tool =
            Tab { page: Page::Tool(CALENDAR), key: "calendar".into(), title: "Calendar".into(), icon: Icon::Clock };
        rig.tabs.extend([tool, Tab::core(Page::Sound)]);
    }
    rig.menu_bar = sample::view();
    rig.menu_bar.allowed = name != "access";
    let mut n = match name {
        "menu-in-a-notch" => Notch::with_preview(Style::Notch, Some(vec2(185.0, 32.0)), Some(preview)),
        _ => Notch::with_preview(Style::Island, None, Some(preview)),
    };
    n.bar = (n.style == Style::Island).then_some(BAR);
    n.retarget(crate::notch::moves::transition::Motion::Resize);
    n.snap();
    if let Some(page) = page {
        n.pager.show(page);
    }
    if matches!(name, "menu" | "menu-in-a-notch") {
        n.pages.menu_bar.open(&[sample::MOUSE, sample::CONFIG]);
        let own_icon = |path: &str| crate::filedrag::icon(std::path::Path::new(path), 64).map(std::sync::Arc::new);
        for (extra, app) in rig.menu_bar.extras.iter_mut().zip(["Karabiner-Elements", "LinearMouse"]) {
            extra.icon = ExtraIcon::App(own_icon(&format!("/Applications/{app}.app")));
        }
    }
    if name == "low-power" {
        n.pages.menu_bar.open(&[sample::BATTERY]);
        let battery = rig.menu_bar.extras.iter_mut().find(|extra| extra.id == sample::BATTERY).expect("a battery");
        battery.charge = Some(Charge { percent: 18, charging: false, low_power: true });
        for entry in &mut battery.entries {
            match entry {
                MenuEntry::Item(item) if item.id == 31 => item.title = "On battery".into(),
                MenuEntry::Item(item) if item.id == 32 => item.ticked = Tick::Yes,
                _ => {}
            }
        }
    }
    if name == "now" {
        use crate::notch::live::tests::{claude, download, recording};
        n.app_activities = vec![claude(), recording(notchbase_sdk::now_ms() - 83_000), download()];
        n.combine_activities();
        n.snap();
    }
    if name == "all-stay" {
        rig.menu_bar.extras.iter_mut().for_each(|extra| extra.stays = true);
    }
    match name {
        "keep" => {
            rig.menu_bar.extras[3].stays = true;
            rig.menu_bar.ask_to_keep("key-3", true);
            n.pages.show_notch_settings();
        }
        "tool-settings" => n.pages.show_tool_settings(&rig.tools[2].id),
        "files" => {
            rig.shelf.add(vec!["README.md".into(), "Cargo.toml".into(), "CONTRIBUTING.md".into()]);
        }
        _ => {}
    }
    let shot = rig.shoot(&mut n, &keys, 50);
    shot.save(folder().join(format!("menu-bar-{name}.png"))).expect("a written snapshot");
}
