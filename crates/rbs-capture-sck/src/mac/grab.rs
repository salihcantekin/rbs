//! Screenshots of a target: thumbnails (ADR-0077 decision 3a) and Region grabs
//! (ADR-0103), through `SCScreenshotManager` (macOS 14).

#[allow(clippy::wildcard_imports)]
use super::*;
/// How long a thumbnail grab may take in all (capture-port.md, `thumbnail`).
const THUMBNAIL_TIMEOUT: Duration = Duration::from_millis(1000);

/// The budget while no screenshot has answered in this process yet. On macOS 26 the
/// first `SCScreenshotManager` grab of a process takes 1.25 to 1.6 s (M4 Pro, macOS
/// 26.7.1, 2026-11-22) and later ones 90 to 185 ms, so with the warm budget the first
/// thumbnail and Region preview of every session failed (capture-port.md, ScreenCaptureKit).
const THUMBNAIL_COLD_TIMEOUT: Duration = Duration::from_millis(3000);

/// A screenshot has answered in this process: later grabs get the warm budget.
static SCREENSHOT_WARM: AtomicBool = AtomicBool::new(false);

/// The whole-grab budget: [`THUMBNAIL_COLD_TIMEOUT`] until the first screenshot of
/// the process answers, then [`THUMBNAIL_TIMEOUT`].
fn grab_budget() -> Duration {
    if SCREENSHOT_WARM.load(Ordering::Acquire) {
        THUMBNAIL_TIMEOUT
    } else {
        THUMBNAIL_COLD_TIMEOUT
    }
}

/// `SCScreenshotManager` appeared in macOS 14; the class is looked up by name so an
/// older system gets `Unsupported` instead of a missing-class panic.
fn screenshots_available() -> bool {
    AnyClass::get(c"SCScreenshotManager").is_some()
}

/// A failure of the grab that is not the caller's fault: the picture may work later.
fn grab_failed() -> CaptureError {
    CaptureError::Backend {
        domain: ErrorDomain::Library,
        code: 2,
        recoverable: true,
    }
}

/// The size a `width` x `height` picture is scaled to so it fits in `max`, keeping the
/// aspect, never upscaling, at least 1 x 1. `None` if any input is zero.
fn fit_size(width: u32, height: u32, max: Size) -> Option<(u32, u32)> {
    if width == 0 || height == 0 || max.width == 0 || max.height == 0 {
        return None;
    }
    let scale = (f64::from(max.width) / f64::from(width))
        .min(f64::from(max.height) / f64::from(height))
        .min(1.0);
    let scaled = |v: u32, cap: u32| ((f64::from(v) * scale).round() as u32).clamp(1, cap);
    Some((scaled(width, max.width), scaled(height, max.height)))
}

/// Converts premultiplied RGBA8 to straight alpha in place.
fn unpremultiply(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a == 0 {
            px[..3].fill(0);
        } else if a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// Draws `image` scaled into a new `width` x `height` sRGB RGBA8 bitmap, straight alpha.
fn image_to_rgba(
    image: &objc2_core_graphics::CGImage,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, CaptureError> {
    let (w, h) = (width as usize, height as usize);
    // SAFETY: `kCGColorSpaceSRGB` is an immutable framework constant.
    let space =
        CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).ok_or_else(grab_failed)?;
    let mut rgba = vec![0u8; w * h * 4];
    // SAFETY: `rgba` holds exactly `h` rows of `w * 4` bytes, matching the width,
    // height, bytes-per-row, 8 bits per component and premultiplied-RGBA layout passed
    // here, and it outlives the context, which is dropped before `rgba` is read or moved.
    let context = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            w,
            h,
            8,
            w * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .ok_or_else(grab_failed)?;
    CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
    let rect = CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(width.into(), height.into()),
    );
    CGContext::draw_image(Some(&context), rect, Some(image));
    drop(context);
    unpremultiply(&mut rgba);
    Ok(rgba)
}

/// One frame of a display or window as a small sRGB picture (ADR-0077 decision 3a).
/// No stream is started and nothing outlives the call; the screenshot API shows no
/// capture border or indicator.
pub(super) fn grab_thumbnail(target: &TargetId, max: Size) -> Result<Thumbnail, CaptureError> {
    let max = Size::new(
        max.width.min(THUMBNAIL_MAX.width),
        max.height.min(THUMBNAIL_MAX.height),
    );
    let (width, height, rgba) = grab_rgba(target, max, "thumbnail needs macOS 14")?;
    Thumbnail::new(width, height, rgba).ok_or_else(grab_failed)
}

