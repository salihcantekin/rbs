//! A cursor file read into time-ordered lists the layer looks up per picture.

use std::io::BufRead;

use rbs_cursor::{Header, Line, Position, ReadError, Reader, ShapeDef};

/// Positions written further apart than this are a still pointer that then moved,
/// not two grid samples of one motion, so nothing is interpolated between them.
const GRID_GAP_NS: u64 = 5_000_000;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    t: u64,
    x: f64,
    y: f64,
    v: bool,
}

/// The cursor file of one recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    header: Header,
    shapes: Vec<ShapeDef>,
    points: Vec<Point>,
    /// Time and index into `shapes`.
    shape_at: Vec<(u64, usize)>,
    hidden: Vec<(u64, bool)>,
    /// Time and place of each button press.
    downs: Vec<(u64, [f64; 2])>,
}

impl Timeline {
    /// Reads a whole cursor file. A `shape` line naming no earlier `shape_def` is
    /// ignored, like any line a reader does not know.
    pub fn read<R: BufRead>(input: R) -> Result<Self, ReadError> {
        let mut reader = Reader::new(input)?;
        let mut t = Self {
            header: reader.header().clone(),
            shapes: Vec::new(),
            points: Vec::new(),
            shape_at: Vec::new(),
            hidden: Vec::new(),
            downs: Vec::new(),
        };
        while let Some(line) = reader.next_line() {
            match line? {
                Line::Move { t: at, at: p } | Line::Up { t: at, at: p, .. } => t.point(at, p),
                Line::Wheel { t: at, at: p, .. } => t.point(at, p),
                Line::Down { t: at, at: p, .. } => {
                    t.point(at, p);
                    t.downs.push((at, [p.x, p.y]));
                }
                Line::ShapeDef(def) => {
                    if !t.shapes.iter().any(|s| s.id == def.id) {
                        t.shapes.push(def);
                    }
                }
                Line::Shape { t: at, id } => {
                    if let Some(i) = t.shapes.iter().position(|s| s.id == id) {
                        t.shape_at.push((at, i));
                    }
                }
                Line::Hidden { t: at, hidden } => t.hidden.push((at, hidden)),
                _ => {}
            }
        }
        // The writer keeps time order; a stable sort keeps a file edited by hand usable.
        t.points.sort_by_key(|p| p.t);
        t.shape_at.sort_by_key(|s| s.0);
        t.hidden.sort_by_key(|h| h.0);
        t.downs.sort_by_key(|d| d.0);
        Ok(t)
    }

    fn point(&mut self, t: u64, p: Position) {
        if let Some(last) = self.points.last()
            && last.x == p.x
            && last.y == p.y
            && last.v == p.v
        {
            return;
        }
        self.points.push(Point {
            t,
            x: p.x,
            y: p.y,
            v: p.v,
        });
    }

    /// The header: the master's size and frame duration.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// The shapes, in the order defined; [`Timeline::shape`] indexes into it.
    pub fn shapes(&self) -> &[ShapeDef] {
        &self.shapes
    }

    /// Where the pointer is at `t` (master time from `t0`) and whether the cursor is
    /// visible there; `None` before the first position. Between two grid samples of
    /// one motion the position is interpolated.
    pub fn position(&self, t: u64) -> Option<([f64; 2], bool)> {
        let i = self.points.partition_point(|p| p.t <= t).checked_sub(1)?;
        let a = self.points[i];
        if let Some(b) = self.points.get(i + 1)
            && a.v
            && b.v
            && b.t - a.t <= GRID_GAP_NS
            && b.t > a.t
        {
            #[allow(clippy::cast_precision_loss)] // Nanoseconds below 5 ms.
            let f = (t - a.t) as f64 / (b.t - a.t) as f64;
            return Some(([a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f], true));
        }
        Some(([a.x, a.y], a.v))
    }

    /// When the pointer last moved at or before `t`.
    pub fn moved_at(&self, t: u64) -> Option<u64> {
        let i = self.points.partition_point(|p| p.t <= t).checked_sub(1)?;
        Some(self.points[i].t)
    }

    /// The shape shown at `t`, as an index into [`Timeline::shapes`].
    pub fn shape(&self, t: u64) -> Option<usize> {
        let i = self.shape_at.partition_point(|s| s.0 <= t).checked_sub(1)?;
        Some(self.shape_at[i].1)
    }

    /// Whether the OS hid the cursor at `t`.
    pub fn hidden(&self, t: u64) -> bool {
        self.hidden
            .partition_point(|h| h.0 <= t)
            .checked_sub(1)
            .is_some_and(|i| self.hidden[i].1)
    }

    /// The presses in `from..=to`, oldest first.
    pub fn downs(&self, from: u64, to: u64) -> &[(u64, [f64; 2])] {
        let a = self.downs.partition_point(|d| d.0 < from);
        let b = self.downs.partition_point(|d| d.0 <= to);
        &self.downs[a..b.max(a)]
    }
}
