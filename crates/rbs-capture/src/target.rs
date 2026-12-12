//! Capture targets: displays, windows and cameras.

use std::fmt;

use rbs_core::media::{PixelFormat, Size};
use rbs_core::timing::FrameRate;

use crate::framebuffer::DisplayScale;

/// What kind of thing a capture target is.
///
/// Non-exhaustive: more kinds may be added in a minor version (`Application`,
/// ADR-0212).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetKind {
    /// A whole display (monitor).
    Display,
    /// A single top-level window.
    Window,
    /// A camera or other video input device.
    Camera,
    /// The windows of one application on one display, with its menus and pop-ups,
    /// other applications left out, at the display's size (ADR-0212).
    Application,
}

impl TargetKind {
    /// All kinds known to this version, in a fixed order.
    pub const ALL: [TargetKind; 4] = [
        TargetKind::Display,
        TargetKind::Window,
        TargetKind::Camera,
        TargetKind::Application,
    ];

    /// The symbol used in capability sets (`display`, `window`, `camera`,
    /// `application`).
    pub const fn as_str(self) -> &'static str {
        match self {
            TargetKind::Display => "display",
            TargetKind::Window => "window",
            TargetKind::Camera => "camera",
            TargetKind::Application => "application",
        }
    }
}

impl fmt::Display for TargetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An opaque, adapter-defined target id.
///
/// Stable for the lifetime of the target. For displays and cameras it should also be
/// stable across restarts where the OS allows it, because scenes store it. Targets
/// chosen through [`CaptureFactory::pick`](crate::CaptureFactory::pick) carry the OS
/// restore token in the id (for example the PipeWire portal restore token), so a scene
/// can reopen them without showing the picker again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TargetId(String);

impl TargetId {
    /// Creates an id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TargetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One uncompressed mode a camera can deliver.
///
/// Compressed camera modes (MJPEG, H.264) are out of scope of this version of the
/// port; see the spec.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraMode {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Native pixel format of the mode.
    pub pixel_format: PixelFormat,
    /// Lowest frame rate of the mode.
    pub min_frame_rate: FrameRate,
    /// Highest frame rate of the mode.
    pub max_frame_rate: FrameRate,
}

impl CameraMode {
    /// A mode with one fixed frame rate.
    pub const fn fixed(
        width: u32,
        height: u32,
        pixel_format: PixelFormat,
        rate: FrameRate,
    ) -> Self {
        Self {
            width,
            height,
            pixel_format,
            min_frame_rate: rate,
            max_frame_rate: rate,
        }
    }

    /// A mode with a range of frame rates.
    pub const fn ranged(
        width: u32,
        height: u32,
        pixel_format: PixelFormat,
        min_frame_rate: FrameRate,
        max_frame_rate: FrameRate,
    ) -> Self {
        Self {
            width,
            height,
            pixel_format,
            min_frame_rate,
            max_frame_rate,
        }
    }
}

/// A target that can be captured, as returned by
/// [`CaptureFactory::enumerate`](crate::CaptureFactory::enumerate) or
/// [`CaptureFactory::pick`](crate::CaptureFactory::pick).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureTarget {
    /// Id to pass back in a [`CaptureRequest`](crate::CaptureRequest).
    pub id: TargetId,
    /// What the target is.
    pub kind: TargetKind,
    /// Human readable name: monitor name, window title, camera model.
    pub name: String,
    /// Native size in pixels when known (displays and windows).
    ///
    /// For a display this is the framebuffer in physical pixels. It is not multiplied
    /// by [`Self::scale`] (ADR-0102 decision 8).
    pub size: Option<(u32, u32)>,
    /// OS pixels per logical point of a display, when the adapter read it.
    /// `None` for windows, cameras and displays whose scale was not read.
    /// The canvas size is [`Self::size`], not this ratio.
    pub scale: Option<DisplayScale>,
    /// Supported modes for cameras; empty for displays and windows.
    pub modes: Vec<CameraMode>,
    /// Name of the application that owns the window, when the OS tells it
    /// (`None` for displays, cameras and adapters that cannot know). Only for
    /// grouping and display; hosts never branch on its value (P3).
    pub app: Option<String>,
    /// A device of another kind that belongs with this target, when the adapter can
    /// tell (a camera's built-in microphone). `None` when unknown. See [`RelatedDevice`].
    pub related: Option<RelatedDevice>,
    /// The display's work area in the same pixels as [`Self::size`] (ADR-0104).
    /// `None` for windows, cameras, and displays whose adapter cannot report one
    /// (the PipeWire portal, and any adapter that has not read it).
    pub work_rect: Option<WorkRect>,
    /// Where a window is now, when the adapter can tell (ADR-0212). A snapshot taken
    /// by `enumerate`; `None` for other kinds and adapters that cannot tell.
    pub presence: Option<Presence>,
    /// The display target an application target's picture is from (ADR-0212). `None`
    /// for other kinds.
    pub display: Option<TargetId>,
}

