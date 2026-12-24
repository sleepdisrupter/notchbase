//! Everything the notch can ask the app to do.

use std::path::PathBuf;

use global_hotkey::hotkey::HotKey;
use notchbase_sdk::protocol::{HandlerId, Surface, UiValue, Value};

use crate::assistant::{Provider, Reply};
use crate::audio::{AppId, DeviceKind};
use crate::media::Control;
use crate::shelf::{ItemId, Op};
use crate::stats::Resource;
use crate::system::permissions;
use crate::tools::shortcuts::ShortcutRef;

use super::{Pick, Pinned, ToolSlot};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    RecordShortcut(ShortcutRef),
    CancelRecording,
    SetShortcut(ShortcutRef, HotKey),
    ClearShortcut(ShortcutRef),
    Tool(ToolSlot, Surface, HandlerId, UiValue),
    SetToolSetting(ToolSlot, String, Value),
    PickToolFolder(ToolSlot, String),
    SetToolEnabled(String, bool),
    MoveTool(ToolSlot, Option<ToolSlot>),
    ReloadTools,
    OpenToolPage(ToolSlot),
    OpenPath(String),
    Typing(bool),
    SetVolume(AppId, f32),
    SetMuted(AppId, bool),
    SetDefaultDevice(DeviceKind, String),
    RefreshStats,
    ListApps(Option<Resource>),
    QuitApp {
        key: String,
        name: String,
        force: bool,
    },
    RevealPath(std::path::PathBuf),
    SetAgent(Provider, bool),
    /// Add notchbase to the AI clients, or take it out, or look again at where they stand.
    Connect(super::Connect),
    SetQuestionsInNotch(bool),
    SetProgressInNotch(bool),
    SetVolumeIndicator(bool),
    SetBrightnessIndicator(bool),
    SetAllDisplays(bool),
    SetWakeAtEdge(bool),
    SetFleeFromKeys(bool),
    SetAutoUpdate(bool),
    SetOpenAtLogin(bool),
    InstallApp,
    UpdateNow,
    Quit,
    Answer(u64, Reply),
    ShowPrompt(u64),
    FocusWindow(u32),
    ShelfRun(Op, Vec<ItemId>),
    ShelfCancel,
    ShelfRemove(ItemId),
    ShelfClear,
    ShelfReveal(ItemId),
    DragOut(Vec<ItemId>),
    Media(Control),
    AirDrop(Vec<ItemId>),
    /// The dock introduction's answer: Turn On (true) or Not Now.
    AnswerDockIntro(bool),
    /// The dock introduction's chevron: open it into its card, or fold the card back.
    OpenDockIntro,
    CancelVideo(u64),
    AllowFullDiskAccess,
    SetLockScreen(bool),
    SetHaptics(bool),
    Dock(super::DockChange),
    SetDodgeMenus(bool),
    SetSnapWindows(bool),
    SetThrottleNotices(bool),
    SetBluetoothIndicator(bool),
    SetBluetoothBattery(bool),
    SetOpenOnHover(bool),
    SetMusicInNotch(bool),
    FindQuery(String),
    FindShown(bool),
    FindPick(Pick),
    FindPin(Pinned),
    FindUnpin(PathBuf),
    FindPinsOrder(Vec<PathBuf>),
    FindClose,
    SetFindEnabled(bool),
    SetFindSystemKey(bool),
    FindForget,
    FindHideAccess,
    ViewChanges,
    ChangesSeen,
    WelcomeStart,
    WelcomeAsk(permissions::Access),
    WelcomeNext,
    WelcomeSkip,
    WelcomeDone,
    ShowPermissions,
    SetMenuBar(bool),
    /// Choose an entry of a hidden menu bar icon's menu, by its id.
    PressMenuEntry(u64),
    /// Bring the menu bar icons back for as long as this one's own popup is open.
    OpenMenuExtra(String),
    /// Read the menu bar again, for an icon an app has added since.
    LookAtMenuBar,
    AllowMenuBar,
    /// Leave these menu bar icons in the menu bar, or hide them, by their keys.
    KeepMenuExtras(Vec<String>, bool),
}
