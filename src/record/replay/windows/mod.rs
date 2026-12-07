//! Desktop Duplication supplies desktop and pointer changes. D3D11 and the hardware MFT share one adapter.

mod encoder;
mod observer;
mod video;

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO,
    IDXGIOutputDuplication,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::core::{Error, Interface, Result};

use super::ring::Cadence;
use super::{Shared, dimensions};
use crate::record::windows::dxgi::{create_device, find_output};
use crate::record::windows::runtime::Runtime;
use crate::record::{Display, Region};

use self::encoder::Encoder;
pub(super) use self::observer::{Observer, safe};
use self::video::{Pointer, Video, provided};

const IDLE_WAIT_MS: u32 = 200;
const MAX_POINTER_BYTES: u32 = 4 * 1024 * 1024;
const ENCODER_DEADLINE: Duration = Duration::from_millis(500);

pub(super) fn run(shared: &Arc<Shared>, display: Display) -> std::result::Result<(), String> {
    let _runtime = Runtime::start()?;
    let region = Region::new(display, [0, 0], display.size);
    let (adapter, output, rotation) = find_output(&region)?;
    let (device, context) =
        create_device(&adapter, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)?;
    let open = || unsafe {
        let protection: ID3D11Multithread = context.cast()?;
        let _ = protection.SetMultithreadProtected(true);
        let duplication = output.DuplicateOutput(&device)?;
        Ok::<_, Error>(duplication)
    };
    let duplication = open().map_err(|error| error.message())?;
    // Choose macroblock-aligned dimensions for hardware MFTs that can't negotiate a visible aperture.
    let size = dimensions(display.size, 16);
    let mut encoder = Encoder::open(&adapter, &device, size)
        .map_err(|error| format!("Replay hardware encoder unavailable: {}", error.message()))?;
    let video = Video::open(device, context, display.size, size, rotation).map_err(|error| error.message())?;
    let mut desktop = Desktop::open(duplication).map_err(|error| error.message())?;
    let mut planned = Cadence::default();
    let mut encoded = Cadence::default();
    let opened = Instant::now();
    let mut last: Option<Instant> = None;

    while shared.live() {
        while let Some(frame) = encoder.receive().map_err(|error| error.message())? {
            encoded.accepted(frame.timestamp, frame.unit.idr)?;
            shared.push(frame.timestamp, frame.unit, frame.format)?;
        }
        let cutoff = shared.pending_cutoff();
        if let Some((_, submitted)) = encoder.waiting()
            && submitted.elapsed() > ENCODER_DEADLINE
        {
            return Err("Replay paused because the Windows hardware encoder stalled".into());
        }

        let now = Instant::now();
        let delay = last.map_or(Duration::ZERO, |last| Duration::from_millis(33).saturating_sub(last.elapsed()));
        if encoder.accepts() && delay.is_zero() {
            let wait = if cutoff.is_some() || encoder.waiting().is_some() { 5 } else { IDLE_WAIT_MS };
            let timeout = if last.is_some() { wait.min(planned.refresh_in(shared.at(now)) as u32) } else { wait };
            let frame = match desktop.next(timeout) {
                Err(error) if error.code() == DXGI_ERROR_ACCESS_LOST => {
                    shared.interrupted("Replay paused because Windows interrupted screen capture".into());
                    break;
                }
                result => result.map_err(|error| error.message())?,
            };
            let now = Instant::now();
            let mut captured = now;
            let changed = frame.is_some();
            if let Some((info, texture)) = frame {
                if !shared.live() {
                    break;
                }
                desktop.update(&video, &info)?;
                captured = desktop.instant(info.LastPresentTime.max(info.LastMouseUpdateTime), now);
                if !desktop.has_image || info.LastPresentTime != 0 {
                    video.copy_desktop(&texture).map_err(|error| error.message())?;
                    desktop.has_image = true;
                }
                desktop.dirty = true;
                desktop.release().map_err(|error| error.message())?;
            }
            if desktop.has_image {
                // If a driver delivers the desktop update late, retain the latest pixels and submit them
                // on the next admissible timestamp, rather than losing the final change on a static display.
                let mut at = shared.at(captured);
                if changed && planned.next(at, true).is_none() {
                    at = shared.at(now);
                }
                if let Some(force) = planned.next(at, changed || desktop.dirty) {
                    if desktop.dirty {
                        video.composite(&desktop.pointer);
                        desktop.dirty = false;
                    }
                    let nv12 = video.nv12().map_err(|error| error.message())?;
                    encoder.submit(&nv12, at, force).map_err(|error| error.message())?;
                    planned.accepted(at, force)?;
                    last = Some(now);
                }
            }
        } else {
            thread::park_timeout(if delay.is_zero() {
                Duration::from_millis(5)
            } else {
                delay.min(Duration::from_millis(5))
            });
        }
        if last.is_none() && now.duration_since(opened) > Duration::from_secs(4) {
            return Err("Replay didn't receive a frame or an encoder input slot".into());
        }
        if cutoff.is_some_and(|cutoff| encoder.waiting().is_none_or(|(at, _)| at >= cutoff)) {
            shared.service_save();
        }
    }
    Ok(())
}

