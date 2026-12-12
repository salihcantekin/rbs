//! Fast CPU pixel and audio conversion for the NDI helper (ADR-0229 decision 6).
//!
//! Hot path: no allocations, no logging, no locks. Converts NDI's `UYVY` frames to
//! 8-bit NV12 (BT.601 below 720 lines, BT.709 otherwise, limited range), `UYVA` frames
//! to straight-alpha `Rgba8`, and planar 32-bit float audio to interleaved `f32`.

#![forbid(unsafe_code)]

use rbs_ndi_shm::{ColorMatrix, ColorRange};

/// Colour matrix tag per ADR-0229 decision 6: BT.601 below 720 lines, BT.709 otherwise.
#[inline]
pub const fn color_matrix_for_height(height: u32) -> ColorMatrix {
    if height < 720 {
        ColorMatrix::Bt601
    } else {
        ColorMatrix::Bt709
    }
}

/// Default colour range tag for NDI Y'CbCr frames (limited range).
pub const NDI_YUV_RANGE: ColorRange = ColorRange::Limited;

/// Converts 8-bit 4:2:2 `UYVY` (`U0 Y0 V0 Y1`) into 8-bit 4:2:0 semi-planar `NV12`
/// (`Y` plane followed by interleaved `UV` plane, stride == `width`).
///
/// Requires even `width >= 2` and `height >= 2`, `src_stride >= width * 2`, and
/// `dst.len() >= width * height * 3 / 2`. Returns the number of bytes written (`0` on
/// invalid geometry).
pub fn uyvy_to_nv12(
    src: &[u8],
    src_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
) -> usize {
    if width < 2
        || height < 2
        || !width.is_multiple_of(2)
        || !height.is_multiple_of(2)
        || src_stride < width * 2
    {
        return 0;
    }
    let y_len = width * height;
    let uv_len = width * (height / 2);
    let total = y_len + uv_len;
    if dst.len() < total || src.len() < src_stride * (height - 1) + width * 2 {
        return 0;
    }
    let (y_plane, uv_plane) = dst[..total].split_at_mut(y_len);
    let pairs = width / 2;
    let row_bytes = pairs * 4;

    for pair_row in 0..(height / 2) {
        let top_y = pair_row * 2;
        let bot_y = top_y + 1;
        let s0 = &src[top_y * src_stride..top_y * src_stride + row_bytes];
        let s1 = &src[bot_y * src_stride..bot_y * src_stride + row_bytes];
        let (y0, y1) = y_plane[top_y * width..(bot_y + 1) * width].split_at_mut(width);
        let uv = &mut uv_plane[pair_row * width..(pair_row + 1) * width];

        // 16 pixels (32 input bytes -> 16 Y0, 16 Y1, 16 UV) per iteration so LLVM
        // lowers deinterleave + rounding average directly to SIMD instructions.
        let mut s0_it = s0.chunks_exact(32);
        let mut s1_it = s1.chunks_exact(32);
        let mut y0_it = y0.chunks_exact_mut(16);
        let mut y1_it = y1.chunks_exact_mut(16);
        let mut uv_it = uv.chunks_exact_mut(16);

        for ((((a0, a1), dy0), dy1), duv) in (&mut s0_it)
            .zip(&mut s1_it)
            .zip(&mut y0_it)
            .zip(&mut y1_it)
            .zip(&mut uv_it)
        {
            for i in 0..16 {
                dy0[i] = a0[i * 2 + 1];
            }
            for i in 0..16 {
                dy1[i] = a1[i * 2 + 1];
            }
            for i in 0..16 {
                let c0 = a0[i * 2];
                let c1 = a1[i * 2];
                // Exact rounding-up average `(c0 + c1 + 1) >> 1` without widening (`pavgb`).
                duv[i] = (c0 | c1) - ((c0 ^ c1) >> 1);
            }
        }

        let s0_rem = s0_it.remainder();
        let s1_rem = s1_it.remainder();
        let y0_rem = y0_it.into_remainder();
        let y1_rem = y1_it.into_remainder();
        let uv_rem = uv_it.into_remainder();
        let rem_pairs = s0_rem.len() / 4;
        for p in 0..rem_pairs {
            let si = p * 4;
            let di = p * 2;
            let u0 = u16::from(s0_rem[si]);
            y0_rem[di] = s0_rem[si + 1];
            let v0 = u16::from(s0_rem[si + 2]);
            y0_rem[di + 1] = s0_rem[si + 3];
            let u1 = u16::from(s1_rem[si]);
            y1_rem[di] = s1_rem[si + 1];
            let v1 = u16::from(s1_rem[si + 2]);
            y1_rem[di + 1] = s1_rem[si + 3];
            uv_rem[di] = ((u0 + u1 + 1) >> 1) as u8;
            uv_rem[di + 1] = ((v0 + v1 + 1) >> 1) as u8;
        }
    }
    total
}

