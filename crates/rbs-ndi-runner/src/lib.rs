//! Helper runner library for `rbs-ndi-runner` (ADR-0229).
//!
//! Exposes the hand-declared NDI v5 C ABI ([`ffi`]), the absolute-path runtime loader
//! ([`loader`]), the fast CPU pixel/audio converters ([`convert`]), and the fake runner
//! loop ([`fake`]) used by deterministic in-cloud conformance tests.

pub mod convert;
pub mod fake;
pub mod ffi;
pub mod loader;
