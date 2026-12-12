//! Pure, safe validation of untrusted NDI shared-memory headers and ring slots
//! (ADR-0229 decision 5; spec `ndi-source.md` invariant 1).
//!
//! Every field written by the helper process is treated as untrusted input: bounds,
//! format consistency, and strictly increasing sequence numbers are checked before
//! any payload byte is read.

/// Section magic `"RBSN"` (`0x4E53_4252`, little-endian `u32`).
pub const MAGIC: u32 = 0x4E53_4252;
/// Current shared-memory section layout version.
pub const LAYOUT_VERSION: u32 = 1;
/// Number of picture ring slots per receiver section (ADR-0229 decision 5).
pub const PIC_SLOTS: u32 = 6;
/// Default number of sound ring slots per receiver section.
pub const SOUND_SLOTS: u32 = 32;
/// Default sound slot capacity in bytes (16 384 f32 samples = 64 KiB).
pub const DEFAULT_SOUND_SLOT_BYTES: u32 = 64 * 1024;
/// Default picture slot capacity in bytes for one NDI receiver (4K UHD: 3840x2160 NV12
/// or RGBA8, also covering 2160x3840 portrait, 3440x1440 ultrawide, and 1080p).
pub const fn default_picture_capacity(alpha: bool) -> usize {
    if alpha {
        3840 * 2160 * 4
    } else {
        3840 * 2160 * 3 / 2
    }
}
/// Maximum accepted picture width or height in pixels (ADR-0229 decision 5).
pub const MAX_DIMENSION: u32 = 8192;
/// Maximum accepted picture payload size in bytes (128 MiB, ADR-0229 decision 5).
pub const MAX_FRAME_BYTES: usize = 128 * 1024 * 1024;
/// Minimum accepted audio sample rate.
pub const MIN_SAMPLE_RATE: u32 = 8_000;
/// Maximum accepted audio sample rate.
pub const MAX_SAMPLE_RATE: u32 = 192_000;
/// Maximum accepted audio channel count.
pub const MAX_SOUND_CHANNELS: u32 = 8;

/// Pixel layout of a picture ring slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PixelLayout {
    /// 8-bit 4:2:0 semi-planar NV12 (default NDI path).
    Nv12 = 1,
    /// 8-bit straight-alpha RGBA (when `alpha` is enabled).
    Rgba8 = 2,
}

impl PixelLayout {
    /// Decodes a raw wire code.
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(Self::Nv12),
            2 => Some(Self::Rgba8),
            _ => None,
        }
    }
}

/// Colour matrix tag of a picture ring slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ColorMatrix {
    /// ITU-R BT.601 (pictures below 720 lines).
    Bt601 = 1,
    /// ITU-R BT.709 (720 lines and above).
    Bt709 = 2,
}

impl ColorMatrix {
    /// Decodes a raw wire code.
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(Self::Bt601),
            2 => Some(Self::Bt709),
            _ => None,
        }
    }
}

/// Colour code range tag of a picture ring slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ColorRange {
    /// Studio / limited range.
    Limited = 1,
    /// Full range.
    Full = 2,
}

impl ColorRange {
    /// Decodes a raw wire code.
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(Self::Limited),
            2 => Some(Self::Full),
            _ => None,
        }
    }
}

/// Untrusted section header fields read from offset 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawHeader {
    /// Magic word (`MAGIC`).
    pub magic: u32,
    /// Layout version (`LAYOUT_VERSION`).
    pub version: u32,
    /// Picture slot count (`PIC_SLOTS`).
    pub pic_slot_count: u32,
    /// Picture payload capacity per slot in bytes.
    pub pic_slot_payload: u32,
    /// Sound slot count.
    pub sound_slot_count: u32,
    /// Sound payload capacity per slot in bytes.
    pub sound_slot_payload: u32,
}

/// Untrusted picture slot metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawPictureMeta {
    /// Monotonic frame sequence number.
    pub seq: u64,
    /// Sender timestamp in nanoseconds (`i64::MAX` = undefined).
    pub timestamp_ns: i64,
    /// Sender timecode in nanoseconds.
    pub timecode_ns: i64,
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
    /// Row stride in bytes.
    pub stride: u32,
    /// Raw [`PixelLayout`] code.
    pub format: u32,
    /// Raw [`ColorMatrix`] code.
    pub matrix: u32,
    /// Raw [`ColorRange`] code.
    pub range: u32,
    /// Display aspect ratio numerator (0 = square pixels).
    pub aspect_num: u32,
    /// Display aspect ratio denominator (0 = square pixels).
    pub aspect_den: u32,
    /// Payload length in bytes.
    pub len: u32,
}

