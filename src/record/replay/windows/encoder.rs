//! Adapter-bound asynchronous Media Foundation H.264 encoding.

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::ptr;
use std::time::Instant;

use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter1;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{Error, GUID, Interface, Result};

use super::super::h264::{Format, MAX_SAMPLE, Unit, start_code, trim_zeroes};
use super::video::provided;

const RATE: u32 = 3_000_000;
const TICKS_PER_MS: i64 = 10_000;
const MAX_PENDING: usize = 3;

pub(super) struct Encoder {
    transform: IMFTransform,
    events: IMFMediaEventGenerator,
    codec: ICodecAPI,
    _manager: IMFDXGIDeviceManager,
    activation: IMFActivate,
    size: [u16; 2],
    input_id: u32,
    output_id: u32,
    credits: usize,
    pending: VecDeque<Pending>,
    parameters: Parameters,
}

struct Pending {
    timestamp: u64,
    submitted: Instant,
}

pub(super) struct Encoded {
    pub timestamp: u64,
    pub unit: Unit,
    pub format: Option<Format>,
}

impl Encoder {
    pub fn open(adapter: &IDXGIAdapter1, device: &ID3D11Device, size: [u16; 2]) -> Result<Self> {
        let mut token = 0;
        let mut manager = None;
        unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager)? };
        let manager = provided(manager)?;
        unsafe { manager.ResetDevice(device, token)? };
        let mut error = Error::new(E_FAIL, "no hardware H.264 encoder on this display adapter");
        for activation in enumerate(adapter)? {
            match Self::activate(&activation, &manager, size) {
                Ok(encoder) => return Ok(encoder),
                Err(err) => {
                    let _ = unsafe { activation.ShutdownObject() };
                    error = err;
                }
            }
        }
        Err(error)
    }

    fn activate(activation: &IMFActivate, manager: &IMFDXGIDeviceManager, size: [u16; 2]) -> Result<Self> {
        unsafe {
            let transform: IMFTransform = activation.ActivateObject()?;
            let attributes = transform.GetAttributes()?;
            if attributes.GetUINT32(&MF_TRANSFORM_ASYNC)? == 0 || attributes.GetUINT32(&MF_SA_D3D11_AWARE)? == 0 {
                return Err(Error::new(E_FAIL, "the replay encoder requires asynchronous GPU input"));
            }
            attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            let events = transform.cast()?;
            let codec: ICodecAPI = transform.cast()?;
            let mut inputs = 0;
            let mut outputs = 0;
            transform.GetStreamCount(&mut inputs, &mut outputs)?;
            if (inputs, outputs) != (1, 1) {
                return Err(Error::new(E_FAIL, "the replay encoder exposed unexpected streams"));
            }
            let (mut input_id, mut output_id) = (0, 0);
            if let Err(error) =
                transform.GetStreamIDs(std::slice::from_mut(&mut input_id), std::slice::from_mut(&mut output_id))
                && error.code() != E_NOTIMPL
            {
                return Err(error);
            }
            let _ = codec.SetValue(&CODECAPI_AVEncCommonLowLatency, &VARIANT::from(true));
            let _ = codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
            let _ = codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(60u32));
            let _ = codec.SetValue(
                &CODECAPI_AVEncCommonRateControlMode,
                &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            );
            let _ = codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(RATE));
            let output = media_type(size, &MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, RATE)?;
            // Baseline disallows B pictures even when a driver ignores the CodecAPI setting.
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            transform.SetOutputType(output_id, &output, 0)?;
            let input = media_type(size, &MFVideoFormat_NV12)?;
            transform.SetInputType(input_id, &input, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let mut parameters = Parameters::default();
            parameters.read(&transform.GetOutputCurrentType(output_id)?);
            Ok(Self {
                transform,
                events,
                codec,
                _manager: manager.clone(),
                activation: activation.clone(),
                size,
                input_id,
                output_id,
                credits: 0,
                pending: VecDeque::new(),
                parameters,
            })
        }
    }

    pub fn accepts(&self) -> bool {
        self.credits != 0 && self.pending.len() < MAX_PENDING
    }

    pub fn waiting(&self) -> Option<(u64, Instant)> {
        self.pending.front().map(|pending| (pending.timestamp, pending.submitted))
    }

    pub fn submit(&mut self, texture: &ID3D11Texture2D, at: u64, force: bool) -> Result<()> {
        unsafe {
            if force {
                self.codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))?;
            }
            let sample = MFCreateSample()?;
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at as i64 * TICKS_PER_MS)?;
            sample.SetSampleDuration(333_333)?;
            self.transform.ProcessInput(self.input_id, &sample, 0)?;
        }
        self.credits -= 1;
        self.pending.push_back(Pending { timestamp: at, submitted: Instant::now() });
        Ok(())
    }

    pub fn receive(&mut self) -> Result<Option<Encoded>> {
        loop {
            let event = match unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(event) => event,
                Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(None),
                Err(error) => return Err(error),
            };
            unsafe { event.GetStatus()?.ok()? };
            match unsafe { event.GetType()? } {
                ty if ty == METransformNeedInput.0 as u32 => self.credits = self.credits.saturating_add(1),
                ty if ty == METransformHaveOutput.0 as u32 => return self.read_output().map(Some),
                _ => {}
            }
        }
    }

    fn read_output(&mut self) -> Result<Encoded> {
        let sample = match self.output() {
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let next = unsafe { self.transform.GetOutputAvailableType(self.output_id, 0)? };
                let size = u64::from(self.size[0]) << 32 | u64::from(self.size[1]);
                if unsafe { next.GetGUID(&MF_MT_SUBTYPE)? } != MFVideoFormat_H264
                    || unsafe { next.GetUINT64(&MF_MT_FRAME_SIZE)? } != size
                {
                    return Err(Error::new(E_FAIL, "replay encoder changed the video format"));
                }
                unsafe { self.transform.SetOutputType(self.output_id, &next, 0)? };
                self.parameters.read(&next);
                self.output()?
            }
            result => result?,
        };
        let timestamp = unsafe { sample.GetSampleTime()? };
        let pending = provided(self.pending.pop_front())?;
        if timestamp != pending.timestamp as i64 * TICKS_PER_MS {
            return Err(Error::new(E_FAIL, "replay encoder reordered frames"));
        }
        let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
        let (mut bytes, mut len) = (ptr::null_mut(), 0);
        unsafe { buffer.Lock(&mut bytes, None, Some(&mut len))? };
        let unit = if bytes.is_null() || !(1..=MAX_SAMPLE).contains(&(len as usize)) {
            Err("Replay encoder returned an invalid output buffer")
        } else {
            let bytes = unsafe { std::slice::from_raw_parts(bytes, len as usize) };
            Unit::annex_b(bytes)
        };
        unsafe { buffer.Unlock()? };
        let mut unit = unit.map_err(|error| Error::new(E_FAIL, error))?;
        let parameters_changed = unit.sps.is_some() || unit.pps.is_some();
        if let Some(sps) = unit.sps.take() {
            self.parameters.sps = sps;
        }
        if let Some(pps) = unit.pps.take() {
            self.parameters.pps = pps;
        }
        if unit.idr && (self.parameters.sps.is_empty() || self.parameters.pps.is_empty()) {
            self.parameters.read(&unsafe { self.transform.GetOutputCurrentType(self.output_id)? });
        }
        let format = (unit.idr || parameters_changed)
            .then(|| Format::from_parameter_sets(self.size, &self.parameters.sps, &self.parameters.pps))
            .transpose()
            .map_err(|error| Error::new(E_FAIL, error))?;
        Ok(Encoded { timestamp: pending.timestamp, unit, format })
    }

    fn output(&self) -> Result<IMFSample> {
        let info = unsafe { self.transform.GetOutputStreamInfo(self.output_id)? };
        let returned = MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
        let supplied = if info.dwFlags & returned as u32 == 0 {
            if !(1..=MAX_SAMPLE).contains(&(info.cbSize as usize)) {
                return Err(Error::new(E_FAIL, "replay encoder's output buffer size is out of range"));
            }
            let sample = unsafe { MFCreateSample()? };
            let buffer = unsafe { MFCreateAlignedMemoryBuffer(info.cbSize, info.cbAlignment.saturating_sub(1))? };
            unsafe { sample.AddBuffer(&buffer)? };
            Some(sample)
        } else {
            None
        };
        let mut out = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: self.output_id,
            pSample: ManuallyDrop::new(supplied),
            ..Default::default()
        };
        let status = unsafe { self.transform.ProcessOutput(0, std::slice::from_mut(&mut out), &mut 0) };
        let sample = ManuallyDrop::into_inner(out.pSample);
        drop(ManuallyDrop::into_inner(out.pEvents));
        status?;
        provided(sample)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.activation.ShutdownObject();
        }
    }
}

