//! A browser page's GPU frame slots on the studio side (ADR-0222 decision 7): the
//! textures (Windows, ADR-0157) or surfaces (macOS, ADR-0167) a helper paints into,
//! lent to the graph as `VideoFrame`s whose lease gives the slot back. Marked low-level
//! crate (P11): the unsafe lease sits here, next to the `rbs-gpu` texture it lends and
//! the `rbs-browser-runner` handover, so `rbs-app` keeps none. `rbs-app` keeps the
//! decision of when to ask and the grave that releases the last reference off the
//! render thread.
//!
//! Empty on other systems, so the workspace builds everywhere.

#[cfg(windows)]
mod d3d;
#[cfg(target_os = "macos")]
mod metal;

#[cfg(windows)]
pub use d3d::PageSlots;
#[cfg(target_os = "macos")]
pub use metal::{Offer, PageSlots};
