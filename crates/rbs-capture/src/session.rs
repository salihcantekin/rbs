//! Capture sessions and the factory trait adapters implement.

use std::fmt;
use std::sync::Arc;

use rbs_core::media::{
    ColorRange, ColorSpace, MatrixCoefficients, MemoryKind, PixelFormat, Size, VideoFormat,
    VideoFrame,
};
use rbs_core::registry::AdapterFactory;
use rbs_core::time::{Clock, Timestamp};
use rbs_core::timing::FrameRate;

use crate::error::CaptureError;
use crate::mapping::{MappingSwitch, PictureMapping};
use crate::target::{CaptureTarget, Permission, RegionGrab, TargetId, TargetKind, Thumbnail};

/// A GPU device, identified the way OS interop APIs identify it. Defined in
/// `rbs-core` since encoders name devices too (ADR-0147 decision 1).
pub use rbs_core::media::GpuDeviceId;

/// A synchronisation primitive the consumer can wait on before reading a native
/// surface. Mirrors the variants of `rbs_core::media::SurfaceSync`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncKind {
    /// The surface is ready when delivered; no wait needed.
    Ready,
    /// A DXGI keyed mutex.
    KeyedMutex,
    /// A shared timeline fence or semaphore.
    TimelineFence,
    /// A Linux sync file.
    SyncFile,
}

/// Where native GPU frames will be imported, so the adapter can produce surfaces that
/// device can open without a copy (principle P4). Filled in by `rbs-gpu`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuImportTarget {
    /// The importing device. Native surfaces must be shareable with it (same adapter).
    pub device: GpuDeviceId,
    /// DMA-BUF `(fourcc, modifier)` pairs the importer accepts. Empty means linear
    /// layout only.
    pub dmabuf_modifiers: Vec<(u32, u64)>,
    /// Synchronisation primitives the importer can wait on, best first.
    pub sync: Vec<SyncKind>,
}

impl GpuImportTarget {
    /// An import target for `device` that accepts linear DMA-BUFs and the given sync
    /// primitives.
    pub fn new(device: GpuDeviceId, sync: &[SyncKind]) -> Self {
        Self {
            device,
            dmabuf_modifiers: Vec::new(),
            sync: sync.to_vec(),
        }
    }

    /// Sets the accepted DMA-BUF `(fourcc, modifier)` pairs.
    pub fn with_dmabuf_modifiers(mut self, modifiers: &[(u32, u64)]) -> Self {
        self.dmabuf_modifiers = modifiers.to_vec();
        self
    }
}

/// What the consumer asks of a capture session.
#[non_exhaustive]
#[derive(Clone)]
pub struct CaptureRequest {
    /// Which target to capture, from `enumerate` or `pick`.
    pub target: TargetId,
    /// Pixel formats the consumer can use, best first. The adapter picks the first one
    /// it can deliver natively, or fails with [`CaptureError::FormatUnsupported`].
    pub pixel_formats: Vec<PixelFormat>,
    /// Memory kinds the consumer can import, best first (for example
    /// `[D3d11, System]`). Same selection rule as `pixel_formats`.
    pub memory: Vec<MemoryKind>,
    /// The device native GPU frames are imported into. Required for every GPU memory
    /// kind in `memory`; without it only `System` can be delivered.
    pub gpu: Option<GpuImportTarget>,
    /// Desired frame rate; `None` means the target's native rate. Displays and windows
    /// treat it as an upper bound; cameras pick the closest supported rate.
    pub frame_rate: Option<FrameRate>,
    /// Requested camera size; ignored for displays and windows.
    pub size: Option<Size>,
    /// Draw the cursor into frames (displays and windows only).
    pub cursor: bool,
    /// The master clock frames are stamped with (ADR-0004).
    pub clock: Arc<dyn Clock>,
    /// The host's switch for the desktop to picture mapping (ADR-0165 decision 5).
    /// `None`: the host never asks for a mapping. An adapter that declares
    /// `capture.mapping` registers on it and does its mapping work only while it is on.
    pub mapping: Option<MappingSwitch>,
    /// The user's colour matrix for a camera's Y'CbCr frames, instead of what the
    /// device reports; `None` is Automatic (ADR-0175). Honoured only by adapters
    /// that declare `capture.color.override`; RGB frames ignore it.
    pub color_matrix: Option<MatrixCoefficients>,
    /// The user's code range for a camera's Y'CbCr frames, instead of what the device
    /// reports; `None` is Automatic (ADR-0175). Same rules as `color_matrix`.
    pub color_range: Option<ColorRange>,
    /// Picture options of displays and applications (ADR-0212).
    pub options: CaptureOptions,
}