/// Region-section grab (ADR-0103): the same screenshot as a thumbnail, long side ≤ 960.
pub(super) fn grab_region(target: &TargetId, max_long: u32) -> Result<RegionGrab, CaptureError> {
    if max_long == 0 {
        return Err(CaptureError::FormatUnsupported);
    }
    let side = max_long.min(REGION_GRAB_LONG);
    let (width, height, rgba) =
        grab_rgba(target, Size::new(side, side), "region_grab needs macOS 14")?;
    RegionGrab::new(width, height, rgba).ok_or_else(grab_failed)
}

/// One screenshot scaled to fit in `max`. `unsupported` is the message when the
/// screenshot API is missing (macOS older than 14).
fn grab_rgba(
    target: &TargetId,
    max: Size,
    unsupported: &'static str,
) -> Result<(u32, u32, Vec<u8>), CaptureError> {
    let started = Instant::now();
    let parsed = parse(target).ok_or(CaptureError::TargetNotFound)?;
    if max.width == 0 || max.height == 0 {
        return Err(CaptureError::FormatUnsupported);
    }
    if !screenshots_available() {
        return Err(CaptureError::Unsupported(unsupported));
    }
    if !permission_granted() {
        return Err(CaptureError::PermissionNotDetermined);
    }
    // Backend failures of a grab are recoverable: the next try may find a frame.
    let budget = grab_budget();
    let content = shareable_content_within(budget).map_err(|e| match e {
        CaptureError::Backend { .. } => grab_failed(),
        other => other,
    })?;
    let (resolved, native) = resolve(&content, &parsed).ok_or(CaptureError::TargetNotFound)?;
    let (width, height) = fit_size(native.0, native.1, max).ok_or_else(grab_failed)?;
    autoreleasepool(|_| {
        // SAFETY: filters built from objects of the current shareable content; the
        // configuration is fresh and configured before use; the colour space name and
        // pixel format are framework constants. `SCScreenshotManager` (macOS 14) is
        // looked up by class name before this point, so older systems never reach it.
        let (filter, config) = unsafe {
            let filter = content_filter(&resolved, None);
            let config = SCStreamConfiguration::new();
            config.setWidth(width as usize);
            config.setHeight(height as usize);
            config.setPixelFormat(PIXEL_FORMAT_BGRA);
            config.setColorSpaceName(kCGColorSpaceSRGB);
            config.setShowsCursor(false);
            (filter, config)
        };
        type Answer = Result<Sendable<CFRetained<objc2_core_graphics::CGImage>>, CaptureError>;
        let (tx, rx) = mpsc::sync_channel::<Answer>(1);
        let block = RcBlock::new(
            move |image: *mut objc2_core_graphics::CGImage, error: *mut NSError| {
                catch_callback(|| {
                    SCREENSHOT_WARM.store(true, Ordering::Release);
                    let result = match NonNull::new(image) {
                        // SAFETY: ScreenCaptureKit passes a valid image for the call; it
                        // is retained before the handler returns.
                        Some(image) => Ok(Sendable(unsafe { CFRetained::retain(image) })),
                        // SAFETY: null or a valid `NSError` for the call.
                        None => Err(match unsafe { error.as_ref() } {
                            Some(error) if error.code() == SCStreamErrorCode::UserDeclined.0 => {
                                CaptureError::PermissionDenied
                            }
                            _ => grab_failed(),
                        }),
                    };
                    let _ = tx.try_send(result);
                });
            },
        );
        // SAFETY: the block matches the documented handler signature and is retained
        // by ScreenCaptureKit for as long as it needs it.
        unsafe {
            SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
                &filter,
                &config,
                Some(&block),
            )
        };
        let left = budget.saturating_sub(started.elapsed());
        let image = rx.recv_timeout(left).map_err(|_| grab_failed())??.0;
        let rgba = image_to_rgba(&image, width, height)?;
        Ok((width, height, rgba))
    })
}

#[cfg(test)]
mod thumbnail_tests {

    use super::*;

    #[test]
    fn fit_keeps_aspect_and_never_upscales() {
        let max = THUMBNAIL_MAX;
        assert_eq!(fit_size(3840, 2160, max), Some((192, 108)));
        assert_eq!(fit_size(1000, 1000, max), Some((108, 108)));
        assert_eq!(fit_size(100, 50, max), Some((100, 50)));
        assert_eq!(fit_size(10_000, 10, max), Some((192, 1)));
        assert_eq!(fit_size(0, 10, max), None);
        assert_eq!(fit_size(10, 10, Size::new(0, 5)), None);
        assert_eq!(fit_size(3840, 2160, Size::new(960, 960)), Some((960, 540)));
        assert_eq!(fit_size(800, 600, Size::new(960, 960)), Some((800, 600)));
    }

