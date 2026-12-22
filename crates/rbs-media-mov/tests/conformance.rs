//! `rbs-media-mov` against fixtures made once with FFmpeg (`fixtures/make.sh`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use rbs_media_decode::{DecodeError, DecodeTarget, MediaDecoder, MediaDecoderFactory};
use rbs_media_mov::MovFactory;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn open(name: &str) -> Box<dyn MediaDecoder> {
    MovFactory::new()
        .open_for(&fixture(name), &DecodeTarget::none().with_keep_alpha())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The picture `make.sh` draws for frame `n`, as straight-alpha `Rgba8`.
fn expected(n: u32, alpha: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 * 36 * 4);
    for y in 0..36u32 {
        for x in 0..64u32 {
            let in_box = (n * 8..=n * 8 + 7).contains(&x) && (8..=15).contains(&y);
            let a = if in_box { 128 } else { x * 4 };
            out.extend_from_slice(&[
                (x * 4) as u8,
                (y * 7) as u8,
                (n * 40) as u8,
                if alpha { a as u8 } else { 255 },
            ]);
        }
    }
    out
}

fn pixels(decoder: &mut dyn MediaDecoder) -> (Duration, Vec<u8>) {
    let sample = decoder.next_picture().unwrap().expect("a picture");
    let (layout, _, bytes) = sample.picture.system_pixels().expect("system pixels");
    assert_eq!(layout, rbs_media_decode::PictureLayout::Rgba8);
    assert_eq!((sample.picture.width, sample.picture.height), (64, 36));
    assert_eq!(sample.frame_duration, Some(Duration::from_millis(100)));
    (sample.pts.unwrap(), bytes.to_vec())
}

#[test]
fn animation_32_keeps_alpha_through_delta_frames() {
    let mut d = open("anim32.mov");
    assert!(d.has_alpha());
    assert!(!d.has_audio());
    assert_eq!(d.duration(), Some(Duration::from_millis(500)));
    for n in 0..5 {
        let (pts, rgba) = pixels(&mut *d);
        assert_eq!(pts, Duration::from_millis(100 * u64::from(n)));
        assert!(rgba == expected(n, true), "frame {n}");
    }
    assert!(d.next_picture().unwrap().is_none());
}

#[test]
fn animation_24_is_opaque() {
    let mut d = open("anim24.mov");
    assert!(!d.has_alpha());
    for n in 0..5 {
        let (_, rgba) = pixels(&mut *d);
        assert!(rgba == expected(n, false), "frame {n}");
    }
}

#[test]
fn seek_to_a_delta_frame_decodes_from_its_sync_frame() {
    let mut d = open("anim32.mov");
    // Frame 2 is a delta frame after sync frame 0; frame 4 after sync frame 3.
    for (cursor, n) in [(250, 2), (420, 4), (0, 0), (130, 1), (130, 1)] {
        d.seek(Duration::from_millis(cursor)).unwrap();
        let (pts, rgba) = pixels(&mut *d);
        assert_eq!(
            pts,
            Duration::from_millis(100 * u64::from(n)),
            "seek {cursor}"
        );
        assert!(rgba == expected(n, true), "seek {cursor}");
    }
}

#[test]
fn png_pictures_keep_alpha_and_seek() {
    let mut d = open("png.mov");
    assert!(d.has_alpha());
    let (_, rgba) = pixels(&mut *d);
    assert!(rgba == expected(0, true));
    d.seek(Duration::from_millis(310)).unwrap();
    let (pts, rgba) = pixels(&mut *d);
    assert_eq!(pts, Duration::from_millis(300));
    assert!(rgba == expected(3, true));
}

#[test]
fn prores_is_refused_with_its_name() {
    let Err(err) = MovFactory::new().open(&fixture("prores4444.mov")) else {
        panic!("ProRes opened");
    };
    assert_eq!(
        err,
        DecodeError::CodecNotAvailable("Apple ProRes 4444".into())
    );
}

#[test]
fn a_file_that_is_not_a_movie_is_unsupported() {
    let Err(err) = MovFactory::new().open(&fixture("make.sh")) else {
        panic!("a script opened");
    };
    assert!(matches!(err, DecodeError::Unsupported(_)), "{err:?}");
}

#[test]
fn a_cut_file_fails_without_panicking() {
    let dir = std::env::temp_dir().join(format!("rbs-media-mov-cut-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = std::fs::read(fixture("anim32.mov")).unwrap();
    // Every few hundred bytes: a cut never panics, and either fails or plays.
    for len in (0..bytes.len()).step_by(997) {
        let path = dir.join("cut.mov");
        std::fs::write(&path, &bytes[..len]).unwrap();
        if let Ok(mut d) = MovFactory::new().open(&path) {
            while let Ok(Some(_)) = d.next_picture() {}
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The tone of `make.sh`: 0.5 and 0.25 times a 440 Hz sine at 8 kHz, two channels.
fn tone(frame: usize, channel: usize) -> f32 {
    let t = frame as f64 / 8000.0;
    let amp = if channel == 0 { 0.5 } else { 0.25 };
    (amp * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as f32
}

fn all_sound(d: &mut dyn MediaDecoder) -> (Vec<f32>, Duration) {
    let mut out = Vec::new();
    let mut first = None;
    while let Some(s) = d.next_sound().unwrap() {
        assert_eq!((s.pcm.sample_rate, s.pcm.channels), (8000, 2));
        first.get_or_insert(s.pts.unwrap());
        out.extend(s.pcm.samples);
    }
    (out, first.unwrap())
}

#[test]
fn pcm_in_every_layout_and_byte_order_reads_the_same_tone() {
    for (codec, tolerance) in [
        ("pcm_s16le", 1e-4),
        ("pcm_s16be", 1e-4),
        ("pcm_s24le", 1e-4),
        ("pcm_s24be", 1e-4),
        ("pcm_s32le", 1e-4),
        ("pcm_f32le", 1e-6),
        ("pcm_f32be", 1e-6),
        ("pcm_u8", 1e-2),
    ] {
        let mut d = open(&format!("sound_{codec}.mov"));
        assert!(d.has_audio(), "{codec}");
        let (samples, first) = all_sound(&mut *d);
        assert_eq!(first, Duration::ZERO, "{codec}");
        assert_eq!(samples.len(), 1600 * 2, "{codec}");
        for (i, &v) in samples.iter().enumerate() {
            let want = tone(i / 2, i % 2);
            assert!(
                (v - want).abs() <= tolerance,
                "{codec} sample {i}: {v} vs {want}"
            );
        }
    }
}

#[test]
fn seek_moves_the_sound_inside_a_chunk() {
    let mut d = open("sound_pcm_s16le.mov");
    d.seek(Duration::from_millis(150)).unwrap();
    let s = d.next_sound().unwrap().unwrap();
    assert_eq!(s.pts, Some(Duration::from_millis(150)));
    assert!((s.pcm.samples[0] - tone(1200, 0)).abs() <= 1e-4);
}
