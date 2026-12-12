//! `cargo xtask make-stinger`: draws the sample Stinger transition (ADR-0238) and
//! writes it as an animated PNG with alpha.
//!
//! The picture is an iris of six dark blades that turns and closes over the program,
//! holds closed while the RBS mark fades in, then opens on the new scene. The mark is
//! read from `crates/rbs-app/assets/brand/rbs-mark.svg`, the colours are the brand
//! colours of `generate_icons.py`. Every frame is drawn here from numbers, so the file
//! needs no authoring tool and is rebuilt the same way after any change to this code:
//!
//! ```text
//! cargo xtask make-stinger            # writes samples/media/rbs-stinger.png
//! cargo xtask make-stinger --preview <dir>   # also writes every frame as a PNG on black
//! ```
//!
//! The cut point is the first frame the closed iris covers fully (frame 12, 0.4 s);
//! RBS finds it from the alpha when the file is chosen (ADR-0140 decision 3).

use std::f64::consts::PI;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "cargo xtask make-stinger [--preview <dir>]";

/// The picture's size: the default canvas.
pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;
/// Frames per second of the timeline.
const FPS: u16 = 30;
/// Timeline frames the iris takes to close, and to open.
const CLOSE: u32 = 12;
/// Frames the mark takes to fade in once the iris is closed.
const FADE_IN: u32 = 4;
/// Frames the closed iris holds with the full mark (one picture, a longer delay).
const HOLD: u16 = 4;
/// How far the iris turns while it closes, and again while it opens; closed, its
/// seams then run on from the gaps between the mark's blades.
const TURN: f64 = PI / 2.0;
/// Hexagon radius (centre to corner) at which the opening clears the whole canvas:
/// its apothem must reach the canvas corner (about 1101 px).
const OPEN_RADIUS: f64 = 1300.0;
/// Height of the mark's 64-unit view box on the canvas.
const MARK_BOX: f64 = 500.0;
/// Width of the violet rim on the opening's edge, and of the seams between blades.
const RIM: f64 = 6.0;
const SEAM: f64 = 2.0;

// Brand colours (`crates/rbs-app/assets/brand/generate_icons.py`).
const BRAND: [f64; 3] = rgb(0x8A, 0x63, 0xFF);
const BRAND_LIGHT: [f64; 3] = rgb(0xA0, 0x7D, 0xFF);
const BRAND_DARK: [f64; 3] = rgb(0x4E, 0x23, 0xD1);
/// Blade tones, unlit and lit (the obsidian of the app icon's tile).
const BLADE_SHADE: [f64; 3] = rgb(0x0D, 0x0E, 0x12);
const BLADE_LIT: [f64; 3] = rgb(0x2A, 0x2C, 0x36);
const SEAM_INK: [f64; 3] = rgb(0x06, 0x06, 0x09);

const fn rgb(r: u8, g: u8, b: u8) -> [f64; 3] {
    [r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0]
}

/// One picture of the file: the iris and the mark, and how many timeline frames it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// Hexagon radius of the opening (0: closed).
    pub radius: f64,
    /// Turn of the iris.
    pub turn: f64,
    /// The mark's opacity and scale.
    pub mark: f64,
    pub mark_scale: f64,
    /// Timeline frames this picture shows.
    pub frames: u16,
}

fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// The pictures of the file, in order.
pub fn shots() -> Vec<Shot> {
    let mut out = Vec::new();
    // Close: frame 0 is fully open (transparent), frame CLOSE fully closed.
    // Closing speeds up to the end, like a shutter, so the opening is still wide one
    // frame before it shuts and the cut found is the frame it shuts.
    for k in 0..=CLOSE {
        let t = f64::from(k) / f64::from(CLOSE);
        let e = t * t;
        out.push(Shot {
            radius: OPEN_RADIUS * (1.0 - e),
            turn: TURN * e,
            mark: 0.0,
            mark_scale: 0.9,
            frames: 1,
        });
    }
    // The mark fades in and grows to full size.
    for k in 1..=FADE_IN {
        let e = ease(f64::from(k) / f64::from(FADE_IN));
        out.push(Shot {
            radius: 0.0,
            turn: TURN,
            mark: e,
            mark_scale: 0.9 + 0.1 * e,
            frames: if k == FADE_IN { HOLD + 1 } else { 1 },
        });
    }
    // Open: the mark grows on and fades out quickly; the last picture is transparent.
    for k in 1..=CLOSE {
        let t = f64::from(k) / f64::from(CLOSE);
        // Opening starts fast and slows down, the closing reversed.
        let e = 1.0 - (1.0 - t) * (1.0 - t);
        out.push(Shot {
            radius: OPEN_RADIUS * e,
            turn: TURN * (1.0 + e),
            mark: (1.0 - 3.0 * t).max(0.0),
            mark_scale: 1.0 + 0.25 * t,
            frames: 1,
        });
    }
    out
}

