//! Drawing into one transparent layer picture and encoding it as PNG.
//!
//! Pixels are straight (not premultiplied) RGBA, as PNG stores them. Only the area
//! drawn last is cleared before the next picture, so a mostly empty 4K picture costs
//! the cursor's area, not the whole frame, until the PNG encoder runs.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // Pixel arithmetic on values clamped to the picture.

/// A straight-alpha RGBA picture: a recorded cursor shape or the standard arrow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes, rows top to bottom.
    pub rgba: Vec<u8>,
}

impl Image {
    /// Reads a PNG (any colour type the decoder expands to 8-bit RGB or RGBA).
    pub fn decode_png(bytes: &[u8]) -> Option<Self> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        let px = (info.width as usize) * (info.height as usize);
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf[..px * 4].to_vec(),
            png::ColorType::Rgb => buf[..px * 3]
                .chunks_exact(3)
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect(),
            png::ColorType::GrayscaleAlpha => buf[..px * 2]
                .chunks_exact(2)
                .flat_map(|c| [c[0], c[0], c[0], c[1]])
                .collect(),
            png::ColorType::Grayscale => buf[..px].iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return None,
        };
        Some(Self {
            width: info.width,
            height: info.height,
            rgba,
        })
    }

    /// Bilinear sample at `(x, y)` in pixel units (pixel centres at `.5`),
    /// premultiplied, transparent outside.
    fn sample(&self, x: f64, y: f64) -> [f64; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let mut out = [0.0; 4];
        for (dx, dy, w) in [
            (0, 0, (1.0 - fx) * (1.0 - fy)),
            (1, 0, fx * (1.0 - fy)),
            (0, 1, (1.0 - fx) * fy),
            (1, 1, fx * fy),
        ] {
            let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
            if w == 0.0
                || px < 0
                || py < 0
                || px >= i64::from(self.width)
                || py >= i64::from(self.height)
            {
                continue;
            }
            let i = (py as usize * self.width as usize + px as usize) * 4;
            let a = f64::from(self.rgba[i + 3]) / 255.0;
            for (c, o) in out.iter_mut().enumerate().take(3) {
                *o += w * f64::from(self.rgba[i + c]) / 255.0 * a;
            }
            out[3] += w * a;
        }
        out
    }
}

/// The standard arrow: black with a white edge, `pt` pixels per point. Returns the
/// image, its size in points and its hot spot in points.
pub(crate) fn arrow(pt: f64) -> (Image, [f64; 2], [f64; 2]) {
    // The classic arrow outline in points, hot spot at the tip, one point of margin.
    const OUTLINE: [[f64; 2]; 7] = [
        [1.0, 1.0],
        [1.0, 18.0],
        [5.0, 14.0],
        [8.0, 21.0],
        [10.5, 20.0],
        [7.5, 13.0],
        [13.0, 13.0],
    ];
    let size = [14.0, 22.0];
    let width = (size[0] * pt).ceil().max(1.0) as u32;
    let height = (size[1] * pt).ceil().max(1.0) as u32;
    let mut rgba = vec![0; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let p = [(f64::from(x) + 0.5) / pt, (f64::from(y) + 0.5) / pt];
            // Signed distance in points, positive inside.
            let d = distance(&OUTLINE, p) * if inside(&OUTLINE, p) { 1.0 } else { -1.0 };
            let alpha = (d * pt + 0.5).clamp(0.0, 1.0);
            if alpha == 0.0 {
                continue;
            }
            let black = ((d - 1.0) * pt + 0.5).clamp(0.0, 1.0);
            let grey = (255.0 * (1.0 - black)).round() as u8;
            let i = (y as usize * width as usize + x as usize) * 4;
            rgba[i..i + 4].copy_from_slice(&[grey, grey, grey, (alpha * 255.0).round() as u8]);
        }
    }
    (
        Image {
            width,
            height,
            rgba,
        },
        size,
        [1.0, 1.0],
    )
}

fn inside(poly: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn distance(poly: &[[f64; 2]], p: [f64; 2]) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (ab, ap) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
        let len = ab[0] * ab[0] + ab[1] * ab[1];
        let t = if len == 0.0 {
            0.0
        } else {
            ((ap[0] * ab[0] + ap[1] * ab[1]) / len).clamp(0.0, 1.0)
        };
        let (dx, dy) = (ap[0] - ab[0] * t, ap[1] - ab[1] * t);
        best = best.min((dx * dx + dy * dy).sqrt());
    }
    best
}

/// One layer picture being drawn.
pub(crate) struct Canvas {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    /// The area drawn since the last clear: x0, y0, x1, y1 (exclusive).
    dirty: Option<[u32; 4]>,
    /// Palette indices of the picture for [`Canvas::encode`], all 0 (transparent)
    /// outside `dirty`; one byte per pixel, reused.
    indices: Vec<u8>,
    /// The area of `indices` written by the last indexed encode, cleared at the next.
    indexed: Option<[u32; 4]>,
}

/// Colours of an indexed picture: index 0 is transparent.
const PALETTE: usize = 256;

