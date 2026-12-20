//! Audio meter scale and ballistics (AudioMeter, rule U16).
//!
//! Spec: `docs/specs/ui-design-system.md`, "AudioMeter". Toolkit-neutral: whoever draws
//! the meter (the toolkit, or a native layer per ADR-0035) gets a [`MeterView`] of
//! positions on the scale and only maps them to pixels.

use std::time::Duration;

use crate::layout::Rect;

/// Bottom of the scale in dBFS. Lower levels show as an empty meter.
pub const FLOOR_DB: f32 = -60.0;
/// Top of the scale in dBFS.
pub const TOP_DB: f32 = 0.0;
/// The `color.meter.mid` zone starts here (dBFS).
pub const MID_FROM_DB: f32 = -18.0;
/// The `color.meter.high` zone starts here (dBFS).
pub const HIGH_FROM_DB: f32 = -6.0;
/// A level at or above this (dBFS) latches the clip indicator.
pub const CLIP_DB: f32 = 0.0;
/// The peak-hold line stays at a new peak this long before it falls.
pub const PEAK_HOLD: Duration = Duration::from_millis(1500);
/// How fast the peak-hold line falls after [`PEAK_HOLD`], in dB per second.
pub const PEAK_FALL_DB_PER_S: f32 = 20.0;
/// Thickness of the peak-hold line in logical pixels.
pub const PEAK_LINE: f32 = 2.0;
/// Highest level an accessible value reports (dBFS); higher input is clamped.
pub const MAX_REPORT_DB: f32 = 24.0;
/// Labelled scale marks in dBFS, top to bottom.
pub const SCALE_MARKS_DB: [f32; 7] = [0.0, -6.0, -12.0, -18.0, -24.0, -36.0, -48.0];

/// Position of `db` on the scale: 0 at [`FLOOR_DB`] and below, 1 at [`TOP_DB`] and
/// above, linear in dB between. Not a number maps to 0.
pub fn position(db: f32) -> f32 {
    let p = (db - FLOOR_DB) / (TOP_DB - FLOOR_DB);
    if p.is_nan() { 0.0 } else { p.clamp(0.0, 1.0) }
}

/// `v` clamped to 0..=1; not a number is 0.
fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

/// What one meter shows at one moment, as positions on the scale (see [`position`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterView {
    /// Top of the bar.
    pub level: f32,
    /// The peak-hold line; never below `level`.
    pub peak: f32,
    /// The clip indicator is lit (latched until [`Meter::reset_clip`]).
    pub clipped: bool,
}

impl MeterView {
    /// An empty meter.
    pub const SILENT: MeterView = MeterView {
        level: 0.0,
        peak: 0.0,
        clipped: false,
    };

    /// The lit part of the bar in each colour zone (`color.meter.low`, `.mid`, `.high`),
    /// as `(from, to)` positions with `from <= to`; an unlit zone is empty (`from == to`).
    pub fn zones(&self) -> [(f32, f32); 3] {
        let mid = position(MID_FROM_DB);
        let high = position(HIGH_FROM_DB);
        let level = unit(self.level);
        let band = |from: f32, to: f32| (from, level.clamp(from, to));
        [band(0.0, mid), band(mid, high), band(high, 1.0)]
    }