fn enumerate(adapter: &IDXGIAdapter1) -> Result<Vec<IMFActivate>> {
    unsafe {
        let adapter = adapter.GetDesc1()?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = provided(attributes)?;
        let luid =
            std::slice::from_raw_parts(ptr::from_ref(&adapter.AdapterLuid).cast(), size_of_val(&adapter.AdapterLuid));
        attributes.SetBlob(&MFT_ENUM_ADAPTER_LUID, luid)?;
        let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
        let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
        let mut activations = ptr::null_mut();
        let mut count = 0;
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &attributes,
            &mut activations,
            &mut count,
        )?;
        let found = if activations.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts_mut(activations, count as usize).iter_mut().filter_map(Option::take).collect()
        };
        CoTaskMemFree(Some(activations.cast()));
        Ok(found)
    }
}

fn media_type([width, height]: [u16; 2], subtype: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let ty = MFCreateMediaType()?;
        ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        ty.SetUINT64(&MF_MT_FRAME_SIZE, u64::from(width) << 32 | u64::from(height))?;
        ty.SetUINT64(&MF_MT_FRAME_RATE, 30u64 << 32 | 1)?;
        ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1u64 << 32 | 1)?;
        ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        ty.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        ty.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        ty.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        ty.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        Ok(ty)
    }
}