/// The RBS mark as closed polygons in its 64-unit view box.
pub struct Mark {
    rings: Vec<Vec<(f64, f64)>>,
}

impl Mark {
    /// Reads the path of `rbs-mark.svg` (absolute `M`, `L`, `Q`, `Z` only).
    pub fn from_svg(svg: &str) -> Result<Self, String> {
        let start = svg.find(" d=\"").ok_or("no path data in the mark")? + 4;
        let len = svg[start..].find('"').ok_or("unterminated path data")?;
        let mut tokens = svg[start..start + len].split_whitespace();
        let mut rings = Vec::new();
        let mut ring: Vec<(f64, f64)> = Vec::new();
        let mut pen = (0.0, 0.0);
        let num = |t: Option<&str>| -> Result<f64, String> {
            t.ok_or("path ends early")?
                .parse::<f64>()
                .map_err(|e| e.to_string())
        };
        while let Some(token) = tokens.next() {
            let (cmd, first) = token.split_at(1);
            let mut first = (!first.is_empty()).then_some(first);
            let mut take = |tokens: &mut std::str::SplitWhitespace<'_>| match first.take() {
                Some(f) => num(Some(f)),
                None => num(tokens.next()),
            };
            match cmd {
                "M" => {
                    if !ring.is_empty() {
                        rings.push(std::mem::take(&mut ring));
                    }
                    pen = (take(&mut tokens)?, take(&mut tokens)?);
                    ring.push(pen);
                }
                "L" => {
                    pen = (take(&mut tokens)?, take(&mut tokens)?);
                    ring.push(pen);
                }
                "Q" => {
                    let c = (take(&mut tokens)?, take(&mut tokens)?);
                    let end = (take(&mut tokens)?, take(&mut tokens)?);
                    for i in 1..=8 {
                        let t = f64::from(i) / 8.0;
                        let u = 1.0 - t;
                        ring.push((
                            u * u * pen.0 + 2.0 * u * t * c.0 + t * t * end.0,
                            u * u * pen.1 + 2.0 * u * t * c.1 + t * t * end.1,
                        ));
                    }
                    pen = end;
                }
                "Z" => rings.push(std::mem::take(&mut ring)),
                other => return Err(format!("path command {other} is not supported")),
            }
        }
        if !ring.is_empty() {
            rings.push(ring);
        }
        Ok(Self { rings })
    }
}

/// The mark's coverage on a square grid over its view box, filled once by scanlines
/// with 4x4 samples per cell, read with bilinear filtering.
pub struct MarkMask {
    size: usize,
    cover: Vec<f32>,
}