    /// Where the lit zones and the peak-hold line go inside `bar` (any coordinate space
    /// with the origin at the top left). Levels that are not a number count as 0; a `bar`
    /// that is not finite gives rectangles that are not finite, which drawing code must
    /// skip ([`Rect`] values come from the toolkit's layout).
    pub fn frames(&self, bar: Rect, orientation: Orientation) -> MeterFrames {
        let along = |from: f32, to: f32| match orientation {
            Orientation::Vertical => Rect {
                x: bar.x,
                y: bar.y + bar.h * (1.0 - to),
                w: bar.w,
                h: bar.h * (to - from),
            },
            Orientation::Horizontal => Rect {
                x: bar.x + bar.w * from,
                y: bar.y,
                w: bar.w * (to - from),
                h: bar.h,
            },
        };
        let zones = self.zones().map(|(from, to)| along(from, to));
        let peak = unit(self.peak);
        let peak_line = (peak > 0.0).then(|| match orientation {
            Orientation::Vertical => Rect {
                x: bar.x,
                y: (bar.y + bar.h * (1.0 - peak))
                    .min(bar.y + bar.h - PEAK_LINE)
                    .max(bar.y),
                w: bar.w,
                h: PEAK_LINE.min(bar.h),
            },
            Orientation::Horizontal => Rect {
                x: (bar.x + bar.w * peak - PEAK_LINE).max(bar.x),
                y: bar.y,
                w: PEAK_LINE.min(bar.w),
                h: bar.h,
            },
        });
        let peak_zone = if peak >= position(HIGH_FROM_DB) {
            2
        } else if peak >= position(MID_FROM_DB) {
            1
        } else {
            0
        };
        MeterFrames {
            zones,
            peak: peak_line,
            peak_zone,
        }
    }

    /// The master's loudness bar (ADR-0092 decision 7) read from this view: `level` is
    /// the short-term loudness and `peak` the target, both as positions on the scale.
    /// The fill is the first zone (the others stay empty) and the target is the peak
    /// line: a mark `mark` thick centred on the target, kept inside `bar`.
    pub fn loudness_frames(&self, bar: Rect, orientation: Orientation, mark: f32) -> MeterFrames {
        let level = unit(self.level);
        let target = unit(self.peak);
        let mark = if mark.is_finite() { mark.max(0.0) } else { 0.0 };
        let (fill, line) = match orientation {
            Orientation::Vertical => (
                Rect {
                    x: bar.x,
                    y: bar.y + bar.h * (1.0 - level),
                    w: bar.w,
                    h: bar.h * level,
                },
                Rect {
                    x: bar.x,
                    y: bar.y
                        + (bar.h * (1.0 - target) - mark / 2.0)
                            .min(bar.h - mark)
                            .max(0.0),
                    w: bar.w,
                    h: mark.min(bar.h),
                },
            ),
            Orientation::Horizontal => (
                Rect {
                    x: bar.x,
                    y: bar.y,
                    w: bar.w * level,
                    h: bar.h,
                },
                Rect {
                    x: bar.x + (bar.w * target - mark / 2.0).min(bar.w - mark).max(0.0),
                    y: bar.y,
                    w: mark.min(bar.w),
                    h: bar.h,
                },
            ),
        };
        let empty = |r: Rect| Rect {
            w: 0.0,
            h: 0.0,
            ..r
        };
        MeterFrames {
            zones: [fill, empty(fill), empty(fill)],
            peak: Some(line),
            peak_zone: 0,
        }
    }
}

/// What a bar on a native meter layer shows (ADR-0035).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BarKind {
    /// A level meter: [`MeterView::frames`] in the meter zone colours.
    #[default]
    Level,
    /// The master's loudness bar: [`MeterView::loudness_frames`] with a target mark
    /// `mark` logical pixels thick (`size.meter.target`), in `color.loudness.fill` and
    /// `color.loudness.target`.
    Loudness {
        /// The target mark's thickness.
        mark: f32,
    },
    /// A noise gate's input bar (`GateBar`, spec `audio-filters.md`): `level` fills the
    /// first zone in `color.meter.low`; the second and third zones are the close and the
    /// open threshold as lines `mark` logical pixels thick (`size.meter.peak`) ending at
    /// their positions, in `color.text.secondary` and `color.accent`. Positions are on
    /// the gate's own scale, worked out by the caller.
    Gate {
        /// The close threshold's position, 0..=1.
        close: f32,
        /// The open threshold's position, 0..=1.
        open: f32,
        /// The lines' thickness.
        mark: f32,
    },
    /// A plain fill to `level` in the meter zone colour `zone` (0 low, 1 mid, 2 high):
    /// a noise gate's gain reduction bar.
    Fill {
        /// The meter zone whose colour fills the bar.
        zone: u8,
    },
}

