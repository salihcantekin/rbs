//! The plain values a native meter layer draws (ADR-0035, ADR-0222 decision 6): where
//! each meter's moving parts go and in which colours. The UI computes them from its
//! meter model (`rbs-ui`), so this crate knows no UI type; the macOS layer that draws
//! them is [`super::MeterLayer`]. The values exist on every system so the UI's mapping
//! is tested everywhere.

/// A rectangle in the meter layer's coordinates: logical points, top-left origin.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MeterRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// Which way a meter's bar grows; the bar's ends are rounded along it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterAxis {
    /// From the bottom up.
    Vertical,
    /// From the left to the right.
    Horizontal,
}

/// What a bar shows, which decides its colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterBar {
    /// A level meter: the zone colours, the peak line in its zone's colour.
    Level,
    /// The loudness bar: the loudness fill, the target mark in the target colour.
    Loudness,
    /// A noise gate's input bar: the fill in the low zone's colour, the second and
    /// third zones as the close and open threshold lines (square ends).
    Gate,
    /// A plain fill in the colour of zone `zone` (0 low, 1 mid, 2 high; square end).
    Fill {
        /// The zone whose colour fills the bar.
        zone: u8,
    },
}

/// Where one meter is: its bar, its clip indicator, its axis and kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterPlace {
    /// The bar the zones fill.
    pub bar: MeterRect,
    /// The clip indicator, filled while clipped.
    pub clip: MeterRect,
    /// Which way the bar grows.
    pub axis: MeterAxis,
    /// What the bar shows.
    pub kind: MeterBar,
}

/// What one meter shows now: the lit part of each zone (empty when unlit), the
/// peak line and its zone, and whether the clip indicator is lit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MeterFrame {
    /// Lit part of the low, mid and high zone (for the loudness bar, its fill).
    pub zones: [MeterRect; 3],
    /// The peak-hold line (the loudness bar's target mark), if shown.
    pub peak: Option<MeterRect>,
    /// Zone of the peak (0 low, 1 mid, 2 high): the line takes that zone's colour.
    pub peak_zone: usize,
    /// The clip indicator is lit.
    pub clipped: bool,
}

/// An sRGB colour with alpha, 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeterRgba {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha.
    pub a: u8,
}

/// The meter colours of one theme (from its tokens: `color.meter.low`, `.mid`, `.high`,
/// `.clip`, `color.loudness.fill`, `.target`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeterPalette {
    /// The low zone.
    pub low: MeterRgba,
    /// The mid zone.
    pub mid: MeterRgba,
    /// The high zone.
    pub high: MeterRgba,
    /// The lit clip indicator.
    pub clip: MeterRgba,
    /// The loudness bar's fill.
    pub loudness_fill: MeterRgba,
    /// The loudness bar's target mark.
    pub loudness_target: MeterRgba,
    /// The gate bar's close threshold line.
    pub gate_close: MeterRgba,
    /// The gate bar's open threshold line.
    pub gate_open: MeterRgba,
}