/// Validated picture slot metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureMeta {
    /// Monotonic frame sequence number.
    pub seq: u64,
    /// Sender timestamp in nanoseconds (`i64::MAX` = undefined).
    pub timestamp_ns: i64,
    /// Sender timecode in nanoseconds.
    pub timecode_ns: i64,
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
    /// Row stride in bytes.
    pub stride: u32,
    /// Pixel layout.
    pub format: PixelLayout,
    /// Colour matrix.
    pub matrix: ColorMatrix,
    /// Colour range.
    pub range: ColorRange,
    /// Display aspect ratio numerator (0 = square pixels).
    pub aspect_num: u32,
    /// Display aspect ratio denominator (0 = square pixels).
    pub aspect_den: u32,
    /// Payload length in bytes.
    pub len: usize,
}

/// Untrusted sound slot metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawSoundMeta {
    /// Monotonic block sequence number.
    pub seq: u64,
    /// Sender timestamp in nanoseconds (`i64::MAX` = undefined).
    pub timestamp_ns: i64,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u32,
    /// Number of audio frames (samples per channel).
    pub frames: u32,
    /// Payload length in bytes (`frames * channels * 4`).
    pub len: u32,
}

/// Validated sound slot metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundMeta {
    /// Monotonic block sequence number.
    pub seq: u64,
    /// Sender timestamp in nanoseconds (`i64::MAX` = undefined).
    pub timestamp_ns: i64,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// Number of audio frames (samples per channel).
    pub frames: u32,
    /// Payload length in bytes.
    pub len: usize,
}

/// Validation failure reason for untrusted shared memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationError {
    /// Wrong magic number.
    BadMagic,
    /// Unsupported layout version.
    UnsupportedVersion,
    /// Invalid slot counts or capacities in header.
    BadRingGeometry,
    /// Sequence number did not strictly increase.
    NonIncreasingSeq,
    /// Width or height is 0, exceeds 8192, or is odd for NV12.
    BadDimensions,
    /// Unknown pixel format, matrix, or range code.
    BadFormat,
    /// Stride is too small for the width and format.
    BadStride,
    /// Payload length disagrees with stride/height/format or exceeds slot/128 MiB cap.
    BadLength,
    /// Audio sample rate, channel count, or frame count is out of bounds.
    BadAudioFormat,
}

/// Validates a raw section header against the mapped byte length.
pub fn validate_header(
    h: RawHeader,
    mapped_len: usize,
    header_bytes: usize,
    slot_header_bytes: usize,
) -> Result<(), ValidationError> {
    if h.magic != MAGIC {
        return Err(ValidationError::BadMagic);
    }
    if h.version != LAYOUT_VERSION {
        return Err(ValidationError::UnsupportedVersion);
    }
    if h.pic_slot_count != PIC_SLOTS
        || h.pic_slot_payload == 0
        || (h.pic_slot_payload as usize) > MAX_FRAME_BYTES
        || h.sound_slot_count == 0
        || h.sound_slot_count > 1024
        || h.sound_slot_payload == 0
        || (h.sound_slot_payload as usize) > 4 * 1024 * 1024
    {
        return Err(ValidationError::BadRingGeometry);
    }
    let pic_stride = slot_header_bytes
        .checked_add(h.pic_slot_payload as usize)
        .ok_or(ValidationError::BadRingGeometry)?;
    let pic_total = pic_stride
        .checked_mul(h.pic_slot_count as usize)
        .ok_or(ValidationError::BadRingGeometry)?;
    let sound_stride = slot_header_bytes
        .checked_add(h.sound_slot_payload as usize)
        .ok_or(ValidationError::BadRingGeometry)?;
    let sound_total = sound_stride
        .checked_mul(h.sound_slot_count as usize)
        .ok_or(ValidationError::BadRingGeometry)?;
    let needed = header_bytes
        .checked_add(pic_total)
        .and_then(|v| v.checked_add(sound_total))
        .ok_or(ValidationError::BadRingGeometry)?;
    if needed > mapped_len {
        return Err(ValidationError::BadRingGeometry);
    }
    Ok(())
}

