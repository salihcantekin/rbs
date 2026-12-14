//! The cursor as a separate track (ADR-0247): while a main-canvas recording runs with
//! the feature on, one cold thread writes the cursor file `<master stem>.cursor.jsonl`
//! and its shapes folder `<master stem>.cursors/` (format: `rbs-cursor`, spec
//! `recording/files.md`, "Cursor track"). The studio starts and stops it
//! ([`crate::Studio::start_cursor_track`]).

use std::fmt;
use std::path::PathBuf;

use rbs_core::time::Timestamp;

pub(crate) mod placement;
pub(crate) mod run;
pub(crate) mod writer;

#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod tests;

/// What a cursor track needs from the recording it belongs to.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorTrackStart {
    /// The master file; the cursor file and shapes folder go beside it.
    pub master: PathBuf,
    /// The manifest's `t0` on the master clock: every line's time counts from it.
    pub t0: Timestamp,
    /// The recording's explicit output size, `None` for the canvas size (ADR-0102).
    pub output: Option<(u32, u32)>,
}

impl CursorTrackStart {
    /// A start for the master `master` of `output` pixels (`None`: the canvas size),
    /// timed from `t0`.
    pub fn new(master: PathBuf, t0: Timestamp, output: Option<(u32, u32)>) -> Self {
        Self { master, t0, output }
    }
}

/// Why a cursor track did not start; the take goes on without it.
#[non_exhaustive]
#[derive(Debug)]
pub enum CursorTrackError {
    /// The studio has no input monitor, or it does not report the pointer
    /// (manifest `[[skipped]] reason = "input_unsupported"`).
    Unsupported,
    /// The OS refuses input access (Input Monitoring on macOS; `"input_permission"`).
    Permission,
    /// A cursor track runs already.
    Running,
    /// Every input subscription is taken.
    Busy,
    /// The cursor file could not be made.
    Io(std::io::Error),
}

impl CursorTrackError {
    /// The manifest's `[[skipped]]` reason for a take left without its cursor file.
    pub fn skip_reason(&self) -> &'static str {
        match self {
            CursorTrackError::Permission => "input_permission",
            CursorTrackError::Unsupported => "input_unsupported",
            CursorTrackError::Running | CursorTrackError::Busy => "input_busy",
            CursorTrackError::Io(_) => "open_failed",
        }
    }
}

impl fmt::Display for CursorTrackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CursorTrackError::Unsupported => f.write_str("this computer reports no pointer"),
            CursorTrackError::Permission => f.write_str("input monitoring is not allowed"),
            CursorTrackError::Running => f.write_str("a cursor track is already recording"),
            CursorTrackError::Busy => f.write_str("too many input subscriptions are open"),
            CursorTrackError::Io(e) => write!(f, "the cursor file could not be made: {e}"),
        }
    }
}

impl std::error::Error for CursorTrackError {}
