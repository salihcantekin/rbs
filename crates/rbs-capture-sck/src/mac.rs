//! The macOS backend: target enumeration, permission and the ScreenCaptureKit session.
//!
//! Threads: `open`, `start`, `stop` and `enumerate` run on a control thread;
//! `latest_frame` on the render thread; the sample handler and the stream delegate on
//! ScreenCaptureKit's queues; the watcher thread (`rbs-sck-watch`) only while a window
//! capture draws the cursor or the picture mapping is on. The render thread only
//! touches the lock-free ring and the per-slot mapping cells. The producer state is
//! behind a mutex that only the sample handler and `stop` take.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::sync::{TryLockError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColor, CGColorSpace, CGContext, CGDisplayBounds,
    CGDisplayCopyDisplayMode, CGDisplayMode, CGEvent, CGImageAlphaInfo, CGInterpolationQuality,
    CGMainDisplayID, CGPreflightScreenCaptureAccess, CGRectMakeWithDictionaryRepresentation,
    CGRequestScreenCaptureAccess, CGWindowListCopyWindowInfo, CGWindowListOption, kCGColorClear,
    kCGColorSpaceSRGB, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowNumber,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetIOSurface,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSOperatingSystemVersion, NSProcessInfo, NSString,
};
use objc2_io_surface::IOSurfaceRef;
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCFrameStatus, SCRunningApplication, SCScreenshotManager,
    SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamErrorCode,
    SCStreamFrameInfoContentRect, SCStreamFrameInfoContentScale, SCStreamFrameInfoScaleFactor,
    SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType, SCWindow,
};

use rbs_capture::edge::EdgeClock;
use rbs_capture::handoff::{FrameMeta, Grave, Graveyard, Ring};
use rbs_capture::{
    CaptureChange, CaptureError, CaptureFactory, CaptureOptions, CaptureRequest, CaptureSession,
    CaptureStats, CaptureTarget, Cover, DisplayReading, DisplayScale, ErrorDomain, GpuDeviceId,
    MappingCell, MappingRegistration, MappingSwitch, Permission, PictureMapping, REGION_GRAB_LONG,
    RegionGrab, ReturnWake, ReturnWatch, SyncKind, THUMBNAIL_MAX, TargetId, TargetKind, Thumbnail,
    caps, choose_framebuffer,
};
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::{ColorSpace, LeaseOwner, MemoryKind, PixelFormat, Size, VideoFormat};

use rbs_core::registry::{AdapterFactory, AdapterId, HARDWARE, ProbeError};
use rbs_core::time::{Clock, Timestamp};
use rbs_core::timing::FrameRate;

use crate::cursor::{self, Above};
use crate::geometry::{self, Content};
use crate::listing::{self, WindowFacts};
use crate::{ADAPTER_ID, Consumer, FRAMES_IN_FLIGHT, QUEUE_DEPTH, RING_SLOTS};

mod app;
mod grab;
mod show;
mod watch;
use grab::{grab_region, grab_thumbnail};
use watch::{Geometry, Watch, cursor_covered};

/// Highest frame rate requested from ScreenCaptureKit (ProMotion displays).
const MAX_RATE: i64 = 120;

/// How long a handed-out surface stays retained after its last use (capture-port.md,
/// native surface rules: at least 10 s).
const HANDLE_GRACE: Duration = Duration::from_secs(10);

/// How often the graveyard's janitor checks stopped sessions.
const JANITOR_PERIOD: Duration = Duration::from_secs(1);

/// Replaced surfaces kept by a running producer before older ones go to the graveyard.
/// ScreenCaptureKit cycles through at most `QUEUE_DEPTH` surfaces per size, so this
/// only fills up after many resizes.
const SEEN_MAX: usize = 64;

/// Longest wait for ScreenCaptureKit's completion handlers on the control thread. The
/// replay daemon answers within a few hundred milliseconds once warm; the first call
/// of a process can take longer (capture-port.md, adapters).
const COMPLETION_TIMEOUT: Duration = Duration::from_secs(2);

/// 'BGRA', `kCVPixelFormatType_32BGRA`.
const PIXEL_FORMAT_BGRA: u32 = 0x4247_5241;

const DISPLAY_PREFIX: &str = "display:";
const WINDOW_PREFIX: &str = "window:";

static GRAVEYARD: Graveyard = Graveyard::new("rbs-sck-janitor", HANDLE_GRACE, JANITOR_PERIOD);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Runs `body` where ScreenCaptureKit called back in. A panic stays in this process.
fn catch_callback(body: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
}

/// Test-only: the next completion block panics once, inside [`catch_callback`].
#[cfg(test)]
static COMPLETION_PANIC: AtomicBool = AtomicBool::new(false);

/// Moves an Objective-C or CoreFoundation object to another thread.
///
/// The wrapped objects are immutable data objects (shareable content, windows,
/// displays) or objects Apple documents as usable from any thread (`SCStream`,
/// `CVPixelBuffer`, `IOSurface`); the adapter never mutates them concurrently.
struct Sendable<T>(T);

// SAFETY: see the type's doc: every wrapped type is thread-safe for the way the adapter
// uses it (retain/release are atomic; reads of immutable properties; `SCStream`
// methods are documented as callable from any thread).
unsafe impl<T> Send for Sendable<T> {}

fn ns_error(error: &NSError) -> CaptureError {
    let code = error.code();
    if code == SCStreamErrorCode::UserDeclined.0 {
        return CaptureError::PermissionDenied;
    }
    CaptureError::Backend {
        domain: ErrorDomain::OsStatus,
        code: code as i64,
        recoverable: false,
    }
}

fn timed_out() -> CaptureError {
    CaptureError::Backend {
        domain: ErrorDomain::Library,
        code: 1,
        recoverable: true,
    }
}

/// Completion block for [`wait_completion`]. A panic sends nothing (the wait times out).
fn completion_block(
    tx: mpsc::SyncSender<Result<(), CaptureError>>,
) -> RcBlock<dyn Fn(*mut NSError)> {
    RcBlock::new(move |error: *mut NSError| {
        catch_callback(|| {
            #[cfg(test)]
            if COMPLETION_PANIC.swap(false, Ordering::Relaxed) {
                panic!("completion");
            }
            // SAFETY: ScreenCaptureKit passes null or a valid `NSError` for the call.
            let result = match unsafe { error.as_ref() } {
                Some(error) => Err(ns_error(error)),
                None => Ok(()),
            };
            let _ = tx.try_send(result);
        });
    })
}

/// Runs an API with a completion handler and waits for the handler on this thread.
fn wait_completion(
    call: impl FnOnce(&block2::DynBlock<dyn Fn(*mut NSError)>),
) -> Result<(), CaptureError> {
    let (tx, rx) = mpsc::sync_channel::<Result<(), CaptureError>>(1);
    let block = completion_block(tx);
    call(&block);
    rx.recv_timeout(COMPLETION_TIMEOUT)
        .unwrap_or_else(|_| Err(timed_out()))
}

/// The displays and windows the user may capture. Blocks until ScreenCaptureKit
/// answers (control thread only).
fn shareable_content() -> Result<Retained<SCShareableContent>, CaptureError> {
    shareable_content_within(COMPLETION_TIMEOUT)
}

/// Like [`shareable_content`] with a caller-chosen wait.
fn shareable_content_within(
    timeout: Duration,
) -> Result<Retained<SCShareableContent>, CaptureError> {
    type Answer = Result<Sendable<Retained<SCShareableContent>>, CaptureError>;
    let (tx, rx) = mpsc::sync_channel::<Answer>(1);
    let block = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            catch_callback(|| {
                // SAFETY: ScreenCaptureKit passes null or valid objects for the call; the
                // content is retained before the handler returns.
                let result = match (unsafe { Retained::retain(content) }, unsafe {
                    error.as_ref()
                }) {
                    (Some(content), _) => Ok(Sendable(content)),
                    (None, Some(error)) => Err(ns_error(error)),
                    (None, None) => Err(timed_out()),
                };
                let _ = tx.try_send(result);
            });
        },
    );
    // SAFETY: the block matches the documented handler signature and is retained by
    // ScreenCaptureKit for as long as it needs it.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&block) };
    match rx.recv_timeout(timeout) {
        Ok(Ok(content)) => Ok(content.0),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(timed_out()),
    }
}

fn display_pixel_size(display: u32) -> (u32, u32) {
    let mode: Option<CFRetained<CGDisplayMode>> = CGDisplayCopyDisplayMode(display);
    let w = CGDisplayMode::pixel_width(mode.as_deref());
    let h = CGDisplayMode::pixel_height(mode.as_deref());
    (clamp_u32(w), clamp_u32(h))
}

