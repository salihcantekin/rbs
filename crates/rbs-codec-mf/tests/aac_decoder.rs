//! The live AAC decoder suite against Media Foundation's AAC decoder (Windows with Media
//! Foundation; it skips where the decoder probes to nothing unless
//! `RBS_REQUIRE_MF_AAC=1`), and what the factory does on other platforms.

#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use rbs_codec::conformance;
use rbs_codec_mf::MfAacDecoderFactory;
use rbs_core::registry::AdapterFactory;

const CASES: [&str; 13] = [
    "lc-48k-stereo/max-frames",
    "lc-48k-stereo/decode",
    "lc-48k-stereo/conceal",
    "lc-48k-stereo/damaged-packet",
    "lc-48k-stereo/foreign-packet",
    "lc-48k-stereo/reset",
    "lc-48k-stereo/raw-with-asc",
    "sbr-24k-mono/decode",
    "sbr-24k-mono/conceal",
    "sbr-24k-mono/damaged-packet",
    "sbr-24k-mono/reset",
    "sbr-24k-mono/raw-with-asc",
    "refuses-six-channels",
];

#[cfg(windows)]
#[test]
fn media_foundation_passes_the_aac_decoder_suite() {
    let factory = MfAacDecoderFactory::new();
    let available = !factory.probe().unwrap().is_empty();
    let required = std::env::var("RBS_REQUIRE_MF_AAC").is_ok_and(|v| v == "1");
    assert!(
        available || !required,
        "RBS_REQUIRE_MF_AAC=1 but the Media Foundation AAC decoder probed to nothing"
    );
    if !available {
        eprintln!("no Media Foundation AAC decoder here: suite skipped");
        return;
    }
    let report = conformance::aac_decoder(&factory);
    eprintln!("{report}");
    report.assert_ran(&CASES);
}

#[cfg(not(windows))]
#[test]
fn off_windows_it_probes_empty_and_refuses_sessions() {
    use rbs_codec::{AudioDecoderConfig, AudioDecoderFactory};
    use rbs_core::media::{AudioFormat, CodecId};

    let factory = MfAacDecoderFactory::new();
    assert!(factory.probe().unwrap().is_empty());
    let config = AudioDecoderConfig::new(CodecId::Aac, AudioFormat::STEREO_48K);
    assert!(factory.create(&config).is_err());
    let report = conformance::aac_decoder(&factory);
    assert!(report.is_success(), "{report}");
    assert!(!CASES.is_empty());
}
