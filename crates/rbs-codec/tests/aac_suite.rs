//! Checks the live AAC decoder suite: a correct fake decoder passes, and one that
//! breaks an invariant fails with the right case. The fake finds each packet in the
//! suite's own clips and plays the clips' tone for it, so it needs no real decoder.
#![allow(clippy::expect_used)]

use rbs_codec::aac::{AacInput, AacStream, Concealer, MAX_FRAMES};
use rbs_codec::conformance::{self, AAC_CLIP_TONE_HZ, AacClip};
use rbs_codec::{
    AudioDecoder, AudioDecoderConfig, AudioDecoderFactory, CreateError, DecodeError, caps,
};
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::{AudioFormat, EncodedPacket};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    /// Reports the coded rate after decoding, ignoring SBR.
    KeepsCoreRate,
    /// Plays the tone at the coded rate while reporting the doubled one.
    WrongPitch,
    /// Concealment repeats the last packet without a fade.
    NoFade,
    /// Accepts any concealment length.
    AnyConcealLength,
    /// A damaged packet breaks the session.
    DamageIsFatal,
}

struct FakeFactory(Fault);

impl AdapterFactory for FakeFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.fake-aac")
    }

    fn display_name(&self) -> &str {
        "fake AAC"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new().with(
            caps::AUDIO_DECODE,
            CapabilityValue::Set(vec!["aac".to_owned()]),
        ))
    }
}

impl AudioDecoderFactory for FakeFactory {
    fn create(&self, config: &AudioDecoderConfig) -> Result<Box<dyn AudioDecoder>, CreateError> {
        let input = AacInput::new(config)?;
        Ok(Box::new(Fake {
            fault: self.0,
            input,
            stream: input.stream(),
            format: config.format,
            clips: conformance::aac_clips(),
            concealer: Concealer::new(),
            broken: false,
        }))
    }
}

struct Fake {
    fault: Fault,
    input: AacInput,
    stream: AacStream,
    format: AudioFormat,
    clips: Vec<AacClip>,
    concealer: Concealer,
    broken: bool,
}

impl Fake {
    /// The index of the packet with this payload in a clip of this stream.
    fn find(&self, payload: &[u8]) -> Option<usize> {
        let clip = self.clips.iter().find(|c| c.stream == self.stream)?;
        clip.raw_packets()
            .iter()
            .position(|p| p.data().as_ref() == payload)
    }
}

impl AudioDecoder for Fake {
    fn format(&self) -> AudioFormat {
        self.format
    }

    fn max_frames(&self) -> usize {
        MAX_FRAMES
    }

    fn decode(&mut self, packet: &EncodedPacket, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        if self.broken {
            return Err(DecodeError::Failed {
                reason: "broken".into(),
                recoverable: false,
            });
        }
        let unit = self.input.split(packet)?;
        self.stream = unit.stream;
        let Some(index) = self.find(unit.payload) else {
            if self.fault == Fault::DamageIsFatal {
                self.broken = true;
            }
            return Err(DecodeError::Corrupt("not a clip packet".into()));
        };
        self.format = if self.fault == Fault::KeepsCoreRate {
            unit.stream.core_format()
        } else {
            unit.stream.output_format()
        };
        let frames = unit.stream.frames_per_packet();
        let channels = self.format.channels.channels();
        let rate = if self.fault == Fault::WrongPitch {
            f64::from(unit.stream.core_rate())
        } else {
            f64::from(self.format.sample_rate.hz())
        };
        for f in 0..frames {
            let t = (index * frames + f) as f64 / rate;
            let s = (t * AAC_CLIP_TONE_HZ * std::f64::consts::TAU).sin() as f32 * 0.125;
            for _ in 0..channels {
                out.push(s);
            }
        }
        self.concealer.remember(out, channels);
        Ok(frames)
    }

    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        let channels = self.format.channels.channels();
        let granule = if self.fault == Fault::AnyConcealLength {
            1
        } else {
            self.stream.frames_per_packet()
        };
        if self.fault == Fault::NoFade {
            out.clear();
            out.resize(frames * channels, 0.5);
            return Ok(frames);
        }
        self.concealer
            .conceal(frames, granule, MAX_FRAMES, channels, out)
    }

    fn reset(&mut self) {
        self.concealer.clear();
    }
}

fn failures(fault: Fault) -> Vec<String> {
    conformance::aac_decoder(&FakeFactory(fault))
        .failures()
        .map(|c| c.name.clone())
        .collect()
}

#[test]
fn a_correct_decoder_passes_every_case() {
    let report = conformance::aac_decoder(&FakeFactory(Fault::None));
    eprintln!("{report}");
    report.assert_ran(&[
        "lc-48k-stereo/decode",
        "lc-48k-stereo/conceal",
        "lc-48k-stereo/damaged-packet",
        "lc-48k-stereo/foreign-packet",
        "lc-48k-stereo/reset",
        "lc-48k-stereo/raw-with-asc",
        "sbr-24k-mono/decode",
        "sbr-24k-mono/raw-with-asc",
        "refuses-six-channels",
    ]);
}

#[test]
fn the_clips_are_short_and_stamped_at_the_coded_rate() {
    let clips = conformance::aac_clips();
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0].packets.len(), 11);
    assert_eq!(clips[0].output_format(), AudioFormat::STEREO_48K);
    assert_eq!(clips[1].stream.core_rate(), 24_000);
    assert_eq!(clips[1].output_format().sample_rate.hz(), 48_000);
    let step = clips[1].packets[1].pts().as_nanos() - clips[1].packets[0].pts().as_nanos();
    assert_eq!(step, 1024 * 1_000_000_000 / 24_000);
}

#[test]
fn ignoring_sbr_fails_the_decode_case() {
    let f = failures(Fault::KeepsCoreRate);
    assert!(f.contains(&"sbr-24k-mono/decode".to_owned()), "{f:?}");
    assert!(!f.iter().any(|n| n.starts_with("lc-48k")), "{f:?}");
}

#[test]
fn a_wrong_pitch_fails_the_decode_case() {
    let f = failures(Fault::WrongPitch);
    assert!(f.contains(&"sbr-24k-mono/decode".to_owned()), "{f:?}");
}

#[test]
fn concealment_without_a_fade_or_with_any_length_fails() {
    assert!(failures(Fault::NoFade).contains(&"lc-48k-stereo/conceal".to_owned()));
    assert!(failures(Fault::AnyConcealLength).contains(&"lc-48k-stereo/conceal".to_owned()));
}

#[test]
fn a_fatal_damaged_packet_fails() {
    let f = failures(Fault::DamageIsFatal);
    assert!(
        f.contains(&"lc-48k-stereo/damaged-packet".to_owned()),
        "{f:?}"
    );
}
