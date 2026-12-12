//! Pixels of still sources (ADR-0074): colours and gradients, PNG files and the
//! built-in sample pictures. Everything here runs on the control thread, never in a
//! node's `process`.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

/// Largest side of a picture, in pixels.
pub const MAX_SIDE: u32 = 8192;
/// Largest decoder buffer, in bytes (ADR-0074 decision 3).
pub const MAX_BYTES: u64 = 128 * 1024 * 1024;
/// Size of a colour source and of the built-in samples when nothing else is asked.
pub const DEFAULT_SIZE: (u32, u32) = (1920, 1080);

/// Straight-alpha sRGB pixels: width, height and `width * height * 4` bytes.
pub type Picture = (u32, u32, Vec<u8>);

/// Parses `#rrggbb` or `#rrggbbaa` (the `#` is optional): the one colour parser of
/// `rbs-params` (ADR-0213 decision 3 (iv)).
pub fn parse_color(text: &str) -> Option<[u8; 4]> {
    rbs_params::parse_color(text)
}

pub(crate) fn lerp(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let mut out = [0u8; 4];
    for i in 0..4 {
        out[i] = (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8;
    }
    out
}

pub(crate) fn fill(w: u32, h: u32, mut pixel: impl FnMut(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            out.extend_from_slice(&pixel(x, y));
        }
    }
    out
}

/// One row of `pixel`, repeated `h` times. The bytes match [`fill`] with a constant pixel.
fn solid(w: u32, h: u32, pixel: [u8; 4]) -> Vec<u8> {
    let width = w as usize;
    let height = h as usize;
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let mut row = Vec::with_capacity(width * 4);
    for _ in 0..width {
        row.extend_from_slice(&pixel);
    }
    let mut out = Vec::with_capacity(row.len() * height);
    for _ in 0..height {
        out.extend_from_slice(&row);
    }
    out
}

/// A position along a gradient line through the picture at `angle` degrees (0 = top to
/// bottom, 90 = left to right), 0.0 at the start and 1.0 at the end.
fn gradient_t(x: u32, y: u32, w: u32, h: u32, angle: f32) -> f32 {
    let (sin, cos) = angle.to_radians().sin_cos();
    let (dx, dy) = (sin, cos);
    let half = (w as f32 * dx.abs() + h as f32 * dy.abs()) / 2.0;
    if half <= f32::EPSILON {
        return 0.0;
    }
    let px = x as f32 + 0.5 - w as f32 / 2.0;
    let py = y as f32 + 0.5 - h as f32 / 2.0;
    (px * dx + py * dy) / (2.0 * half) + 0.5
}

/// A solid colour (`second` is `None`) or a linear gradient from `first` to `second`.
pub fn color_picture(
    w: u32,
    h: u32,
    first: [u8; 4],
    second: Option<[u8; 4]>,
    angle: f32,
) -> Vec<u8> {
    match second {
        None => solid(w, h, first),
        Some(second) => fill(w, h, |x, y| {
            lerp(first, second, gradient_t(x, y, w, h, angle))
        }),
    }
}

/// Decodes a PNG or JPEG file into straight-alpha RGBA8, chosen by the file's first
/// bytes, not its name (ADR-0171 decision 3). A JPEG is turned upright by its EXIF
/// orientation.
pub fn decode_picture(path: &Path) -> Result<Picture, String> {
    use std::io::Read;
    let mut head = [0u8; 8];
    let n = File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| e.to_string())?;
    match &head[..n] {
        [0xFF, 0xD8, 0xFF, ..] => crate::jpeg::decode_jpeg(path),
        _ => decode_png(path),
    }
}

/// Decodes a PNG file into straight-alpha RGBA8.
pub fn decode_png(path: &Path) -> Result<Picture, String> {
    decode_limited(path, MAX_BYTES)
}

