//! The switcher at work: which apps it lists, what its keys ask for and the switch itself. The dock runs one, and so
//! does the switcher on its own with the dock off (`alone.rs`).

use std::collections::HashMap;

use egui::{Rect, vec2};
use objc2_core_foundation::CGRect;

use crate::app::global_rect;
use crate::switcher::{Entry, Key, Switcher};
use crate::{mac, windows};

#[derive(Default)]
pub struct Switching {
    /// Cmd+Tab's panel, while it's up.
    pub panel: Option<Switcher>,
    /// The screen it's on: the one the pointer was on when it opened.
    screen: CGRect,
    /// Apps by when they were last in front, newest first.
    pub recent: Vec<i32>,
    /// App icons for the panel, by pid.
    icons: HashMap<i32, egui::ColorImage>,
}

impl Switching {
    /// The screen the panel is up on, while it shows.
    pub fn showing_on(&self) -> Option<CGRect> {
        self.panel.as_ref().is_some_and(|s| s.visible() && !s.closing).then_some(self.screen)
    }

    pub fn animating(&self) -> bool {
        self.panel.as_ref().is_some_and(|s| s.animating())
    }

    pub fn close(&mut self) {
        if let Some(s) = &mut self.panel {
            s.close();
        }
    }

    /// Moves the panel on by `dt`. True when it has just gone.
    pub fn step(&mut self, dt: f32) -> bool {
        let Some(s) = &mut self.panel else { return false };
        s.step(dt);
        let gone = s.gone();
        if gone {
            self.panel = None;
        }
        gone
    }

    /// Keeps the order apps were last in front.
    fn note_front(&mut self) {
        let me = std::process::id() as i32;
        if let Some(front) = mac::frontmost_pid().filter(|p| *p != me)
            && self.recent.first() != Some(&front)
        {
            self.recent.retain(|p| *p != front);
            self.recent.insert(0, front);
        }
    }

    /// The apps the switcher shows on screen `on` of `screens`: only ones with a window open on that screen right
    /// now. Hidden apps, minimized windows, windows on other Spaces and windows on other screens are left out. Most
    /// recently used first.
    fn entries(&mut self, screens: &[Rect], on: usize) -> Vec<Entry> {
        let running = mac::running_apps();
        let apps: Vec<(i32, bool)> = running.iter().map(|a| (a.pid, a.hidden)).collect();
        let shown = crate::switcher::shown_apps(&apps, &windows::switcher_windows(), screens, on);
        let mut out = Vec::new();
        for (pid, window) in shown {
            let Some(app) = running.iter().find(|a| a.pid == pid) else { continue };
            let mut e = Entry::new(app.pid, app.name.clone());
            e.window = Some(window);
            let icon = self.icons.entry(app.pid).or_insert_with(|| {
                mac::icon_for_pid(app.pid, 128)
                    .unwrap_or_else(|| egui::ColorImage::new([1, 1], vec![egui::Color32::TRANSPARENT]))
            });
            e.icon = Some(icon.clone());
            out.push(e);
        }
        let rank = |pid: i32| self.recent.iter().position(|p| *p == pid).unwrap_or(usize::MAX);
        out.sort_by_key(|e| rank(e.pid));
        out
    }

    /// Handles what the switcher's keys asked for since the last look. `primary_top` is the main screen's top in
    /// AppKit's points. True when there were any.
    pub fn step_keys(&mut self, primary_top: f64) -> bool {
        self.note_front();
        let keys = crate::switcher::take_keys();
        let any = !keys.is_empty();
        for key in keys {
            match key {
                Key::Next | Key::Prev => {
                    let by = if key == Key::Next { 1 } else { -1 };
                    match &mut self.panel {
                        Some(s) if !s.closing => s.step_by(by),
                        _ => self.open(key == Key::Next, primary_top),
                    }
                }
                Key::Release | Key::Choose => self.switch_now(),
                Key::Esc => match &mut self.panel {
                    Some(s) => s.close(),
                    None => crate::switcher::finished(),
                },
                Key::Quit => {
                    if let Some(s) = self.panel.as_mut().filter(|s| !s.closing)
                        && let Some(e) = s.entries.get(s.selected)
                    {
                        mac::quit(e.pid);
                        let i = s.selected;
                        s.remove(i);
                    }
                }
                Key::Hide => {
                    if let Some(s) = self.panel.as_mut().filter(|s| !s.closing)
                        && let Some(e) = s.entries.get_mut(s.selected)
                    {
                        mac::hide(e.pid);
                        e.hidden = true;
                    }
                }
                Key::Click(at) => {
                    let corner = global_rect(self.screen, primary_top).min.to_vec2();
                    if let Some(s) = self.panel.as_mut().filter(|s| !s.closing) {
                        match s.at(at - corner) {
                            Some(i) => {
                                s.selected = i;
                                self.switch_now();
                            }
                            None => s.close(),
                        }
                    } else {
                        crate::switcher::finished();
                    }
                }
            }
        }
        let corner = global_rect(self.screen, primary_top).min.to_vec2();
        if let Some(s) = self.panel.as_mut().filter(|s| s.visible() && !s.closing) {
            s.hover(mac::pointer() - corner);
        }
        any
    }

    /// Opens the panel on the screen the pointer is on, with only that screen's windows.
    fn open(&mut self, forward: bool, primary_top: f64) {
        let screens = mac::screens();
        let rects: Vec<Rect> = screens.iter().map(|s| global_rect(s.frame, primary_top)).collect();
        let on = crate::switcher::screen_at(mac::pointer(), &rects);
        let Some((on, screen)) = on.map(|i| (i, screens[i].frame)) else {
            crate::switcher::finished();
            return;
        };
        let entries = self.entries(&rects, on);
        if entries.is_empty() {
            crate::switcher::finished();
            return;
        }
        self.screen = screen;
        let front = mac::frontmost_pid();
        let size = vec2(screen.size.width as f32, screen.size.height as f32);
        self.panel = Some(Switcher::new(entries, forward, front, size));
    }

    /// Switches to the app picked and closes the panel.
    fn switch_now(&mut self) {
        let Some(s) = self.panel.as_mut().filter(|s| !s.closing) else {
            crate::switcher::finished();
            return;
        };
        let pick = s.entries.get(s.selected).map(|e| (e.pid, e.window));
        s.close();
        match pick {
            // Its window on this screen comes to the front, not whichever one it last had in front elsewhere. Apps
            // answer Accessibility slowly at times, so it's on a thread of its own.
            Some((pid, Some(id))) => {
                let raised =
                    std::thread::Builder::new().name("switch".into()).spawn(move || windows::raise_id(pid, id));
                if raised.is_err() {
                    mac::activate(pid);
                }
            }
            Some((pid, None)) => mac::activate(pid),
            None => {}
        }
    }
}