    #[test]
    fn straight_alpha_is_recovered() {
        let mut px = [128, 64, 0, 128, 9, 9, 9, 0, 10, 20, 30, 255];
        unpremultiply(&mut px);
        assert_eq!(px, [255, 128, 0, 128, 0, 0, 0, 0, 10, 20, 30, 255]);
    }

    #[test]
    fn refuses_what_it_cannot_grab() {
        let factory = SckCaptureFactory::new();
        let nothing = Size::new(0, 0);
        assert!(matches!(
            factory.thumbnail(&TargetId::new("nope"), THUMBNAIL_MAX),
            Err(CaptureError::TargetNotFound)
        ));
        assert!(matches!(
            factory.thumbnail(&TargetId::new(format!("{DISPLAY_PREFIX}1")), nothing),
            Err(CaptureError::FormatUnsupported)
        ));
        assert!(matches!(
            factory.region_grab(&TargetId::new("nope"), REGION_GRAB_LONG),
            Err(CaptureError::TargetNotFound)
        ));
        assert!(matches!(
            factory.region_grab(&TargetId::new(format!("{DISPLAY_PREFIX}1")), 0),
            Err(CaptureError::FormatUnsupported)
        ));
    }

    /// Calls `grab` until ScreenCaptureKit answers. A grab that ran out of its budget
    /// (the recoverable backend error: "may work later") is asked again, because on a
    /// loaded machine the screenshot service can take longer than the product's budget
    /// and that budget is not what these tests check. The limit is a hang guard only.
    fn answered<T>(mut grab: impl FnMut() -> Result<T, CaptureError>) -> Result<T, CaptureError> {
        let hang_guard = Instant::now() + Duration::from_secs(60);
        loop {
            match grab() {
                Err(CaptureError::Backend {
                    recoverable: true, ..
                }) if Instant::now() < hang_guard => {}
                other => return other,
            }
        }
    }

    /// With screen recording permission: the main display yields a picture that fits.
    /// Set `RBS_THUMB_DUMP=<dir>` to also write it as a PPM for a look.
    #[test]
    fn main_display_thumbnail() {
        if !permission_granted() || !screenshots_available() {
            eprintln!("skipped: needs screen recording permission and macOS 14");
            return;
        }
        let factory = SckCaptureFactory::new();
        let id = TargetId::new(format!("{DISPLAY_PREFIX}{}", CGMainDisplayID()));
        // The preflight can say yes where ScreenCaptureKit still declines (a headless
        // CI runner, 2026-12-15): that is the same missing permission.
        let thumb = match answered(|| factory.thumbnail(&id, THUMBNAIL_MAX)) {
            Err(CaptureError::PermissionDenied) => {
                eprintln!("skipped: ScreenCaptureKit declined screen recording");
                return;
            }
            other => other.expect("thumbnail"),
        };
        assert!(thumb.width() <= THUMBNAIL_MAX.width && thumb.height() <= THUMBNAIL_MAX.height);
        assert!(thumb.width() == THUMBNAIL_MAX.width || thumb.height() == THUMBNAIL_MAX.height);
        assert!(
            thumb.rgba().chunks_exact(4).any(|p| p[..3] != [0, 0, 0]),
            "all black"
        );
        if let Some(dir) = std::env::var_os("RBS_THUMB_DUMP") {
            let mut ppm = format!("P6\n{} {}\n255\n", thumb.width(), thumb.height()).into_bytes();
            for p in thumb.rgba().chunks_exact(4) {
                ppm.extend_from_slice(&p[..3]);
            }
            std::fs::write(std::path::Path::new(&dir).join("display.ppm"), ppm).expect("write");
        }
    }

    /// With screen recording permission: the region grab is larger than a thumbnail
    /// and stops at the 960 long side. Same skip as `main_display_thumbnail`.
    #[test]
    fn main_display_region_grab() {
        if !permission_granted() || !screenshots_available() {
            eprintln!("skipped: needs screen recording permission and macOS 14");
            return;
        }
        let factory = SckCaptureFactory::new();
        let id = TargetId::new(format!("{DISPLAY_PREFIX}{}", CGMainDisplayID()));
        let grab = match answered(|| factory.region_grab(&id, REGION_GRAB_LONG)) {
            Err(CaptureError::PermissionDenied) => {
                eprintln!("skipped: ScreenCaptureKit declined screen recording");
                return;
            }
            other => other.expect("region grab"),
        };
        let long = grab.width().max(grab.height());
        assert!(long <= REGION_GRAB_LONG);
        assert!(long > THUMBNAIL_MAX.width.max(THUMBNAIL_MAX.height));
        assert!(
            grab.rgba().chunks_exact(4).any(|p| p[..3] != [0, 0, 0]),
            "all black"
        );
    }
}
