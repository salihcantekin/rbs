//! The sample output profiles the release package ships (`samples/profiles`, ADR-0227)
//! are made here from the same types the app saves, so they always read. Run with
//! `RBS_REGEN_SAMPLES=1` to rewrite the files after a change to the profile sections.

#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use std::path::PathBuf;

use rbs_studio_host::record_profile::{RateMode, RecordProfile};
use rbs_studio_host::stream_profile::StreamProfile;
use rbs_studio_host::user_session::{RECORDING, STREAM, scrub_profile};
use rbs_user_data::OutputProfile;
use rbs_user_data::document::render;

fn recording(name: &str, quality: u8, audio_kbps: u32) -> (String, OutputProfile) {
    let mut rec = RecordProfile::new();
    rec.rate_control = RateMode::ConstantQuality;
    rec.quality = quality;
    rec.audio_kbps = audio_kbps;
    let mut p = OutputProfile::new();
    p.set(RECORDING, &rec).unwrap();
    (name.to_owned(), p)
}

fn streaming(name: &str, video_kbps: u32) -> (String, OutputProfile) {
    let mut stream = StreamProfile::new();
    stream.encoding.video_kbps = video_kbps;
    stream.encoding.keyframe_seconds = 2;
    let mut p = OutputProfile::new();
    p.set(STREAM, &stream).unwrap();
    (name.to_owned(), p)
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/profiles")
}

#[test]
fn the_shipped_sample_profiles_are_what_the_app_would_save() {
    let regen = std::env::var_os("RBS_REGEN_SAMPLES").is_some();
    let all = [
        (
            "recording-high-quality",
            recording("Recording - high quality", 18, 192),
        ),
        (
            "recording-small-files",
            recording("Recording - small files", 28, 128),
        ),
        ("stream-6000", streaming("Streaming - 6 Mbps", 6000)),
        (
            "stream-low-bandwidth-3000",
            streaming("Streaming - low bandwidth, 3 Mbps", 3000),
        ),
    ];
    for (file, (name, mut profile)) in all {
        scrub_profile(&mut profile);
        let text = render(&profile, Some(&name)).unwrap();
        let path = dir().join(format!("{file}.toml"));
        if regen {
            std::fs::create_dir_all(dir()).unwrap();
            std::fs::write(&path, &text).unwrap();
        }
        let shipped = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (RBS_REGEN_SAMPLES=1 writes it)", path.display()));
        assert_eq!(shipped.replace("\r\n", "\n"), text, "{file}");
    }
}