/// A display's capture framebuffer in pixels and its scale label. The mode is already
/// the framebuffer; the scale is only the label.
fn display_framebuffer(display: &SCDisplay) -> ((u32, u32), Option<DisplayScale>) {
    // SAFETY: a plain property read of an immutable SCDisplay.
    let (w, h) = display_pixel_size(unsafe { display.displayID() });
    let scale = display_scale_ratio(display);
    let size = choose_framebuffer(DisplayReading {
        monitor: None,
        mode: (w > 0 && h > 0).then_some((w, h)),
        scale,
    })
    .map_or((w, h), |c| (c.width, c.height));
    (size, scale)
}

/// The main display's framebuffer in physical pixels, and the point-width scale
/// for the Video settings label (ADR-0102 decision 8).
///
/// Core Graphics only: `CGMainDisplayID`, `CGDisplayCopyDisplayMode` (the same
/// pixel size display enumeration reads) and the point width from
/// `CGDisplayBounds`. Does not open ScreenCaptureKit shareable content.
///
/// `None` when the pixel size is 0, which covers a missing mode and a pixel
/// side of 0. The scale is `None` when the point width is missing or 0. The
/// pixel size is not multiplied by the scale.
pub fn main_display() -> Option<(u32, u32, Option<DisplayScale>)> {
    let id = CGMainDisplayID();
    let (width, height) = display_pixel_size(id);
    let points = point_width(CGDisplayBounds(id).size.width);
    main_display_reading((width > 0 && height > 0).then_some((width, height)), points)
}

/// Pixel size plus the scale label. `None` when the pixel size is missing or a
/// side of it is 0. The scale is `None` when the point width is missing or 0.
fn main_display_reading(
    pixels: Option<(u32, u32)>,
    points: Option<u32>,
) -> Option<(u32, u32, Option<DisplayScale>)> {
    let (width, height) = pixels.filter(|(width, height)| *width > 0 && *height > 0)?;
    let scale = points.and_then(|points| DisplayScale::from_pixels_per_point(width, points));
    Some((width, height, scale))
}

/// Point width from [`CGDisplayBounds`], as the integer [`display_scale_ratio`]
/// divides by. `None` when the width is not a positive finite value.
fn point_width(width: f64) -> Option<u32> {
    if !width.is_finite() || width <= 0.0 || width > f64::from(u32::MAX) {
        return None;
    }
    let points = width.round() as u32;
    (points > 0).then_some(points)
}

fn clamp_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Pixels per point of a display.
fn display_scale(display: &SCDisplay) -> f64 {
    // SAFETY: plain property reads of an immutable SCDisplay.
    let (id, points) = unsafe { (display.displayID(), display.width()) };
    let (pixels, _) = display_pixel_size(id);
    if points <= 0 || pixels == 0 {
        1.0
    } else {
        f64::from(pixels) / points as f64
    }
}

/// The same ratio as [`display_scale`], as integers, for the Video settings label.
/// The pixel size stays the framebuffer; this ratio is not applied to it.
fn display_scale_ratio(display: &SCDisplay) -> Option<DisplayScale> {
    // SAFETY: plain property reads of an immutable SCDisplay.
    let (id, points) = unsafe { (display.displayID(), display.width()) };
    let (pixels, _) = display_pixel_size(id);
    let points = u32::try_from(points).ok().filter(|p| *p > 0)?;
    DisplayScale::from_pixels_per_point(pixels, points)
}

/// Pixels per point of the display that shows the centre of `window` (the main
/// display's if none does).
fn window_scale(content: &SCShareableContent, window: &SCWindow) -> f64 {
    // SAFETY: plain property reads of immutable shareable-content objects.
    unsafe {
        let frame = window.frame();
        let (cx, cy) = (
            frame.origin.x + frame.size.width / 2.0,
            frame.origin.y + frame.size.height / 2.0,
        );
        let displays = content.displays();
        let contains = |d: &SCDisplay| {
            let r = d.frame();
            cx >= r.origin.x
                && cx < r.origin.x + r.size.width
                && cy >= r.origin.y
                && cy < r.origin.y + r.size.height
        };
        let main = CGMainDisplayID();
        displays
            .iter()
            .find(|d| contains(d))
            .or_else(|| displays.iter().find(|d| d.displayID() == main))
            .map_or(1.0, |d| display_scale(&d))
    }
}

fn rect_pixels(rect: CGRect, scale: f64) -> (u32, u32) {
    let px = |v: f64| (v * scale).round().clamp(0.0, f64::from(u32::MAX)) as u32;
    (px(rect.size.width), px(rect.size.height))
}

/// What the listing rules (`listing` module, ADR-0212) need to know about a window.
fn window_facts(window: &SCWindow) -> WindowFacts {
    // SAFETY: plain property reads of an immutable SCWindow.
    unsafe {
        WindowFacts {
            layer: window.windowLayer(),
            titled: window.title().is_some_and(|t| t.length() > 0),
            on_screen: window.isOnScreen(),
        }
    }
}

#[derive(Clone)]
enum Parsed {
    Display(u32),
    Window(u32),
    /// An application on a display (ADR-0212): bundle id and display id.
    Application {
        bundle: String,
        display: u32,
    },
}

fn parse(id: &TargetId) -> Option<Parsed> {
    let id = id.as_str();
    if let Some((bundle, display)) = listing::parse_app_id(id) {
        let display = display.strip_prefix(DISPLAY_PREFIX)?.parse().ok()?;
        let bundle = bundle.to_owned();
        return Some(Parsed::Application { bundle, display });
    }
    if let Some(rest) = id.strip_prefix(DISPLAY_PREFIX) {
        return rest.parse().ok().map(Parsed::Display);
    }
    id.strip_prefix(WINDOW_PREFIX)?
        .parse()
        .ok()
        .map(Parsed::Window)
}

/// A target found in the shareable content.
enum Resolved {
    /// The display, and RBS's own application where the display filter must exclude
    /// something to deliver frames (macOS 12, see [`own_application`]).
    Display(Retained<SCDisplay>, Option<Retained<SCRunningApplication>>),
    Window(Retained<SCWindow>),
    /// The display and every running process with the bundle id.
    Application(Retained<SCDisplay>, Vec<Retained<SCRunningApplication>>),
}

fn resolve(content: &SCShareableContent, parsed: &Parsed) -> Option<(Resolved, (u32, u32))> {
    // SAFETY: plain property reads of immutable shareable-content objects.
    unsafe {
        match *parsed {
            Parsed::Application {
                ref bundle,
                display: id,
            } => {
                let display = content.displays().iter().find(|d| d.displayID() == id)?;
                let apps: Vec<_> = content
                    .applications()
                    .iter()
                    .filter(|a| a.bundleIdentifier().to_string() == *bundle)
                    .collect();
                if apps.is_empty() {
                    return None;
                }
                Some((Resolved::Application(display, apps), display_pixel_size(id)))
            }
            Parsed::Display(id) => {
                let display = content.displays().iter().find(|d| d.displayID() == id)?;
                let own = if os_at_least(13, 0) {
                    None
                } else {
                    own_application(content)
                };
                Some((Resolved::Display(display, own), display_pixel_size(id)))
            }
            Parsed::Window(id) => {
                let window = content.windows().iter().find(|w| w.windowID() == id)?;
                let size = rect_pixels(window.frame(), window_scale(content, &window));
                Some((Resolved::Window(window), size))
            }
        }
    }
}

/// RBS's own process in the shareable content, if it is listed (it is not when RBS
/// has no window, as in a headless run or a test).
///
/// On macOS 12 a display filter with empty exclusion lists starts but delivers no
/// sample at all; the same filter with any application excluded streams normally
/// (found by Samet Çelikbıçak on macOS 12.7.6, Intel, #13/#14; OBS also avoids
/// ScreenCaptureKit display capture below macOS 13). Excluding RBS itself is the
/// content-neutral choice: it also keeps RBS's own windows out of the picture there.
fn own_application(content: &SCShareableContent) -> Option<Retained<SCRunningApplication>> {
    let own = std::process::id();
    // SAFETY: plain property reads of immutable shareable-content objects.
    unsafe {
        content
            .applications()
            .iter()
            .find(|app| u32::try_from(app.processID()).ok() == Some(own))
    }
}

/// The content filter of a resolved target. `menu_bar` is the application option,
/// applied where the OS has it (macOS 14.2).
fn content_filter(resolved: &Resolved, menu_bar: Option<bool>) -> Retained<SCContentFilter> {
    // SAFETY: filters built from objects of the current shareable content;
    // `setIncludeMenuBar` only on systems that have it.
    unsafe {
        match resolved {
            Resolved::Display(display, Some(own)) => {
                SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
                    SCContentFilter::alloc(),
                    display,
                    &NSArray::from_retained_slice(std::slice::from_ref(own)),
                    &NSArray::new(),
                )
            }
            Resolved::Display(display, None) => SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                display,
                &NSArray::new(),
            ),
            Resolved::Window(window) => {
                SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), window)
            }
            Resolved::Application(display, apps) => {
                let filter =
                    SCContentFilter::initWithDisplay_includingApplications_exceptingWindows(
                        SCContentFilter::alloc(),
                        display,
                        &NSArray::from_retained_slice(apps),
                        &NSArray::new(),
                    );
                if os_at_least(14, 2) {
                    filter.setIncludeMenuBar(menu_bar.unwrap_or(false));
                }
                filter
            }
        }
    }
}

