//! WebRTC adapter of the RBS peer port (`rbs-peer`) on str0m, a sans-IO WebRTC
//! library (ADR-0139 decision 2). Pure-Rust crypto: see [`crypto`].
//!
//! Contract: `docs/specs/peer-port.md`.

pub mod compact;
mod crypto;
pub mod engine;
pub mod lan;
mod link;
pub mod media;
pub mod net;
pub mod payload;
mod receive_queue;
mod receiver;
mod share_transport;
#[cfg(test)]
mod sim_tests;
#[cfg(test)]
mod spike_tests;
pub mod stun;
pub mod turn;

pub use link::{GuestReceiver, WebRtcMedia, WebRtcTransport};
pub use net::{TYPE_ID, WebRtcPeerFactory};
pub use share_transport::{
    GuestShareTransports, RETURN_SCHEME, RETURN_TRANSPORT_ID, ReturnTransports, SHARE_SCHEME,
    SHARE_TRANSPORT_ID, return_url, share_url,
};