/// Validates untrusted picture slot metadata before any payload byte is read.
pub fn validate_picture_meta(
    raw: RawPictureMeta,
    slot_capacity: usize,
    last_seq: u64,
) -> Result<PictureMeta, ValidationError> {
    if raw.seq == 0 || raw.seq <= last_seq {
        return Err(ValidationError::NonIncreasingSeq);
    }
    let format = PixelLayout::from_u32(raw.format).ok_or(ValidationError::BadFormat)?;
    let matrix = ColorMatrix::from_u32(raw.matrix).ok_or(ValidationError::BadFormat)?;
    let range = ColorRange::from_u32(raw.range).ok_or(ValidationError::BadFormat)?;
    if raw.width == 0 || raw.height == 0 || raw.width > MAX_DIMENSION || raw.height > MAX_DIMENSION
    {
        return Err(ValidationError::BadDimensions);
    }
    let w = raw.width as usize;
    let h = raw.height as usize;
    let stride = raw.stride as usize;
    let expected_len = match format {
        PixelLayout::Nv12 => {
            if !raw.width.is_multiple_of(2) || !raw.height.is_multiple_of(2) {
                return Err(ValidationError::BadDimensions);
            }
            if stride < w {
                return Err(ValidationError::BadStride);
            }
            let y_bytes = stride.checked_mul(h).ok_or(ValidationError::BadLength)?;
            let uv_bytes = stride
                .checked_mul(h / 2)
                .ok_or(ValidationError::BadLength)?;
            y_bytes
                .checked_add(uv_bytes)
                .ok_or(ValidationError::BadLength)?
        }
        PixelLayout::Rgba8 => {
            let min_stride = w.checked_mul(4).ok_or(ValidationError::BadStride)?;
            if stride < min_stride {
                return Err(ValidationError::BadStride);
            }
            stride.checked_mul(h).ok_or(ValidationError::BadLength)?
        }
    };
    let len = raw.len as usize;
    if len != expected_len || len > MAX_FRAME_BYTES || len > slot_capacity {
        return Err(ValidationError::BadLength);
    }
    Ok(PictureMeta {
        seq: raw.seq,
        timestamp_ns: raw.timestamp_ns,
        timecode_ns: raw.timecode_ns,
        width: raw.width,
        height: raw.height,
        stride: raw.stride,
        format,
        matrix,
        range,
        aspect_num: raw.aspect_num,
        aspect_den: raw.aspect_den,
        len,
    })
}

/// Validates untrusted sound slot metadata before any sample byte is read.
pub fn validate_sound_meta(
    raw: RawSoundMeta,
    slot_capacity: usize,
    last_seq: u64,
) -> Result<SoundMeta, ValidationError> {
    if raw.seq == 0 || raw.seq <= last_seq {
        return Err(ValidationError::NonIncreasingSeq);
    }
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&raw.sample_rate)
        || raw.channels == 0
        || raw.channels > MAX_SOUND_CHANNELS
        || raw.frames == 0
    {
        return Err(ValidationError::BadAudioFormat);
    }
    let expected_len = (raw.frames as usize)
        .checked_mul(raw.channels as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(ValidationError::BadLength)?;
    let len = raw.len as usize;
    if len != expected_len || len > slot_capacity {
        return Err(ValidationError::BadLength);
    }
    let channels = u16::try_from(raw.channels).map_err(|_| ValidationError::BadAudioFormat)?;
    Ok(SoundMeta {
        seq: raw.seq,
        timestamp_ns: raw.timestamp_ns,
        sample_rate: raw.sample_rate,
        channels,
        frames: raw.frames,
        len,
    })
}

