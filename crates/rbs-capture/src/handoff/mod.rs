//! Building blocks for hardware adapters: the lock-free hand-off of captured surfaces
//! from an OS callback thread to the render thread ([`Ring`]), and deferred release of
//! surfaces whose handle values may still be cached by an importer ([`Graveyard`]).
//! See `docs/specs/capture-port.md`, "Hand-off helpers".
//!

mod graveyard;
mod pacing;
mod ring;
mod surface;

pub use graveyard::{Grave, Graveyard};
pub use pacing::{
    DELAY_MARGIN_NS, FramePacing, MAX_DELAY_NS, MAX_WAITING, PACED_PENDING_LIMIT, paced_ring_slots,
};
pub use ring::{FrameMeta, Ring};
pub use surface::SurfaceConsumer;
