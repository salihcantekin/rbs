//! Re-exports the shared sender-to-master [`ClockMap`] (moved to `crate::timeline` in
//! ADR-0229 decision 7) so existing guest callers and tests keep their paths.

pub use crate::timeline::clock_map::{
    ClockMap, ClockMapConfig, FIT_SECONDS, MAX_DRIFT_PPM, RESYNC_NS, SLEW_NS_PER_S,
};