impl BarKind {
    /// Where `view`'s moving parts go inside `bar`.
    pub fn frames(self, view: &MeterView, bar: Rect, orientation: Orientation) -> MeterFrames {
        match self {
            BarKind::Level => view.frames(bar, orientation),
            BarKind::Loudness { mark } => view.loudness_frames(bar, orientation, mark),
            BarKind::Gate { close, open, mark } => {
                view.gate_frames(bar, orientation, [close, open], mark)
            }
            BarKind::Fill { .. } => view.fill_frames(bar, orientation),
        }
    }
}

impl MeterView {
    /// The fill up to `level` from the bar's start, as the first zone; the other zones
    /// are empty and there is no peak line.
    pub fn fill_frames(&self, bar: Rect, orientation: Orientation) -> MeterFrames {
        let fill = along(bar, orientation, 0.0, unit(self.level));
        MeterFrames {
            zones: [fill, empty(fill), empty(fill)],
            peak: None,
            peak_zone: 0,
        }
    }

    /// A noise gate's input bar ([`BarKind::Gate`]): the fill to `level` as the first
    /// zone, and the two thresholds of `lines` (close, open) as the second and third: a
    /// line `mark` thick across the bar that ends at its position, kept inside the bar,
    /// as the toolkit draws it.
    pub fn gate_frames(
        &self,
        bar: Rect,
        orientation: Orientation,
        lines: [f32; 2],
        mark: f32,
    ) -> MeterFrames {
        let mark = if mark.is_finite() { mark.max(0.0) } else { 0.0 };
        let fill = along(bar, orientation, 0.0, unit(self.level));
        let line = |at: f32| {
            let at = unit(at);
            match orientation {
                Orientation::Vertical => Rect {
                    x: bar.x,
                    y: bar.y + (bar.h * (1.0 - at)).min(bar.h - mark).max(0.0),
                    w: bar.w,
                    h: mark.min(bar.h),
                },
                Orientation::Horizontal => Rect {
                    x: bar.x + (bar.w * at - mark).max(0.0),
                    y: bar.y,
                    w: mark.min(bar.w),
                    h: bar.h,
                },
            }
        };
        MeterFrames {
            zones: [fill, line(lines[0]), line(lines[1])],
            peak: None,
            peak_zone: 0,
        }
    }
}

/// The part of `bar` from position `from` to `to` along `orientation`.
fn along(bar: Rect, orientation: Orientation, from: f32, to: f32) -> Rect {
    match orientation {
        Orientation::Vertical => Rect {
            x: bar.x,
            y: bar.y + bar.h * (1.0 - to),
            w: bar.w,
            h: bar.h * (to - from),
        },
        Orientation::Horizontal => Rect {
            x: bar.x + bar.w * from,
            y: bar.y,
            w: bar.w * (to - from),
            h: bar.h,
        },
    }
}

/// `r` with no size, where it is.
fn empty(r: Rect) -> Rect {
    Rect {
        w: 0.0,
        h: 0.0,
        ..r
    }
}

/// Which way a meter's bar grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// From the bottom up.
    Vertical,
    /// From the left to the right.
    Horizontal,
}

/// Rectangles of one meter's moving parts, from [`MeterView::frames`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterFrames {
    /// Lit part of each zone (`color.meter.low`, `.mid`, `.high`); empty when unlit.
    pub zones: [Rect; 3],
    /// The peak-hold line, if the peak is above the floor.
    pub peak: Option<Rect>,
    /// Zone of the peak (0 low, 1 mid, 2 high): the line takes that zone's colour.
    pub peak_zone: usize,
}

/// A meter's accessible value (spec "AudioMeter", Accessibility). Its text comes from one
/// Fluent message, `meter-value`, with the variables `$db` (a number, or absent when
/// silent) and `$clipped` (`"yes"` or `"no"`) and selectors on both, so each language
/// orders the parts itself; [`AccessibleLevel::english`] is the built-in English text
/// until the UI has Fluent strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessibleLevel {
    /// Highest level of the period in whole dBFS; `None` below the scale's floor.
    pub level: Option<i32>,
    /// The clip indicator is lit.
    pub clipped: bool,
}

