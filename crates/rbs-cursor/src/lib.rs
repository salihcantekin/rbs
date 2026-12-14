//! The cursor track file of a recording (ADR-0247 decision 5,
//! `docs/specs/recording/files.md`, "Cursor track").
//!
//! One JSON object per line (JSON Lines, UTF-8). The first line is the [`Header`];
//! every later line is a [`Line`]. Times are integer nanoseconds from the recording
//! manifest's `t0`; positions are master pixels rounded to 0.01.
//!
//! Reader rules: unknown line kinds and unknown keys are ignored, a header with a
//! higher `format` is refused, and a click or wheel line without `v` takes the last
//! position line's `v`. Every complete line is valid on its own, so a file cut short by
//! a crash reads up to its last complete line.

#![forbid(unsafe_code)]

mod line;
mod read;
mod write;

pub use line::{Button, Header, Line, Position, ShapeDef};
pub use read::{ReadError, Reader};
pub use write::Writer;

/// The format this crate writes and the highest it reads.
pub const FORMAT: u32 = 1;

/// The `kind` of the header line.
pub const KIND: &str = "rbs-cursor";

/// Rounds a pixel coordinate to 0.01, the precision the file keeps.
pub fn round_px(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
