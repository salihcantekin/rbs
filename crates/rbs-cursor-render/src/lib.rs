//! The cursor layer of a recording (ADR-0247 decision 9).
//!
//! Reads a cursor file (`rbs-cursor`) and renders a transparent picture the size of
//! the master at its frame rate: the cursor shape at each position, scaled around its
//! hot spot, with an optional click ring (off by default). Every frame is one sample
//! holding a whole PNG (indexed when it has at most 256 colours), so editors read a
//! constant rate and the master's frame count (ADR-0259). The samples go to a MOV
//! muxer handed in by the caller (`CodecId::Png`), and the chunks are written to the
//! file here, `Patch` chunks included.
//!
//! Time: a cursor line's `t` is master time from the manifest's `t0`. A layer
//! picture at layer time `l` shows the cursor at the master time whose file time is
//! `l + start_offset_ns` of the master ([`FileClock`]): paused spans are skipped, so
//! the layer stays aligned with the master after a pause.

#![forbid(unsafe_code)]

mod clock;
mod draw;
mod layer;
mod master;
mod recording;
mod style;
mod timeline;
mod write;

pub use clock::FileClock;
pub use draw::Image;
pub use layer::{Layer, LayerSize};
pub use recording::{JobError, LayerJob, owed};
pub use style::{RING, ShapeChoice, Style};
pub use timeline::Timeline;
pub use write::{Control, RenderError, Rendered, render_to_file};