/// The system's constant clear colour, which lives as long as the process (so it can
/// be given to setters that do not retain it).
fn clear_color() -> Option<CFRetained<CGColor>> {
    // SAFETY: `kCGColorClear` is a framework constant naming a constant colour.
    CGColor::constant_color(Some(unsafe { kCGColorClear }))
}

fn os_at_least(major: isize, minor: isize) -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: major,
        minorVersion: minor,
        patchVersion: 0,
    })
}

fn permission_granted() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// A request in this process was refused. `CGRequestScreenCaptureAccess` shows its
/// alert once per app and then answers false without asking, so from here on the
/// permission reads as denied, not "not asked" (ADR-0141 decision 5).
static REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the screen recording prompt can be shown here: RBS is its own responsible
/// app and declares `NSScreenCaptureUsageDescription` (ADR-0141).
fn prompt_is_safe() -> bool {
    rbs_system_probe::app_identity::cached().prompt_is_safe("NSScreenCaptureUsageDescription")
}

/// What the stream is configured with. Shared by the session (reconfigure) and the
/// producer (follows the target's size).
struct Config {
    /// The cursor was asked for.
    cursor: bool,
    /// A window capture's cursor is over a window stacked above the target, so the
    /// stream does not draw it (see `crate::cursor`).
    cursor_covered: bool,
    frame_rate: Option<FrameRate>,
    size: Size,
    /// An application capture: transparent background, window shadows option.
    application: bool,
    options: CaptureOptions,
}

/// Checks the zero-copy part of a request (capture-port.md, zero-copy negotiation).
/// IOSurfaces are global: any Metal device of the machine can import them.
fn accept(request: &CaptureRequest, size: Size) -> Result<Config, CaptureError> {
    let application = matches!(parse(&request.target), Some(Parsed::Application { .. }));
    if !request.pixel_formats.contains(&PixelFormat::Bgra8)
        || !request.memory.contains(&MemoryKind::Metal)
    {
        return Err(CaptureError::FormatUnsupported);
    }
    let Some(gpu) = request.gpu.as_ref() else {
        return Err(CaptureError::FormatUnsupported);
    };
    if !matches!(gpu.device, GpuDeviceId::MetalRegistryId(_))
        || !gpu.sync.contains(&SyncKind::Ready)
    {
        return Err(CaptureError::FormatUnsupported);
    }
    Ok(Config {
        cursor: request.cursor,
        cursor_covered: false,
        frame_rate: request.frame_rate,
        size,
        application,
        options: request.options,
    })
}

/// Factory of the ScreenCaptureKit adapter.
#[derive(Debug, Default)]
pub struct SckCaptureFactory;

impl SckCaptureFactory {
    /// Creates the factory. Does nothing until used.
    pub fn new() -> Self {
        Self
    }
}

impl AdapterFactory for SckCaptureFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new(ADAPTER_ID)
    }

    fn display_name(&self) -> &str {
        "ScreenCaptureKit"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        // Cheap (capture-port.md: within 50 ms): only the OS version, no
        // ScreenCaptureKit call, which could start its daemon.
        let version = NSOperatingSystemVersion {
            majorVersion: 12,
            minorVersion: 3,
            patchVersion: 0,
        };
        if !NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(version) {
            return Err(ProbeError::new("ScreenCaptureKit needs macOS 12.3"));
        }
        let set =
            |items: &[&str]| CapabilityValue::Set(items.iter().map(|s| (*s).to_owned()).collect());
        let kinds = ["display", "window", "application"];
        let app_if = |major, minor| {
            if os_at_least(major, minor) {
                set(&["application"])
            } else {
                set(&[])
            }
        };
        Ok(CapabilitySet::new()
            .with(caps::TARGET_KINDS, set(&kinds))
            .with(caps::TARGET_ENUMERATE, set(&kinds))
            .with(caps::TARGET_PICKER, set(&[]))
            .with(caps::PIXEL_FORMATS, set(&[PixelFormat::Bgra8.as_str()]))
            .with(caps::MEMORY, set(&[MemoryKind::Metal.as_str()]))
            .with(caps::CURSOR, CapabilityValue::Flag(true))
            .with(caps::WINDOW_AREAS, CapabilityValue::Flag(true))
            .with(caps::MAPPING, set(&kinds))
            .with(caps::FRAME_RATE_MAX, CapabilityValue::Int(MAX_RATE))
            .with(
                caps::FRAMES_IN_FLIGHT,
                CapabilityValue::Int(FRAMES_IN_FLIGHT as i64),
            )
            .with(caps::RETURN_EVENT, set(&["application"]))
            .with(caps::REGION_GRAB_SHOW, set(&["window", "application"]))
            .with(caps::OPTION_MENU_BAR, app_if(14, 2))
            .with(caps::OPTION_WINDOW_SHADOWS, app_if(14, 0))
            .with(caps::HDR, CapabilityValue::Flag(false))
            .with(HARDWARE, CapabilityValue::Flag(true))
            .with(caps::PERMISSION_DISPLAY, CapabilityValue::Flag(true))
            .with(caps::PERMISSION_WINDOW, CapabilityValue::Flag(true))
            .with(caps::PERMISSION_APPLICATION, CapabilityValue::Flag(true))
            .with(
                caps::PERMISSION_APPLICATION_RESTART,
                CapabilityValue::Flag(true),
            )
            .with(
                caps::PERMISSION_APPLICATION_PROMPT,
                CapabilityValue::Flag(prompt_is_safe()),
            )
            // A screen recording grant applies after the app restarts.
            .with(
                caps::PERMISSION_DISPLAY_RESTART,
                CapabilityValue::Flag(true),
            )
            .with(caps::PERMISSION_WINDOW_RESTART, CapabilityValue::Flag(true))
            .with(
                caps::PERMISSION_DISPLAY_PROMPT,
                CapabilityValue::Flag(prompt_is_safe()),
            )
            .with(
                caps::PERMISSION_WINDOW_PROMPT,
                CapabilityValue::Flag(prompt_is_safe()),
            ))
    }
}

impl CaptureFactory for SckCaptureFactory {
    fn enumerate(&self, kind: TargetKind) -> Result<Vec<CaptureTarget>, CaptureError> {
        if !matches!(
            kind,
            TargetKind::Display | TargetKind::Window | TargetKind::Application
        ) {
            return Err(CaptureError::Unsupported(
                "cameras are not captured by ScreenCaptureKit",
            ));
        }
        if !permission_granted() {
            return Err(CaptureError::PermissionNotDetermined);
        }
        let content = shareable_content()?;
        // SAFETY: plain property reads of immutable shareable-content objects.
        unsafe {
            match kind {
                TargetKind::Application => Ok(app::enumerate(&content)),
                TargetKind::Display => {
                    let main = CGMainDisplayID();
                    Ok(content
                        .displays()
                        .iter()
                        .enumerate()
                        .map(|(index, d)| {
                            let id = d.displayID();
                            let ((w, h), scale) = display_framebuffer(&d);
                            let name = if id == main {
                                format!("Display {} (main)", index + 1)
                            } else {
                                format!("Display {}", index + 1)
                            };
                            let target = CaptureTarget::new(
                                TargetId::new(format!("{DISPLAY_PREFIX}{id}")),
                                TargetKind::Display,
                                name,
                            )
                            .with_size(w, h);
                            match scale {
                                Some(scale) => target.with_scale(scale),
                                None => target,
                            }
                        })
                        .collect())
                }
                _ => {
                    // Windows on other Spaces (native full screen) and of hidden apps
                    // are listed too, after the ones on the current desktop (ADR-0212).
                    let mut windows: Vec<_> = content
                        .windows()
                        .iter()
                        .map(|w| (window_facts(&w), w))
                        .filter(|(facts, _)| listing::listed(*facts))
                        .map(|(facts, w)| (facts.on_screen, w))
                        .collect();
                    listing::on_screen_first(&mut windows);
                    let displays: Vec<listing::Rect> = content
                        .displays()
                        .iter()
                        .map(|d| app::rect(d.frame()))
                        .collect();
                    Ok(windows
                        .into_iter()
                        .map(|(on_screen, w)| {
                            let presence =
                                listing::presence(on_screen, app::rect(w.frame()), &displays);
                            let (width, height) =
                                rect_pixels(w.frame(), window_scale(&content, &w));
                            let title = w.title().map(|t| t.to_string()).unwrap_or_default();
                            let app = w
                                .owningApplication()
                                .map(|a| a.applicationName().to_string());
                            let name = match &app {
                                Some(app) => format!("{app} - {title}"),
                                None => title,
                            };
                            let target = CaptureTarget::new(
                                TargetId::new(format!("{WINDOW_PREFIX}{}", w.windowID())),
                                TargetKind::Window,
                                name,
                            )
                            .with_size(width, height)
                            .with_presence(presence);
                            match app.filter(|a| !a.is_empty()) {
                                Some(app) => target.with_app(app),
                                None => target,
                            }
                        })
                        .collect())
                }
            }
        }
    }

