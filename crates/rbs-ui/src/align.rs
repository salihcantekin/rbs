//! Alignment of a dragged box to the canvas and to the other sources (ADR-0232).
//!
//! Toolkit-neutral and pure. A [`Snap`] holds what a drag aligns to, frozen when the
//! drag starts: the canvas and the boxes of the other sources. It pulls a value onto
//! the nearest line within the snap distance, and [`Snap::hit`] says which lines and
//! sizes the finished box now shares, for the drawing. Nothing here runs outside a
//! drag, and the search is one loop over the targets per pointer event.

use crate::layout::Rect;
use crate::transform::{Mark, MarkKind, OUTLINE_WIDTH, Viewport};

/// How close, canvas pixels, two lines must be to count as the same line.
const SAME: f32 = 0.01;
/// Most line segments one hit holds: up to two lines per axis plus the size hints.
pub const MAX_SEGMENTS: usize = 8;

/// What a drag aligns to. Cheap to copy; the targets are borrowed.
#[derive(Debug, Clone, Copy)]
pub struct Snap<'a> {
    /// Canvas width and height.
    pub canvas: [f32; 2],
    /// Snap distance in canvas pixels; 0 or less turns snapping off.
    pub dist: f32,
    /// Boxes of the other visible sources (turned ones as their bounds).
    pub targets: &'a [Rect],
}

/// A straight piece of a guide, canvas pixels (one coordinate is the same at both ends).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    /// One end.
    pub a: [f32; 2],
    /// The other end.
    pub b: [f32; 2],
}

/// The lines and sizes a box shares with its targets, for drawing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Hit {
    segments: [Option<Segment>; MAX_SEGMENTS],
    len: usize,
}

impl Hit {
    /// The segments to draw.
    pub fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        self.segments[..self.len].iter().flatten().copied()
    }

    /// Does it hold nothing.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn push(&mut self, s: Segment) {
        if self.len < MAX_SEGMENTS && !self.segments().any(|o| o == s) {
            self.segments[self.len] = Some(s);
            self.len += 1;
        }
    }
}

/// Which parts of a box take part in a [`Snap::hit`]: start, centre and end of each axis,
/// and whether its width or height is compared.
#[derive(Debug, Clone, Copy, Default)]
pub struct Parts {
    /// Left, centre, right.
    pub x: [bool; 3],
    /// Top, centre, bottom.
    pub y: [bool; 3],
    /// Compare the width with the targets'.
    pub width: bool,
    /// Compare the height with the targets'.
    pub height: bool,
}

impl Parts {
    /// Every line (a moved box).
    pub const ALL: Parts = Parts {
        x: [true; 3],
        y: [true; 3],
        width: false,
        height: false,
    };
}

fn axis(r: Rect, a: usize) -> (f32, f32) {
    if a == 0 { (r.x, r.w) } else { (r.y, r.h) }
}