/// Where a listed window is when `enumerate` ran (ADR-0212). The picker shows a badge
/// for the last two; nothing else branches on it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Presence {
    /// On the desktop shown now.
    Shown,
    /// In full screen on a desktop (Space) that is not shown. Its picture is live
    /// only while that desktop is shown.
    FullScreenElsewhere,
    /// Not shown now: on another desktop, of a hidden application or minimised.
    NotShown,
}

impl Presence {
    /// The symbol used by the control API (`shown`, `full_screen`, `not_shown`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Presence::Shown => "shown",
            Presence::FullScreenElsewhere => "full_screen",
            Presence::NotShown => "not_shown",
        }
    }
}

/// A display's work area, origin at the top-left of the capture framebuffer (ADR-0104).
///
/// Pixels, not points. Optional: an adapter that cannot read it leaves the field
/// absent, and "Reset to system" is then a no-op.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkRect {
    /// Left edge, in framebuffer pixels.
    pub x: u32,
    /// Top edge, in framebuffer pixels.
    pub y: u32,
    /// Width in framebuffer pixels.
    pub width: u32,
    /// Height in framebuffer pixels.
    pub height: u32,
}

/// Maps a monitor rectangle and its work area onto a capture framebuffer.
///
/// `monitor` and `work` are `(left, top, right, bottom)` in one coordinate space
/// (Windows `rcMonitor` / `rcWork`, or points before scaling). `framebuffer` is
/// the capture size in pixels. When the monitor rectangle's size differs from the
/// framebuffer, the work area is scaled into it. `None` when either rectangle is
/// empty or the work area does not sit inside the monitor.
pub fn work_rect_in_framebuffer(
    framebuffer: (u32, u32),
    monitor: (i32, i32, i32, i32),
    work: (i32, i32, i32, i32),
) -> Option<WorkRect> {
    let inside =
        work.0 >= monitor.0 && work.1 >= monitor.1 && work.2 <= monitor.2 && work.3 <= monitor.3;
    if !inside {
        return None;
    }
    desktop_rect_in_framebuffer(framebuffer, monitor, work)
}

