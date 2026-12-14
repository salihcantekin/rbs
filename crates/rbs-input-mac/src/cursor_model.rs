//! Platform-neutral part of the macOS cursor shape read (ADR-0247 decision 7): the
//! drawing size, straight alpha and the shape key. Pure, so the tests run on every OS.
//!
//! `NSCursor.currentSystem` has no handle, so the key is a hash of the drawn image
//! and its hot spot: the same cursor drawn twice gives the same key, and the writer
//! stores a shape's PNG only for a key it has not seen.

/// The PNG is drawn at 2 pixels per point, whatever the cursor's largest
/// representation (2x or 10x on macOS 26).
pub(crate) const SCALE: f32 = 2.0;

/// The pixel size of a cursor of `size_pt` points drawn at [`SCALE`], or `None` for an
/// empty or absurd size (above 512 points a side).
pub(crate) fn pixel_size(size_pt: [f64; 2]) -> Option<(u32, u32)> {
    let side = |pt: f64| {
        let px = (pt * f64::from(SCALE)).round();
        (pt.is_finite() && pt > 0.0 && pt <= 512.0).then_some(px.max(1.0) as u32)
    };
    Some((side(size_pt[0])?, side(size_pt[1])?))
}

/// Premultiplied RGBA (what a CoreGraphics bitmap context holds) to straight RGBA.
pub(crate) fn unpremultiply(rgba: &mut [u8]) {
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

/// FNV-1a over the pixel size, hot spot and pixels: the shape key.
pub(crate) fn key(width: u32, height: u32, hot_pt: [f32; 2], rgba: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let head = [
        width.to_le_bytes(),
        height.to_le_bytes(),
        hot_pt[0].to_bits().to_le_bytes(),
        hot_pt[1].to_bits().to_le_bytes(),
    ];
    head.iter()
        .flatten()
        .chain(rgba)
        .fold(OFFSET, |h, &b| (h ^ u64::from(b)).wrapping_mul(PRIME))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_size_is_twice_the_points_and_refuses_nonsense() {
        assert_eq!(pixel_size([23.0, 22.0]), Some((46, 44)));
        assert_eq!(pixel_size([0.2, 0.2]), Some((1, 1)));
        assert_eq!(pixel_size([0.0, 10.0]), None);
        assert_eq!(pixel_size([f64::NAN, 10.0]), None);
        assert_eq!(pixel_size([600.0, 10.0]), None);
    }

    #[test]
    fn unpremultiply_restores_colour_and_clears_transparent_pixels() {
        let mut px = [64, 0, 32, 128, 9, 9, 9, 0, 10, 20, 30, 255];
        unpremultiply(&mut px);
        assert_eq!(px, [128, 0, 64, 128, 0, 0, 0, 0, 10, 20, 30, 255]);
    }

    #[test]
    fn key_follows_pixels_size_and_hot_spot() {
        let a = key(1, 1, [0.0, 0.0], &[1, 2, 3, 4]);
        assert_eq!(a, key(1, 1, [0.0, 0.0], &[1, 2, 3, 4]));
        assert_ne!(a, key(1, 1, [0.0, 0.0], &[1, 2, 3, 5]));
        assert_ne!(a, key(1, 1, [1.0, 0.0], &[1, 2, 3, 4]));
        assert_ne!(
            key(2, 1, [0.0, 0.0], &[0; 8]),
            key(1, 2, [0.0, 0.0], &[0; 8])
        );
    }
}