impl Snap<'_> {
    /// Snapping that does nothing (a turned box being resized).
    pub fn off(canvas: [f32; 2]) -> Snap<'static> {
        Snap {
            canvas,
            dist: 0.0,
            targets: &[],
        }
    }

    fn dist(&self) -> f32 {
        self.dist.max(0.0)
    }

    /// Every line on axis `a` (0 horizontal positions, 1 vertical): the canvas's edges
    /// and centre, then each target's start, centre and end.
    fn lines(&self, a: usize) -> impl Iterator<Item = f32> + '_ {
        let c = self.canvas[a];
        [0.0, c / 2.0, c]
            .into_iter()
            .chain(self.targets.iter().flat_map(move |t| {
                let (s, l) = axis(*t, a);
                [s, s + l / 2.0, s + l]
            }))
    }

    /// The shift that puts the nearest of `points` on the nearest line within the
    /// distance; 0 when none is near.
    fn shift(&self, a: usize, points: &[f32]) -> f32 {
        let d = self.dist();
        if d <= 0.0 {
            return 0.0;
        }
        let mut best = (f32::INFINITY, 0.0);
        for g in self.lines(a) {
            for p in points {
                let s = g - p;
                if s.abs() <= d && s.abs() < best.0 {
                    best = (s.abs(), s);
                }
            }
        }
        best.1
    }

    /// A span of `len` starting at `start` moved so its start, centre or end is on a line.
    pub fn span(&self, a: usize, start: f32, len: f32) -> f32 {
        start + self.shift(a, &[start, start + len / 2.0, start + len])
    }

    /// One edge value moved onto the nearest line.
    pub fn edge(&self, a: usize, v: f32) -> f32 {
        v + self.shift(a, &[v])
    }

    /// A width (`a` = 0) or height (`a` = 1) moved onto the nearest target size within
    /// the distance; unchanged when none is near.
    pub fn size(&self, a: usize, len: f32) -> f32 {
        let d = self.dist();
        if d <= 0.0 {
            return len;
        }
        self.targets
            .iter()
            .map(|t| axis(*t, a).1)
            .filter(|l| (l - len).abs() <= d)
            .min_by(|p, q| (p - len).abs().total_cmp(&(q - len).abs()))
            .unwrap_or(len)
    }

    /// The lines and sizes `r` shares with the canvas and the targets, for drawing.
    /// Empty when snapping is off.
    pub fn hit(&self, r: Rect, parts: Parts) -> Hit {
        let mut out = Hit::default();
        if self.dist() <= 0.0 {
            return out;
        }
        for a in 0..2 {
            let (s, l) = axis(r, a);
            let flags = if a == 0 { parts.x } else { parts.y };
            let other = if a == 0 { (r.y, r.h) } else { (r.x, r.w) };
            for (i, on) in flags.into_iter().enumerate() {
                if !on {
                    continue;
                }
                let p = s + l * i as f32 / 2.0;
                let mut span = (other.0, other.0 + other.1);
                let mut found = false;
                if [0.0, self.canvas[a] / 2.0, self.canvas[a]]
                    .iter()
                    .any(|g| (g - p).abs() < SAME)
                {
                    span = (0.0, self.canvas[1 - a]);
                    found = true;
                }
                for t in self.targets {
                    let (ts, tl) = axis(*t, a);
                    if (0..3).any(|k| (ts + tl * k as f32 / 2.0 - p).abs() < SAME) {
                        let (o, ol) = axis(*t, 1 - a);
                        span = (span.0.min(o), span.1.max(o + ol));
                        found = true;
                    }
                }
                if found {
                    out.push(line(a, p, span));
                }
            }
        }
        for (a, on) in [(0, parts.width), (1, parts.height)] {
            if !on {
                continue;
            }
            let (_, l) = axis(r, a);
            for t in self.targets {
                if (axis(*t, a).1 - l).abs() < SAME {
                    // A segment along the same-sized side of both boxes: the bottom
                    // for a width, the right side for a height.
                    out.push(side(r, a));
                    out.push(side(*t, a));
                }
            }
        }
        out
    }
}

/// A line at `at` on axis `a` between `span` on the other axis.
fn line(a: usize, at: f32, span: (f32, f32)) -> Segment {
    if a == 0 {
        Segment {
            a: [at, span.0],
            b: [at, span.1],
        }
    } else {
        Segment {
            a: [span.0, at],
            b: [span.1, at],
        }
    }
}

/// The bottom side of `r` for a width (`a` = 0), its right side for a height.
fn side(r: Rect, a: usize) -> Segment {
    if a == 0 {
        line(1, r.y + r.h, (r.x, r.x + r.w))
    } else {
        line(0, r.x + r.w, (r.y, r.y + r.h))
    }
}