fn decode_limited(path: &Path, max_bytes: u64) -> Result<Picture, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("a picture of {w} x {h} pixels is not supported"));
    }
    // The buffer the decoder will fill, before any conversion to RGBA.
    let size = reader
        .output_buffer_size()
        .ok_or("the picture is too large")?;
    if size as u64 > max_bytes {
        return Err("the picture is too large".to_owned());
    }
    let mut buffer = vec![0u8; size];
    let frame = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let used = frame.buffer_size();
    let rgba = match frame.color_type {
        // The decoder already wrote RGBA into `buffer`. Keep that allocation.
        png::ColorType::Rgba => {
            buffer.truncate(used);
            buffer
        }
        png::ColorType::Rgb => buffer[..used]
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buffer[..used]
            .iter()
            .flat_map(|&g| [g, g, g, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buffer[..used]
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return Err("indexed colour was not expanded".to_owned()),
    };
    Ok((frame.width, frame.height, rgba))
}

/// What a built-in sample picture is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    /// Fills the canvas behind everything.
    Background,
    /// A border or plate drawn over the picture; transparent in the middle.
    Frame,
}

/// One built-in sample picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// The `sample` setting.
    pub id: &'static str,
    /// Name for lists.
    pub name: &'static str,
    /// What it is for.
    pub kind: SampleKind,
}

/// The built-in sample pictures, generated in code (ADR-0074 decision 6).
pub const SAMPLES: [Sample; 17] = [
    Sample {
        id: "aurora",
        name: "Aurora",
        kind: SampleKind::Background,
    },
    Sample {
        id: "sunset",
        name: "Sunset",
        kind: SampleKind::Background,
    },
    Sample {
        id: "slate",
        name: "Slate",
        kind: SampleKind::Background,
    },
    Sample {
        id: "dots",
        name: "Dots",
        kind: SampleKind::Background,
    },
    Sample {
        id: "midnight",
        name: "Midnight",
        kind: SampleKind::Background,
    },
    Sample {
        id: "studio-warm",
        name: "Warm studio",
        kind: SampleKind::Background,
    },
    Sample {
        id: "forest",
        name: "Deep forest",
        kind: SampleKind::Background,
    },
    Sample {
        id: "blueprint",
        name: "Grid",
        kind: SampleKind::Background,
    },
    Sample {
        id: "drift-aurora",
        name: "Drifting aurora",
        kind: SampleKind::Background,
    },
    Sample {
        id: "moving-grid",
        name: "Moving grid",
        kind: SampleKind::Background,
    },
    Sample {
        id: "starfield",
        name: "Starfield",
        kind: SampleKind::Background,
    },
    Sample {
        id: "flowing-waves",
        name: "Flowing waves",
        kind: SampleKind::Background,
    },
    Sample {
        id: "floating-bokeh",
        name: "Floating bokeh",
        kind: SampleKind::Background,
    },
    Sample {
        id: "frame-thin",
        name: "Thin frame",
        kind: SampleKind::Frame,
    },
    Sample {
        id: "frame-thick",
        name: "Rounded frame",
        kind: SampleKind::Frame,
    },
    Sample {
        id: "frame-neon",
        name: "Neon frame",
        kind: SampleKind::Frame,
    },
    Sample {
        id: "lower-third",
        name: "Lower third plate",
        kind: SampleKind::Frame,
    },
];

/// Default seamless looping scroll of an animated sample background, or `None` for a
/// still sample (uses the GPU scroll layer, ADR-0150).
pub fn sample_scroll(id: &str) -> Option<rbs_scene::Scroll> {
    use rbs_scene::activity::OnReturn;
    use rbs_scene::{Scroll, ScrollDirection};
    let (direction, speed) = match id {
        "drift-aurora" => (ScrollDirection::Left, 48.0),
        "moving-grid" => (ScrollDirection::Up, 36.0),
        "starfield" => (ScrollDirection::Left, 28.0),
        "flowing-waves" => (ScrollDirection::Left, 52.0),
        "floating-bokeh" => (ScrollDirection::Up, 32.0),
        _ => return None,
    };
    Some(Scroll::new(direction, speed).with_on_return(OnReturn::Continue))
}

