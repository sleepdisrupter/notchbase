//! The current default render endpoint and its Core Audio notifications.

use std::ptr::null;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_NOT_FOUND, PROPERTYKEY};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows_core::{PCWSTR, Result, implement};

use crate::platform::Apartment;
use crate::system::volume::steps::Change;
use crate::system::volume::watch::Event;
use crate::system::volume::{Level, Reading};

const RETRY_DEVICE: Duration = Duration::from_millis(500);

#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient)]
struct Callback(Sender<Event>);

impl Callback_Impl {
    fn changed(&self) -> Result<()> {
        let _ = self.0.send(Event::Output);
        Ok(())
    }
}

impl IAudioEndpointVolumeCallback_Impl for Callback_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.changed()
    }
}

impl IMMNotificationClient_Impl for Callback_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            return self.changed();
        }
        Ok(())
    }

    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.changed()
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.changed()
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.changed()
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

struct Endpoint {
    id: String,
    volume: IAudioEndpointVolume,
    callback: Option<IAudioEndpointVolumeCallback>,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        if let Some(callback) = &self.callback {
            let _ = unsafe { self.volume.UnregisterControlChangeNotify(callback) };
        }
    }
}

pub struct Output {
    sender: Sender<Event>,
    enumerator: Option<IMMDeviceEnumerator>,
    endpoint: Option<Endpoint>,
    default: Option<IMMNotificationClient>,
    absent: bool,
    checked_at: Option<Instant>,
    _apartment: Apartment,
}

impl Output {
    pub fn open(sender: Sender<Event>) -> Self {
        Self {
            sender,
            enumerator: None,
            endpoint: None,
            default: None,
            absent: false,
            checked_at: None,
            _apartment: Apartment::join(),
        }
    }

    pub fn event_driven(&self) -> bool {
        self.default.is_some()
            && (self.absent || self.endpoint.as_ref().is_some_and(|endpoint| endpoint.callback.is_some()))
    }

    pub fn read(&mut self) -> Option<Reading> {
        self.follow_default();
        let Endpoint { id, volume, .. } = self.endpoint.as_ref()?;
        let Ok(level) = (unsafe { volume.GetMasterVolumeLevelScalar() }) else {
            self.endpoint = None;
            return None;
        };
        let muted = unsafe { volume.GetMute() }.is_ok_and(|m| m.as_bool());
        Some(Reading { device: id.clone(), level: Level { volume: level.clamp(0.0, 1.0), muted } })
    }

    pub fn apply(&mut self, change: Change) {
        let Some(Endpoint { volume, .. }) = &self.endpoint else { return };
        unsafe {
            if let Some(level) = change.volume {
                let _ = volume.SetMasterVolumeLevelScalar(level, null());
            }
            if let Some(muted) = change.muted {
                let _ = volume.SetMute(muted, null());
            }
        }
    }

    fn follow_default(&mut self) {
        let now = Instant::now();
        if !self.event_driven() && self.checked_at.is_some_and(|at| now.duration_since(at) < RETRY_DEVICE) {
            return;
        }
        self.checked_at = Some(now);
        if self.enumerator.is_none() {
            self.enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        }
        let Some(enumerator) = &self.enumerator else { return };
        if self.default.is_none() {
            let callback: IMMNotificationClient = Callback(self.sender.clone()).into();
            if unsafe { enumerator.RegisterEndpointNotificationCallback(&callback) }.is_ok() {
                self.default = Some(callback);
            }
        }
        self.absent = false;
        let device = match unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) } {
            Ok(device) => device,
            Err(err) => {
                self.absent = err.code() == ERROR_NOT_FOUND.to_hresult();
                self.endpoint = None;
                if !self.absent {
                    self.unsubscribe_default();
                    self.enumerator = None;
                }
                return;
            }
        };
        let Some(id) = device_id(&device) else {
            self.endpoint = None;
            return;
        };
        if self.endpoint.as_ref().is_none_or(|endpoint| endpoint.id != id) {
            self.endpoint = unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
                .ok()
                .map(|volume| Endpoint { id, volume, callback: None });
        }
        if let Some(endpoint) = self.endpoint.as_mut().filter(|endpoint| endpoint.callback.is_none()) {
            let callback: IAudioEndpointVolumeCallback = Callback(self.sender.clone()).into();
            if unsafe { endpoint.volume.RegisterControlChangeNotify(&callback) }.is_ok() {
                endpoint.callback = Some(callback);
            }
        }
    }

    fn unsubscribe_default(&mut self) {
        if let (Some(enumerator), Some(callback)) = (&self.enumerator, self.default.take()) {
            let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&callback) };
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.unsubscribe_default();
    }
}

fn device_id(device: &IMMDevice) -> Option<String> {
    let raw = unsafe { device.GetId() }.ok()?;
    let id = unsafe { raw.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(raw.0 as *const _)) };
    id
}