/// Picture options of a capture (ADR-0212). `None` keeps the adapter's default. An
/// adapter honours an option only for the kinds it declares in the option's capability
/// (`caps::OPTION_MENU_BAR`, `caps::OPTION_WINDOW_SHADOWS`) and ignores it otherwise:
/// `open` never refuses a request over an option. Changing an option replaces the
/// session.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaptureOptions {
    /// Include the system menu bar. It belongs to the frontmost application, so it
    /// can show another application.
    pub menu_bar: Option<bool>,
    /// Draw window shadows.
    pub window_shadows: Option<bool>,
}

impl CaptureOptions {
    /// Options with both set.
    pub const fn new(menu_bar: Option<bool>, window_shadows: Option<bool>) -> Self {
        Self {
            menu_bar,
            window_shadows,
        }
    }
}

impl CaptureRequest {
    /// A request for `target` with no format or memory preference yet, no GPU import
    /// target, no cursor and the native frame rate.
    pub fn new(target: TargetId, clock: Arc<dyn Clock>) -> Self {
        Self {
            target,
            pixel_formats: Vec::new(),
            memory: Vec::new(),
            gpu: None,
            frame_rate: None,
            size: None,
            cursor: false,
            clock,
            mapping: None,
            color_matrix: None,
            color_range: None,
            options: CaptureOptions::default(),
        }
    }

    /// Sets the picture options (ADR-0212).
    pub fn with_options(mut self, options: CaptureOptions) -> Self {
        self.options = options;
        self
    }

    /// Sets the acceptable pixel formats, best first.
    pub fn with_pixel_formats(mut self, formats: &[PixelFormat]) -> Self {
        self.pixel_formats = formats.to_vec();
        self
    }

    /// Sets the acceptable memory kinds, best first.
    pub fn with_memory(mut self, memory: &[MemoryKind]) -> Self {
        self.memory = memory.to_vec();
        self
    }

    /// Sets the GPU device frames are imported into.
    pub fn with_gpu(mut self, gpu: GpuImportTarget) -> Self {
        self.gpu = Some(gpu);
        self
    }

    /// Sets the desired frame rate.
    pub fn with_frame_rate(mut self, rate: FrameRate) -> Self {
        self.frame_rate = Some(rate);
        self
    }

    /// Sets the requested camera size.
    pub fn with_size(mut self, size: Size) -> Self {
        self.size = Some(size);
        self
    }

    /// Enables or disables the cursor.
    pub fn with_cursor(mut self, cursor: bool) -> Self {
        self.cursor = cursor;
        self
    }

    /// Gives the session the host's mapping switch (ADR-0165 decision 5).
    pub fn with_mapping(mut self, switch: MappingSwitch) -> Self {
        self.mapping = Some(switch);
        self
    }

    /// Sets the user's colour matrix and range for Y'CbCr frames; `None` keeps what
    /// the device reports (ADR-0175).
    pub fn with_color(
        mut self,
        matrix: Option<MatrixCoefficients>,
        range: Option<ColorRange>,
    ) -> Self {
        self.color_matrix = matrix;
        self.color_range = range;
        self
    }