/// Converts `UYVA` (`UYVY` plane of `src_stride * height` followed by an 8-bit alpha
/// plane of `width * height`) into straight-alpha `Rgba8` (`dst.len() >= width * height * 4`).
pub fn uyva_to_rgba8(
    src: &[u8],
    src_stride: usize,
    width: usize,
    height: usize,
    matrix: ColorMatrix,
    dst: &mut [u8],
) -> usize {
    if width < 2 || height == 0 || !width.is_multiple_of(2) || src_stride < width * 2 {
        return 0;
    }
    let yuv_bytes = src_stride * height;
    let alpha_bytes = width * height;
    let out_bytes = width * height * 4;
    if src.len() < yuv_bytes + alpha_bytes || dst.len() < out_bytes {
        return 0;
    }
    let alpha_plane = &src[yuv_bytes..yuv_bytes + alpha_bytes];
    // Fixed-point limited-range YCbCr -> RGB coefficients (Q10).
    let (cr_r, cb_g, cr_g, cb_b) = match matrix {
        ColorMatrix::Bt709 => (1836_i32, -218_i32, -546_i32, 2163_i32),
        ColorMatrix::Bt601 => (1634_i32, -401_i32, -833_i32, 2066_i32),
    };
    let pairs = width / 2;
    for y in 0..height {
        let srow = &src[y * src_stride..y * src_stride + width * 2];
        let arow = &alpha_plane[y * width..(y + 1) * width];
        let drow = &mut dst[y * width * 4..(y + 1) * width * 4];
        for p in 0..pairs {
            let si = p * 4;
            let u = i32::from(srow[si]) - 128;
            let y0 = (i32::from(srow[si + 1]) - 16).max(0) * 1192;
            let v = i32::from(srow[si + 2]) - 128;
            let y1 = (i32::from(srow[si + 3]) - 16).max(0) * 1192;

            let r_off = cr_r * v;
            let g_off = cb_g * u + cr_g * v;
            let b_off = cb_b * u;

            let px0 = p * 2;
            let di0 = px0 * 4;
            drow[di0] = ((y0 + r_off + 512) >> 10).clamp(0, 255) as u8;
            drow[di0 + 1] = ((y0 + g_off + 512) >> 10).clamp(0, 255) as u8;
            drow[di0 + 2] = ((y0 + b_off + 512) >> 10).clamp(0, 255) as u8;
            drow[di0 + 3] = arow[px0];

            let di1 = di0 + 4;
            drow[di1] = ((y1 + r_off + 512) >> 10).clamp(0, 255) as u8;
            drow[di1 + 1] = ((y1 + g_off + 512) >> 10).clamp(0, 255) as u8;
            drow[di1 + 2] = ((y1 + b_off + 512) >> 10).clamp(0, 255) as u8;
            drow[di1 + 3] = arow[px0 + 1];
        }
    }
    out_bytes
}

