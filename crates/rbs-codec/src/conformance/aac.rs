//! The live AAC decoder suite (ADR-0275 decision 7, `docs/specs/backend-ports.md`,
//! "Live decoders").
//!
//! Two clips, made with FFmpeg (`fixtures/README.md`): AAC LC at 48 kHz stereo, and AAC
//! LC at 24 kHz mono, which the adapters decode as HE-AAC (implicit SBR, see
//! [`crate::aac`]) to 48 kHz and 2048 frames per packet. Both are a 440 Hz sine of
//! 0.2 s in ADTS, one frame per packet.

use rbs_core::conformance::{Outcome, Report, guarded, probe_case, set_values};
use rbs_core::media::{AudioFormat, BitstreamFormat, Bytes, CodecId, EncodedPacket};
use rbs_core::time::Timestamp;

use crate::aac::{AacStream, AdtsHeader, MAX_CHANNELS};
use crate::caps;
use crate::decoder::{AudioDecoder, AudioDecoderConfig, AudioDecoderFactory, DecodeError};

const LC_48K_STEREO: &[u8] = include_bytes!("../../fixtures/aac-lc-48k-stereo.adts");
const LC_24K_MONO: &[u8] = include_bytes!("../../fixtures/aac-lc-24k-mono.adts");

/// Frequency of the clips' sine.
pub const AAC_CLIP_TONE_HZ: f64 = 440.0;

/// A short ADTS clip for [`aac_decoder`].
#[derive(Debug, Clone)]
pub struct AacClip {
    /// Case name prefix.
    pub name: &'static str,
    /// One whole ADTS frame per packet, stamped 1024 samples apart at the coded rate.
    pub packets: Vec<EncodedPacket>,
    /// The stream of the ADTS headers.
    pub stream: AacStream,
    /// The configuration a caller passes: the header's rate and channels, no extradata.
    pub config: AudioDecoderConfig,
}

impl AacClip {
    /// The decoded format the suite expects after the first decode.
    pub fn output_format(&self) -> AudioFormat {
        self.stream.output_format()
    }

    /// The same packets without their ADTS headers, for a session configured with the
    /// stream's `AudioSpecificConfig`.
    pub fn raw_packets(&self) -> Vec<EncodedPacket> {
        self.packets
            .iter()
            .filter_map(|p| {
                let header = AdtsHeader::parse(p.data()).ok()?;
                let payload = p.data().slice(header.header_length..);
                EncodedPacket::new(
                    CodecId::Aac,
                    BitstreamFormat::Raw,
                    p.pts(),
                    p.dts(),
                    true,
                    payload,
                )
                .ok()
            })
            .collect()
    }
}

/// Splits an ADTS file into one packet per frame. Stops at the first bad header.
fn clip(name: &'static str, file: &'static [u8]) -> Option<AacClip> {
    let first = AdtsHeader::parse(file).ok()?;
    let stream = AacStream::from_adts(&first).ok()?;
    let rate = u64::from(first.sample_rate());
    let mut packets = Vec::new();
    let mut at = 0;
    while let Ok(h) = AdtsHeader::parse(file.get(at..)?) {
        let data = file.get(at..at + h.frame_length)?;
        let pts = Timestamp::from_nanos(
            1_000_000_007 + packets.len() as u64 * 1024 * 1_000_000_000 / rate,
        );
        packets.push(
            EncodedPacket::new(
                CodecId::Aac,
                BitstreamFormat::Adts,
                pts,
                pts,
                true,
                Bytes::from_static(data),
            )
            .ok()?,
        );
        at += h.frame_length;
        if at >= file.len() {
            break;
        }
    }
    let config = AudioDecoderConfig::new(CodecId::Aac, AacStream::core_format(&stream));
    Some(AacClip {
        name,
        packets,
        stream,
        config,
    })
}

/// The suite's clips: AAC LC 48 kHz stereo, and 24 kHz mono decoded with SBR.
pub fn aac_clips() -> Vec<AacClip> {
    [
        clip("lc-48k-stereo", LC_48K_STEREO),
        clip("sbr-24k-mono", LC_24K_MONO),
    ]
    .into_iter()
    .flatten()
    .collect()
}

type Decoder<'a> = &'a mut dyn AudioDecoder;