    /// The colour of frames whose device reports `device`, with the user's matrix and
    /// range applied (ADR-0175). RGB colour (an `Rgb` matrix) is returned unchanged.
    /// Adapters call this once when they build the session's format, never per frame.
    pub fn color_for(&self, device: ColorSpace) -> ColorSpace {
        if device.matrix == MatrixCoefficients::Rgb {
            return device;
        }
        ColorSpace::new(
            device.primaries,
            device.transfer,
            self.color_matrix.unwrap_or(device.matrix),
            self.color_range.unwrap_or(device.range),
        )
    }
}

impl fmt::Debug for CaptureRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaptureRequest")
            .field("target", &self.target)
            .field("pixel_formats", &self.pixel_formats)
            .field("memory", &self.memory)
            .field("gpu", &self.gpu)
            .field("frame_rate", &self.frame_rate)
            .field("size", &self.size)
            .field("cursor", &self.cursor)
            .field("mapping", &self.mapping)
            .field("color_matrix", &self.color_matrix)
            .field("color_range", &self.color_range)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

/// A change to an open session.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureChange {
    /// Show or hide the cursor.
    Cursor(bool),
    /// Change the desired frame rate (same rules as [`CaptureRequest::frame_rate`]).
    FrameRate(FrameRate),
}

/// Counters of a capture session, for diagnostics and the conformance suite.
///
/// Non-exhaustive: adapters start from `CaptureStats::default()` and set fields.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureStats {
    /// Frames returned by [`CaptureSession::latest_frame`].
    pub delivered: u64,
    /// Frames received from the OS but never delivered: replaced by a newer one, or
    /// discarded because the consumer held every surface. Frames the OS drops
    /// internally are not visible to the adapter and not counted.
    pub dropped: u64,
    /// Frames copied to system memory because zero-copy was not possible (P4).
    pub cpu_copied: u64,
}

/// One capture of one target.
///
/// Created in Standby by [`CaptureFactory::open`]; [`start`](Self::start) makes it
/// Active and [`stop`](Self::stop) returns it to Standby (ADR-0013). Dropping the
/// session releases everything it holds. Driven from one thread at a time.
pub trait CaptureSession: Send {
    /// The negotiated output format. Changes only when the target is resized; the
    /// first frame with the new size carries the new format.
    fn format(&self) -> VideoFormat;

    /// Standby -> Active: starts the OS capture stream.
    ///
    /// May allocate, start threads and block briefly (at most 500 ms). Called during
    /// warm-up, never from the render tick. Calling it on an Active session is a no-op.
    fn start(&mut self) -> Result<(), CaptureError>;

    /// Active -> Standby: stops the stream and releases the threads, pools and GPU
    /// resources `start` acquired. Idempotent. Frames still held by consumers stay
    /// valid until they are dropped.
    fn stop(&mut self);

    /// Returns the newest frame produced since the previous call, or `None`.
    ///
    /// **Real-time**: called from the render thread on every tick. Must not allocate,
    /// free, block, do I/O, log or take any lock; the hand-off from the capture thread
    /// is lock-free (for example an atomic latest-slot swap). Replaced frames are
    /// counted as dropped; their OS objects are released on the producer's own thread,
    /// never inside this call. Returns `Ok(None)` while in Standby.
    fn latest_frame(&mut self) -> Result<Option<VideoFrame>, CaptureError>;

    /// The frame to show at render tick `tick` (master time), or `None` to keep the
    /// last one (ADR-0265). An adapter that paces returns the newest waiting frame
    /// whose paced time is at or before `tick` minus the learned delay; older waiting
    /// frames are counted as dropped and newer ones wait for a later tick.
    ///
    /// **Real-time**: the same rules as [`Self::latest_frame`]. The default returns
    /// [`Self::latest_frame`], so an adapter that does not pace shows the newest frame.
    fn frame_for_tick(&mut self, tick: Timestamp) -> Result<Option<VideoFrame>, CaptureError> {
        let _ = tick;
        self.latest_frame()
    }