/// Parses an untrusted byte slice as a raw header + picture meta + sound meta and runs
/// all validators (used by the fuzz target and property tests).
pub fn fuzz_validate_bytes(data: &[u8]) {
    let u32_at = |off: usize| -> u32 {
        data.get(off..off + 4)
            .and_then(|s| s.try_into().ok())
            .map_or(0, u32::from_le_bytes)
    };
    let u64_at = |off: usize| -> u64 {
        data.get(off..off + 8)
            .and_then(|s| s.try_into().ok())
            .map_or(0, u64::from_le_bytes)
    };
    let header = RawHeader {
        magic: u32_at(0),
        version: u32_at(4),
        pic_slot_count: u32_at(8),
        pic_slot_payload: u32_at(12),
        sound_slot_count: u32_at(16),
        sound_slot_payload: u32_at(20),
    };
    let _ = validate_header(header, data.len().saturating_mul(1024), 128, 64);
    let pic = RawPictureMeta {
        seq: u64_at(24),
        timestamp_ns: u64_at(32) as i64,
        timecode_ns: u64_at(40) as i64,
        width: u32_at(48),
        height: u32_at(52),
        stride: u32_at(56),
        format: u32_at(60),
        matrix: u32_at(64),
        range: u32_at(68),
        aspect_num: u32_at(72),
        aspect_den: u32_at(76),
        len: u32_at(80),
    };
    if let Ok(valid) = validate_picture_meta(pic, MAX_FRAME_BYTES, 0) {
        assert!(valid.width <= MAX_DIMENSION && valid.height <= MAX_DIMENSION);
        assert!(valid.len <= MAX_FRAME_BYTES);
    }
    let snd = RawSoundMeta {
        seq: u64_at(84),
        timestamp_ns: u64_at(92) as i64,
        sample_rate: u32_at(100),
        channels: u32_at(104),
        frames: u32_at(108),
        len: u32_at(112),
    };
    if let Ok(valid) = validate_sound_meta(snd, DEFAULT_SOUND_SLOT_BYTES as usize, 0) {
        assert!(valid.len <= DEFAULT_SOUND_SLOT_BYTES as usize);
        assert_eq!(
            valid.len,
            valid.frames as usize * usize::from(valid.channels) * 4
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good_nv12() -> RawPictureMeta {
        RawPictureMeta {
            seq: 1,
            timestamp_ns: 1_000_000,
            timecode_ns: 0,
            width: 1920,
            height: 1080,
            stride: 1920,
            format: PixelLayout::Nv12 as u32,
            matrix: ColorMatrix::Bt709 as u32,
            range: ColorRange::Limited as u32,
            aspect_num: 16,
            aspect_den: 9,
            len: 1920 * 1080 * 3 / 2,
        }
    }

    #[test]
    fn valid_nv12_and_rgba8_pass_and_invalid_fields_fail() {
        let cap = 4 * 1024 * 1024;
        assert!(validate_picture_meta(good_nv12(), cap, 0).is_ok());
        assert_eq!(
            validate_picture_meta(good_nv12(), cap, 1),
            Err(ValidationError::NonIncreasingSeq)
        );
        let mut bad = good_nv12();
        bad.width = MAX_DIMENSION + 2;
        assert_eq!(
            validate_picture_meta(bad, MAX_FRAME_BYTES, 0),
            Err(ValidationError::BadDimensions)
        );
        let mut odd = good_nv12();
        odd.width = 1921;
        assert_eq!(
            validate_picture_meta(odd, cap, 0),
            Err(ValidationError::BadDimensions)
        );
        let mut bad_len = good_nv12();
        bad_len.len += 1;
        assert_eq!(
            validate_picture_meta(bad_len, cap, 0),
            Err(ValidationError::BadLength)
        );
        let rgba = RawPictureMeta {
            seq: 2,
            format: PixelLayout::Rgba8 as u32,
            width: 1280,
            height: 720,
            stride: 1280 * 4,
            len: 1280 * 720 * 4,
            ..good_nv12()
        };
        assert!(validate_picture_meta(rgba, 8 * 1024 * 1024, 1).is_ok());
    }

    #[test]
    fn property_fuzz_never_accepts_out_of_bounds_or_panics() {
        let mut state: u64 = 0xDEAD_BEEF_CAFE_BABE;
        let mut buf = [0u8; 128];
        for _ in 0..10_000 {
            for chunk in buf.chunks_exact_mut(8) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                chunk.copy_from_slice(&state.to_le_bytes());
            }
            fuzz_validate_bytes(&buf);
        }
    }
}