    fn open(&self, request: &CaptureRequest) -> Result<Box<dyn CaptureSession>, CaptureError> {
        let parsed = parse(&request.target).ok_or(CaptureError::TargetNotFound)?;
        if !permission_granted() {
            return Err(CaptureError::PermissionNotDetermined);
        }
        // Refuse what cannot be delivered before asking the OS.
        accept(request, Size::new(0, 0))?;
        let content = shareable_content()?;
        let (_, (w, h)) = resolve(&content, &parsed).ok_or(CaptureError::TargetNotFound)?;
        // Screens and windows are captured at their own size (`request.size` is for
        // cameras).
        let size = Size::new(w, h);
        let config = Arc::new(Mutex::new(accept(request, size)?));
        let watch = Arc::new(Watch::new(parsed.clone(), Arc::clone(&config)));
        Ok(Box::new(SckSession {
            parsed,
            config,
            switch: request.mapping.clone(),
            registration: None,
            watch,
            mapping: None,
            clock: Arc::clone(&request.clock),
            format: VideoFormat::new(size, PixelFormat::Bgra8, ColorSpace::SRGB),
            active: None,
            next_sequence: 0,
            last_timestamp: None,
            base: CaptureStats::default(),
        }))
    }

    fn window_areas(&self, display: &TargetId) -> Result<rbs_capture::WindowAreas, CaptureError> {
        use rbs_capture::{WindowArea, WindowAreas, desktop_rect_in_framebuffer};
        // An application target lists only its own windows (ADR-0212 decision 13),
        // matched by process, never by the app label.
        let (wanted, only) = match parse(display) {
            Some(Parsed::Display(id)) => (id, None),
            Some(Parsed::Application { bundle, display }) => (display, Some(bundle)),
            _ => return Err(CaptureError::TargetNotFound),
        };
        // Without permission the titles are empty: never prompt, say so.
        if !permission_granted() {
            return Err(CaptureError::PermissionDenied);
        }
        let content = shareable_content()?;
        let own = std::process::id();
        // SAFETY: plain property reads of immutable shareable-content objects.
        unsafe {
            let shown = content
                .displays()
                .iter()
                .find(|d| d.displayID() == wanted)
                .ok_or(CaptureError::TargetNotFound)?;
            let (w, h) = display_pixel_size(wanted);
            let picture = choose_framebuffer(DisplayReading {
                monitor: None,
                mode: (w > 0 && h > 0).then_some((w, h)),
                scale: display_scale_ratio(&shown),
            })
            .map(|c| (c.width, c.height))
            .unwrap_or((w, h));
            // Global points: a display above or left of the main one has negative
            // values. The mapping is framebuffer pixels over points, not the
            // backing scale, which differs in scaled display modes.
            let d = shown.frame();
            let points = |v: f64| v.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
            let monitor = (
                points(d.origin.x),
                points(d.origin.y),
                points(d.origin.x + d.size.width),
                points(d.origin.y + d.size.height),
            );
            let areas = content
                .windows()
                .iter()
                .filter(|w| listing::has_display_area(window_facts(w)))
                .filter(|w| match &only {
                    Some(bundle) => w
                        .owningApplication()
                        .is_some_and(|a| a.bundleIdentifier().to_string() == *bundle),
                    None => true,
                })
                .filter(|w| {
                    w.owningApplication()
                        .is_none_or(|a| u32::try_from(a.processID()).ok() != Some(own))
                })
                .filter_map(|w| {
                    let f = w.frame();
                    let rect = desktop_rect_in_framebuffer(
                        picture,
                        monitor,
                        (
                            points(f.origin.x.floor()),
                            points(f.origin.y.floor()),
                            points((f.origin.x + f.size.width).ceil()),
                            points((f.origin.y + f.size.height).ceil()),
                        ),
                    )?;
                    let app = w
                        .owningApplication()
                        .map(|a| a.applicationName().to_string())
                        .unwrap_or_default();
                    let title = w.title().map(|t| t.to_string()).unwrap_or_default();
                    Some(WindowArea::new(app, title, rect))
                })
                .collect();
            Ok(WindowAreas::new(picture, areas))
        }
    }

    fn thumbnail(&self, target: &TargetId, max: Size) -> Result<Thumbnail, CaptureError> {
        grab_thumbnail(target, max)
    }

    fn region_grab(&self, target: &TargetId, max_long: u32) -> Result<RegionGrab, CaptureError> {
        grab_region(target, max_long)
    }

    fn region_grab_shown(
        &self,
        target: &TargetId,
        max_long: u32,
    ) -> Result<RegionGrab, CaptureError> {
        show::grab_region_shown(target, max_long)
    }

    fn permission(&self, kind: TargetKind) -> Permission {
        match kind {
            TargetKind::Display | TargetKind::Window | TargetKind::Application
                if !permission_granted() =>
            {
                // macOS does not tell "not asked" from "refused"; a refused request in
                // this process does.
                if REFUSED.load(std::sync::atomic::Ordering::Acquire) {
                    Permission::Denied
                } else {
                    Permission::NotDetermined
                }
            }
            _ => Permission::Granted,
        }
    }

    fn request_permission(&self, kind: TargetKind) -> Result<Permission, CaptureError> {
        match kind {
            TargetKind::Display | TargetKind::Window | TargetKind::Application => {
                if permission_granted() {
                    Ok(Permission::Granted)
                } else if !prompt_is_safe() {
                    Ok(self.permission(kind))
                } else if CGRequestScreenCaptureAccess() {
                    Ok(Permission::Granted)
                } else {
                    REFUSED.store(true, std::sync::atomic::Ordering::Release);
                    Ok(Permission::Denied)
                }
            }
            _ => Ok(Permission::Granted),
        }
    }

    fn watch_return(
        &self,
        target: &TargetId,
        wake: ReturnWake,
    ) -> Result<ReturnWatch, CaptureError> {
        match parse(target) {
            Some(Parsed::Application { bundle, .. }) => app::watch_return(&bundle, wake),
            Some(_) => Err(CaptureError::Unsupported("watch_return")),
            None => Err(CaptureError::TargetNotFound),
        }
    }
}

/// A pixel buffer held by a ring slot, with the surface it names.
struct Held {
    buffer: CFRetained<CVPixelBuffer>,
    surface: CFRetained<IOSurfaceRef>,
}

/// The ring and the pixel buffers its slots name. Frames hold an `Arc` of it.
struct Shared {
    ring: Ring,
    /// One entry per slot. Only the producer (sample handler, or `stop`) locks it.
    slots: Mutex<Vec<Option<Sendable<Held>>>>,
    /// The picture mapping of each slot's frame, written by the producer while it has
    /// the slot claimed and read by `latest_frame` while the frame is held.
    mappings: Box<[MappingCell]>,
}

impl AsRef<Ring> for Shared {
    fn as_ref(&self) -> &Ring {
        &self.ring
    }
}

// SAFETY: delegates to `Ring`, whose counting is exact when its calling protocol is
// followed (`rbs_capture::handoff::Ring`): the producer publishes, abandons and
// replaces only slots it claimed, and every lease releases exactly the reference it
// adopted or retained. A slot's pixel buffer (and so its IOSurface) is retained in
// `slots` and only replaced while the slot is claimed, so it stays valid and unwritten
// by ScreenCaptureKit while any lease (which holds an `Arc<Shared>`) refers to it.
// Neither method locks.
unsafe impl LeaseOwner for Shared {
    fn retain(&self, token: u64) {
        self.ring.retain(token);
    }

    fn release(&self, token: u64) {
        self.ring.release(token);
    }
}

/// Surfaces a frame was handed out with and that the producer no longer holds, kept
/// for the grace so their pointer values are not reused while an importer may cache
/// them.
struct Seen {
    entries: Vec<(Sendable<CFRetained<IOSurfaceRef>>, Instant)>,
}

impl Seen {
    fn with_capacity() -> Self {
        Self {
            entries: Vec::with_capacity(SEEN_MAX),
        }
    }

