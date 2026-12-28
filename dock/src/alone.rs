//! The switcher without the dock: with the dock off and its switcher kept (`Config::switcher_alone`), this app runs
//! only the keys and the panel. No dock window, and the system Dock is never touched.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::CGRect;
use objc2_foundation::NSObjectProtocol;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS as _};
use winit::window::WindowId;

use crate::app::Overlay;
use crate::config::Config;
use crate::switching::Switching;
use crate::{lifecycle, mac};

const CONFIG_POLL: Duration = Duration::from_millis(500);
/// While a panel is on its way up but not yet drawn (see `switcher::SHOW_AFTER`).
const OPENING_POLL: Duration = Duration::from_millis(16);
/// Frames never come closer than this, in case a swap doesn't wait for the display.
const SHORTEST_FRAME: Duration = Duration::from_micros(7_800);

struct Alone {
    dir: PathBuf,
    config: Config,
    stamp: Option<SystemTime>,
    checked: Instant,
    overlay: Option<Overlay>,
    /// Every screen's frame as last seen, so the overlay is put back after they change.
    screens: Vec<CGRect>,
    switching: Switching,
    /// The main screen's top, in AppKit's points.
    primary_top: f64,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    /// An app came forward: its place in the order is noted even with no key pressed.
    wake: Arc<AtomicBool>,
    last_frame: Instant,
    idle: bool,
    /// The dock was turned back on: quit and start again with it.
    again: bool,
    failed: Option<String>,
}

/// Runs the switcher until it's turned off or quit. True: start again, with the dock.
pub fn run(dir: PathBuf) -> Result<bool, String> {
    let mut builder = EventLoop::<()>::with_user_event();
    builder
        .with_activation_policy(ActivationPolicy::Accessory)
        .with_default_menu(false)
        .with_activate_ignoring_other_apps(false);
    let event_loop = builder.build().map_err(|e| e.to_string())?;
    let proxy = event_loop.create_proxy();
    crate::switcher::on_wake(move || {
        let _ = proxy.send_event(());
    });
    let wake = Arc::new(AtomicBool::new(false));
    let (woken, proxy) = (Arc::clone(&wake), event_loop.create_proxy());
    let observers = mac::watch_apps(move || {
        woken.store(true, Ordering::Relaxed);
        let _ = proxy.send_event(());
    });
    let mut app = Alone {
        config: Config::read(&dir).unwrap_or_default(),
        dir,
        stamp: None,
        checked: Instant::now(),
        overlay: None,
        screens: Vec::new(),
        switching: Switching::default(),
        primary_top: 0.0,
        observers,
        wake,
        last_frame: Instant::now(),
        idle: true,
        again: false,
        failed: None,
    };
    let result = event_loop.run_app(&mut app).map_err(|e| e.to_string());
    app.shutdown();
    match app.failed.take() {
        Some(err) => Err(err),
        None => result.map(|()| app.again),
    }
}

impl Alone {
    fn create(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let main = mac::screens().into_iter().next().ok_or("no screen")?;
        self.primary_top = main.frame.origin.y + main.frame.size.height;
        self.overlay = Some(Overlay::open(event_loop, main.frame)?);
        // The keys need Accessibility and the windows' pictures Screen Recording; macOS asks for each once.
        crate::avoid::Avoider::new().trusted();
        crate::windows::can_capture(true);
        Ok(())
    }

    /// Screens come, go and move: the panel is laid out for them as they were, and macOS may have moved the overlay.
    fn follow_screens(&mut self) {
        let screens: Vec<CGRect> = mac::screens().iter().map(|s| s.frame).collect();
        let Some(&main) = screens.first() else { return };
        self.primary_top = main.origin.y + main.size.height;
        if screens == self.screens {
            return;
        }
        self.screens = screens;
        self.switching.close();
        if let Some(o) = &mut self.overlay {
            // Forgotten first, so it's placed even over a frame it had before.
            o.screen = CGRect::ZERO;
            o.place(main);
        }
    }

