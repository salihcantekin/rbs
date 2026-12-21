//! `keeps-decoding-after-damage` (ADR-0276): a session created with
//! [`AfterDecodeError::KeepDecoding`] keeps decoding after the platform fails on a
//! damaged access unit.

use rbs_core::conformance::{Outcome, Report, guarded};
use rbs_core::media::{Bytes, EncodedPacket};

use super::{Decoder, b_frame_clip};
use crate::error::VideoDecodeError;
use crate::h264;
use crate::video_decoder::{AfterDecodeError, VideoDecoderConfig, VideoDecoderFactory};

/// The access unit of [`b_frame_clip`] that is damaged: the first after the IDR, a P
/// picture that later pictures refer to.
pub const DAMAGED_UNIT: usize = 1;
/// Bytes of the damaged unit's last NAL unit (header and slice header) left intact;
/// every byte after them is overwritten with `0xFF`.
pub const DAMAGE_FROM: usize = 16;

/// `packet` with every byte of its last NAL unit after [`DAMAGE_FROM`] set to `0xFF`.
/// `None` when that NAL unit is too short to damage.
pub fn damaged(packet: &EncodedPacket) -> Option<EncodedPacket> {
    let data = packet.data();
    let last = h264::nal_units(data).last()?;
    // `nal_units` lends sub-slices of `data`: the NAL unit starts at this offset.
    let start = last.as_ptr() as usize - data.as_ptr() as usize;
    if last.len() <= DAMAGE_FROM + 8 {
        return None;
    }
    let mut bytes = data.to_vec();
    for b in &mut bytes[start + DAMAGE_FROM..] {
        *b = 0xFF;
    }
    EncodedPacket::new(
        packet.codec(),
        packet.bitstream(),
        packet.pts(),
        packet.dts(),
        packet.keyframe(),
        Bytes::from(bytes),
    )
    .ok()
}

/// Runs the case on a fresh `KeepDecoding` session and records it.
pub(super) fn keeps_decoding_case(report: &mut Report, factory: &dyn VideoDecoderFactory) {
    let clip = b_frame_clip();
    let config = VideoDecoderConfig::h264_annex_b(clip.size)
        .with_after_error(AfterDecodeError::KeepDecoding);
    let outcome = guarded(|| {
        let mut decoder = factory.create(&config).map_err(|e| e.to_string())?;
        run(decoder.as_mut(), &clip.packets)
    });
    report.record(
        "keeps-decoding-after-damage",
        match outcome {
            Ok(None) => Outcome::Passed,
            Ok(Some(why)) => Outcome::Skipped(why),
            Err(e) => Outcome::Failed(e),
        },
    );
}

/// `Ok(None)` passed, `Ok(Some(why))` the platform reported no error on the damage.
fn run(decoder: Decoder<'_>, packets: &[EncodedPacket]) -> Result<Option<String>, String> {
    let bad = packets
        .get(DAMAGED_UNIT)
        .and_then(damaged)
        .ok_or("the B-frame fixture has no unit to damage")?;
    let mut out = Vec::new();
    for p in &packets[..DAMAGED_UNIT] {
        decoder.submit(p).map_err(|e| e.to_string())?;
        decoder.drain(&mut out).map_err(|e| e.to_string())?;
    }
    let submitted = decoder.submit(&bad);
    let drained = decoder.drain(&mut out);
    let failed = |r: &Result<(), VideoDecodeError>| {
        matches!(
            r,
            Err(VideoDecodeError::Failed {
                recoverable: true,
                ..
            })
        )
    };
    if !failed(&submitted) && !failed(&drained) {
        if let Err(e) = submitted.and(drained) {
            return Err(format!(
                "the damaged unit gave {e:?}, not a recoverable Failed"
            ));
        }
        return Ok(Some(
            "the platform decoded the damaged unit without an error (it conceals)".into(),
        ));
    }
    // Every later packet must reach the platform decoder. Whether it can make a picture
    // from a damaged reference is the platform's concealment, not the port's contract
    // (macOS's software decoder fails every picture that refers to the damaged one).
    for (i, p) in packets.iter().enumerate().skip(DAMAGED_UNIT + 1) {
        let r = decoder.submit(p);
        if r == Err(VideoDecodeError::NeedKeyframe) {
            return Err(format!("packet {i} after the damage gave NeedKeyframe"));
        }
        let _ = decoder.drain(&mut out);
        if decoder.stats().need_keyframe {
            return Err(format!("stats.need_keyframe true after packet {i}"));
        }
    }
    Ok(None)
}