    /// Keeps `surface` from `now`. Never allocates: when full, the oldest entry goes to
    /// the graveyard, which keeps it for the rest of its grace.
    fn keep(&mut self, surface: CFRetained<IOSurfaceRef>, now: Instant) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|(s, _)| std::ptr::eq(&*s.0, &*surface))
        {
            entry.1 = now;
            return;
        }
        if self.entries.len() == SEEN_MAX {
            let (oldest, since) = self.entries.remove(0);
            GRAVEYARD.bury(Box::new(SurfaceGrave {
                _surface: oldest,
                until: since + HANDLE_GRACE,
            }));
        }
        self.entries.push((Sendable(surface), now));
    }

    /// Releases surfaces whose grace has passed.
    fn expire(&mut self, now: Instant) {
        self.entries
            .retain(|(_, since)| now.saturating_duration_since(*since) < HANDLE_GRACE);
    }
}

/// One surface moved out of a full [`Seen`] list. Kept until its own grace ends.
struct SurfaceGrave {
    _surface: Sendable<CFRetained<IOSurfaceRef>>,
    until: Instant,
}

impl Grave for SurfaceGrave {
    fn is_idle(&self) -> bool {
        // The graveyard adds its own grace from the first idle sample.
        Instant::now() + HANDLE_GRACE >= self.until
    }
    fn bytes(&self) -> u64 {
        0
    }
}

/// The surfaces of a stopped capture. Kept while frames reference them (so the last
/// lease never frees anything on the render thread) and for the grace after that.
struct RingGrave {
    shared: Arc<Shared>,
    _seen: Seen,
    bytes: u64,
}

impl Grave for RingGrave {
    fn is_idle(&self) -> bool {
        self.shared.ring.is_idle()
    }
    fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// Producer state, touched by the sample handler and by `stop`.
struct Producer {
    shared: Arc<Shared>,
    config: Arc<Mutex<Config>>,
    /// The stream, to follow the target's size. Set once the stream exists.
    stream: Option<Sendable<Retained<SCStream>>>,
    /// The native size seen on the previous complete frame.
    last_native: Option<(u32, u32)>,
    lost: Arc<AtomicBool>,
    seen: Seen,
    sequence: u64,
    clock: Arc<dyn Clock>,
    /// 100 ms buckets. A new producer starts a fresh estimate; `resume` restores
    /// only the monotonic floor from the session's last delivered stamp.
    edge: EdgeClock,
    stopped: bool,
    /// The mapping switch and the target's desktop frame, from the watcher thread.
    watch: Arc<Watch>,
    /// The last geometry read from `watch`, used when the watcher holds its lock.
    geometry: Option<Geometry>,
    /// Samples the handler skipped, by reason; logged once when the stream stops.
    skipped: Skipped,
}

/// Samples the sample handler skipped, by reason. Only skip paths add to it (one
/// integer add, no lock beyond the producer's own); `stop` logs it on its cold path, so
/// a black preview on a system that sends something unexpected (macOS 12) shows in
/// the diagnostics log why no frame arrived.
#[derive(Default, Clone, Copy)]
struct Skipped {
    /// No frame-info attachment (status) on the sample.
    no_info: u64,
    /// A status other than `Complete` (idle, blank, suspended, started).
    not_complete: u64,
    /// No image buffer.
    no_image: u64,
    /// A pixel format other than the BGRA the stream asked for.
    other_format: u64,
    /// The last such pixel format, as a FourCC.
    last_format: u32,
    /// An image buffer without an IOSurface.
    no_surface: u64,
}

impl Skipped {
    fn total(&self) -> u64 {
        self.no_info + self.not_complete + self.no_image + self.other_format + self.no_surface
    }
}

/// A FourCC as text (`'BGRA'`), or its hex value when it is not printable.
fn fourcc_text(code: u32) -> String {
    let bytes = code.to_be_bytes();
    if bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        bytes.iter().map(|&b| char::from(b)).collect()
    } else {
        format!("{code:#010x}")
    }
}

/// Nanoseconds on the host clock (`mach_absolute_time`), the clock of the sample
/// buffers' presentation times.
fn host_nanos() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid out pointer.
    let _ = unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) };
    let secs = u64::try_from(ts.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(ts.tv_nsec).unwrap_or(0);
    secs.saturating_mul(1_000_000_000).saturating_add(nanos)
}

fn cm_time_nanos(time: CMTime) -> Option<u64> {
    if !time.flags.contains(CMTimeFlags::Valid) || time.timescale <= 0 || time.value < 0 {
        return None;
    }
    let nanos = i128::from(time.value) * 1_000_000_000 / i128::from(time.timescale);
    u64::try_from(nanos).ok()
}

/// What ScreenCaptureKit attaches to a screen sample.
struct FrameInfo {
    status: SCFrameStatus,
    /// The target's own size in pixels, before ScreenCaptureKit scaled it to fit the
    /// configured output.
    native_size: Option<(u32, u32)>,
    /// Where the content sits in the output buffer.
    content: Option<Content>,
}

fn number(dict: &NSDictionary<NSString, AnyObject>, key: &NSString) -> Option<Retained<NSNumber>> {
    dict.objectForKey(key)?.downcast::<NSNumber>().ok()
}

/// Reads the attachments of a sample.
fn frame_info(sample: &CMSampleBuffer) -> Option<FrameInfo> {
    // SAFETY: reads the sample's attachments array without creating it.
    let attachments = unsafe { sample.sample_attachments_array(false) }?;
    if attachments.count() < 1 {
        return None;
    }
    // SAFETY: index 0 exists; the element is a CF object kept alive by `attachments`
    // during this function. Its type is checked before it is used as a dictionary.
    let element = unsafe {
        NonNull::new(attachments.value_at_index(0).cast_mut())?
            .cast::<CFType>()
            .as_ref()
    };
    let cf_dict = element.downcast_ref::<CFDictionary>()?;
    // SAFETY: CFDictionary is toll-free bridged to NSDictionary; the attachment keys
    // are strings.
    let dict =
        unsafe { &*(cf_dict as *const CFDictionary).cast::<NSDictionary<NSString, AnyObject>>() };
    // SAFETY: the keys are immutable framework constants.
    let (status_key, rect_key, content_scale_key, scale_key) = unsafe {
        (
            SCStreamFrameInfoStatus,
            SCStreamFrameInfoContentRect,
            SCStreamFrameInfoContentScale,
            SCStreamFrameInfoScaleFactor,
        )
    };
    let status = SCFrameStatus(number(dict, status_key)?.integerValue());
    let mut content = None;
    let native_size = (|| {
        let rect_dict = dict
            .objectForKey(rect_key)?
            .downcast::<NSDictionary>()
            .ok()?;
        let mut rect = CGRect::default();
        // SAFETY: a dictionary of a CGRect (CGRectCreateDictionaryRepresentation), toll-
        // free bridged; `rect` is a valid out pointer.
        let ok = unsafe {
            let cf = &*(&*rect_dict as *const NSDictionary).cast::<CFDictionary>();
            CGRectMakeWithDictionaryRepresentation(Some(cf), &mut rect)
        };
        let content_scale = number(dict, content_scale_key)?.doubleValue();
        let scale = number(dict, scale_key)?.doubleValue();
        if !ok || content_scale <= 0.0 || scale <= 0.0 {
            return None;
        }
        content = Some(Content {
            rect: cursor::Rect {
                x: rect.origin.x,
                y: rect.origin.y,
                width: rect.size.width,
                height: rect.size.height,
            },
            scale_factor: scale,
        });
        // The content rect is in points of the output; undo the fit scaling.
        let size = rect_pixels(rect, scale / content_scale);
        (size.0 > 0 && size.1 > 0).then_some(size)
    })();
    Some(FrameInfo {
        status,
        native_size,
        content,
    })
}

/// Logs the samples the handler skipped (cold path, at stop). See [`skipped_line`].
fn log_skipped(skipped: &Skipped, delivered: u64) {
    match skipped_line(skipped, delivered) {
        Some((true, line)) => rbs_core::warn!(rbs_core::log::Area::Capture, "{line}"),
        Some((false, line)) => rbs_core::debug!(rbs_core::log::Area::Capture, "{line}"),
        None => {}
    }
}

/// The stop summary of the skipped samples, and whether it is a warning. Idle samples
/// are normal on a still screen, so only a run that delivered nothing (also when no
/// sample reached the handler at all, as with the macOS 12 display filter), or skipped
/// samples for a reason other than their status, is a warning. `None`: nothing to say.
fn skipped_line(skipped: &Skipped, delivered: u64) -> Option<(bool, String)> {
    if skipped.total() == 0 {
        return (delivered == 0).then(|| {
            (
                true,
                format!("{ADAPTER_ID} received no sample from ScreenCaptureKit; 0 delivered"),
            )
        });
    }
    let unusual = skipped.no_info + skipped.no_image + skipped.other_format + skipped.no_surface;
    let line = format!(
        "{ADAPTER_ID} skipped samples: {} without frame info, {} not complete, {} without \
         image, {} in another pixel format (last {}), {} without IOSurface; {delivered} \
         delivered",
        skipped.no_info,
        skipped.not_complete,
        skipped.no_image,
        skipped.other_format,
        fourcc_text(skipped.last_format),
        skipped.no_surface,
    );
    Some((delivered == 0 || unusual > 0, line))
}