    /// Picks up `dock.json` changed by notchbase's settings. False when the switcher alone is no longer wanted.
    fn follow_config(&mut self, now: Instant) -> bool {
        if now - self.checked < CONFIG_POLL {
            return true;
        }
        self.checked = now;
        self.follow_screens();
        let stamp = std::fs::metadata(Config::path(&self.dir)).and_then(|m| m.modified()).ok();
        if stamp != self.stamp {
            self.stamp = stamp;
            if let Some(config) = Config::read(&self.dir) {
                self.config = config;
            }
        }
        self.again = self.config.show_dock;
        self.config.switcher_alone()
    }

    fn tick(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if lifecycle::quit_requested() || !self.follow_config(now) {
            event_loop.exit();
            return;
        }
        crate::switcher::set_windows_keys(self.config.windows_shortcuts);
        crate::switcher::set_may_show(true);
        // Without Accessibility there's no tap yet, and macOS keeps its own Cmd+Tab until there is.
        crate::switcher::set_catching(crate::titlebar::start());
        // For trying it by hand (`--try-switch`).
        lifecycle::take_try_minimize();
        if lifecycle::take_try_restore() {
            let path = self.dir.join("try-switch");
            if let Ok(script) = std::fs::read_to_string(&path) {
                let _ = std::fs::remove_file(path);
                std::thread::spawn(move || crate::titlebar::post_keys(&script));
            }
        }
        self.wake.store(false, Ordering::Relaxed);
        let keys = self.switching.step_keys(self.primary_top);
        if keys || self.switching.animating() {
            self.render();
        }
        if self.switching.animating() {
            event_loop.set_control_flow(ControlFlow::Poll);
            return;
        }
        self.idle = true;
        let wait = if self.switching.panel.is_some() { OPENING_POLL } else { CONFIG_POLL };
        event_loop.set_control_flow(ControlFlow::WaitUntil(now + wait));
    }

    fn render(&mut self) {
        let since = self.last_frame.elapsed();
        if since < SHORTEST_FRAME {
            std::thread::sleep(SHORTEST_FRAME - since);
        }
        let now = Instant::now();
        let dt = if std::mem::take(&mut self.idle) {
            SHORTEST_FRAME.as_secs_f32()
        } else {
            (now - self.last_frame).as_secs_f32().min(1.0 / 20.0)
        };
        self.last_frame = now;
        self.switching.step(dt);
        let Some(o) = &mut self.overlay else { return };
        if let Some(screen) = self.switching.showing_on() {
            o.place(screen);
        }
        let panel = &mut self.switching.panel;
        let showing = panel.as_ref().is_some_and(|s| s.visible());
        if !showing && !o.shown {
            return;
        }
        let glass = panel.as_ref().map(|s| s.glass());
        let liquid = &o.liquid;
        let draw = |gl: &glow::Context, size, ppp| {
            if let Some((blobs, alpha)) = &glass {
                liquid.draw(gl, size, ppp, blobs, *alpha, None, None);
            }
        };
        let pictures = |ui: &mut egui::Ui| {
            if let Some(s) = panel.as_mut() {
                s.paint(ui.painter());
            }
        };
        o.gl.frame(draw, pictures, None, None);
        o.gl.present();
        o.shown = showing;
    }

    fn shutdown(&mut self) {
        // Making way for a newer copy after an update: it takes Cmd+Tab over as it is.
        if !lifecycle::take_handover(&self.dir) {
            crate::switcher::set_catching(false);
            crate::switcher::system_switcher(true);
        }
        mac::unwatch(&self.observers);
        self.observers.clear();
        self.overlay = None;
        lifecycle::release(&self.dir);
    }
}

impl ApplicationHandler for Alone {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.overlay.is_some() {
            return;
        }
        if let Err(err) = self.create(event_loop) {
            self.failed = Some(err);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(o) = &self.overlay {
                    o.gl.resized();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.tick(event_loop);
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.shutdown();
    }
}