    /// Session counters. Cheap enough for every tick.
    fn stats(&self) -> CaptureStats;

    /// Applies a change while open. Not real-time. Adapters that cannot apply a change
    /// return [`CaptureError::Unsupported`]; they never ignore it silently.
    fn reconfigure(&mut self, change: CaptureChange) -> Result<(), CaptureError> {
        let _ = change;
        Err(CaptureError::Unsupported("reconfigure"))
    }

    /// The id the host should store for this target from now on, when it differs from
    /// the id the session was opened with.
    ///
    /// Some OS restore tokens are single use: the PipeWire screen-cast portal hands
    /// out a new token at every `start` and invalidates the one it restored. Such
    /// adapters return the id carrying the newest token of the same choice; the host
    /// reads it after every successful `start` and replaces the id it stores (in the
    /// scene) with it. Within one process the adapter keeps accepting every id that
    /// named the choice. `None` means the opened id stays valid, or, after `start`
    /// returned `TargetNotFound`, that no id restores the choice any more (the user
    /// picks again). Not real-time; call it on a control thread. Default: `None`.
    fn target_to_store(&self) -> Option<TargetId> {
        None
    }

    /// The desktop to picture mapping of the newest frame `latest_frame` returned,
    /// tagged with that frame's time (ADR-0165 decision 5). `None` while the request's
    /// mapping switch is off or missing, before the first mapped frame, or when the
    /// adapter cannot map (the default). REAL-TIME: the same rules as `latest_frame`
    /// (no allocation, lock, wait, I/O or logging).
    fn latest_mapping(&self) -> Option<PictureMapping> {
        None
    }
}

/// The factory every capture adapter implements.
///
/// Methods added in later minor versions come with a default implementation that
/// returns [`CaptureError::Unsupported`], so existing adapters keep compiling.
pub trait CaptureFactory: AdapterFactory {
    /// Lists the targets of `kind` available now.
    ///
    /// Not real-time; may take up to 100 ms. Never shows a permission prompt: returns
    /// [`CaptureError::PermissionNotDetermined`] or [`CaptureError::PermissionDenied`]
    /// instead. Returns [`CaptureError::Unsupported`] for kinds the adapter cannot list
    /// (for example kinds offered only through [`pick`](Self::pick)). Keeps no
    /// resources afterwards.
    fn enumerate(&self, kind: TargetKind) -> Result<Vec<CaptureTarget>, CaptureError>;

    /// Opens a session for one target, in Standby.
    ///
    /// Never prompts and never activates the device: the session owns no threads, OS
    /// capture streams, device handles or GPU resources until
    /// [`CaptureSession::start`] (a camera's light stays off). The adapter validates
    /// the target and negotiates the format from what `enumerate` or `pick` reported.
    fn open(&self, request: &CaptureRequest) -> Result<Box<dyn CaptureSession>, CaptureError>;

    /// Shows the operating system's picker for `kind` and returns the chosen target.
    ///
    /// Blocks until the user chooses or cancels (cancel returns
    /// [`CaptureError::Cancelled`]); call it from a control thread, never from
    /// the render loop. The returned id carries any OS restore token, so it can be
    /// stored in a scene and passed to `open` later without a new prompt.
    fn pick(&self, kind: TargetKind) -> Result<CaptureTarget, CaptureError> {
        let _ = kind;
        Err(CaptureError::Unsupported("pick"))
    }

    /// Whether capturing `kind` is currently allowed. Fast; never prompts.
    fn permission(&self, kind: TargetKind) -> Permission {
        let _ = kind;
        Permission::Granted
    }

    /// Asks the user for permission to capture `kind` if it is not determined yet.
    /// Blocks while the OS prompt is shown; call it from a thread that is neither the
    /// UI thread nor a real-time thread (ADR-0141). Shows no prompt when the adapter
    /// does not declare the permission's `.prompt` capability.
    fn request_permission(&self, kind: TargetKind) -> Result<Permission, CaptureError> {
        Ok(self.permission(kind))
    }