/// Maps any desktop rectangle onto a display's capture framebuffer (ADR-0210).
///
/// `monitor` and `rect` are `(left, top, right, bottom)` in one coordinate space
/// (global points or physical pixels; a monitor above or left of the main one has
/// negative values). The rectangle is clipped to the monitor first, then each axis
/// is mapped by framebuffer size over monitor size, the start rounded down and the
/// end up, so a mapped edge never cuts into the window. `None` when the framebuffer
/// or the monitor is empty, or nothing of `rect` is left after clipping.
pub fn desktop_rect_in_framebuffer(
    framebuffer: (u32, u32),
    monitor: (i32, i32, i32, i32),
    rect: (i32, i32, i32, i32),
) -> Option<WorkRect> {
    let (fw, fh) = framebuffer;
    if fw == 0 || fh == 0 {
        return None;
    }
    let mon_w = i64::from(monitor.2) - i64::from(monitor.0);
    let mon_h = i64::from(monitor.3) - i64::from(monitor.1);
    if mon_w <= 0 || mon_h <= 0 {
        return None;
    }
    let left = i64::from(rect.0.max(monitor.0)) - i64::from(monitor.0);
    let top = i64::from(rect.1.max(monitor.1)) - i64::from(monitor.1);
    let right = i64::from(rect.2.min(monitor.2)) - i64::from(monitor.0);
    let bottom = i64::from(rect.3.min(monitor.3)) - i64::from(monitor.1);
    if right <= left || bottom <= top {
        return None;
    }
    let down = |value: i64, span: i64, pixels: u32| -> Option<u32> {
        u32::try_from(value.checked_mul(i64::from(pixels))? / span).ok()
    };
    let up = |value: i64, span: i64, pixels: u32| -> Option<u32> {
        let scaled = value.checked_mul(i64::from(pixels))?;
        u32::try_from((scaled + span - 1) / span).ok()
    };
    let x0 = down(left, mon_w, fw)?;
    let y0 = down(top, mon_h, fh)?;
    let x1 = up(right, mon_w, fw)?.min(fw);
    let y1 = up(bottom, mon_h, fh)?.min(fh);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(WorkRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// One window on a display, for cropping the display to it (ADR-0210).
///
/// `rect` is in framebuffer pixels of the display's capture picture, clipped to it.
/// Window titles are for the UI only: adapters neither log nor store them.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowArea {
    /// The application's name.
    pub app: String,
    /// The window's title.
    pub title: String,
    /// The window's frame now, in framebuffer pixels (same space as [`WorkRect`]).
    pub rect: WorkRect,
}

impl WindowArea {
    /// A window.
    pub fn new(app: impl Into<String>, title: impl Into<String>, rect: WorkRect) -> Self {
        Self {
            app: app.into(),
            title: title.into(),
            rect,
        }
    }
}

/// The windows on one display, front to back, and the picture size their rectangles
/// are relative to (ADR-0210).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowAreas {
    /// The framebuffer size the rectangles are mapped into.
    pub picture: (u32, u32),
    /// The windows.
    pub areas: Vec<WindowArea>,
}

impl WindowAreas {
    /// A list.
    pub fn new(picture: (u32, u32), areas: Vec<WindowArea>) -> Self {
        Self { picture, areas }
    }
}

/// The kind of a [`RelatedDevice`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelatedKind {
    /// An audio input device.
    Audio,
}

/// A hint that a capture target has a companion device (ADR-0096, decision 5).
///
/// `id` is opaque: it is an id the audio adapter of the same platform can resolve to
/// one of its input devices. Hosts only pass it on; they never parse it or branch on
/// vendor or model names (P3). If the audio adapter cannot resolve it, the suggestion
/// is not shown.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedDevice {
    /// What kind of device it is.
    pub kind: RelatedKind,
    /// Opaque id the audio adapter can resolve.
    pub id: String,
}

impl RelatedDevice {
    /// An audio input device with the given opaque id.
    pub fn audio(id: impl Into<String>) -> Self {
        Self {
            kind: RelatedKind::Audio,
            id: id.into(),
        }
    }
}

impl CaptureTarget {
    /// A target with no known size and no modes.
    pub fn new(id: TargetId, kind: TargetKind, name: impl Into<String>) -> Self {
        Self {
            id,
            kind,
            name: name.into(),
            size: None,
            scale: None,
            modes: Vec::new(),
            app: None,
            related: None,
            work_rect: None,
            presence: None,
            display: None,
        }
    }

    /// Sets the OS scale of a display. The pixel size is unchanged.
    pub fn with_scale(mut self, scale: DisplayScale) -> Self {
        self.scale = Some(scale);
        self
    }

    /// Sets the related device.
    pub fn with_related(mut self, related: RelatedDevice) -> Self {
        self.related = Some(related);
        self
    }

    /// Sets the native size.
    pub fn with_size(mut self, width: u32, height: u32) -> Self {
        self.size = Some((width, height));
        self
    }

    /// Sets the name of the owning application.
    pub fn with_app(mut self, app: impl Into<String>) -> Self {
        self.app = Some(app.into());
        self
    }