impl Canvas {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
            dirty: None,
            indices: vec![0; width as usize * height as usize],
            indexed: None,
        }
    }

    /// Makes the picture transparent again.
    pub(crate) fn clear(&mut self) {
        if let Some([x0, y0, x1, y_end]) = self.dirty.take() {
            let stride = self.width as usize * 4;
            for y in y0..y_end {
                let row = y as usize * stride;
                self.rgba[row + x0 as usize * 4..row + x1 as usize * 4].fill(0);
            }
        }
    }

    /// The pixel box covering `[x0, x1) x [y0, y1)` in picture pixels, clipped.
    fn clip(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) -> Option<[u32; 4]> {
        let w = f64::from(self.width);
        let h = f64::from(self.height);
        let b = [
            x0.floor().clamp(0.0, w) as u32,
            y0.floor().clamp(0.0, h) as u32,
            x1.ceil().clamp(0.0, w) as u32,
            y1.ceil().clamp(0.0, h) as u32,
        ];
        if b[0] >= b[2] || b[1] >= b[3] {
            return None;
        }
        self.dirty = Some(match self.dirty {
            None => b,
            Some(d) => [
                d[0].min(b[0]),
                d[1].min(b[1]),
                d[2].max(b[2]),
                d[3].max(b[3]),
            ],
        });
        Some(b)
    }

    /// Composites a premultiplied colour over pixel `(x, y)`.
    fn over(&mut self, x: u32, y: u32, src: [f64; 4]) {
        if src[3] <= 0.0 {
            return;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let da = f64::from(self.rgba[i + 3]) / 255.0;
        let out_a = src[3] + da * (1.0 - src[3]);
        for c in 0..3 {
            let dc = f64::from(self.rgba[i + c]) / 255.0 * da;
            let v = (src[c] + dc * (1.0 - src[3])) / out_a;
            self.rgba[i + c] = (v * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        self.rgba[i + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    /// Draws `image` with its top-left corner at `at` (picture pixels, fractional),
    /// `scale` picture pixels per image pixel, faded by `opacity`.
    pub(crate) fn image(&mut self, image: &Image, at: [f64; 2], scale: f64, opacity: f64) {
        if scale <= 0.0 || opacity <= 0.0 {
            return;
        }
        let w = f64::from(image.width) * scale;
        let h = f64::from(image.height) * scale;
        let Some([x0, y0, x1, y1]) = self.clip(at[0], at[1], at[0] + w, at[1] + h) else {
            return;
        };
        for y in y0..y1 {
            for x in x0..x1 {
                let sx = (f64::from(x) + 0.5 - at[0]) / scale;
                let sy = (f64::from(y) + 0.5 - at[1]) / scale;
                let s = image.sample(sx, sy).map(|c| c * opacity);
                self.over(x, y, s);
            }
        }
    }

    /// A ring of `radius` and `width` picture pixels around `centre`: white with a
    /// dark edge, so it shows on light and dark pictures, faded by `alpha`.
    pub(crate) fn ring(&mut self, centre: [f64; 2], radius: f64, width: f64, alpha: f64) {
        if alpha <= 0.0 || radius <= 0.0 {
            return;
        }
        let outer = radius + width;
        let Some([x0, y0, x1, y1]) = self.clip(
            centre[0] - outer - 1.0,
            centre[1] - outer - 1.0,
            centre[0] + outer + 1.0,
            centre[1] + outer + 1.0,
        ) else {
            return;
        };
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = f64::from(x) + 0.5 - centre[0];
                let dy = f64::from(y) + 0.5 - centre[1];
                let off = ((dx * dx + dy * dy).sqrt() - radius).abs();
                let edge = (width / 2.0 + 1.0 - off + 0.5).clamp(0.0, 1.0) * alpha * 0.5;
                self.over(x, y, [0.0, 0.0, 0.0, edge]);
                let core = (width / 2.0 - off + 0.5).clamp(0.0, 1.0) * alpha;
                self.over(x, y, [core, core, core, core]);
            }
        }
    }

    /// The picture as a PNG, deflate level 2 without row filters. Every frame of the
    /// layer is a whole picture (ADR-0259), so it is written **indexed** (colour type
    /// 3, a palette with `tRNS` alpha, one byte a pixel) when it has at most 256
    /// colours, as a cursor and its click rings nearly always do: a transparent
    /// 1080p picture is about 2 KB instead of about 8 KB as RGBA. A picture with more
    /// colours is written as 8-bit RGBA, unchanged. Every fully transparent pixel is
    /// index 0, whatever its colour channels hold (straight alpha: it shows nothing).
    /// Level 2: the fast (fdeflate) mode left an RGBA 1080p picture at about 43 KB
    /// (owner's take, 2026-12-15).
    pub(crate) fn encode(&mut self) -> Result<Vec<u8>, png::EncodingError> {
        if let Some([x0, y0, x1, y1]) = self.indexed.take() {
            for y in y0..y1 {
                let row = y as usize * self.width as usize;
                self.indices[row + x0 as usize..row + x1 as usize].fill(0);
            }
        }
        let palette = self.index_dirty();
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_deflate_compression(png::DeflateCompression::Level(2));
        encoder.set_filter(png::Filter::NoFilter);
        match palette {
            Some(colours) => {
                encoder.set_color(png::ColorType::Indexed);
                let rgb: Vec<u8> = colours.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
                let alpha: Vec<u8> = colours.iter().map(|c| c[3]).collect();
                encoder.set_palette(rgb);
                encoder.set_trns(alpha);
                let mut writer = encoder.write_header()?;
                writer.write_image_data(&self.indices)?;
                writer.finish()?;
            }
            None => {
                encoder.set_color(png::ColorType::Rgba);
                let mut writer = encoder.write_header()?;
                writer.write_image_data(&self.rgba)?;
                writer.finish()?;
            }
        }
        Ok(out)
    }

    /// Writes the palette index of every pixel in the drawn area into `indices` and
    /// returns the palette (index 0 transparent), or `None` when the area has more
    /// than 256 colours.
    fn index_dirty(&mut self) -> Option<Vec<[u8; 4]>> {
        let mut colours: Vec<[u8; 4]> = vec![[0; 4]];
        let Some(area @ [x0, y0, x1, y1]) = self.dirty else {
            return Some(colours);
        };
        self.indexed = Some(area);
        let mut lookup: std::collections::HashMap<[u8; 4], u8> = std::collections::HashMap::new();
        let width = self.width as usize;
        for y in y0 as usize..y1 as usize {
            for x in x0 as usize..x1 as usize {
                let i = (y * width + x) * 4;
                let c = [
                    self.rgba[i],
                    self.rgba[i + 1],
                    self.rgba[i + 2],
                    self.rgba[i + 3],
                ];
                let index = if c[3] == 0 {
                    0
                } else if let Some(&index) = lookup.get(&c) {
                    index
                } else if colours.len() < PALETTE {
                    // Below PALETTE (256), so it fits a byte.
                    let index = colours.len() as u8;
                    colours.push(c);
                    lookup.insert(c, index);
                    index
                } else {
                    return None;
                };
                self.indices[y * width + x] = index;
            }
        }
        Some(colours)
    }

    #[cfg(test)]
    pub(crate) fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
mod size_tests {
    use super::Canvas;

    #[test]
    fn a_mostly_transparent_1080p_picture_stays_small() {
        let mut canvas = Canvas::new(1920, 1080);
        canvas.clip(900.0, 500.0, 930.0, 540.0);
        for y in 500..540 {
            for x in 900..930 {
                canvas.over(x, y, [1.0, 1.0, 1.0, 1.0]);
            }
        }
        let png = canvas.encode().unwrap();
        assert!(png.len() < 4 * 1024, "{} bytes", png.len());
        let image = super::Image::decode_png(&png).unwrap();
        let at = |x: usize, y: usize| &image.rgba[(y * 1920 + x) * 4..(y * 1920 + x) * 4 + 4];
        assert_eq!(at(910, 520), [255, 255, 255, 255]);
        assert_eq!(at(10, 10), [0, 0, 0, 0]);
    }

    #[test]
    fn a_picture_with_few_colours_is_indexed_and_decodes_exactly() {
        let mut canvas = Canvas::new(64, 32);
        canvas.clip(0.0, 0.0, 64.0, 4.0);
        // 200 colours, partly transparent: indexed, every pixel back as drawn.
        for i in 0..200u32 {
            let v = f64::from(i) / 255.0;
            canvas.over(i % 64, i / 64, [v * 0.5, v * 0.5, v * 0.5, 0.5]);
        }
        let png = canvas.encode().unwrap();
        assert_eq!(png[25], 3, "colour type 3 (indexed)");
        let image = super::Image::decode_png(&png).unwrap();
        for i in 0..200u32 {
            let (x, y) = (i % 64, i / 64);
            let j = ((y * 64 + x) * 4) as usize;
            assert_eq!(image.rgba[j..j + 4], canvas.pixel(x, y), "pixel {x},{y}");
        }
        // The next picture: index buffer cleared, nothing left of the first.
        canvas.clear();
        canvas.clip(63.0, 31.0, 64.0, 32.0);
        canvas.over(63, 31, [1.0, 1.0, 1.0, 1.0]);
        let image = super::Image::decode_png(&canvas.encode().unwrap()).unwrap();
        assert_eq!(image.rgba[..4], [0, 0, 0, 0], "first picture gone");
    }

    #[test]
    fn a_picture_with_many_colours_stays_rgba() {
        let mut canvas = Canvas::new(32, 32);
        canvas.clip(0.0, 0.0, 32.0, 10.0);
        for i in 0..300u32 {
            let v = f64::from(i) / 300.0;
            canvas.over(i % 32, i / 32, [v, 1.0 - v, 0.25, 1.0]);
        }
        let png = canvas.encode().unwrap();
        assert_eq!(png[25], 6, "colour type 6 (RGBA)");
        let image = super::Image::decode_png(&png).unwrap();
        assert_eq!(image.rgba[..4], canvas.pixel(0, 0));
    }
}