    /// One small picture of a target for browsing a list (ADR-0077).
    ///
    /// The picture is scaled to fit inside `min(max, THUMBNAIL_MAX)`, keeps the
    /// target's aspect ratio, is never scaled up and is at least 1 x 1, in sRGB (an
    /// HDR source is tone-mapped or clipped). An empty `max` returns
    /// [`CaptureError::FormatUnsupported`].
    ///
    /// Works without a session: it grabs one frame and releases everything before it
    /// returns (no threads, streams or handles remain). Never prompts; without
    /// permission it returns [`CaptureError::PermissionDenied`] or
    /// [`CaptureError::PermissionNotDetermined`]. It must return within about one
    /// second, otherwise with a recoverable [`CaptureError::Backend`]; the host cannot
    /// cancel a call, it abandons the result. May be called from any thread that is
    /// not real-time, from at least two threads at once and while sessions are open;
    /// never from the render loop or an audio callback.
    ///
    /// A grab must have no user-visible side effect: no permission prompt, no
    /// capture border or recording indicator, no camera light. An adapter that cannot
    /// avoid one returns [`CaptureError::Unsupported`], as it must for cameras and
    /// microphones. [`CaptureError::TargetNotFound`] means the target is gone. The
    /// picture is for the UI only: adapters log neither target names nor pixels, even
    /// on error paths; nothing is stored or sent anywhere.
    fn thumbnail(&self, target: &TargetId, max: Size) -> Result<Thumbnail, CaptureError> {
        let _ = (target, max);
        Err(CaptureError::Unsupported("thumbnail"))
    }

    /// The windows on a display and their frames, to crop the display to one of them
    /// (ADR-0210). Declared by the capability [`caps::WINDOW_AREAS`](crate::caps).
    ///
    /// Rectangles are in framebuffer pixels of the display's capture picture, clipped
    /// to it; the adapter converts scale and clips with
    /// [`desktop_rect_in_framebuffer`](crate::desktop_rect_in_framebuffer), the engine
    /// does neither. Front to back; windows that are hidden, minimised, cloaked, tool
    /// windows, the app's own, or not on this display are left out. Not real-time,
    /// returns within about one second, from any non-UI thread, keeps no handles,
    /// never prompts (without permission: [`CaptureError::PermissionDenied`]), and
    /// neither logs nor stores titles.
    fn window_areas(&self, display: &TargetId) -> Result<crate::WindowAreas, CaptureError> {
        let _ = display;
        Err(CaptureError::Unsupported("window_areas"))
    }

    /// One picture for the source Region section (ADR-0103 decision 4).
    ///
    /// Not [`Self::thumbnail`]: the long side is at most `REGION_GRAB_LONG`
    /// (960), whatever `max_long` asks for, and `THUMBNAIL_MAX` is not raised.
    /// The picture is scaled to fit in a square of that side, keeps the target's
    /// aspect, is never scaled up and is at least 1 x 1, in sRGB. An empty
    /// `max_long` returns [`CaptureError::FormatUnsupported`].
    ///
    /// The same rules as `thumbnail` otherwise: no session, no prompt, no visible
    /// side effect, about one second, UI-only (not logged, not stored). The host
    /// keeps one grab in flight and cancels it when the section closes; this
    /// method itself does not queue. Cameras that cannot grab without a light
    /// return [`CaptureError::Unsupported`].
    fn region_grab(&self, target: &TargetId, max_long: u32) -> Result<RegionGrab, CaptureError> {
        let _ = (target, max_long);
        Err(CaptureError::Unsupported("region_grab"))
    }