impl Producer {
    fn on_sample(&mut self, sample: &CMSampleBuffer) {
        if self.stopped {
            return;
        }
        let Some(info) = frame_info(sample) else {
            self.skipped.no_info += 1;
            return;
        };
        if info.status == SCFrameStatus::Stopped {
            // The window closed or the display went away; the delegate is not always
            // told (invariant 7).
            self.lost.store(true, Ordering::Release);
            return;
        }
        if info.status != SCFrameStatus::Complete {
            self.skipped.not_complete += 1;
            return;
        }
        if let Some(native) = info.native_size {
            self.follow_size(native);
        }
        let arrived = self.clock.now();
        let host = host_nanos();
        // SAFETY: the image buffer of a complete screen sample is a CVPixelBuffer.
        let Some(buffer) = (unsafe { sample.image_buffer() }) else {
            self.skipped.no_image += 1;
            return;
        };
        let format = CVPixelBufferGetPixelFormatType(&buffer);
        if format != PIXEL_FORMAT_BGRA {
            self.skipped.other_format += 1;
            self.skipped.last_format = format;
            return;
        }
        let Some(surface) = CVPixelBufferGetIOSurface(Some(&buffer)) else {
            self.skipped.no_surface += 1;
            return;
        };
        let width = clamp_u32(CVPixelBufferGetWidth(&buffer));
        let height = clamp_u32(CVPixelBufferGetHeight(&buffer));
        let now = Instant::now();
        self.seen.expire(now);

        let shared = Arc::clone(&self.shared);
        let ring = &shared.ring;
        let Some(slot) = ring.claim() else {
            // The consumer holds every slot: drop rather than wait (invariant 9).
            ring.count_drop();
            self.sequence += 1;
            return;
        };
        {
            let mut slots = lock(&shared.slots);
            let Some(entry) = slots.get_mut(slot) else {
                ring.abandon(slot);
                return;
            };
            let value = CFRetained::as_ptr(&surface).as_ptr() as u64;
            if ring.handle(slot) != Some(value) {
                if let Some(old) = entry.take() {
                    // A surface a frame was handed out with keeps its pointer value
                    // reserved for the grace; others go back to ScreenCaptureKit now.
                    if ring.handed_out(slot) {
                        self.seen.keep(old.0.surface, now);
                    }
                }
                ring.set_handle(slot, value);
            }
            *entry = Some(Sendable(Held { buffer, surface }));
        }

        // Clock edge (ADR-0004): pair the host clock with the master clock now, then
        // convert the sample's host-clock presentation time. A sample with no
        // presentation time is stamped as arrival. The estimate and the delivered
        // stamp move only on this publish path.
        // SAFETY: reading the timing of a valid sample buffer.
        let source = cm_time_nanos(unsafe { sample.presentation_time_stamp() });
        let timestamp = match source {
            Some(source) => {
                self.edge.observe(host, arrived);
                self.edge.to_master(source, arrived)
            }
            None => self.edge.deliver_arrival(arrived),
        };

        // While the switch is off the cell is left alone: `latest_frame` then reads
        // none, and a stale one carries another frame's time.
        if self.watch.mapping.load(Ordering::Acquire) {
            let mapping = self.mapping(timestamp, info.content, (width, height));
            if let Some(cell) = shared.mappings.get(slot) {
                cell.publish(mapping);
            }
        } else {
            self.geometry = None;
        }
        ring.publish(
            slot,
            FrameMeta::new(
                timestamp.as_nanos(),
                self.sequence,
                source.unwrap_or(0),
                width,
                height,
            ),
        );
        self.sequence += 1;
    }

    /// The picture mapping of a frame (switch on), once the watcher has read the
    /// target's frame. Never waits for the watcher's lock.
    fn mapping(
        &mut self,
        timestamp: Timestamp,
        content: Option<Content>,
        (width, height): (u32, u32),
    ) -> Option<PictureMapping> {
        match self.watch.geometry.try_lock() {
            Ok(geometry) => self.geometry = *geometry,
            Err(TryLockError::Poisoned(geometry)) => self.geometry = *geometry.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
        let geometry = self.geometry?;
        let (origin, scale) = geometry::picture_mapping(geometry.target, content, (width, height))?;
        Some(
            PictureMapping::new(timestamp, origin, scale, Size::new(width, height))
                .with_cover(geometry.cover),
        )
    }

    /// Reconfigures the stream when the target's size changed, so later frames are
    /// delivered at the new size (invariant 6) instead of scaled into the old one.
    fn follow_size(&mut self, native: (u32, u32)) {
        if self.last_native == Some(native) {
            return;
        }
        self.last_native = Some(native);
        let Some(stream) = self.stream.as_ref() else {
            return;
        };
        let mut config = lock(&self.config);
        let size = Size::new(native.0, native.1);
        if config.size == size {
            return;
        }
        config.size = size;
        // Sent under the lock, so updates from the cursor watcher keep their order.
        send_configuration(&stream.0, &config);
    }
}

struct OutputIvars {
    producer: Arc<Mutex<Producer>>,
    lost: Arc<AtomicBool>,
}

define_class!(
    // SAFETY:
    // - NSObject has no subclassing requirements.
    // - `RbsSckOutput` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "RbsSckOutput"]
    #[ivars = OutputIvars]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn stream_did_output(
            &self,
            _stream: &SCStream,
            sample: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            // A panic must not unwind into ScreenCaptureKit. The frame is dropped.
            catch_callback(|| {
                if kind == SCStreamOutputType::Screen {
                    // GCD queues do not always drain an autorelease pool per work item.
                    autoreleasepool(|_| lock(&self.ivars().producer).on_sample(sample));
                }
            });
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stream_did_stop(&self, _stream: &SCStream, _error: &NSError) {
            let lost = &self.ivars().lost;
            // A panic must not unwind into ScreenCaptureKit. The stream still counts
            // as stopped: that is the error status for this callback.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                lost.store(true, Ordering::Release);
            }))
            .is_err()
            {
                lost.store(true, Ordering::Release);
            }
        }
    }
);

impl Output {
    fn new(ivars: OutputIvars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ivars);
        // SAFETY: `init` of NSObject on a freshly allocated instance.
        unsafe { msg_send![super(this), init] }
    }
}

struct Active {
    stream: Sendable<Retained<SCStream>>,
    output: Sendable<Retained<Output>>,
    _queue: Sendable<DispatchRetained<DispatchQueue>>,
    producer: Arc<Mutex<Producer>>,
    consumer: Consumer<Shared>,
    shared: Arc<Shared>,
    lost: Arc<AtomicBool>,
    /// An application capture's process-exit watch (ADR-0212 decision 9).
    exit: Option<app::ExitWatch>,
}

struct SckSession {
    parsed: Parsed,
    config: Arc<Mutex<Config>>,
    /// The host's mapping switch (ADR-0165 decision 5).
    switch: Option<MappingSwitch>,
    /// Held while Active with a switch.
    registration: Option<MappingRegistration>,
    /// The watcher thread's state (cursor of window captures, picture mapping).
    watch: Arc<Watch>,
    /// The mapping of the frame `latest_frame` returned last.
    mapping: Option<PictureMapping>,
    clock: Arc<dyn Clock>,
    format: VideoFormat,
    active: Option<Active>,
    next_sequence: u64,
    last_timestamp: Option<Timestamp>,
    /// Counters of earlier Active periods.
    base: CaptureStats,
}

fn frame_interval(rate: Option<FrameRate>) -> CMTime {
    let per = rate.map_or(Duration::ZERO, FrameRate::frame_duration);
    CMTime {
        value: i64::try_from(per.as_nanos()).unwrap_or(i64::MAX),
        timescale: 1_000_000_000,
        flags: CMTimeFlags::Valid,
        epoch: 0,
    }
}

/// Sends `config` to a running stream without waiting for it to apply, so the caller
/// (the sample handler, the cursor watcher) never blocks. Callers hold the config lock
/// so updates reach ScreenCaptureKit in the order they were made.
fn send_configuration(stream: &SCStream, config: &Config) {
    let config = configuration(config);
    // SAFETY: a valid configuration; no completion handler.
    unsafe { stream.updateConfiguration_completionHandler(&config, None) };
}