/// Appends the guide lines of `hit` as marks over the picture in `view`, each
/// [`OUTLINE_WIDTH`] wide ([`MarkKind::Align`]). Not cleared.
pub fn marks(view: &Viewport, hit: &Hit, out: &mut Vec<Mark>) {
    let t = OUTLINE_WIDTH;
    for s in hit.segments() {
        let r = view.to_view(Rect {
            x: s.a[0].min(s.b[0]),
            y: s.a[1].min(s.b[1]),
            w: (s.b[0] - s.a[0]).abs(),
            h: (s.b[1] - s.a[1]).abs(),
        });
        if !(r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite()) {
            continue;
        }
        // A vertical line has no width on the canvas: draw it `t` wide, centred.
        let rect = if s.a[0] == s.b[0] {
            Rect {
                x: r.x - t / 2.0,
                w: t,
                ..r
            }
        } else {
            Rect {
                y: r.y - t / 2.0,
                h: t,
                ..r
            }
        };
        out.push(Mark::upright(rect, MarkKind::Align));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: [f32; 2] = [1920.0, 1080.0];

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn a_span_snaps_to_another_boxes_edge() {
        let t = [r(500.0, 100.0, 200.0, 100.0)];
        let s = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &t,
        };
        // Its right end (303 + 200) is 3 px from the target's left edge.
        assert_eq!(s.span(0, 303.0, 200.0), 300.0);
        // Out of reach stays.
        assert_eq!(s.span(0, 100.0, 200.0), 100.0);
    }

    #[test]
    fn centres_snap_and_the_nearest_line_wins() {
        let t = [r(400.0, 0.0, 100.0, 100.0)];
        let s = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &t,
        };
        // Centre 452 vs the target's centre 450 and its start 400.
        assert_eq!(s.span(0, 402.0, 100.0), 400.0);
        assert_eq!(s.span(0, 398.0, 104.0), 398.0);
    }

    #[test]
    fn the_canvas_is_still_a_target() {
        let s = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &[],
        };
        assert_eq!(s.span(0, 5.0, 100.0), 0.0);
        assert_eq!(s.span(0, 1815.0, 100.0), 1820.0);
    }

    #[test]
    fn zero_distance_snaps_nothing_and_hits_nothing() {
        let t = [r(0.0, 0.0, 10.0, 10.0)];
        let s = Snap {
            canvas: CANVAS,
            dist: 0.0,
            targets: &t,
        };
        assert_eq!(s.span(0, 1.0, 10.0), 1.0);
        assert!(s.hit(r(0.0, 0.0, 10.0, 10.0), Parts::ALL).is_empty());
    }

    #[test]
    fn sizes_snap_to_a_target_size() {
        let t = [r(0.0, 0.0, 300.0, 120.0)];
        let s = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &t,
        };
        assert_eq!(s.size(0, 305.0), 300.0);
        assert_eq!(s.size(0, 330.0), 330.0);
        assert_eq!(s.size(1, 125.0), 120.0);
    }

    #[test]
    fn a_hit_names_the_shared_line_and_spans_both_boxes() {
        let t = [r(500.0, 400.0, 100.0, 100.0)];
        let s = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &t,
        };
        let h = s.hit(r(500.0, 100.0, 50.0, 50.0), Parts::ALL);
        let segs: Vec<Segment> = h.segments().collect();
        // Left edges are shared: a vertical line at 500 from y 100 to 500.
        assert!(segs.contains(&Segment {
            a: [500.0, 100.0],
            b: [500.0, 500.0]
        }));
    }

    #[test]
    fn a_hit_marks_equal_widths_on_both_boxes() {
        let t = [r(800.0, 400.0, 120.0, 100.0)];
        let s = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &t,
        };
        let parts = Parts {
            width: true,
            ..Parts::default()
        };
        let h = s.hit(r(100.0, 100.0, 120.0, 50.0), parts);
        assert_eq!(h.segments().count(), 2);
        let none = s.hit(r(100.0, 100.0, 121.0, 50.0), parts);
        assert!(none.is_empty());
    }

    #[test]
    fn marks_are_thin_rectangles_and_only_for_hits() {
        let t = [r(500.0, 400.0, 100.0, 100.0)];
        let s = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &t,
        };
        let view = Viewport {
            area: r(0.0, 0.0, 960.0, 540.0),
            canvas: CANVAS,
            zoom: Default::default(),
        };
        let mut out = Vec::new();
        marks(&view, &Hit::default(), &mut out);
        assert!(out.is_empty());
        let h = s.hit(r(500.0, 100.0, 50.0, 50.0), Parts::ALL);
        marks(&view, &h, &mut out);
        assert!(!out.is_empty());
        assert!(
            out.iter()
                .all(|m| m.kind == MarkKind::Align && m.angle == 0.0)
        );
        assert!(
            out.iter()
                .all(|m| m.rect.w == OUTLINE_WIDTH || m.rect.h == OUTLINE_WIDTH)
        );
    }
}
