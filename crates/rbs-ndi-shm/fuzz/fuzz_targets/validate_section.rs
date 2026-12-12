//! LibFuzzer target for untrusted NDI shared-memory header and slot validation
//! (ADR-0229 decision 5).
//!
//! Run with `cargo +nightly fuzz run validate_section` inside `crates/rbs-ndi-shm/fuzz`.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    rbs_ndi_shm::fuzz_validate_bytes(data);
});
