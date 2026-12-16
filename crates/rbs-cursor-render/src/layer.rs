//! What each layer picture shows, and drawing it.

#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // Positions in picture pixels, far inside i64 and f64 range.

use rbs_core::timing::FrameRate;

use crate::clock::FileClock;
use crate::draw::{Canvas, Image, arrow};
use crate::style::{RING, ShapeChoice, Style};
use crate::timeline::Timeline;

/// Picture lines the cursor's size in points is measured against: on a 1080-line
/// master a 20-point cursor is 20 pixels tall, on a 2160-line master 40. The file
/// does not know how far the screen was scaled into the master, so the layer keeps
/// the cursor's share of the picture; *size* in the style changes it.
const REFERENCE_LINES: f64 = 1080.0;
/// Click ring radius and line width at full growth, in points.
const RING_RADIUS_PT: f64 = 22.0;
const RING_WIDTH_PT: f64 = 2.5;
/// Positions are compared and drawn in quarter pixels.
const SUBPIXEL: f64 = 4.0;
/// The image index of the standard arrow in a [`State`].
const ARROW: usize = usize::MAX;

/// The layer picture's size, rate and length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerSize {
    /// Width in pixels (the master's).
    pub width: u32,
    /// Height in pixels (the master's).
    pub height: u32,
    /// Pictures per second (the master's, or a lower rate the user picked).
    pub frame_rate: FrameRate,
    /// Number of pictures.
    pub frames: u64,
}

impl LayerSize {
    /// A layer as long as `duration_ns` of the master, in whole frames rounded to
    /// the nearest: the master's frame count when `duration_ns` is its frames at its
    /// rate, give or take the rounding of its last sample (a 599-frame take at 30 fps
    /// that lasts 19.978 s is 599 frames, not 600, so an editor shows both clips the
    /// same length).
    pub fn for_duration(width: u32, height: u32, frame_rate: FrameRate, duration_ns: u64) -> Self {
        let r = frame_rate.per_second();
        let unit = u128::from(r.den()) * 1_000_000_000;
        let frames = (u128::from(duration_ns) * u128::from(r.num()) + unit / 2) / unit;
        Self {
            width,
            height,
            frame_rate,
            frames: u64::try_from(frames).unwrap_or(u64::MAX),
        }
    }

    /// When picture `index` starts, in nanoseconds of layer time (exact, no
    /// accumulated rounding).
    pub fn time_ns(&self, index: u64) -> u64 {
        let r = self.frame_rate.per_second();
        let ns = u128::from(index) * u128::from(r.den()) * 1_000_000_000 / u128::from(r.num());
        u64::try_from(ns).unwrap_or(u64::MAX)
    }
}

/// What one picture shows. Two equal states draw the same pixels, so a picture is
/// written only when its state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct State {
    /// Hot spot in quarter pixels and the image to draw.
    cursor: Option<(i64, i64, usize)>,
    /// Centre in quarter pixels and growth in thousandths of each ring.
    rings: Vec<(i64, i64, u32)>,
}

/// One recording's cursor layer: the timeline, the shape pictures and the style.
pub struct Layer {
    timeline: Timeline,
    shapes: Vec<Option<Image>>,
    arrow: Image,
    arrow_hot_px: [f64; 2],
    style: Style,
    clock: FileClock,
    size: LayerSize,
    /// Picture pixels per cursor point.
    ppt: f64,
    canvas: Canvas,
}

impl Layer {
    /// A layer. `shapes[i]` is the decoded PNG of `timeline.shapes()[i]`, `None`
    /// when it is missing or unreadable (the standard arrow stands in).
    pub fn new(
        timeline: Timeline,
        shapes: Vec<Option<Image>>,
        style: Style,
        clock: FileClock,
        size: LayerSize,
    ) -> Self {
        let style = style.clamped();
        let ppt = f64::from(size.height) / REFERENCE_LINES * f64::from(style.size);
        let (arrow, _, hot) = arrow(ppt);
        Self {
            timeline,
            shapes,
            arrow,
            arrow_hot_px: [hot[0] * ppt, hot[1] * ppt],
            style,
            clock,
            size,
            ppt,
            canvas: Canvas::new(size.width, size.height),
        }
    }