    /// Sets the camera modes.
    pub fn with_modes(mut self, modes: Vec<CameraMode>) -> Self {
        self.modes = modes;
        self
    }

    /// Sets the display work area. `None` clears it.
    pub fn with_work_rect(mut self, work: Option<WorkRect>) -> Self {
        self.work_rect = work;
        self
    }

    /// Sets where a window is now (ADR-0212).
    pub fn with_presence(mut self, presence: Presence) -> Self {
        self.presence = Some(presence);
        self
    }

    /// Sets the display an application target's picture is from (ADR-0212).
    pub fn with_display(mut self, display: TargetId) -> Self {
        self.display = Some(display);
        self
    }
}

/// Whether the application may capture a kind of target.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// Capture is allowed (or the OS has no permission model for it).
    Granted,
    /// The user or a policy refused it. Only the user can change this, in OS settings.
    Denied,
    /// The user has not been asked yet; [`CaptureFactory::request_permission`] will ask.
    ///
    /// [`CaptureFactory::request_permission`]: crate::CaptureFactory::request_permission
    NotDetermined,
    /// The OS or an administrator forbids it and the user cannot change it (macOS
    /// parental controls or device management, a Windows policy). ADR-0141.
    Restricted,
    /// The OS has a permission for this kind but no way to read it before use; it asks
    /// the first time the kind is captured. ADR-0141.
    Unknown,
}

/// The largest thumbnail an adapter may return, in pixels (about 80 KiB of RGBA8).
pub const THUMBNAIL_MAX: Size = Size {
    width: 192,
    height: 108,
};

/// Longest side of a region-section grab, in pixels (ADR-0103 decision 4).
///
/// This is not [`THUMBNAIL_MAX`]. A region preview is a separate grab.
pub const REGION_GRAB_LONG: u32 = 960;

/// A small owned RGBA8 picture of a target, for browsing a list (never on the frame path).
///
/// A bounded exception to P4: it is one picture on request, at most [`THUMBNAIL_MAX`],
/// and is never stored or sent anywhere. The fields are private so the size always
/// matches the bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    size: Size,
    rgba: Vec<u8>,
}

impl Thumbnail {
    /// Builds a thumbnail, or `None` if the size is zero, larger than [`THUMBNAIL_MAX`]
    /// or does not match the length of `rgba` (`width * height * 4` bytes, sRGB RGBA8,
    /// straight alpha, rows top to bottom, no padding).
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Thumbnail> {
        let len = u64::from(width) * u64::from(height) * 4;
        let ok = width > 0
            && height > 0
            && width <= THUMBNAIL_MAX.width
            && height <= THUMBNAIL_MAX.height;
        (ok && len == rgba.len() as u64).then_some(Thumbnail {
            size: Size { width, height },
            rgba,
        })
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.size.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.size.height
    }

    /// The pixels, `width * height * 4` bytes.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// The pixels, by value.
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }
}

/// One owned RGBA8 picture for the source Region section (ADR-0103 decision 4).
///
/// Not a thumbnail: the long side is at most [`REGION_GRAB_LONG`], and
/// [`THUMBNAIL_MAX`] does not apply. UI-only; adapters do not log or store it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionGrab {
    size: Size,
    rgba: Vec<u8>,
}

impl RegionGrab {
    /// Builds a grab, or `None` if the size is zero, the long side is over
    /// [`REGION_GRAB_LONG`], or `rgba` is not `width * height * 4` bytes.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<RegionGrab> {
        let len = u64::from(width) * u64::from(height) * 4;
        let ok = width > 0 && height > 0 && width.max(height) <= REGION_GRAB_LONG;
        (ok && len == rgba.len() as u64).then_some(RegionGrab {
            size: Size { width, height },
            rgba,
        })
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.size.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.size.height
    }

    /// The pixels, `width * height * 4` bytes.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// The pixels, by value.
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }
}

#[cfg(test)]
mod thumbnail_tests {
    use super::*;

