//! Sound-only opens of the Media Foundation adapter (ADR-0277 decision 3), run on Windows.
//!
//! Fixtures: `tone.*` are 0.5 s of a 440 Hz tone at 48 kHz in each offered format
//! (made with `ffmpeg -f lavfi -i sine=frequency=440:sample_rate=48000:duration=0.5
//! -af volume=0.3`, a peak near 0.037, about -29 dBFS), `silent.mp4` is `clip.mp4`
//! without its sound. A codec the machine lacks is a skip with a reason, not a failure.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use rbs_media_decode::{DecodeTarget, MediaDecoderFactory};
use rbs_media_mf::MfMediaFactory;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[cfg(not(windows))]
#[test]
fn other_platforms_refuse_a_sound_only_open() {
    let target = DecodeTarget::none().with_sound_only();
    assert!(
        MfMediaFactory::new()
            .open_for(&fixture("tone.mp3"), &target)
            .is_err()
    );
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::time::Duration;

    use rbs_core::capability::CapabilityValue;
    use rbs_core::registry::AdapterFactory;
    use rbs_media_decode::{DecodeError, caps};

    /// Every offered sound-only extension on this platform (ADR-0277 decision 6).
    const OFFERED: &[&str] = &["mp3", "wav", "m4a", "aac", "flac"];

    fn sound_only() -> DecodeTarget {
        DecodeTarget::none().with_sound_only()
    }

    #[test]
    fn the_adapter_declares_sound_only() {
        let set = MfMediaFactory::new().probe().unwrap();
        assert_eq!(
            set.get(&caps::SOUND_ONLY),
            Some(&CapabilityValue::Flag(true))
        );
    }

    #[test]
    fn each_offered_format_opens_sound_only_and_plays_its_whole_length() {
        for ext in OFFERED {
            let name = format!("tone.{ext}");
            let mut decoder = match MfMediaFactory::new().open_for(&fixture(&name), &sound_only()) {
                Ok(decoder) => decoder,
                Err(DecodeError::Unsupported(why)) => {
                    eprintln!("skipped {name}: {why}");
                    continue;
                }
                Err(e) => panic!("{name}: {e}"),
            };
            assert!(decoder.has_audio(), "{name}");
            assert!(
                decoder.next_picture().unwrap().is_none(),
                "{name}: a picture"
            );
            // Media Foundation's FLAC source states no length (seen on the Windows PR
            // check); the player then shows no end, and a loop still starts again at
            // the end of the stream.
            match decoder.duration() {
                Some(length) => assert!(
                    length > Duration::from_millis(400) && length < Duration::from_millis(600),
                    "{name}: {length:?}"
                ),
                None => assert_eq!(*ext, "flac", "{name}: no stated length"),
            }
            let mut frames = 0usize;
            let mut loudest = 0f32;
            let mut rate = 0;
            while let Some(sample) = decoder.next_sound().unwrap() {
                let channels = usize::from(sample.pcm.channels.max(1));
                frames += sample.pcm.samples.len() / channels;
                rate = sample.pcm.sample_rate;
                loudest = sample
                    .pcm
                    .samples
                    .iter()
                    .fold(loudest, |m, s| m.max(s.abs()));
            }
            assert_eq!(rate, 48_000, "{name}");
            // Not silence: the tone peaks near 0.037 (lossy formats a little lower).
            assert!(loudest > 0.01, "{name}: peak {loudest}");
            // 0.5 s, give or take 50 ms of encoder priming or padding.
            assert!(
                (21_600..=26_400).contains(&frames),
                "{name}: {frames} frames"
            );
        }
    }

    #[test]
    fn a_seek_moves_the_sound() {
        let mut decoder = MfMediaFactory::new()
            .open_for(&fixture("tone.wav"), &sound_only())
            .unwrap();
        decoder.seek(Duration::from_millis(250)).unwrap();
        let first = decoder.next_sound().unwrap().expect("sound after the seek");
        let pts = first.pts.expect("a stamp");
        assert!(
            pts >= Duration::from_millis(200) && pts <= Duration::from_millis(260),
            "{pts:?}"
        );
    }

    #[test]
    fn a_sound_file_opened_for_pictures_is_no_picture() {
        let refused = MfMediaFactory::new().open(&fixture("tone.mp3"));
        assert!(
            matches!(refused, Err(DecodeError::NoPicture)),
            "{:?}",
            refused.err()
        );
    }

    #[test]
    fn a_video_file_opened_sound_only_gives_only_its_sound() {
        let Ok(mut decoder) = MfMediaFactory::new().open_for(&fixture("clip.mp4"), &sound_only())
        else {
            eprintln!("skipped: the AAC decoder is missing");
            return;
        };
        assert!(decoder.next_picture().unwrap().is_none());
        assert!(decoder.next_sound().unwrap().is_some());
    }

    #[test]
    fn a_video_file_without_sound_is_no_sound() {
        let refused = MfMediaFactory::new().open_for(&fixture("silent.mp4"), &sound_only());
        assert!(
            matches!(refused, Err(DecodeError::NoSound)),
            "{:?}",
            refused.err()
        );
    }
}