/// A frame added as a transparent colour with a border, so its thickness stays
/// editable, instead of a picture with the ring baked in. `(width, corner radius)`
/// in the item's box units (canvas pixels when the frame fills the canvas). The
/// numbers match the generated picture of the same id, which the Library shows.
pub fn plain_frame(id: &str) -> Option<(f32, f32)> {
    match id {
        "frame-thin" => Some((4.0, 6.0)),
        "frame-thick" => Some((28.0, 40.0)),
        _ => None,
    }
}

/// Signed distance from `(px, py)` to a rounded rectangle centred in `w` x `h`
/// inset by `inset`, negative inside.
fn rounded_rect_distance(px: f32, py: f32, w: f32, h: f32, inset: f32, radius: f32) -> f32 {
    let (hx, hy) = (w / 2.0 - inset, h / 2.0 - inset);
    let qx = (px - w / 2.0).abs() - (hx - radius);
    let qy = (py - h / 2.0).abs() - (hy - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

/// Coverage 0..1 of a pixel from a signed distance (one pixel wide edge).
pub(crate) fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

fn with_alpha(c: [u8; 4], coverage: f32) -> [u8; 4] {
    [c[0], c[1], c[2], (f32::from(c[3]) * coverage).round() as u8]
}

fn ring(w: u32, h: u32, inset: f32, width: f32, radius: f32, color: [u8; 4]) -> Vec<u8> {
    fill(w, h, |x, y| {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let outer = rounded_rect_distance(px, py, w as f32, h as f32, inset, radius);
        let inner = rounded_rect_distance(
            px,
            py,
            w as f32,
            h as f32,
            inset + width,
            (radius - width).max(0.0),
        );
        with_alpha(color, coverage(outer) * (1.0 - coverage(inner)))
    })
}

/// The pixels of the sample `id` at `w` x `h`, or `None` for an unknown id or an empty size.
pub fn sample_picture(id: &str, w: u32, h: u32) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let scale = h as f32 / 1080.0;
    Some(match id {
        "aurora" => {
            let (a, b, c) = ([14, 18, 52, 255], [92, 48, 150, 255], [20, 150, 160, 255]);
            fill(w, h, |x, y| {
                let t = gradient_t(x, y, w, h, 135.0);
                if t < 0.55 {
                    lerp(a, b, t / 0.55)
                } else {
                    lerp(b, c, (t - 0.55) / 0.45)
                }
            })
        }
        "sunset" => {
            let (a, b, c) = ([36, 20, 70, 255], [220, 80, 90, 255], [250, 190, 90, 255]);
            fill(w, h, |x, y| {
                let t = gradient_t(x, y, w, h, 0.0);
                if t < 0.6 {
                    lerp(a, b, t / 0.6)
                } else {
                    lerp(b, c, (t - 0.6) / 0.4)
                }
            })
        }
        "slate" => color_picture(w, h, [44, 48, 56, 255], Some([22, 24, 30, 255]), 0.0),
        "dots" => {
            let spacing = (48.0 * scale).max(8.0);
            let dot = spacing * 0.12;
            fill(w, h, |x, y| {
                let (fx, fy) = (
                    (x as f32 + 0.5) % spacing - spacing / 2.0,
                    (y as f32 + 0.5) % spacing - spacing / 2.0,
                );
                let d = (fx * fx + fy * fy).sqrt() - dot;
                lerp([24, 26, 34, 255], [70, 76, 96, 255], coverage(d))
            })
        }
        "frame-thin" => ring(
            w,
            h,
            14.0 * scale,
            (4.0 * scale).max(1.0),
            6.0 * scale,
            [240, 240, 240, 255],
        ),
        "frame-thick" => ring(
            w,
            h,
            10.0 * scale,
            28.0 * scale,
            40.0 * scale,
            [250, 250, 250, 255],
        ),
        "frame-neon" => {
            let core = ring(
                w,
                h,
                18.0 * scale,
                (5.0 * scale).max(1.0),
                14.0 * scale,
                [120, 240, 255, 255],
            );
            let glow = fill(w, h, |x, y| {
                let d = rounded_rect_distance(
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                    w as f32,
                    h as f32,
                    18.0 * scale + 2.5 * scale,
                    14.0 * scale,
                );
                let falloff = (1.0 - (d.abs() / (40.0 * scale)).min(1.0)).powi(2) * 0.8;
                [60, 200, 255, (falloff * 255.0) as u8]
            });
            // Source-over of the bright core on the glow, both straight alpha.
            core.chunks_exact(4)
                .zip(glow.chunks_exact(4))
                .flat_map(|(c, g)| {
                    let (ca, ga) = (f32::from(c[3]) / 255.0, f32::from(g[3]) / 255.0);
                    let a = ca + ga * (1.0 - ca);
                    if a <= 0.0 {
                        return [0, 0, 0, 0];
                    }
                    let mix = |i: usize| {
                        ((f32::from(c[i]) * ca + f32::from(g[i]) * ga * (1.0 - ca)) / a).round()
                            as u8
                    };
                    [mix(0), mix(1), mix(2), (a * 255.0).round() as u8]
                })
                .collect()
        }
        "lower-third" => {
            let (left, right) = (80.0 * scale, w as f32 - 80.0 * scale);
            let (top, bottom) = (h as f32 - 220.0 * scale, h as f32 - 100.0 * scale);
            fill(w, h, |x, y| {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                if px < left || px > right * 0.6 || py < top || py > bottom {
                    return [0, 0, 0, 0];
                }
                if px < left + 10.0 * scale {
                    return [250, 190, 60, 255];
                }
                [20, 22, 30, 215]
            })
        }
        _ => return crate::still_backgrounds::background_picture(id, w, h),
    })
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn colours_parse_with_and_without_alpha() {
        assert_eq!(parse_color("#102030"), Some([16, 32, 48, 255]));
        assert_eq!(parse_color("10203040"), Some([16, 32, 48, 64]));
        assert_eq!(parse_color(" #102030 "), Some([16, 32, 48, 255]));
        assert_eq!(
            parse_color("##102030"),
            Some([16, 32, 48, 255]),
            "as before"
        );
        for bad in ["", "#12", "#gg0000", "#1234567", "#é2030", "+1+2+3"] {
            assert_eq!(parse_color(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_solid_colour_fills_every_pixel() {
        let px = color_picture(3, 2, [1, 2, 3, 4], None, 0.0);
        assert_eq!(px.len(), 3 * 2 * 4);
        assert!(px.chunks_exact(4).all(|p| p == [1, 2, 3, 4]));
    }

    #[test]
    fn a_gradient_runs_from_the_first_colour_to_the_second() {
        let (w, h) = (4, 100);
        let px = color_picture(w, h, [0, 0, 0, 255], Some([255, 255, 255, 255]), 0.0);
        let at = |y: u32| px[((y * w) * 4) as usize];
        assert!(at(0) < 8 && at(h - 1) > 247, "{} {}", at(0), at(h - 1));
        assert!(at(10) < at(50) && at(50) < at(90));
        // 90 degrees runs left to right.
        let (w, h) = (100, 4);
        let px = color_picture(w, h, [0, 0, 0, 255], Some([255, 255, 255, 255]), 90.0);
        assert!(px[0] < 8 && px[(w as usize - 1) * 4] > 247);
    }

    #[test]
    fn every_sample_is_made_at_any_size_and_unknown_ones_are_not() {
        for s in SAMPLES {
            let px = sample_picture(s.id, 64, 36).unwrap();
            assert_eq!(px.len(), 64 * 36 * 4, "{}", s.id);
            let transparent = px.chunks_exact(4).filter(|p| p[3] == 0).count();
            match s.kind {
                SampleKind::Background => assert_eq!(transparent, 0, "{}", s.id),
                SampleKind::Frame => assert!(transparent > 64 * 36 / 2, "{}", s.id),
            }
        }
        assert!(sample_picture("nope", 64, 36).is_none());
        assert!(sample_picture("aurora", 0, 36).is_none());
        let ids: std::collections::HashSet<_> = SAMPLES.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), SAMPLES.len(), "sample ids are unique");
    }

    #[test]
    fn animated_samples_have_valid_scroll_and_wrap_seamlessly() {
        use rbs_scene::ScrollDirection;
        let (w, h) = (128u32, 72u32);
        let animated: Vec<_> = SAMPLES
            .iter()
            .filter_map(|s| sample_scroll(s.id).map(|scroll| (s, scroll)))
            .collect();
        assert!(!animated.is_empty());
        for (sample, scroll) in animated {
            assert_eq!(sample.kind, SampleKind::Background, "{}", sample.id);
            assert!(scroll.is_valid(), "{}", sample.id);
            let px = sample_picture(sample.id, w, h).unwrap();
            let at = |x: u32, y: u32| {
                let i = ((y * w + x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2], px[i + 3]]
            };
            // Opposite edges along the scroll axis should transition smoothly without a seam.
            let max_diff = match scroll.direction {
                ScrollDirection::Left | ScrollDirection::Right => (0..h)
                    .flat_map(|y| {
                        let l = at(0, y);
                        let r = at(w - 1, y);
                        (0..4).map(move |c| l[c].abs_diff(r[c]))
                    })
                    .max()
                    .unwrap_or(0),
                ScrollDirection::Up | ScrollDirection::Down => (0..w)
                    .flat_map(|x| {
                        let t = at(x, 0);
                        let b = at(x, h - 1);
                        (0..4).map(move |c| t[c].abs_diff(b[c]))
                    })
                    .max()
                    .unwrap_or(0),
                _ => 0,
            };
            assert!(
                max_diff <= 20,
                "{} has a visible seam across its scroll boundary (max channel diff {max_diff})",
                sample.id
            );
        }
    }

    #[test]
    fn a_png_file_decodes_to_straight_alpha_rgba() {
        let dir = std::env::temp_dir().join(format!("rbs-still-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.png");
        let mut enc = png::Encoder::new(File::create(&path).unwrap(), 2, 1);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[10, 20, 30, 40, 50, 60])
            .unwrap();
        let (w, h, px) = decode_png(&path).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(px, [10, 20, 30, 255, 40, 50, 60, 255]);
        assert!(decode_png(&dir.join("missing.png")).is_err());
        std::fs::write(dir.join("bad.png"), b"not a png").unwrap();
        assert!(decode_png(&dir.join("bad.png")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_gray(path: &Path, w: u32, h: u32) {
        let mut enc = png::Encoder::new(File::create(path).unwrap(), w, h);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let mut stream = writer.stream_writer().unwrap();
        let row = vec![0u8; w as usize];
        for _ in 0..h {
            std::io::Write::write_all(&mut stream, &row).unwrap();
        }
        stream.finish().unwrap();
    }

    #[test]
    fn pictures_over_the_size_limits_are_refused_before_decoding() {
        let dir = std::env::temp_dir().join(format!("rbs-still-limits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // At the limit of a side.
        write_gray(&dir.join("side.png"), MAX_SIDE, 1);
        assert_eq!(decode_png(&dir.join("side.png")).unwrap().0, MAX_SIDE);
        // One pixel over it.
        write_gray(&dir.join("wide.png"), MAX_SIDE + 1, 1);
        assert!(
            decode_png(&dir.join("wide.png"))
                .unwrap_err()
                .contains("not supported")
        );
        // Within both sides but a decoder buffer over the byte limit.
        write_gray(&dir.join("big.png"), 100, 100);
        assert!(
            decode_limited(&dir.join("big.png"), 9_999)
                .unwrap_err()
                .contains("too large")
        );
        assert!(decode_limited(&dir.join("big.png"), 10_000).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