    /// [`Self::region_grab`] of a target the OS does not draw now (a full-screen window
    /// or application on a desktop that is not shown, ADR-0212): the adapter brings the
    /// target's application forward, so the OS shows its desktop, waits for a picture,
    /// grabs it and brings this application forward again. The user sees the switch,
    /// so a host calls it only when the user asks for it. Declared per kind by the
    /// capability [`caps::REGION_GRAB_SHOW`](crate::caps); otherwise `Unsupported`.
    /// Blocks for up to a few seconds; any thread that is neither the UI thread nor a
    /// real-time thread. Never prompts; nothing is kept afterwards.
    fn region_grab_shown(
        &self,
        target: &TargetId,
        max_long: u32,
    ) -> Result<RegionGrab, CaptureError> {
        let _ = (target, max_long);
        Err(CaptureError::Unsupported("region_grab_shown"))
    }

    /// Tells the host when a missing target may be back, so it can reload a source
    /// without polling of its own (ADR-0212). Declared per kind by the capability
    /// [`caps::RETURN_EVENT`](crate::caps); otherwise `Unsupported`.
    ///
    /// `wake` fires when the target goes from absent to present (an application
    /// starts, a camera is plugged in again, ADR-0264), and once at registration when
    /// it is present already; never again while it stays present. It runs on an
    /// adapter thread, must not block, and may fire more than once over the watch's
    /// life. Dropping the returned [`ReturnWatch`] unregisters; no call to `wake`
    /// starts after the drop returns. The adapter keeps threads or OS handles for it
    /// only while a watch is held (P13). Never prompts; any non-real-time thread.
    fn watch_return(
        &self,
        target: &TargetId,
        wake: ReturnWake,
    ) -> Result<ReturnWatch, CaptureError> {
        let _ = (target, wake);
        Err(CaptureError::Unsupported("watch_return"))
    }
}

/// The callback of [`CaptureFactory::watch_return`].
pub type ReturnWake = Arc<dyn Fn() + Send + Sync>;

/// A registration of [`CaptureFactory::watch_return`]. Dropping it unregisters; no
/// call to the wake starts after the drop returns.
pub struct ReturnWatch {
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl ReturnWatch {
    /// A watch whose drop runs `stop`. The adapter's `stop` waits until no wake runs.
    pub fn new(stop: impl FnOnce() + Send + 'static) -> Self {
        Self {
            stop: Some(Box::new(stop)),
        }
    }
}

impl Drop for ReturnWatch {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

impl fmt::Debug for ReturnWatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReturnWatch").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod color_tests {
    use super::*;
    use rbs_core::time::TestClock;

    fn request() -> CaptureRequest {
        CaptureRequest::new(TargetId::new("cam"), Arc::new(TestClock::new()))
    }

    #[test]
    fn automatic_keeps_the_device_colour() {
        let r = request();
        assert_eq!(
            r.color_for(ColorSpace::BT709_LIMITED),
            ColorSpace::BT709_LIMITED
        );
    }

    #[test]
    fn the_users_matrix_and_range_win_for_ycbcr() {
        let r = request().with_color(Some(MatrixCoefficients::Bt601), Some(ColorRange::Full));
        let c = r.color_for(ColorSpace::BT709_LIMITED);
        assert_eq!(
            (c.matrix, c.range),
            (MatrixCoefficients::Bt601, ColorRange::Full)
        );
        assert_eq!(c.transfer, ColorSpace::BT709_LIMITED.transfer);
        let only_range = request().with_color(None, Some(ColorRange::Full));
        let c = only_range.color_for(ColorSpace::BT709_LIMITED);
        assert_eq!(
            (c.matrix, c.range),
            (MatrixCoefficients::Bt709, ColorRange::Full)
        );
    }

    #[test]
    fn rgb_frames_ignore_it() {
        let r = request().with_color(Some(MatrixCoefficients::Bt601), Some(ColorRange::Limited));
        assert_eq!(r.color_for(ColorSpace::SRGB), ColorSpace::SRGB);
    }
}
