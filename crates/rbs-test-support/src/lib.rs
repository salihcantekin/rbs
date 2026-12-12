//! Helpers shared by RBS tests, benches and cost examples, so each lives once
//! (ADR-0032, `docs/specs/testing-strategy.md`, "Shared test helpers").
//!
//! - [`wait`]: wait for a condition another thread makes true, with a hang guard that
//!   is never a timing (ADR-0032).
//! - `gpu` (feature `gpu`): one GPU context per test process, or a skip when the
//!   machine has no adapter.
//! - [`bench`](mod@bench) (feature `bench`): this process's CPU time and peak memory.
//!
//! Only ever a dev-dependency (`cargo xtask check-layers`). It may write to standard
//! error: a skipped GPU test says so there.

#![forbid(unsafe_code)]

#[cfg(feature = "bench")]
pub mod bench;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod wait;

#[cfg(feature = "bench")]
pub use bench::{cpu_time, peak_rss_mib};
#[cfg(feature = "gpu")]
pub use gpu::gpu_or_skip;
pub use wait::{HANG_GUARD, eventually, wait_until};