    /// The layer's size, rate and length.
    pub fn size(&self) -> &LayerSize {
        &self.size
    }

    /// Whether shape `index` of the cursor file has its picture (`false`: the
    /// standard arrow stands in); `None` for an index the file does not define.
    pub fn shape_loaded(&self, index: usize) -> Option<bool> {
        self.shapes.get(index).map(Option::is_some)
    }

    fn quarter(v: f64) -> i64 {
        (v * SUBPIXEL).round() as i64
    }

    /// What picture `index` shows.
    pub(crate) fn state(&self, index: u64) -> State {
        let t = self.clock.master_ns(self.size.time_ns(index));
        let mut state = State {
            cursor: None,
            rings: Vec::new(),
        };
        if self.style.click_rings {
            let ring_ns = u64::try_from(RING.as_nanos()).unwrap_or(u64::MAX);
            for &(at, p) in self.timeline.downs(t.saturating_sub(ring_ns - 1), t) {
                let growth = ((t - at) as f64 / ring_ns as f64 * 1000.0) as u32;
                state
                    .rings
                    .push((Self::quarter(p[0]), Self::quarter(p[1]), growth));
            }
        }
        if self.style.opacity <= 0.0 || self.timeline.hidden(t) {
            return state;
        }
        let Some((p, true)) = self.timeline.position(t) else {
            return state;
        };
        if let (Some(still), Some(moved)) = (self.style.hide_when_still, self.timeline.moved_at(t))
            && u128::from(t - moved) >= still.as_nanos()
        {
            return state;
        }
        let image = match (self.style.shape, self.timeline.shape(t)) {
            (ShapeChoice::Recorded, Some(i)) if self.shapes.get(i).is_some_and(Option::is_some) => {
                i
            }
            _ => ARROW,
        };
        state.cursor = Some((Self::quarter(p[0]), Self::quarter(p[1]), image));
        state
    }

    /// Draws `state` and encodes it.
    pub(crate) fn draw(&mut self, state: &State) -> Result<Vec<u8>, png::EncodingError> {
        self.canvas.clear();
        for &(x, y, growth) in &state.rings {
            let p = f64::from(growth.min(1000)) / 1000.0;
            let radius = RING_RADIUS_PT * self.ppt * (0.25 + 0.75 * p);
            let width = (RING_WIDTH_PT * self.ppt).max(1.5);
            self.canvas.ring(
                [x as f64 / SUBPIXEL, y as f64 / SUBPIXEL],
                radius,
                width,
                1.0 - p,
            );
        }
        if let Some((x, y, image)) = state.cursor {
            let at = [x as f64 / SUBPIXEL, y as f64 / SUBPIXEL];
            let opacity = f64::from(self.style.opacity);
            match self.shapes.get(image).and_then(Option::as_ref) {
                Some(img) => {
                    let def = &self.timeline.shapes()[image];
                    let scale = if def.scale > 0.0 {
                        self.ppt / f64::from(def.scale)
                    } else {
                        self.ppt
                    };
                    let top_left = [
                        at[0] - f64::from(def.hot[0]) * self.ppt,
                        at[1] - f64::from(def.hot[1]) * self.ppt,
                    ];
                    self.canvas.image(img, top_left, scale, opacity);
                }
                None => {
                    let top_left = [at[0] - self.arrow_hot_px[0], at[1] - self.arrow_hot_px[1]];
                    self.canvas.image(&self.arrow, top_left, 1.0, opacity);
                }
            }
        }
        self.canvas.encode()
    }
}

#[cfg(test)]
mod tests;
