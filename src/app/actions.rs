//! Carries out each `Action` the notch sends back.

use winit::event_loop::ActiveEventLoop;

use crate::bridge::{Action, Page};
use crate::config::Config;

use super::App;

const NOT_SAVED: &str = "Couldn't save the setting";

impl App {
    pub(super) fn handle(&mut self, event_loop: &ActiveEventLoop, action: Action) {
        match action {
            Action::RecordShortcut(which) => self.start_recording(which),
            Action::CancelRecording => self.stop_recording(),
            Action::SetShortcut(which, hotkey) => self.set_shortcut(which, hotkey),
            Action::ClearShortcut(which) => self.clear_shortcut(which),
            Action::Tool(slot, surface, handler, value) => self.tool_event(event_loop, slot, surface, handler, value),
            Action::SetToolSetting(slot, key, value) => self.set_tool_setting(slot, key, value),
            Action::PickToolFolder(slot, key) => self.pick_tool_folder(slot, key),
            Action::SetToolEnabled(id, on) => self.set_tool_enabled(event_loop, id, on),
            Action::MoveTool(slot, before) => self.move_tool(slot, before),
            Action::ReloadTools => self.reload_tools(event_loop),
            Action::OpenToolPage(slot) => self.update_notch(|notch| notch.open_page(Page::Tool(slot))),
            Action::OpenPath(path) => self.open_path(&path),
            Action::Typing(on) => self.set_typing(on),
            Action::SetVolume(id, volume) => {
                self.quiet_volume_indicator(id);
                self.panel.mixer.set_volume(id, volume);
            }
            Action::SetMuted(id, muted) => {
                self.quiet_volume_indicator(id);
                self.panel.mixer.set_muted(id, muted);
            }
            Action::SetDefaultDevice(kind, id) => self.panel.mixer.set_default_device(kind, &id),
            Action::RefreshStats => self.panel.stats.refresh_usage(),
            Action::ListApps(by) => self.panel.stats.list_apps(by),
            Action::QuitApp { key, name, force } => {
                if !self.panel.stats.quit_app(&key, force) {
                    self.notify(&format!("Couldn't quit {name}"));
                }
            }
            Action::RevealPath(path) => crate::filedrag::reveal(&path),
            Action::SetAgent(provider, on) => self.set_agent(provider, on),
            Action::Connect(job) => {
                if self.panel.connect.request(job) {
                    self.redraw_notch();
                }
            }
            Action::SetQuestionsInNotch(on) => self.set_questions_in_notch(on),
            Action::SetProgressInNotch(on) => self.set_progress_in_notch(on),
            Action::UpdateNow => self.update_now(),
            Action::SetVolumeIndicator(on) => self.set_volume_indicator(on),
            Action::SetBrightnessIndicator(on) => self.set_brightness_indicator(on),
            Action::SetAllDisplays(on) => self.set_all_displays(event_loop, on),
            Action::SetWakeAtEdge(on) => self.set_wake_at_edge(on),
            Action::SetFleeFromKeys(on) => self.set_flee_from_keys(on),
            Action::SetHaptics(on) => self.set_haptics(on),
            Action::Dock(change) => self.change_dock(&change),
            Action::SetDodgeMenus(on) => self.set_dodge_menus(on),
            Action::SetSnapWindows(on) => self.set_snap_windows(on),
            Action::SetThrottleNotices(on) => self.set_throttle_notices(on),
            switch @ (Action::SetBluetoothIndicator(_)
            | Action::SetBluetoothBattery(_)
            | Action::SetOpenOnHover(_)
            | Action::SetMusicInNotch(_)) => self.set_switch(&switch),
            Action::SetLockScreen(on) => self.set_lock_screen(on),
            Action::AllowFullDiskAccess => self.allow_full_disk_access(),
            Action::SetAutoUpdate(on) => self.set_auto_update(on),
            Action::SetOpenAtLogin(on) => self.set_open_at_login(on),
            Action::InstallApp => self.install_app(event_loop),
            Action::Quit => event_loop.exit(),
            Action::Answer(id, reply) => {
                if let Some(next) = self.answer(id, reply) {
                    self.handle(event_loop, next);
                }
            }
            Action::ShowPrompt(id) => self.show_prompt(id),
            Action::FocusWindow(pid) => self.focus_window(pid),
            Action::ShelfRun(op, ids) => self.run_shelf_op(op, &ids),
            Action::ShelfCancel => self.panel.shelf.cancel(),
            Action::ShelfRemove(id) => self.panel.shelf.remove(id),
            Action::ShelfClear => self.panel.shelf.clear(),
            Action::ShelfReveal(id) => self.reveal_shelf_item(id),
            Action::DragOut(ids) => self.drag_out(&ids),
            Action::Media(control) => self.control_media(control),
            Action::AirDrop(items) => self.airdrop_items(&items),
            Action::AnswerDockIntro(on) => self.answer_dock_intro(on, None),
            Action::OpenDockIntro => self.update_notch(|notch| {
                notch.toggle_dock_intro();
            }),
            Action::CancelVideo(id) => self.cancel_video(id),
            Action::FindQuery(text) => self.find_query(&text),
            Action::FindShown(shown) => self.find_shown(shown),
            Action::FindPick(pick) => self.find_pick(&pick),
            Action::FindPin(pinned) => self.find_pin(&pinned),
            Action::FindUnpin(path) => self.find_unpin(&path),
            Action::FindPinsOrder(order) => self.find_order_pins(&order),
            Action::FindClose => self.find_close(),
            Action::SetFindEnabled(on) => self.set_find_enabled(on),
            Action::SetFindSystemKey(on) => self.set_find_system_key(on),
            Action::FindForget => self.find_forget(),
            Action::FindHideAccess => self.find_hide_access(),
            Action::ViewChanges => self.view_changes(None),
            Action::ChangesSeen => self.mark_changes_seen(),
            Action::WelcomeStart => self.welcome_start(),
            Action::WelcomeAsk(access) => self.welcome_ask(access),
            Action::WelcomeNext => self.welcome_next(),
            Action::WelcomeSkip => self.welcome_skip(),
            Action::WelcomeDone => self.welcome_done(),
            Action::ShowPermissions => self.show_permissions(None),
            Action::SetMenuBar(on) => self.set_menu_bar(on),
            Action::PressMenuEntry(id) => self.press_menu_entry(id),
            Action::OpenMenuExtra(key) => self.open_menu_extra(key),
            Action::LookAtMenuBar => self.look_at_menu_bar(),
            Action::AllowMenuBar => self.allow_menu_bar(),
            Action::KeepMenuExtras(keys, stay) => self.keep_menu_extras(&keys, stay),
        }
    }
}

