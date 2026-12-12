//! Well-known capability keys of encoder adapters.
//!
//! Values use the stable names of `rbs_core::media` types (`CodecId::as_str`,
//! `MemoryKind::as_str`, `PixelFormat::as_str`). See `docs/specs/output-ports.md`.

use rbs_core::capability::{CapabilityKey, CapabilitySet, CapabilityValue};

pub use rbs_core::registry::HARDWARE;

/// Set: video codecs the adapter encodes (`h264`, `hevc`, `av1`, `vp9`).
pub const VIDEO_ENCODE: CapabilityKey = CapabilityKey::new_static("codec.video.encode");
/// Set: audio codecs the adapter encodes (`aac`, `opus`, `pcm`, `flac`).
pub const AUDIO_ENCODE: CapabilityKey = CapabilityKey::new_static("codec.audio.encode");
/// Set: audio codecs the adapter decodes from live packets (`opus`).
pub const AUDIO_DECODE: CapabilityKey = CapabilityKey::new_static("codec.audio.decode");
/// Set: `<codec>.<profile>` names, for example `h264.high`, `hevc.main10`.
pub const VIDEO_PROFILES: CapabilityKey = CapabilityKey::new_static("codec.video.profiles");
/// Set: bit depths, `8` and/or `10`.
pub const VIDEO_BIT_DEPTH: CapabilityKey = CapabilityKey::new_static("codec.video.bit_depth");
/// IntRange: supported picture widths.
pub const VIDEO_WIDTH: CapabilityKey = CapabilityKey::new_static("codec.video.width");
/// IntRange: supported picture heights.
pub const VIDEO_HEIGHT: CapabilityKey = CapabilityKey::new_static("codec.video.height");
/// Int: highest frame rate at the largest size.
pub const VIDEO_FPS_MAX: CapabilityKey = CapabilityKey::new_static("codec.video.fps.max");
/// Set: rate-control modes, see [`RATE_CONTROL_NAMES`].
pub const VIDEO_RATE_CONTROL: CapabilityKey = CapabilityKey::new_static("codec.video.rate_control");
/// Int: most B-frames between references; 0 when not supported.
pub const VIDEO_B_FRAMES_MAX: CapabilityKey = CapabilityKey::new_static("codec.video.b_frames.max");
/// Prefix of the per-codec B-frame keys, see [`video_b_frames_max_for`].
pub const VIDEO_B_FRAMES_MAX_PREFIX: &str = "codec.video.b_frames.max.";

/// Int, optional: most B-frames a session of `codec` (a [`VIDEO_ENCODE`] value) uses,
/// `codec.video.b_frames.max.<codec>` (ADR-0219). Declared only for a listed codec;
/// [`VIDEO_B_FRAMES_MAX`] is then not above it. Build the key here, never by hand.
pub fn video_b_frames_max_for(codec: &str) -> CapabilityKey {
    CapabilityKey::new(format!("{VIDEO_B_FRAMES_MAX_PREFIX}{codec}"))
}

/// The B-frame bound of `codec` in `caps` (ADR-0219 decision 3): its own key when
/// declared, else [`VIDEO_B_FRAMES_MAX`], else 0. Negative values read as 0.
pub fn b_frames_max(caps: &CapabilitySet, codec: &str) -> u32 {
    let int = |key: &CapabilityKey| match caps.get(key) {
        Some(CapabilityValue::Int(n)) => Some(u32::try_from(*n).unwrap_or(0)),
        _ => None,
    };
    int(&video_b_frames_max_for(codec))
        .or_else(|| int(&VIDEO_B_FRAMES_MAX))
        .unwrap_or(0)
}

/// Set: runtime changes honoured, see [`RECONFIGURE_BITRATE`] and [`RECONFIGURE_KEYFRAME`].
pub const RECONFIGURE: CapabilityKey = CapabilityKey::new_static("codec.reconfigure");
/// Int: concurrent sessions; absent means unlimited.
pub const SESSIONS_MAX: CapabilityKey = CapabilityKey::new_static("codec.sessions.max");
/// Set: input memory kinds (`MemoryKind` names).
pub const INPUT_MEMORY: CapabilityKey = CapabilityKey::new_static("input.memory");
/// Set: input pixel formats (`PixelFormat` names).
pub const INPUT_PIXEL_FORMAT: CapabilityKey = CapabilityKey::new_static("input.pixel_format");
/// Set: audio sample rates in Hz, as decimal strings.
pub const AUDIO_SAMPLE_RATES: CapabilityKey = CapabilityKey::new_static("codec.audio.sample_rates");
/// Int: most audio channels.
pub const AUDIO_CHANNELS_MAX: CapabilityKey = CapabilityKey::new_static("codec.audio.channels.max");

/// Value of [`RECONFIGURE`]: bitrate changes while running.
pub const RECONFIGURE_BITRATE: &str = "bitrate";
/// Value of [`RECONFIGURE`]: keyframe on request.
pub const RECONFIGURE_KEYFRAME: &str = "keyframe";

/// Values of [`VIDEO_RATE_CONTROL`], matching [`crate::RateControl::name`].
/// A slice, so that adding a mode stays a minor change.
pub const RATE_CONTROL_NAMES: &[&str] = &["cbr", "cbr_padded", "vbr", "constant_quality"];

/// Set: video codecs the adapter decodes from live packets (`h264`).
pub const VIDEO_DECODE: CapabilityKey = CapabilityKey::new_static("codec.video.decode");
/// Set: memory kinds a decoder session can hand out (`MemoryKind` names; `system` is
/// always possible).
pub const DECODE_OUTPUT_MEMORY: CapabilityKey = CapabilityKey::new_static("decode.output_memory");
/// Set: `<codec>.<profile>` names a decoder accepts (`h264.high`).
pub const VIDEO_DECODE_PROFILES: CapabilityKey =
    CapabilityKey::new_static("codec.video.decode.profiles");
/// IntRange: picture widths a decoder accepts.
pub const VIDEO_DECODE_WIDTH: CapabilityKey = CapabilityKey::new_static("codec.video.decode.width");
/// IntRange: picture heights a decoder accepts.
pub const VIDEO_DECODE_HEIGHT: CapabilityKey =
    CapabilityKey::new_static("codec.video.decode.height");
/// Int: highest frame rate at the largest size a decoder keeps up with.
pub const VIDEO_DECODE_FPS_MAX: CapabilityKey =
    CapabilityKey::new_static("codec.video.decode.fps.max");