impl MarkMask {
    pub fn new(mark: &Mark, size: usize) -> Self {
        const SUB: usize = 4;
        let fine = size * SUB;
        let mut hits = vec![0u16; size * size];
        let mut crossings: Vec<(f64, i32)> = Vec::new();
        for row in 0..fine {
            let y = (row as f64 + 0.5) / fine as f64 * 64.0;
            crossings.clear();
            for ring in &mark.rings {
                for (i, &(x0, y0)) in ring.iter().enumerate() {
                    let (x1, y1) = ring[(i + 1) % ring.len()];
                    if (y0 <= y) != (y1 <= y) {
                        let x = x0 + (y - y0) / (y1 - y0) * (x1 - x0);
                        crossings.push((x, if y1 > y0 { 1 } else { -1 }));
                    }
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding == 0 {
                    continue;
                }
                // Sample columns whose centres fall in [pair[0].0, pair[1].0).
                let from = (pair[0].0 / 64.0 * fine as f64 - 0.5).ceil().max(0.0) as usize;
                let to =
                    ((pair[1].0 / 64.0 * fine as f64 - 0.5).ceil().max(0.0) as usize).min(fine);
                for col in from..to {
                    hits[(row / SUB) * size + col / SUB] += 1;
                }
            }
        }
        let cover = hits
            .into_iter()
            .map(|h| f32::from(h) / (SUB * SUB) as f32)
            .collect();
        Self { size, cover }
    }

    /// Coverage at view-box point `(x, y)`.
    fn at(&self, x: f64, y: f64) -> f64 {
        let n = self.size as f64;
        let fx = x / 64.0 * n - 0.5;
        let fy = y / 64.0 * n - 0.5;
        let get = |cx: f64, cy: f64| {
            if cx < 0.0 || cy < 0.0 || cx >= n || cy >= n {
                0.0
            } else {
                f64::from(self.cover[cy as usize * self.size + cx as usize])
            }
        };
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let top = get(x0, y0) * (1.0 - tx) + get(x0 + 1.0, y0) * tx;
        let bottom = get(x0, y0 + 1.0) * (1.0 - tx) + get(x0 + 1.0, y0 + 1.0) * tx;
        top * (1.0 - ty) + bottom * ty
    }
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Straight-alpha `over`.
fn over(dst: ([f64; 3], f64), src: ([f64; 3], f64)) -> ([f64; 3], f64) {
    let a = src.1 + dst.1 * (1.0 - src.1);
    if a <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    let c = |i: usize| (src.0[i] * src.1 + dst.0[i] * dst.1 * (1.0 - src.1)) / a;
    ([c(0), c(1), c(2)], a)
}

/// The iris at the canvas point `(x, y)` from the centre (y down): colour and coverage.
fn iris(shot: &Shot, x: f64, y: f64) -> ([f64; 3], f64) {
    let apothem = shot.radius * (PI / 6.0).cos();
    // Side normals; side i's normal points at `turn + 30° + 60° i`.
    let normal = |i: i32| {
        let a = shot.turn + PI / 6.0 + f64::from(i) * PI / 3.0;
        (a.cos(), a.sin())
    };
    let mut sd = f64::MIN;
    for i in 0..6 {
        let (nx, ny) = normal(i);
        sd = sd.max(nx * x + ny * y - apothem);
    }
    // Closed, the blades meet in the centre and cover every pixel.
    let cover = if shot.radius <= 0.0 {
        1.0
    } else {
        (sd + 0.5).clamp(0.0, 1.0)
    };
    if cover <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    // Which blade: seams are the sides extended past their corners, at the angle
    // `normal + acos(apothem / rho)` for a point at distance rho.
    let rho = x.hypot(y).max(apothem).max(1e-6);
    let phi = y.atan2(x);
    let rel = (phi - (shot.turn + PI / 6.0) - (apothem / rho).clamp(-1.0, 1.0).acos())
        .rem_euclid(2.0 * PI);
    let slot = rel / (PI / 3.0);
    let blade = slot.floor() as i32;
    // Distance to the nearer seam: the extended side of this blade or the next.
    let seam_dist = |i: i32| {
        let (nx, ny) = normal(i);
        (nx * x + ny * y - apothem).abs()
    };
    let near = if slot.fract() < 0.5 {
        seam_dist(blade)
    } else {
        seam_dist(blade + 1)
    };
    // Lit from the top left: the blade's middle direction against that light.
    let middle = shot.turn + PI / 6.0 + (f64::from(blade) + 0.5) * PI / 3.0;
    let light = 0.5 + 0.5 * (middle - (-3.0 * PI / 4.0)).cos();
    let mut colour = mix(BLADE_SHADE, BLADE_LIT, light);
    let seam = (SEAM / 2.0 - near + 0.5).clamp(0.0, 1.0) * (rho > apothem + 1.0) as u8 as f64;
    colour = mix(colour, SEAM_INK, seam);
    // The violet rim on the opening's edge, thinner as the opening closes.
    let rim_width = RIM * (apothem / 40.0).min(1.0);
    let rim = (rim_width - sd + 0.5).clamp(0.0, 1.0) * (sd > -0.5) as u8 as f64;
    colour = mix(colour, BRAND, rim);
    (colour, cover)
}

/// Draws one picture as straight-alpha `Rgba8`, `width` x `height` (the design is
/// drawn at 1920x1080 and scaled to fit).
pub fn draw(shot: &Shot, mask: &MarkMask, width: u32, height: u32) -> Vec<u8> {
    let scale = f64::from(width) / f64::from(WIDTH);
    let mut out = vec![0u8; (width * height * 4) as usize];
    let cx = f64::from(width) / 2.0;
    let cy = f64::from(height) / 2.0;
    let mark_px = MARK_BOX * shot.mark_scale * scale;
    for py in 0..height {
        for px in 0..width {
            let x = (f64::from(px) + 0.5 - cx) / scale;
            let y = (f64::from(py) + 0.5 - cy) / scale;
            let mut pixel = iris(shot, x, y);
            if shot.mark > 0.0 {
                let mx = f64::from(px) - (cx - mark_px / 2.0);
                let my = f64::from(py) - (cy - mark_px / 2.0);
                if mx > -1.0 && my > -1.0 && mx < mark_px + 1.0 && my < mark_px + 1.0 {
                    let cover = mask.at(mx / mark_px * 64.0, my / mark_px * 64.0);
                    if cover > 0.0 {
                        let g = ((mx + my) / (2.0 * mark_px)).clamp(0.0, 1.0);
                        let colour = if g < 0.5 {
                            mix(BRAND_LIGHT, BRAND, g * 2.0)
                        } else {
                            mix(BRAND, BRAND_DARK, g * 2.0 - 1.0)
                        };
                        pixel = over(pixel, (colour, cover * shot.mark));
                    }
                }
            }
            let i = ((py * width + px) * 4) as usize;
            let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            if pixel.1 > 0.0 {
                out[i] = byte(pixel.0[0]);
                out[i + 1] = byte(pixel.0[1]);
                out[i + 2] = byte(pixel.0[2]);
            }
            out[i + 3] = byte(pixel.1);
        }
    }
    out
}

fn write_png(
    path: &Path,
    width: u32,
    height: u32,
    frames: &[(Vec<u8>, u16)],
) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    if frames.len() > 1 {
        let count = u32::try_from(frames.len()).map_err(|e| e.to_string())?;
        // Plays once; the media source's own `loop` decides anyway.
        encoder.set_animated(count, 1).map_err(|e| e.to_string())?;
    }
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    for (rgba, delay) in frames {
        if frames.len() > 1 {
            writer
                .set_frame_delay(*delay, FPS)
                .map_err(|e| e.to_string())?;
        }
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    writer.finish().map_err(|e| e.to_string())
}

/// Black behind a picture, for the preview frames.
fn on_black(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for px in out.chunks_exact_mut(4) {
        let a = u16::from(px[3]);
        for c in &mut px[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
        px[3] = 255;
    }
    out
}

pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let preview = match args {
        [] => None,
        [flag, dir] if flag == "--preview" => Some(PathBuf::from(dir)),
        _ => return Err(format!("usage: {USAGE}")),
    };
    let svg_path = root.join("crates/rbs-app/assets/brand/rbs-mark.svg");
    let svg = fs::read_to_string(&svg_path).map_err(|e| format!("{}: {e}", svg_path.display()))?;
    let mark = Mark::from_svg(&svg)?;
    let mask = MarkMask::new(&mark, 1024);
    let shots = shots();
    let mut frames = Vec::with_capacity(shots.len());
    for shot in &shots {
        frames.push((draw(shot, &mask, WIDTH, HEIGHT), shot.frames));
    }
    let dir = root.join("samples/media");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join("rbs-stinger.png");
    write_png(&out, WIDTH, HEIGHT, &frames)?;
    let bytes = fs::metadata(&out).map_err(|e| e.to_string())?.len();
    println!(
        "make-stinger: wrote {} ({} pictures, {} KiB)",
        out.display(),
        frames.len(),
        bytes / 1024
    );
    if let Some(dir) = preview {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (i, (rgba, _)) in frames.iter().enumerate() {
            let path = dir.join(format!("frame-{i:02}.png"));
            write_png(&path, WIDTH, HEIGHT, &[(on_black(rgba), 1)])?;
        }
        println!("make-stinger: preview frames in {}", dir.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark() -> Mark {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let svg = fs::read_to_string(root.join("crates/rbs-app/assets/brand/rbs-mark.svg"))
            .expect("mark");
        Mark::from_svg(&svg).expect("parse")
    }

    fn alpha(rgba: &[u8]) -> impl Iterator<Item = u8> + '_ {
        rgba.chunks_exact(4).map(|p| p[3])
    }

    /// The first and last pictures show nothing; the closed iris covers every pixel,
    /// which is how RBS finds the cut (ADR-0140 decision 3). Drawn at 96x54.
    #[test]
    fn the_iris_opens_clear_and_covers_fully_when_closed() {
        let mark = MarkMask::new(&mark(), 64);
        let shots = shots();
        let first = draw(&shots[0], &mark, 96, 54);
        assert!(alpha(&first).all(|a| a == 0));
        let last = draw(&shots[shots.len() - 1], &mark, 96, 54);
        assert!(alpha(&last).all(|a| a == 0));
        let cut = CLOSE as usize;
        for shot in &shots[cut..cut + FADE_IN as usize + 1] {
            assert!(alpha(&draw(shot, &mark, 96, 54)).all(|a| a == 255));
        }
        // The frame before the cut still shows the program in its centre.
        assert!(iris(&shots[cut - 1], 0.0, 0.0).1 < 1.0);
    }

    #[test]
    fn the_timeline_is_a_little_over_a_second() {
        let total: u32 = shots().iter().map(|s| u32::from(s.frames)).sum();
        assert_eq!(total, 33);
    }

    #[test]
    fn the_mark_path_reads_six_blades() {
        let mark = mark();
        assert_eq!(mark.rings.len(), 6);
        let mask = MarkMask::new(&mark, 256);
        assert!(mask.at(44.0, 12.0) > 0.99);
        assert!(mask.at(32.0, 32.0) < 0.01);
    }
}