    #[test]
    fn a_thumbnail_is_bounded_and_exact() {
        assert!(Thumbnail::new(2, 1, vec![0; 8]).is_some());
        assert!(Thumbnail::new(2, 1, vec![0; 7]).is_none());
        assert!(Thumbnail::new(0, 1, vec![]).is_none());
        assert!(Thumbnail::new(193, 1, vec![0; 193 * 4]).is_none());
        assert!(Thumbnail::new(1, 109, vec![0; 109 * 4]).is_none());
        assert!(Thumbnail::new(1, 108, vec![0; 108 * 4]).is_some());
        assert!(Thumbnail::new(192, 108, vec![0; 192 * 108 * 4]).is_some());
    }

    #[test]
    fn a_region_grab_allows_a_longer_side_than_a_thumbnail() {
        assert!(RegionGrab::new(960, 540, vec![0; 960 * 540 * 4]).is_some());
        assert!(RegionGrab::new(961, 1, vec![0; 961 * 4]).is_none());
        assert!(RegionGrab::new(192, 108, vec![0; 192 * 108 * 4]).is_some());
        assert!(Thumbnail::new(960, 540, vec![0; 960 * 540 * 4]).is_none());
    }

    #[test]
    fn a_work_area_scales_into_the_framebuffer() {
        let same = work_rect_in_framebuffer((1920, 1080), (0, 0, 1920, 1080), (0, 40, 1920, 1080));
        assert_eq!(
            same,
            Some(WorkRect {
                x: 0,
                y: 40,
                width: 1920,
                height: 1040,
            })
        );
        // Points on a 2x framebuffer become physical pixels.
        let hidpi = work_rect_in_framebuffer((3840, 2160), (0, 0, 1920, 1080), (0, 40, 1920, 1040));
        assert_eq!(
            hidpi,
            Some(WorkRect {
                x: 0,
                y: 80,
                width: 3840,
                height: 2000,
            })
        );
        assert!(
            work_rect_in_framebuffer((0, 1080), (0, 0, 1920, 1080), (0, 0, 1920, 1080)).is_none()
        );
    }

    #[test]
    fn a_desktop_rect_is_clipped_then_mapped() {
        let fb = (3840, 2160);
        let mon = (0, 0, 1920, 1080);
        // 200 % scale: a window half off the right edge keeps its visible half.
        let r = desktop_rect_in_framebuffer(fb, mon, (1820, 100, 2020, 300)).unwrap();
        assert_eq!((r.x, r.y, r.width, r.height), (3640, 200, 200, 400));
        // No overlap, and a window beyond the display.
        assert!(desktop_rect_in_framebuffer(fb, mon, (1920, 0, 2500, 100)).is_none());
        // Larger than the display: the whole display.
        let r = desktop_rect_in_framebuffer(fb, mon, (-50, -50, 5000, 5000)).unwrap();
        assert_eq!((r.x, r.y, r.width, r.height), (0, 0, 3840, 2160));
    }

    #[test]
    fn a_second_display_with_negative_origin_maps_from_its_own_corner() {
        // A display left of and above the main one, at 125 % (physical 1:1 pixels).
        let mon = (-2400, -300, 0, 1140);
        let r = desktop_rect_in_framebuffer((2400, 1440), mon, (-2300, -200, -1300, 400)).unwrap();
        assert_eq!((r.x, r.y, r.width, r.height), (100, 100, 1000, 600));
        // A window across the two displays is its part on this one.
        let r = desktop_rect_in_framebuffer((2400, 1440), mon, (-100, 0, 500, 100)).unwrap();
        assert_eq!((r.x, r.width), (2300, 100));
    }

    #[test]
    fn fractional_scale_rounds_outward() {
        // 150 %: 1920x1080 points onto 2880x1620 pixels; odd edges never cut the window.
        let r =
            desktop_rect_in_framebuffer((2880, 1620), (0, 0, 1920, 1080), (1, 1, 3, 3)).unwrap();
        assert_eq!((r.x, r.y), (1, 1));
        assert!(r.x + r.width >= 4 && r.y + r.height >= 4);
    }
}
