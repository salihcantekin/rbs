//! The live AAC decoder suite against AudioToolbox (macOS, where AAC decoding is part of
//! every supported version, so the suite must run, not skip), and what the factory does
//! on other platforms.

#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use rbs_codec::conformance;
use rbs_codec_audiotoolbox::AacDecoderFactory;

#[cfg(target_os = "macos")]
#[test]
fn audiotoolbox_passes_the_aac_decoder_suite() {
    let report = conformance::aac_decoder(&AacDecoderFactory::new());
    eprintln!("{report}");
    report.assert_ran(&[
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
    ]);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn off_macos_it_probes_empty_and_refuses_sessions() {
    use rbs_codec::{AudioDecoderConfig, AudioDecoderFactory};
    use rbs_core::media::{AudioFormat, CodecId};
    use rbs_core::registry::AdapterFactory;

    let factory = AacDecoderFactory::new();
    assert!(factory.probe().unwrap().is_empty());
    let config = AudioDecoderConfig::new(CodecId::Aac, AudioFormat::STEREO_48K);
    assert!(factory.create(&config).is_err());
    let report = conformance::aac_decoder(&factory);
    assert!(report.is_success(), "{report}");
    assert!(!rbs_codec_audiotoolbox::decoder_capabilities().is_empty());
}