/// Runs the live AAC decoder suite against `factory`.
///
/// For each clip: the session is created from the ADTS header's rate and channels;
/// `max_frames` covers SBR (2048); every packet decodes without growing a reserved
/// `out`; `format()` after the first decode is the clip's output format (twice the
/// coded rate with SBR); the decoded sound is the clip's 440 Hz tone at that rate; a
/// session configured with the `AudioSpecificConfig` decodes the same packets without
/// their headers; `conceal` gives one packet of finite samples that fade to silence
/// and refuses other lengths; a damaged packet leaves the session usable; a packet of
/// another codec is `InvalidInput`; `reset` keeps decoding. A configuration of six
/// channels is refused at `create`.
pub fn aac_decoder(factory: &dyn AudioDecoderFactory) -> Report {
    let mut report = Report::default();
    let Some(caps) = probe_case(&mut report, factory) else {
        return report;
    };
    let names = set_values(&caps, &caps::AUDIO_DECODE);
    if !names.iter().any(|n| n == CodecId::Aac.as_str()) {
        report.record(
            "codec.audio.decode",
            Outcome::Skipped("adapter does not declare aac on this machine".into()),
        );
        return report;
    }
    let clips = aac_clips();
    if clips.len() != 2 {
        report.record("clips", Outcome::Failed("a fixture did not parse".into()));
        return report;
    }
    for clip in &clips {
        clip_cases(&mut report, factory, clip);
    }
    let six = AudioDecoderConfig::new(CodecId::Aac, AudioFormat::STEREO_48K)
        .with_extradata(Bytes::from_static(&[0x11, 0xb0]));
    report.check(
        "refuses-six-channels",
        match guarded(|| Ok(factory.create(&six).is_err())) {
            Ok(true) => Ok(()),
            Ok(false) => Err("a 5.1 AudioSpecificConfig was accepted".into()),
            Err(e) => Err(e),
        },
    );
    report
}

fn clip_cases(report: &mut Report, factory: &dyn AudioDecoderFactory, clip: &AacClip) {
    let name = clip.name;
    let mut decoder = match guarded(|| factory.create(&clip.config).map_err(|e| e.to_string())) {
        Ok(d) => d,
        Err(e) => {
            report.record(format!("{name}/create"), Outcome::Failed(e));
            return;
        }
    };
    report.check(
        format!("{name}/max-frames"),
        if decoder.max_frames() >= 2048 {
            Ok(())
        } else {
            Err(format!("max_frames {} below 2048", decoder.max_frames()))
        },
    );
    report.check(
        format!("{name}/decode"),
        guarded(|| decode_clip(decoder.as_mut(), clip, &clip.packets)),
    );
    report.check(
        format!("{name}/conceal"),
        guarded(|| conceal_case(decoder.as_mut(), clip)),
    );
    report.check(
        format!("{name}/damaged-packet"),
        guarded(|| damaged_case(decoder.as_mut(), clip)),
    );
    report.check(
        format!("{name}/foreign-packet"),
        guarded(|| foreign_case(decoder.as_mut())),
    );
    report.check(
        format!("{name}/reset"),
        guarded(|| {
            decoder.reset();
            decode_clip(decoder.as_mut(), clip, &clip.packets)
        }),
    );
    drop(decoder);
    report.check(
        format!("{name}/raw-with-asc"),
        guarded(|| {
            let asc = clip.stream.core_asc();
            let config = clip
                .config
                .clone()
                .with_extradata(Bytes::copy_from_slice(&asc));
            let mut d = factory.create(&config).map_err(|e| e.to_string())?;
            decode_clip(d.as_mut(), clip, &clip.raw_packets())
        }),
    );
}

fn out_buffer(decoder: Decoder<'_>) -> Vec<f32> {
    Vec::with_capacity(decoder.max_frames() * MAX_CHANNELS)
}

/// Decodes `packets`, checks buffers, format and frame counts, and checks the tone.
fn decode_clip(
    decoder: Decoder<'_>,
    clip: &AacClip,
    packets: &[EncodedPacket],
) -> Result<(), String> {
    let mut out = out_buffer(decoder);
    let capacity = out.capacity();
    let expected = clip.output_format();
    let granule = clip.stream.frames_per_packet();
    let channels = expected.channels.channels();
    let mut sound: Vec<f32> = Vec::new();
    let mut total = 0;
    for (i, p) in packets.iter().enumerate() {
        let n = decoder
            .decode(p, &mut out)
            .map_err(|e| format!("packet {i}: {e}"))?;
        if out.capacity() != capacity {
            return Err(format!("packet {i}: decode grew the reserved buffer"));
        }
        if n > decoder.max_frames() {
            return Err(format!(
                "packet {i}: {n} frames, max_frames is {}",
                decoder.max_frames()
            ));
        }
        if n > 0 {
            let format = decoder.format();
            if format != expected {
                return Err(format!(
                    "packet {i}: format {format:?} after decoding, expected {expected:?}"
                ));
            }
            if out.len() != n * channels {
                return Err(format!(
                    "packet {i}: {} samples for {n} frames of {channels} channel(s)",
                    out.len()
                ));
            }
            if out.iter().any(|s| !s.is_finite()) {
                return Err(format!("packet {i}: samples that are not finite"));
            }
        }
        total += n;
        sound.extend(out.iter().step_by(channels));
    }
    // A decoder may hold back up to one packet (priming); the rest must come out.
    let least = packets.len().saturating_sub(2) * granule;
    if total < least {
        return Err(format!(
            "{total} frames from {} packets of {granule}",
            packets.len()
        ));
    }
    check_tone(&sound, expected.sample_rate.hz())
}

