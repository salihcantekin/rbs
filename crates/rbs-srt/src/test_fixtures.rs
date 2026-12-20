//! The libsrt capture (`tests/fixtures/libsrt-capture.txt`, made by
//! `tests/fixtures/capture.py`) for the known-answer tests. Test support only.

#![allow(clippy::unwrap_used, clippy::expect_used)]

/// The passphrase the capture used.
pub(crate) const PASSPHRASE: &[u8] = b"rbs-fixture-passphrase";
/// The stream id the capture's caller sent.
pub(crate) const STREAM_ID: &[u8] = b"fixture-stream";

const CAPTURE: &str = include_str!("../tests/fixtures/libsrt-capture.txt");

/// Every packet with `label`, in capture order.
pub(crate) fn all(label: &str) -> Vec<Vec<u8>> {
    CAPTURE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once(' '))
        .filter(|(name, _)| *name == label)
        .map(|(_, hex)| decode(hex))
        .collect()
}

/// The first packet with `label`.
pub(crate) fn one(label: &str) -> Vec<u8> {
    all(label).into_iter().next().expect("label in the capture")
}

pub(crate) fn decode(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

/// Whether `payload` is whole MPEG-TS packets (a sync byte every 188 bytes).
pub(crate) fn is_ts(payload: &[u8]) -> bool {
    !payload.is_empty()
        && payload.len().is_multiple_of(188)
        && payload.chunks(188).all(|p| p[0] == 0x47)
}