/// Converts NDI planar 32-bit float audio into interleaved `f32` samples.
/// Returns the number of interleaved `f32` samples written (`channels * frames`).
pub fn planar_f32_to_interleaved(
    src_bytes: &[u8],
    channels: usize,
    frames: usize,
    channel_stride_bytes: usize,
    dst: &mut [f32],
) -> usize {
    let total = channels.saturating_mul(frames);
    let plane_bytes = frames.saturating_mul(4);
    if channels == 0
        || frames == 0
        || channel_stride_bytes < plane_bytes
        || dst.len() < total
        || src_bytes.len() < channel_stride_bytes * (channels - 1) + plane_bytes
    {
        return 0;
    }
    for ch in 0..channels {
        let plane = &src_bytes[ch * channel_stride_bytes..ch * channel_stride_bytes + plane_bytes];
        for (i, chunk) in plane.chunks_exact(4).enumerate() {
            let sample = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            dst[i * channels + ch] = if sample.is_finite() { sample } else { 0.0 };
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uyvy_to_nv12_packs_luma_and_averages_chroma_vertically() {
        // 4x2 UYVY frame: row 0 has U=100,V=150; row 1 has U=102,V=152.
        let src = [
            // row 0: pair 0 (Y=16,32), pair 1 (Y=48,64)
            100, 16, 150, 32, 110, 48, 160, 64,
            // row 1: pair 0 (Y=80,96), pair 1 (Y=112,128)
            102, 80, 152, 96, 112, 112, 162, 128,
        ];
        let mut dst = vec![0u8; 4 * 2 * 3 / 2];
        assert_eq!(uyvy_to_nv12(&src, 8, 4, 2, &mut dst), 12);
        assert_eq!(&dst[0..4], &[16, 32, 48, 64]);
        assert_eq!(&dst[4..8], &[80, 96, 112, 128]);
        assert_eq!(&dst[8..12], &[101, 151, 111, 161]);
    }

    #[test]
    fn uyva_to_rgba8_preserves_alpha_and_neutral_grey() {
        // 2x2 neutral grey (Y=126, U=128, V=128) with alpha [10, 20, 30, 40].
        let mut src = vec![
            128, 126, 128, 126, // row 0
            128, 126, 128, 126, // row 1
        ];
        src.extend_from_slice(&[10, 20, 30, 40]);
        let mut dst = vec![0u8; 2 * 2 * 4];
        assert_eq!(
            uyva_to_rgba8(&src, 4, 2, 2, ColorMatrix::Bt709, &mut dst),
            16
        );
        assert_eq!(dst[3], 10);
        assert_eq!(dst[7], 20);
        assert_eq!(dst[11], 30);
        assert_eq!(dst[15], 40);
        // Neutral grey: R == G == B (~128).
        assert_eq!(dst[0], dst[1]);
        assert_eq!(dst[1], dst[2]);
        assert!((126..=130).contains(&dst[0]));
    }

    #[test]
    fn planar_audio_interleaves_and_sanitises_non_finite_samples() {
        let mut src = Vec::new();
        for s in [0.25_f32, f32::NAN] {
            src.extend_from_slice(&s.to_le_bytes());
        }
        for s in [-0.5_f32, 0.75_f32] {
            src.extend_from_slice(&s.to_le_bytes());
        }
        let mut dst = [0.0_f32; 4];
        assert_eq!(planar_f32_to_interleaved(&src, 2, 2, 8, &mut dst), 4);
        assert_eq!(dst, [0.25, -0.5, 0.0, 0.75]);
    }

    #[test]
    #[ignore = "run in --release to measure ADR-0229 decision 6 conversion ceilings"]
    fn bench_uyvy_to_nv12_1080p_and_4k() {
        for (label, w, h, iters) in [
            ("1080p", 1920usize, 1080usize, 120u32),
            ("2160p", 3840, 2160, 40),
        ] {
            let src = vec![0x80u8; w * 2 * h];
            let mut dst = vec![0u8; w * h * 3 / 2];
            // Warmup.
            assert_eq!(uyvy_to_nv12(&src, w * 2, w, h, &mut dst), dst.len());
            let start = std::time::Instant::now();
            for _ in 0..iters {
                let n = uyvy_to_nv12(&src, w * 2, w, h, &mut dst);
                std::hint::black_box(n);
            }
            let per_frame_ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
            eprintln!("uyvy_to_nv12 {label} ({w}x{h}): {per_frame_ms:.3} ms/frame");
        }
    }
}
