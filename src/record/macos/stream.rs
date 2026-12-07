//! Builds the ScreenCaptureKit stream: a filter on the recorded display that leaves out notchbase's own windows,
//! the capture settings, and a QuickTime movie output with H.264 video.

use std::sync::Arc;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, ProtocolObject};
use objc2::{AnyThread, msg_send, sel};
use objc2_av_foundation::{AVFileTypeQuickTimeMovie, AVVideoCodecTypeH264};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_media::CMTime;
use objc2_foundation::{NSArray, NSString, NSURL};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCDisplay, SCRecordingOutput, SCRecordingOutputConfiguration,
    SCRunningApplication, SCShareableContent, SCStream, SCStreamConfiguration,
};

use super::delegate::{Delegate, describe};
use super::shared::{Capture, Shared};
use crate::record::job::Job;

const FPS: u32 = 60;
const QUEUE_DEPTH: isize = 6;
const SAMPLE_RATE: isize = 48_000;
const CHANNELS: isize = 2;
const DISPLAY_GONE: &str = "That display is no longer connected";
const REQUIRES_MACOS_15: &str = "Record Screen needs macOS 15 or later";

fn recording_classes() -> Result<(&'static AnyClass, &'static AnyClass), String> {
    let classes = AnyClass::get(c"SCRecordingOutput").zip(AnyClass::get(c"SCRecordingOutputConfiguration"));
    classes
        .filter(|_| {
            AnyClass::get(c"SCStream").is_some_and(|class| class.responds_to(sel!(addRecordingOutput:error:)))
                && AnyClass::get(c"SCStreamConfiguration").is_some_and(|class| {
                    class.responds_to(sel!(setCaptureMicrophone:))
                        && class.responds_to(sel!(setMicrophoneCaptureDeviceID:))
                })
        })
        .ok_or_else(|| REQUIRES_MACOS_15.into())
}

pub(in crate::record) fn available() -> Result<(), String> {
    recording_classes().map(|_| ())
}

pub(in crate::record) fn display_filter(
    content: &SCShareableContent,
    wanted: u32,
) -> Result<(Retained<SCDisplay>, Retained<SCContentFilter>), String> {
    let display = unsafe { content.displays() }
        .iter()
        .find(|display| unsafe { display.displayID() } == wanted)
        .ok_or(DISPLAY_GONE)?;
    let me = std::process::id() as i32;
    let ours: Vec<Retained<SCRunningApplication>> =
        unsafe { content.applications() }.iter().filter(|app| unsafe { app.processID() } == me).collect();
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
            SCContentFilter::alloc(),
            &display,
            &NSArray::from_retained_slice(&ours),
            &NSArray::new(),
        )
    };
    Ok((display, filter))
}

pub(super) fn build(content: &SCShareableContent, job: &Job, shared: &Arc<Shared>) -> Result<Capture, String> {
    let (output_class, configuration_class) = recording_classes()?;
    let (display, filter) = display_filter(content, job.region.display.id)?;
    let delegate = Delegate::new(shared.clone());
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &configuration(job, &display),
            Some(ProtocolObject::from_ref(&*delegate)),
        )
    };
    let config = output_configuration(configuration_class, job);
    let output: Option<Retained<SCRecordingOutput>> = unsafe {
        let allocated: objc2::rc::Allocated<SCRecordingOutput> = msg_send![output_class, alloc];
        msg_send![allocated, initWithConfiguration: &*config, delegate: &*delegate]
    };
    let output = output.ok_or("Couldn't create the recording output")?;
    unsafe { stream.addRecordingOutput_error(&output) }.map_err(|error| describe(&error))?;
    Ok(Capture { stream, _output: output, _delegate: delegate })
}

/// Output at the area's size in pixels, cropped with a source rectangle in points for a partial area.
fn configuration(job: &Job, display: &SCDisplay) -> Retained<SCStreamConfiguration> {
    let region = job.region;
    let points = unsafe { display.width() }.max(1) as f64;
    let scale = f64::from(region.display.size[0]) / points;
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { region.display.scale.max(1.0) };
    let [x, y] = region.origin.map(|side| f64::from(side) / scale);
    let [w, h] = region.size.map(|side| f64::from(side) / scale);
    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setWidth(region.size[0] as usize);
        config.setHeight(region.size[1] as usize);
        if !region.is_whole() {
            config.setSourceRect(CGRect::new(CGPoint::new(x, y), CGSize::new(w, h)));
        }
        config.setScalesToFit(false);
        config.setShowsCursor(true);
        config.setMinimumFrameInterval(CMTime::new(1, job.max_fps.unwrap_or(FPS).clamp(1, 120) as i32));
        config.setQueueDepth(QUEUE_DEPTH);
        config.setCaptureResolution(SCCaptureResolutionType::Best);
        config.setCapturesAudio(job.desktop);
        config.setExcludesCurrentProcessAudio(true);
        config.setSampleRate(SAMPLE_RATE);
        config.setChannelCount(CHANNELS);
        config.setCaptureMicrophone(job.microphone);
        if job.microphone
            && let Some(id) = &job.microphone_id
        {
            config.setMicrophoneCaptureDeviceID(Some(&NSString::from_str(id)));
        }
    }
    config
}

fn output_configuration(class: &AnyClass, job: &Job) -> Retained<SCRecordingOutputConfiguration> {
    let config: Retained<SCRecordingOutputConfiguration> = unsafe { msg_send![class, new] };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&job.path.to_string_lossy()));
    unsafe {
        config.setOutputURL(&url);
        if let Some(movie) = AVFileTypeQuickTimeMovie {
            config.setOutputFileType(movie);
        }
        if let Some(h264) = AVVideoCodecTypeH264 {
            config.setVideoCodecType(h264);
        }
    }
    config
}