/// The four switches the notch reads straight from `config::current()` each time it needs them, so a change takes
/// effect on the next frame with nothing to restart. A song already showing on the closed notch stays for the rest of
/// its few seconds; the next one doesn't show.
impl App {
    fn set_switch(&mut self, action: &Action) {
        if let Err(err) = self.config.update(|config| write_switch(config, action)) {
            self.report(NOT_SAVED, err);
        }
        self.redraw_notch();
    }
}

/// Puts the switch `action` is about into `config`. Anything else changes nothing.
fn write_switch(config: &mut Config, action: &Action) {
    match *action {
        Action::SetBluetoothIndicator(on) => config.bluetooth.indicator = on,
        Action::SetBluetoothBattery(on) => config.bluetooth.battery = on,
        Action::SetOpenOnHover(on) => config.notch.open_on_hover = on,
        Action::SetMusicInNotch(on) => config.music.in_notch = on,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_switch_writes_its_own_key() {
        let mut config = Config::default();
        assert!(config.bluetooth.indicator && config.bluetooth.battery && config.notch.open_on_hover);
        assert!(config.music.in_notch);
        write_switch(&mut config, &Action::SetBluetoothIndicator(false));
        assert!(!config.bluetooth.indicator && config.bluetooth.battery);
        write_switch(&mut config, &Action::SetBluetoothBattery(false));
        assert!(!config.bluetooth.battery);
        write_switch(&mut config, &Action::SetOpenOnHover(false));
        assert!(!config.notch.open_on_hover && config.music.in_notch);
        write_switch(&mut config, &Action::SetMusicInNotch(false));
        assert!(!config.music.in_notch);
        write_switch(&mut config, &Action::SetMusicInNotch(true));
        assert!(config.music.in_notch, "and back on");
    }

    #[test]
    fn written_switch_lands_in_config_json_under_its_key() {
        let mut config = Config::default();
        for action in [
            Action::SetBluetoothIndicator(false),
            Action::SetBluetoothBattery(false),
            Action::SetOpenOnHover(false),
            Action::SetMusicInNotch(false),
        ] {
            write_switch(&mut config, &action);
        }
        let json = serde_json::to_value(&config).expect("the config serializes");
        assert_eq!(json["bluetooth"]["indicator"], false);
        assert_eq!(json["bluetooth"]["battery"], false);
        assert_eq!(json["notch"]["open_on_hover"], false);
        assert_eq!(json["music"]["in_notch"], false);
        assert_eq!(json["music"]["dance"], true, "the keys beside it stay as they were");
    }

    #[test]
    fn other_actions_change_nothing() {
        let mut config = Config::default();
        write_switch(&mut config, &Action::SetHaptics(false));
        assert_eq!(config, Config::default());
    }
}
