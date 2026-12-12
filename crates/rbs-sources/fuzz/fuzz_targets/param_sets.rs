//! Any bytes as an SPS, a PPS, an Opus packet and an Annex B access unit reach the
//! safe-Rust checks that run before a platform decoder sees anything (ADR-0139
//! decision 11). None may panic, hang or allocate without bound.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rbs_codec::h264::{parse_pps, parse_sps};
use rbs_sources::guest::checks::{ParamSets, opus_samples};

fuzz_target!(|data: &[u8]| {
    let _ = parse_sps(data);
    let _ = parse_pps(data);
    let _ = opus_samples(data);
    // The same bytes as two access units in a row, so a later SPS or PPS is checked
    // against the first one's.
    let mut sets = ParamSets::new();
    let _ = sets.check(data);
    let half = data.len() / 2;
    let _ = sets.check(&data[half..]);
    let _ = sets.size();
});