/// The second half of the first channel is the clip's tone at `rate`: loud enough, and
/// its zero crossings within 20 % of the tone's (a wrong rate halves or doubles them).
fn check_tone(sound: &[f32], rate: u32) -> Result<(), String> {
    let half = sound.get(sound.len() / 2..).unwrap_or_default();
    if half.len() < 1024 {
        return Err(format!("only {} frames decoded", sound.len()));
    }
    let rms = (half.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / half.len() as f64).sqrt();
    if rms < 0.02 {
        return Err(format!("decoded tone too quiet (rms {rms:.4})"));
    }
    let crossings = half
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count() as f64;
    let expected = 2.0 * AAC_CLIP_TONE_HZ * half.len() as f64 / f64::from(rate);
    if (crossings - expected).abs() > expected * 0.2 {
        return Err(format!(
            "{crossings} zero crossings where a {AAC_CLIP_TONE_HZ} Hz tone at {rate} Hz has {expected:.0}"
        ));
    }
    Ok(())
}

fn conceal_case(decoder: Decoder<'_>, clip: &AacClip) -> Result<(), String> {
    let mut out = out_buffer(decoder);
    let granule = clip.stream.frames_per_packet();
    let channels = clip.output_format().channels.channels();
    for p in clip.packets.iter().take(4) {
        decoder.decode(p, &mut out).map_err(|e| e.to_string())?;
    }
    let n = decoder
        .conceal(granule, &mut out)
        .map_err(|e| format!("conceal {granule}: {e}"))?;
    if n != granule || out.len() != granule * channels {
        return Err(format!(
            "conceal {granule} gave {n} frames, {} samples",
            out.len()
        ));
    }
    if out.iter().any(|s| !s.is_finite()) {
        return Err("concealment is not finite".into());
    }
    let tail = out.get(out.len() - channels..).unwrap_or_default();
    if tail.iter().any(|s| s.abs() > 0.01) {
        return Err(format!("concealment does not fade to silence: {tail:?}"));
    }
    match decoder.conceal(granule - 1, &mut out) {
        Err(DecodeError::InvalidInput(_)) => {}
        other => return Err(format!("conceal {}: {other:?}", granule - 1)),
    }
    let next = clip.packets.get(4).ok_or("clip too short")?;
    decoder
        .decode(next, &mut out)
        .map_err(|e| format!("decode after conceal: {e}"))?;
    Ok(())
}

fn damaged_case(decoder: Decoder<'_>, clip: &AacClip) -> Result<(), String> {
    let mut out = out_buffer(decoder);
    let good = clip.packets.get(5).ok_or("clip too short")?;
    let mut bytes = good.data().to_vec();
    for (i, b) in bytes.iter_mut().enumerate().skip(7) {
        *b = (i as u8).wrapping_mul(0x9d) ^ 0xa5;
    }
    let damaged = EncodedPacket::new(
        CodecId::Aac,
        BitstreamFormat::Adts,
        good.pts(),
        good.dts(),
        true,
        Bytes::from(bytes),
    )
    .map_err(|e| e.to_string())?;
    match decoder.decode(&damaged, &mut out) {
        Ok(_) => {}
        Err(e) if e.is_recoverable() => {}
        Err(e) => return Err(format!("damaged packet: unrecoverable {e}")),
    }
    for p in clip.packets.iter().skip(6) {
        decoder
            .decode(p, &mut out)
            .map_err(|e| format!("decode after a damaged packet: {e}"))?;
    }
    Ok(())
}

fn foreign_case(decoder: Decoder<'_>) -> Result<(), String> {
    let mut out = out_buffer(decoder);
    let opus = EncodedPacket::new(
        CodecId::Opus,
        BitstreamFormat::Raw,
        Timestamp::ZERO,
        Timestamp::ZERO,
        true,
        Bytes::from_static(&[0xfc, 0xff, 0xfe]),
    )
    .map_err(|e| e.to_string())?;
    match decoder.decode(&opus, &mut out) {
        Err(DecodeError::InvalidInput(_)) => Ok(()),
        other => Err(format!("an opus packet gave {other:?}")),
    }
}
