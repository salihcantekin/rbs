//! Shared network-source timeline primitives (ADR-0139 decision 11, ADR-0229 decision 7):
//! the sender-to-master [`ClockMap`], the generic hold-until-release [`HoldQueue`], the
//! byte [`TokenBucket`], and the once-a-minute [`MinuteWindow`] summary timer.
//!
//! Pure, clock-injected code running on a source's own worker thread (never on the
//! render or audio thread). Both the guest source (`guest/`) and the NDI source (`ndi/`)
//! build on these primitives; codec-specific rules (such as H.264 keyframe gating and
//! RTP checks) stay in the source that needs them.

pub mod bucket;
pub mod clock_map;
pub mod count_line;
pub mod jitter;

pub use bucket::TokenBucket;
pub use clock_map::{
    ClockMap, ClockMapConfig, FIT_SECONDS, MAX_DRIFT_PPM, RESYNC_NS, SLEW_NS_PER_S,
};
pub use count_line::{COUNT_LINE_PERIOD, MinuteWindow, sub};
pub use jitter::{Held, HoldCounts, HoldLimits, HoldQueue, HoldResult};