fn configuration(config: &Config) -> Retained<SCStreamConfiguration> {
    let size = config.size;
    // SAFETY: a fresh configuration object, configured before use; the colour space
    // name is a framework constant.
    unsafe {
        let stream_config = SCStreamConfiguration::new();
        stream_config.setWidth(size.width as usize);
        stream_config.setHeight(size.height as usize);
        stream_config.setPixelFormat(PIXEL_FORMAT_BGRA);
        stream_config.setColorSpaceName(kCGColorSpaceSRGB);
        stream_config.setShowsCursor(config.cursor && !config.cursor_covered);
        stream_config.setQueueDepth(QUEUE_DEPTH as isize);
        stream_config.setMinimumFrameInterval(frame_interval(config.frame_rate));
        if config.application {
            // Only the app's windows, transparent elsewhere (ADR-0212 decision 10).
            // `setBackgroundColor` does not retain the colour, and `SCStream` copies
            // the configuration later, so the colour must outlive it: the system's
            // constant clear colour lives as long as the process. A colour created
            // here was freed when the call returned, and starting the stream crashed.
            if let Some(clear) = clear_color() {
                stream_config.setBackgroundColor(&clear);
            }
            if os_at_least(14, 0) {
                let shadows = config.options.window_shadows.unwrap_or(true);
                stream_config.setIgnoreShadowsDisplay(!shadows);
            }
        }
        stream_config
    }
}

impl SckSession {
    fn activate(&mut self) -> Result<Active, CaptureError> {
        let content = shareable_content()?;
        let (resolved, _) = resolve(&content, &self.parsed).ok_or(CaptureError::TargetNotFound)?;
        let filter = content_filter(&resolved, lock(&self.config).options.menu_bar);
        let window = match self.parsed {
            Parsed::Window(id) => Some(id),
            _ => None,
        };
        let config = {
            let mut config = lock(&self.config);
            config.cursor_covered = match window {
                Some(id) if config.cursor => cursor_covered(id),
                _ => false,
            };
            configuration(&config)
        };

        let shared = Arc::new(Shared {
            ring: Ring::new(&[0; RING_SLOTS]),
            slots: Mutex::new((0..RING_SLOTS).map(|_| None).collect()),
            mappings: (0..RING_SLOTS).map(|_| MappingCell::new()).collect(),
        });
        let lost = Arc::new(AtomicBool::new(false));
        let producer = Arc::new(Mutex::new(Producer {
            shared: Arc::clone(&shared),
            config: Arc::clone(&self.config),
            stream: None,
            last_native: None,
            lost: Arc::clone(&lost),
            seen: Seen::with_capacity(),
            sequence: self.next_sequence,
            clock: Arc::clone(&self.clock),
            edge: {
                let mut edge = EdgeClock::new(Duration::from_millis(100));
                if let Some(last) = self.last_timestamp {
                    edge.resume(last);
                }
                edge
            },
            stopped: false,
            watch: Arc::clone(&self.watch),
            geometry: None,
            skipped: Skipped::default(),
        }));
        let output = Output::new(OutputIvars {
            producer: Arc::clone(&producer),
            lost: Arc::clone(&lost),
        });
        let queue = DispatchQueue::new("org.rbs.capture.sck", None);
        let delegate = ProtocolObject::<dyn SCStreamDelegate>::from_ref(&*output);
        // SAFETY: the filter and configuration are valid; the delegate is retained by
        // `Active` for the life of the stream.
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(delegate),
            )
        };
        let sink = ProtocolObject::<dyn SCStreamOutput>::from_ref(&*output);
        // SAFETY: the output and queue outlive the stream's use of them (both are kept
        // in `Active` until `stop` removes the output).
        unsafe {
            stream.addStreamOutput_type_sampleHandlerQueue_error(
                sink,
                SCStreamOutputType::Screen,
                Some(&queue),
            )
        }
        .map_err(|e| ns_error(&e))?;
        // SAFETY: the completion block matches the documented signature.
        let started = wait_completion(|block| unsafe {
            stream.startCaptureWithCompletionHandler(Some(block))
        });
        if let Err(e) = started {
            // A late start would otherwise leave capture running with no owner.
            // SAFETY: stopping and removing what was started and added above.
            let _ = unsafe {
                stream.stopCaptureWithCompletionHandler(None);
                stream.removeStreamOutput_type_error(sink, SCStreamOutputType::Screen)
            };
            return Err(e);
        }
        let exit = match &resolved {
            Resolved::Application(_, apps) => {
                let pids: Vec<_> = apps
                    .iter()
                    // SAFETY: a plain property read of an immutable SCRunningApplication.
                    .map(|a| unsafe { a.processID() })
                    .collect();
                match app::ExitWatch::start(&pids, Arc::clone(&lost)) {
                    Ok(exit) => Some(exit),
                    Err(e) => {
                        // SAFETY: stopping and removing what was started and added above.
                        let _ = unsafe {
                            stream.stopCaptureWithCompletionHandler(None);
                            stream.removeStreamOutput_type_error(sink, SCStreamOutputType::Screen)
                        };
                        return Err(e);
                    }
                }
            }
            _ => None,
        };
        lock(&producer).stream = Some(Sendable(stream.clone()));
        // SAFETY: `shared`'s ring only ever names IOSurfaces of BGRA8 pixel buffers of
        // the published size, retained in `shared.slots` while their slot is referenced
        // (see the `LeaseOwner` impl); ScreenCaptureKit delivers complete frames only.
        let consumer = unsafe { Consumer::new(Arc::clone(&shared), self.format) };
        *lock(&self.watch.stream) = Some(Sendable(stream.clone()));
        Ok(Active {
            stream: Sendable(stream),
            output: Sendable(output),
            _queue: Sendable(queue),
            producer,
            consumer,
            shared,
            lost,
            exit,
        })
    }

    fn update_configuration(&self) -> Result<(), CaptureError> {
        let Some(active) = self.active.as_ref() else {
            return Ok(());
        };
        let config = configuration(&lock(&self.config));
        let stream = &active.stream.0;
        // SAFETY: a valid configuration and a completion block of the documented
        // signature.
        wait_completion(|block| unsafe {
            stream.updateConfiguration_completionHandler(&config, Some(block));
        })
    }
}

impl CaptureSession for SckSession {
    fn format(&self) -> VideoFormat {
        self.active
            .as_ref()
            .map_or(self.format, |a| a.consumer.format())
    }

    fn start(&mut self) -> Result<(), CaptureError> {
        if self.active.is_some() {
            return Ok(());
        }
        let active = self.activate()?;
        self.active = Some(active);
        let watch = &self.watch;
        watch.cursor.store(
            matches!(self.parsed, Parsed::Window(_)) && lock(&self.config).cursor,
            Ordering::SeqCst,
        );
        watch.active.store(true, Ordering::SeqCst);
        if let Some(switch) = &self.switch {
            // The callback only stores the state and, when it turns on, spawns the
            // watcher if none runs (no join, no wait); `stop` joins it (capture-port.md, picture mapping
            // rule 2).
            let weak: Weak<Watch> = Arc::downgrade(watch);
            self.registration = Some(switch.register(move |on| {
                if let Some(watch) = weak.upgrade() {
                    watch.mapping.store(on, Ordering::SeqCst);
                    if on {
                        watch.signal();
                    }
                }
            }));
        }
        watch.ensure();
        Ok(())
    }

    fn stop(&mut self) {
        // Unregister first, holding no lock the callback takes.
        self.registration = None;
        self.mapping = None;
        self.watch.mapping.store(false, Ordering::SeqCst);
        self.watch.stop();
        let Some(mut active) = self.active.take() else {
            return;
        };
        // Joins the exit watch's thread; it holds no lock of the session.
        active.exit = None;
        let stream = &active.stream.0;
        // SAFETY: a completion block of the documented signature.
        let _ = wait_completion(|block| unsafe {
            stream.stopCaptureWithCompletionHandler(Some(block));
        });
        let sink = ProtocolObject::<dyn SCStreamOutput>::from_ref(&*active.output.0);
        // SAFETY: removing the output added in `activate`.
        let _ = unsafe { stream.removeStreamOutput_type_error(sink, SCStreamOutputType::Screen) };
        let (seen, skipped) = {
            // Waits for a handler that is still running, then makes later ones no-ops.
            let mut producer = lock(&active.producer);
            producer.stopped = true;
            producer.stream = None;
            self.next_sequence = producer.sequence;
            self.last_timestamp = producer.edge.last();
            let seen = std::mem::replace(
                &mut producer.seen,
                Seen {
                    entries: Vec::new(),
                },
            );
            (seen, std::mem::take(&mut producer.skipped))
        };
        let ring = &active.shared.ring;
        let waiting = ring.clear();
        self.base.delivered += active.consumer.delivered();
        self.base.dropped += ring.dropped() + u64::from(waiting);
        // Stop is a cold path: the peak tells a device run how many slots the
        // session needed (perf audit C-11/C-12).
        rbs_core::info!(
            rbs_core::log::Area::Capture,
            "capture stopped ({ADAPTER_ID}, peak {} of {} slots in use, {} dropped)",
            ring.peak_busy(),
            ring.len(),
            ring.dropped()
        );
        log_skipped(&skipped, active.consumer.delivered());
        self.format = active.consumer.format();
        // Pixel buffers nobody took a frame of never left the adapter: give them back
        // now. The rest stay in the graveyard while frames reference them and for the
        // grace after that.
        let bytes = {
            let mut slots = lock(&active.shared.slots);
            let mut bytes = 0u64;
            for (slot, entry) in slots.iter_mut().enumerate() {
                if ring.is_free(slot) && !ring.handed_out(slot) {
                    *entry = None;
                } else if let Some(held) = entry.as_ref() {
                    let w = CVPixelBufferGetWidth(&held.0.buffer) as u64;
                    let h = CVPixelBufferGetHeight(&held.0.buffer) as u64;
                    bytes += w * h * 4;
                }
            }
            bytes
        };
        GRAVEYARD.bury(Box::new(RingGrave {
            shared: Arc::clone(&active.shared),
            _seen: seen,
            bytes,
        }));
    }