impl AccessibleLevel {
    /// English text: "silent", "-12 dBFS", "-12 dBFS, clipped".
    pub fn english(&self) -> String {
        let level = match self.level {
            None => "silent".to_owned(),
            Some(db) => format!("{db} dBFS"),
        };
        if self.clipped {
            format!("{level}, clipped")
        } else {
            level
        }
    }

    /// [`Self::english`] in the language shown (ADR-0273).
    pub fn shown(&self) -> String {
        use crate::text::{Message, show};
        let level = match self.level {
            None => Message::app_w_meter_silent(),
            Some(db) => Message::app_w_meter_dbfs(db),
        };
        if self.clipped {
            show(&Message::app_w_meter_clipped(level))
        } else {
            show(&level)
        }
    }
}

/// Ballistics of one meter: the level, the peak-hold line and the clip latch.
///
/// Time is passed in by the caller (time since any fixed start, the same for every
/// call), so tests drive it without sleeping. No allocation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Meter {
    /// Highest level since the last [`Meter::take_report`].
    report_db: f32,
    level_db: f32,
    peak_db: f32,
    peak_at: Duration,
    clipped: bool,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

impl Meter {
    /// A silent meter.
    pub const fn new() -> Self {
        Meter {
            report_db: f32::NEG_INFINITY,
            level_db: f32::NEG_INFINITY,
            peak_db: f32::NEG_INFINITY,
            peak_at: Duration::ZERO,
            clipped: false,
        }
    }

    /// Takes the newest level (dBFS, the peak of the samples since the last update).
    /// Not a number counts as silence.
    pub fn update(&mut self, level_db: f32, now: Duration) {
        let level_db = if level_db.is_nan() {
            f32::NEG_INFINITY
        } else {
            level_db
        };
        self.level_db = level_db;
        if level_db > self.report_db {
            self.report_db = level_db;
        }
        if level_db >= self.peak_at_time(now) {
            self.peak_db = level_db;
            self.peak_at = now;
        }
        if level_db >= CLIP_DB {
            self.clipped = true;
        }
    }

    /// Turns the clip indicator off (the operator acknowledged it).
    pub fn reset_clip(&mut self) {
        self.clipped = false;
    }

    /// The peak-hold value in dBFS at `now`: held for [`PEAK_HOLD`], then falling.
    pub fn peak_at_time(&self, now: Duration) -> f32 {
        let since = now.saturating_sub(self.peak_at);
        match since.checked_sub(PEAK_HOLD) {
            None => self.peak_db,
            Some(falling) => self.peak_db - PEAK_FALL_DB_PER_S * falling.as_secs_f32(),
        }
    }

    /// The level last given to [`Meter::update`], in dBFS.
    pub fn level_db(&self) -> f32 {
        self.level_db
    }

    /// The accessible value since the last call (the highest level since then, and the
    /// clip latch); starts a new report period. Call it at most once per second.
    pub fn take_report(&mut self) -> AccessibleLevel {
        let db = std::mem::replace(&mut self.report_db, f32::NEG_INFINITY);
        let level = if db < FLOOR_DB {
            None
        } else {
            // Whole dB, rounded down so a level never reads higher than it was (-0.4 dBFS
            // must not read as 0 dBFS without "clipped"). Levels above the scale are
            // reported up to MAX_REPORT_DB; anything higher (or infinite) is a bad input.
            Some(db.min(MAX_REPORT_DB).floor() as i32)
        };
        AccessibleLevel {
            level,
            clipped: self.clipped,
        }
    }

