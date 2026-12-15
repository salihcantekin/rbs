//! The system cursor's shape on macOS (ADR-0247 decision 7). Cold path: called only by
//! the cursor track's writer thread, which also limits how often (30 a second).
//!
//! `NSCursor.currentSystem` (`currentSystemCursor`, deprecated since macOS 15 but
//! working on 26.7.1, ADR-0247 Review) gives the image and hot spot. The image's best
//! representation is drawn into a CoreGraphics bitmap at 2 pixels per point and turned
//! into straight RGBA; the key is a hash of that image (`cursor_model`). A nil cursor
//! or a failed draw answers `None`, and the track then records no shapes.

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSCursor;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGInterpolationQuality,
    kCGColorSpaceSRGB,
};
use rbs_input::CursorShape;

use crate::cursor_model::{self, SCALE};

/// The current system cursor's image, or `None` when macOS gives none.
pub(crate) fn shape() -> Option<CursorShape> {
    autoreleasepool(|_| {
        #[allow(deprecated)] // the only system-wide cursor image; nil is handled
        let cursor = NSCursor::currentSystemCursor()?;
        let image = cursor.image();
        let size = image.size();
        let hot = cursor.hotSpot();
        let (width, height) = cursor_model::pixel_size([size.width, size.height])?;
        // SAFETY: a null proposed rect and no context or hints ask for the image's best
        // representation, as the method documents.
        let cg = unsafe {
            image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None)
        }?;
        let (w, h) = (width as usize, height as usize);
        // SAFETY: `kCGColorSpaceSRGB` is an immutable framework constant.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
        let mut rgba = vec![0u8; w * h * 4];
        // SAFETY: `rgba` holds exactly `h` rows of `w * 4` bytes, matching the width,
        // height, bytes per row, 8 bits per component and premultiplied RGBA layout
        // passed here, and it outlives the context, dropped before `rgba` is read.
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
        }?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
        let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64));
        CGContext::draw_image(Some(&context), rect, Some(&cg));
        drop(context);
        cursor_model::unpremultiply(&mut rgba);
        let hot_pt = [hot.x as f32, hot.y as f32];
        Some(CursorShape {
            key: cursor_model::key(width, height, hot_pt, &rgba),
            size_pt: [width as f32 / SCALE, height as f32 / SCALE],
            hot_pt,
            scale: SCALE,
            width,
            height,
            rgba,
            name: None,
            invert: false,
        })
    })
}