#[derive(Default)]
struct Parameters {
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl Parameters {
    fn read(&mut self, ty: &IMFMediaType) {
        let size = unsafe { ty.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) }.unwrap_or(0) as usize;
        if !(4..=u16::MAX as usize).contains(&size) {
            return;
        }
        let mut header = vec![0; size];
        if unsafe { ty.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None) }.is_err() {
            return;
        }
        if header[0] == 1 {
            if let Some((sps, pps)) = avcc_parameters(&header) {
                self.sps = sps.to_vec();
                self.pps = pps.to_vec();
            }
        } else {
            let mut tail = header.as_slice();
            while let Some((start, prefix)) = start_code(tail) {
                tail = &tail[start + prefix..];
                let end = start_code(tail).map_or(tail.len(), |(at, _)| at);
                let nal = trim_zeroes(&tail[..end]);
                match nal.first().map(|header| header & 31) {
                    Some(7) => self.sps = nal.to_vec(),
                    Some(8) => self.pps = nal.to_vec(),
                    _ => {}
                }
                tail = &tail[end..];
            }
        }
    }
}

fn avcc_parameters(header: &[u8]) -> Option<(&[u8], &[u8])> {
    if *header.get(5)? & 31 != 1 {
        return None;
    }
    let (sps, tail) = parameter(header.get(6..)?)?;
    if *tail.first()? != 1 {
        return None;
    }
    let (pps, _) = parameter(tail.get(1..)?)?;
    Some((sps, pps))
}

fn parameter(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let size = u16::from_be_bytes(data.get(..2)?.try_into().ok()?) as usize;
    Some((data.get(2..2 + size)?, data.get(2 + size..)?))
}