    /// What the meter shows at `now`.
    pub fn view(&self, now: Duration) -> MeterView {
        let level = position(self.level_db);
        MeterView {
            level,
            peak: position(self.peak_at_time(now)).max(level),
            clipped: self.clipped,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_loudness_bar_fills_to_the_reading_and_marks_the_target() {
        let bar = Rect {
            x: 10.0,
            y: 20.0,
            w: 6.0,
            h: 100.0,
        };
        let view = MeterView {
            level: 0.25,
            peak: 0.75,
            clipped: false,
        };
        let f = BarKind::Loudness { mark: 2.0 }.frames(&view, bar, Orientation::Vertical);
        assert_eq!(f.zones[0].y, 95.0, "the fill grows from the bottom");
        assert_eq!(f.zones[0].h, 25.0);
        assert_eq!(f.zones[1].h, 0.0, "one colour only");
        assert_eq!(f.zones[2].w, 0.0);
        let mark = f.peak.unwrap_or_default();
        assert_eq!((mark.y, mark.h), (44.0, 2.0), "centred on the target");
        let top = MeterView {
            level: 1.0,
            peak: 1.0,
            clipped: false,
        };
        let f = top.loudness_frames(bar, Orientation::Horizontal, 2.0);
        assert_eq!(f.zones[0].w, 6.0);
        let mark = f.peak.unwrap_or_default();
        assert_eq!(mark.x, 14.0, "a target at the top stays inside the bar");
        assert_eq!(
            BarKind::Level.frames(&view, bar, Orientation::Vertical),
            view.frames(bar, Orientation::Vertical)
        );
    }

    #[test]
    fn the_gate_bar_fills_to_the_input_and_draws_its_thresholds_as_the_toolkit_does() {
        let bar = Rect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 12.0,
        };
        let view = MeterView {
            level: 0.25,
            peak: 0.0,
            clipped: false,
        };
        let kind = BarKind::Gate {
            close: 0.5,
            open: 0.6,
            mark: 2.0,
        };
        let f = kind.frames(&view, bar, Orientation::Horizontal);
        assert_eq!(
            (f.zones[0].x, f.zones[0].w, f.zones[0].h),
            (10.0, 25.0, 12.0)
        );
        // `x: max(0px, parent.width * pos - Tokens.size-meter-peak)` in `GateBar`.
        assert_eq!((f.zones[1].x, f.zones[1].w), (58.0, 2.0), "close line");
        assert_eq!((f.zones[2].x, f.zones[2].w), (68.0, 2.0), "open line");
        assert_eq!(f.peak, None);
        let low = BarKind::Gate {
            close: 0.0,
            open: f32::NAN,
            mark: 2.0,
        }
        .frames(&MeterView::SILENT, bar, Orientation::Horizontal);
        assert_eq!(low.zones[0].w, 0.0, "silent input is empty");
        assert_eq!(low.zones[1].x, 10.0, "a line at the start stays inside");
        assert_eq!(low.zones[2].x, 10.0, "not a number counts as 0");
        let fill = BarKind::Fill { zone: 1 }.frames(
            &MeterView {
                level: 2.0,
                peak: 0.0,
                clipped: false,
            },
            bar,
            Orientation::Horizontal,
        );
        assert_eq!(fill.zones[0].w, 100.0, "the fill stops at the end");
        assert_eq!((fill.zones[1].w, fill.zones[2].w), (0.0, 0.0));
        assert_eq!(fill.peak, None);
    }

    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn position_is_clamped_and_linear() {
        assert_eq!(position(-120.0), 0.0);
        assert_eq!(position(f32::NEG_INFINITY), 0.0);
        assert_eq!(position(f32::NAN), 0.0);
        assert_eq!(position(6.0), 1.0);
        assert_eq!(position(0.0), 1.0);
        assert!((position(-30.0) - 0.5).abs() < 1e-6);
        assert!((position(MID_FROM_DB) - 0.7).abs() < 1e-6);
        assert!((position(HIGH_FROM_DB) - 0.9).abs() < 1e-6);
    }

    #[test]
    fn position_is_monotonic() {
        let mut last = 0.0;
        for i in 0..=1400 {
            let db = -70.0 + i as f32 * 0.05;
            let p = position(db);
            assert!(p >= last, "{db} dB went down");
            assert!((0.0..=1.0).contains(&p));
            last = p;
        }
    }

    #[test]
    fn scale_marks_are_on_the_scale_and_ordered() {
        for pair in SCALE_MARKS_DB.windows(2) {
            assert!(pair[0] > pair[1]);
        }
        for db in SCALE_MARKS_DB {
            assert!((FLOOR_DB..=TOP_DB).contains(&db));
        }
    }

    #[test]
    fn zones_split_the_bar_at_the_zone_marks() {
        let mid = position(MID_FROM_DB);
        let high = position(HIGH_FROM_DB);
        let empty = MeterView::SILENT.zones();
        assert!(empty.iter().all(|(a, b)| a == b));
        let low_only = MeterView {
            level: 0.5,
            ..MeterView::SILENT
        }
        .zones();
        assert_eq!(low_only, [(0.0, 0.5), (mid, mid), (high, high)]);
        let full = MeterView {
            level: 1.0,
            ..MeterView::SILENT
        }
        .zones();
        assert_eq!(full, [(0.0, mid), (mid, high), (high, 1.0)]);
        for i in 0..=100 {
            let level = i as f32 / 100.0;
            let z = MeterView {
                level,
                ..MeterView::SILENT
            }
            .zones();
            let lit: f32 = z.iter().map(|(a, b)| b - a).sum();
            assert!((lit - level).abs() < 1e-5, "{level}");
        }
    }

    #[test]
    fn vertical_frames_grow_from_the_bottom() {
        let bar = Rect {
            x: 10.0,
            y: 20.0,
            w: 8.0,
            h: 100.0,
        };
        let v = MeterView {
            level: 0.8,
            peak: 0.95,
            clipped: false,
        };
        let f = v.frames(bar, Orientation::Vertical);
        // Low zone: 0..0.7 -> y 50..120.
        assert_eq!(
            f.zones[0],
            Rect {
                x: 10.0,
                y: 50.0,
                w: 8.0,
                h: 70.0
            }
        );
        // Mid zone: 0.7..0.8 -> y 40..50.
        assert!((f.zones[1].y - 40.0).abs() < 1e-4 && (f.zones[1].h - 10.0).abs() < 1e-4);
        assert_eq!(f.zones[2].h, 0.0);
        let peak = f.peak.unwrap_or_default();
        assert!((peak.y - 25.0).abs() < 1e-4 && peak.h == PEAK_LINE);
        assert_eq!(f.peak_zone, 2);
    }

    #[test]
    fn horizontal_frames_grow_from_the_left() {
        let bar = Rect {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 6.0,
        };
        let v = MeterView {
            level: 0.5,
            peak: 0.5,
            clipped: false,
        };
        let f = v.frames(bar, Orientation::Horizontal);
        assert_eq!(
            f.zones[0],
            Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 6.0
            }
        );
        assert_eq!(f.zones[1].w, 0.0);
        assert_eq!(
            f.peak,
            Some(Rect {
                x: 98.0,
                y: 0.0,
                w: PEAK_LINE,
                h: 6.0
            })
        );
        assert_eq!(f.peak_zone, 0);
    }