struct Desktop {
    duplication: IDXGIOutputDuplication,
    pointer: Pointer,
    shape: Vec<u8>,
    frequency: i64,
    acquired: bool,
    dirty: bool,
    has_image: bool,
}

impl Desktop {
    fn open(duplication: IDXGIOutputDuplication) -> Result<Self> {
        let mut frequency = 0;
        unsafe { QueryPerformanceFrequency(&mut frequency)? };
        Ok(Self {
            duplication,
            pointer: Pointer::default(),
            shape: Vec::new(),
            frequency,
            acquired: false,
            dirty: false,
            has_image: false,
        })
    }

    fn next(&mut self, timeout: u32) -> Result<Option<(DXGI_OUTDUPL_FRAME_INFO, ID3D11Texture2D)>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        match unsafe { self.duplication.AcquireNextFrame(timeout, &mut info, &mut resource) } {
            Ok(()) => {
                self.acquired = true;
                if info.ProtectedContentMaskedOut.as_bool() {
                    return Err(Error::new(E_FAIL, "Replay paused while Windows masks protected content"));
                }
                Ok(Some((info, provided(resource)?.cast()?)))
            }
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn release(&mut self) -> Result<()> {
        self.acquired = false;
        unsafe { self.duplication.ReleaseFrame() }
    }

    fn update(&mut self, video: &Video, info: &DXGI_OUTDUPL_FRAME_INFO) -> std::result::Result<(), String> {
        if info.LastMouseUpdateTime != 0 {
            self.pointer.at = [info.PointerPosition.Position.x, info.PointerPosition.Position.y];
            self.pointer.visible = info.PointerPosition.Visible.as_bool();
        }
        if info.PointerShapeBufferSize != 0 {
            if info.PointerShapeBufferSize > MAX_POINTER_BYTES {
                return Err("Windows returned an oversized replay pointer shape".into());
            }
            self.shape.resize(info.PointerShapeBufferSize as usize, 0);
            let mut size = 0;
            let mut desc = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            unsafe {
                self.duplication.GetFramePointerShape(
                    info.PointerShapeBufferSize,
                    self.shape.as_mut_ptr().cast(),
                    &mut size,
                    &mut desc,
                )
            }
            .map_err(|error| error.message())?;
            let shape = self.shape.get(..size as usize).ok_or("Windows returned an invalid replay pointer shape")?;
            self.pointer.upload(&video.device, desc, shape).map_err(|error| error.message())?;
        }
        Ok(())
    }

    fn instant(&self, captured: i64, now: Instant) -> Instant {
        let mut current = 0;
        let frequency = self.frequency.max(1) as f64;
        if captured <= 0 || unsafe { QueryPerformanceCounter(&mut current) }.is_err() {
            return now;
        }
        let ago = (current - captured) as f64 / frequency;
        if (0.0..=1.0).contains(&ago) { now - Duration::from_secs_f64(ago) } else { now }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        if self.acquired {
            let _ = self.release();
        }
    }
}