    fn latest_frame(&mut self) -> Result<Option<rbs_core::media::VideoFrame>, CaptureError> {
        let Some(active) = self.active.as_mut() else {
            return Ok(None);
        };
        if active.lost.load(Ordering::Acquire) {
            return Err(CaptureError::TargetLost);
        }
        let frame = active.consumer.next();
        if let Some(frame) = frame.as_ref() {
            // The frame holds its slot, so the producer does not rewrite this cell. A
            // mapping written before the switch last went off belongs to another frame.
            self.mapping = if self.watch.mapping.load(Ordering::Acquire) {
                active
                    .consumer
                    .last_slot()
                    .and_then(|slot| active.shared.mappings.get(slot))
                    .and_then(MappingCell::get)
                    .filter(|m| m.frame_time == frame.timestamp())
            } else {
                None
            };
        }
        Ok(frame)
    }

    fn latest_mapping(&self) -> Option<PictureMapping> {
        // The frame's origin and scale with the newest covered test: no new frame
        // arrives while a window's content stands still (capture-port.md rule 4).
        self.mapping
            .filter(|_| self.active.is_some() && self.watch.mapping.load(Ordering::Acquire))
            .map(|m| m.with_cover(self.watch.cover()))
    }

    fn stats(&self) -> CaptureStats {
        let mut stats = self.base;
        if let Some(active) = self.active.as_ref() {
            stats.delivered += active.consumer.delivered();
            stats.dropped += active.shared.ring.dropped();
        }
        stats
    }

    fn reconfigure(&mut self, change: CaptureChange) -> Result<(), CaptureError> {
        match change {
            CaptureChange::Cursor(on) => {
                {
                    let mut config = lock(&self.config);
                    config.cursor = on;
                    config.cursor_covered = false;
                }
                if matches!(self.parsed, Parsed::Window(_)) {
                    // A watcher with nothing left to do ends within one poll.
                    self.watch.cursor.store(on, Ordering::SeqCst);
                    self.watch.ensure();
                }
                self.update_configuration()
            }
            CaptureChange::FrameRate(rate) => {
                lock(&self.config).frame_rate = Some(rate);
                self.update_configuration()
            }
            _ => Err(CaptureError::Unsupported("change not supported")),
        }
    }
}

impl Drop for SckSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod main_display_tests {

    use super::main_display_reading;

    #[test]
    fn scale_ratio_is_pixel_width_over_point_width() {
        let (width, height, scale) =
            main_display_reading(Some((3024, 1964)), Some(1512)).expect("pixel size");
        assert_eq!((width, height), (3024, 1964));
        assert_eq!(scale.expect("scale").percent(), 200);

        let full = main_display_reading(Some((1920, 1080)), Some(1920)).expect("pixel size");
        assert_eq!(full.0, 1920);
        assert_eq!(full.1, 1080);
        assert_eq!(full.2.expect("scale").percent(), 100);

        // A missing mode, or a pixel side of 0, has no reading.
        assert!(main_display_reading(None, Some(1512)).is_none());
        assert!(main_display_reading(Some((0, 1080)), Some(1920)).is_none());
        assert!(main_display_reading(Some((1920, 0)), Some(1920)).is_none());
        // A point width of 0 keeps the framebuffer and drops the scale.
        let missing_points = main_display_reading(Some((1920, 1080)), None).expect("pixel size");
        assert_eq!((missing_points.0, missing_points.1), (1920, 1080));
        assert!(missing_points.2.is_none());
        let zero_points = main_display_reading(Some((1920, 1080)), Some(0)).expect("pixel size");
        assert!(zero_points.2.is_none());
    }
}

#[cfg(test)]
mod skipped_tests {
    use super::*;

    #[test]
    fn fourcc_prints_as_text_or_hex() {
        assert_eq!(fourcc_text(PIXEL_FORMAT_BGRA), "BGRA");
        assert_eq!(fourcc_text(u32::from_be_bytes(*b"420v")), "420v");
        assert_eq!(fourcc_text(0x0000_0020), "0x00000020");
    }

    /// Regression (macOS 12.7.6, #14): when no sample reached the handler, every
    /// counter was zero and the summary was suppressed, so a black preview left no
    /// line in the log.
    #[test]
    fn a_run_without_any_sample_is_a_warning() {
        let (warn, line) = skipped_line(&Skipped::default(), 0).expect("a line");
        assert!(warn);
        assert!(line.contains("no sample"), "{line}");
        // Frames delivered and nothing skipped: nothing to say.
        assert!(skipped_line(&Skipped::default(), 10).is_none());
        // Only idle samples while frames arrive: a debug line.
        let idle = Skipped {
            not_complete: 3,
            ..Skipped::default()
        };
        assert_eq!(skipped_line(&idle, 10).map(|l| l.0), Some(false));
        assert_eq!(skipped_line(&idle, 0).map(|l| l.0), Some(true));
        // Another pixel format is always a warning, with its FourCC.
        let other = Skipped {
            other_format: 1,
            last_format: u32::from_be_bytes(*b"420v"),
            ..Skipped::default()
        };
        let (warn, line) = skipped_line(&other, 10).expect("a line");
        assert!(warn);
        assert!(line.contains("420v"), "{line}");
    }

    #[test]
    fn skipped_total_counts_every_reason() {
        let skipped = Skipped {
            no_info: 1,
            not_complete: 2,
            no_image: 3,
            other_format: 4,
            last_format: PIXEL_FORMAT_BGRA,
            no_surface: 5,
        };
        assert_eq!(skipped.total(), 15);
        assert_eq!(Skipped::default().total(), 0);
    }
}

#[cfg(test)]
mod callback_tests {
    use super::*;

    #[test]
    fn completion_block_contains_a_panic() {
        let (tx, rx) = mpsc::sync_channel(1);
        let block = completion_block(tx);
        COMPLETION_PANIC.store(true, Ordering::Relaxed);
        block.call((std::ptr::null_mut(),));
        assert!(rx.try_recv().is_err());
        assert!(!COMPLETION_PANIC.load(Ordering::Relaxed));
        block.call((std::ptr::null_mut(),));
        assert!(matches!(rx.try_recv(), Ok(Ok(()))));
    }
}

#[cfg(test)]
mod configuration_tests {

    use super::*;

    /// Regression (2026-12-03): an application capture crashed in `SCStream` init
    /// (`CGColorCreateCopy` on a freed colour) because the background colour given to
    /// the unretaining setter was dropped at once. The configuration's colour must stay
    /// valid after the call that set it, through a copy as `SCStream` makes.
    #[test]
    fn an_application_configuration_keeps_a_valid_clear_background() {
        let config = Config {
            cursor: true,
            cursor_covered: false,
            frame_rate: None,
            size: Size::new(640, 360),
            application: true,
            options: CaptureOptions::default(),
        };
        for _ in 0..3 {
            let stream_config = configuration(&config);
            // Churn the allocator so a freed colour's memory is reused.
            let churn: Vec<_> = (0..64)
                .map(|i| CGColor::new_generic_gray(f64::from(i) / 64.0, 1.0))
                .collect();
            // `SCStreamConfiguration` conforms to NSCopying from macOS 13; on macOS 12
            // `copy` aborts with an unrecognized `copyWithZone:` (macOS 12.7.6, #16), so
            // there the configuration itself must keep the colour.
            let copy: Retained<SCStreamConfiguration> =
                if stream_config.respondsToSelector(objc2::sel!(copyWithZone:)) {
                    // SAFETY: the object implements `copyWithZone:`; `copy` returns an
                    // owned object (the `copy` method family).
                    unsafe { msg_send![&*stream_config, copy] }
                } else {
                    stream_config.clone()
                };
            // SAFETY: the copy keeps its colour, as `SCStream` init relies on.
            let background = unsafe { copy.backgroundColor() };
            assert_eq!(CGColor::alpha(Some(&*background)), 0.0);
            drop(churn);
        }
    }
}