    #[test]
    fn peak_line_stays_inside_the_bar() {
        let bar = Rect {
            x: 0.0,
            y: 0.0,
            w: 4.0,
            h: 50.0,
        };
        for i in 0..=100 {
            let p = i as f32 / 100.0;
            let v = MeterView {
                level: 0.0,
                peak: p,
                clipped: false,
            };
            let f = v.frames(bar, Orientation::Vertical);
            match f.peak {
                None => assert_eq!(p, 0.0),
                Some(r) => assert!(r.y >= 0.0 && r.y + r.h <= 50.0 + 1e-4, "{p}"),
            }
        }
    }

    #[test]
    fn silent_meter_shows_nothing() {
        assert_eq!(Meter::new().view(ms(0)), MeterView::SILENT);
    }

    #[test]
    fn peak_holds_then_falls() {
        let mut m = Meter::new();
        m.update(-12.0, ms(0));
        m.update(-40.0, ms(100));
        // Held.
        assert_eq!(m.peak_at_time(ms(1500)), -12.0);
        // Falling at 20 dB/s after the hold: 0.5 s later, 10 dB lower.
        assert!((m.peak_at_time(ms(2000)) - -22.0).abs() < 1e-3);
        let v = m.view(ms(2000));
        assert!((v.peak - position(-22.0)).abs() < 1e-6);
        assert!((v.level - position(-40.0)).abs() < 1e-6);
    }

