//! Pure trait boundary between `rbs-sources` (Engine) and the composition root's NDI
//! supervisor (`rbs-app` `ndi_tree.rs`, ADR-0229 decision 2).

use rbs_core::media::{ColorSpace, PixelFormat};

use super::settings::NdiSettings;

/// One discovered NDI sender returned by `NdiTree::targets`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NdiDiscoveredSource {
    /// Full NDI name (`MACHINE (Source)`), used as the target id.
    pub ndi_name: String,
    /// Last-known sender address, written to `url_address` when the user picks it.
    pub url_address: String,
}

/// One validated picture delivered from the helper's shared-memory ring.
#[derive(Debug, Clone)]
pub struct NdiPictureFrame {
    /// Monotonic frame sequence number.
    pub seq: u64,
    /// Sender timestamp in nanoseconds (`i64::MAX` = undefined).
    pub timestamp_ns: i64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row stride in bytes.
    pub stride: u32,
    /// System pixel layout (`PixelFormat::Nv12` or `PixelFormat::Rgba8`).
    pub format: PixelFormat,
    /// Colour space (BT.601 limited below 720p, BT.709 limited >= 720p, or sRGB for RGBA8).
    pub color_space: ColorSpace,
    /// Display aspect ratio numerator (0 = square pixels).
    pub aspect_num: u32,
    /// Display aspect ratio denominator (0 = square pixels).
    pub aspect_den: u32,
    /// Owned picture bytes.
    pub data: Vec<u8>,
}

/// One validated interleaved `f32` sound block delivered from the helper's ring.
#[derive(Debug, Clone)]
pub struct NdiSoundBlock {
    /// Monotonic block sequence number.
    pub seq: u64,
    /// Sender timestamp in nanoseconds (`i64::MAX` = undefined).
    pub timestamp_ns: i64,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Frames (samples per channel).
    pub frames: u32,
    /// Interleaved `f32` samples.
    pub samples: Vec<f32>,
}

/// Helper-reported status of an open NDI receiver.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NdiLinkStatus {
    /// True while connected to the sender.
    pub connected: bool,
    /// True when receiving NDI HX.
    pub hx: bool,
    /// Measured frame rate.
    pub fps: f32,
    /// Measured bit rate in bits per second.
    pub bit_rate: u64,
    /// Total frames dropped by the helper.
    pub dropped: u64,
    /// Optional failure reason id (`ndi_source_offline`, `ndi_helper_stopped`, etc.).
    pub reason: Option<String>,
}

/// Pure engine-side trait for polling one NDI receiver and sending control messages
/// (ADR-0229 decision 2). Implemented by `rbs-app` over `rbs-ndi-shm` + `rbs-ndi-ipc`,
/// and by fakes in unit/conformance tests.
pub trait NdiFeed: Send {
    /// Drains the next picture from the helper ring, if any.
    fn poll_picture(&mut self) -> Option<NdiPictureFrame>;
    /// Drains the next sound block from the helper ring, if any.
    fn poll_sound(&mut self) -> Option<NdiSoundBlock>;
    /// Switches video on or off (`false` -> `NDIlib_recv_bandwidth_audio_only`).
    fn set_video_enabled(&mut self, video: bool);
    /// Asks the supervisor to restart this receiver (e.g. 50 consecutive timestamp outliers).
    fn request_restart(&mut self);
    /// Returns `true` when the helper crashed or timed out and this feed is dead.
    fn is_lost(&self) -> bool;
    /// Current helper-reported status and failure reason.
    fn link_status(&self) -> NdiLinkStatus;
}

/// Composition-root factory for NDI runtime probing, discovery and receiver opening.
pub trait NdiTree: Send + Sync {
    /// True when the NDI runtime file exists on this computer (path test only, no load).
    fn runtime_available(&self) -> bool;
    /// Synchronous discovery list: returns the helper's current list and starts a refresh
    /// when idle (ADR-0229 decision 12).
    fn targets(&self) -> Vec<NdiDiscoveredSource>;
    /// Opens a receiver feed for `settings`.
    fn open(&self, settings: &NdiSettings) -> Result<Box<dyn NdiFeed>, String>;
}