    #[test]
    fn peak_never_below_level() {
        let mut m = Meter::new();
        m.update(-6.0, ms(0));
        // Long after the hold the peak has fallen below the new level.
        m.update(-30.0, ms(10_000));
        let v = m.view(ms(10_000));
        assert!(v.peak >= v.level);
    }

    #[test]
    fn a_higher_level_restarts_the_hold() {
        let mut m = Meter::new();
        m.update(-20.0, ms(0));
        m.update(-10.0, ms(1000));
        assert_eq!(m.peak_at_time(ms(2400)), -10.0);
    }

    #[test]
    fn a_level_above_the_falling_peak_takes_over() {
        let mut m = Meter::new();
        m.update(-10.0, ms(0));
        // At 2.0 s the held peak has fallen to -20 dB; -15 dB is above it.
        m.update(-15.0, ms(2000));
        assert_eq!(m.peak_at_time(ms(2000)), -15.0);
        assert_eq!(m.peak_at_time(ms(3000)), -15.0);
    }

    #[test]
    fn clip_latches_until_reset() {
        let mut m = Meter::new();
        m.update(-1.0, ms(0));
        assert!(!m.view(ms(0)).clipped);
        m.update(0.0, ms(33));
        m.update(-50.0, ms(66));
        assert!(m.view(ms(5000)).clipped);
        m.reset_clip();
        assert!(!m.view(ms(5000)).clipped);
    }

    #[test]
    fn nan_views_draw_nothing() {
        let bar = Rect {
            x: 0.0,
            y: 0.0,
            w: 8.0,
            h: 40.0,
        };
        let v = MeterView {
            level: f32::NAN,
            peak: f32::NAN,
            clipped: false,
        };
        let f = v.frames(bar, Orientation::Vertical);
        assert!(f.zones.iter().all(|r| r.h == 0.0));
        assert_eq!(f.peak, None);
    }

    #[test]
    fn peak_line_stays_inside_a_bar_shorter_than_the_line() {
        let bar = Rect {
            x: 0.0,
            y: 10.0,
            w: 8.0,
            h: 1.0,
        };
        let v = MeterView {
            level: 0.0,
            peak: 1.0,
            clipped: false,
        };
        let r = v
            .frames(bar, Orientation::Vertical)
            .peak
            .unwrap_or_default();
        assert!(r.y >= 10.0 && r.y + r.h <= 11.0 + 1e-6, "{r:?}");
    }

    #[test]
    fn accessible_value_reports_the_period_peak() {
        let mut m = Meter::new();
        assert_eq!(m.take_report().english(), "silent");
        m.update(-30.4, ms(0));
        m.update(-12.2, ms(100));
        m.update(-40.0, ms(200));
        assert_eq!(
            m.take_report(),
            AccessibleLevel {
                level: Some(-13),
                clipped: false
            }
        );
        // A new period starts empty.
        assert_eq!(m.take_report().level, None);
        m.update(-70.0, ms(300));
        assert_eq!(m.take_report().english(), "silent");
        m.update(0.4, ms(400));
        assert_eq!(m.take_report().english(), "0 dBFS, clipped");
        m.update(f32::NEG_INFINITY, ms(500));
        assert_eq!(m.take_report().english(), "silent, clipped");
    }

    #[test]
    fn accessible_value_never_reads_higher_than_the_level() {
        let mut m = Meter::new();
        m.update(-0.4, ms(0));
        assert_eq!(m.take_report().english(), "-1 dBFS");
        m.update(-12.9, ms(10));
        assert_eq!(m.take_report().level, Some(-13));
    }

    #[test]
    fn accessible_value_clamps_bad_high_input() {
        let mut m = Meter::new();
        m.update(f32::INFINITY, ms(0));
        assert_eq!(m.take_report().level, Some(MAX_REPORT_DB as i32));
    }

    #[test]
    fn nan_counts_as_silence() {
        let mut m = Meter::new();
        m.update(f32::NAN, ms(0));
        assert_eq!(m.view(ms(0)), MeterView::SILENT);
        assert_eq!(m.level_db(), f32::NEG_INFINITY);
    }
}
