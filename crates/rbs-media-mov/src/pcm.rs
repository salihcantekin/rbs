//! Uncompressed QuickTime sound to interleaved `f32` (ADR-0280 decision 1).

use crate::boxes::SoundEntry;

/// How one sample is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sample {
    /// 8-bit unsigned (`raw `).
    U8,
    /// Signed integer of 1 to 4 bytes.
    Int { bytes: u8, little: bool },
    /// IEEE float of 4 or 8 bytes.
    Float { bytes: u8, little: bool },
}

/// A PCM layout: the sample type, channels and bytes of one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) sample: Sample,
    pub(crate) channels: u16,
    pub(crate) bytes_per_frame: usize,
    pub(crate) rate: u32,
}

/// `kAudioFormatFlagIsFloat`, `IsBigEndian`, `IsSignedInteger` of a version 2 `lpcm`.
const LPCM_FLOAT: u32 = 1;
const LPCM_BIG_ENDIAN: u32 = 2;

/// The layout of a sound description, or `None` for a compressed or unknown format.
pub(crate) fn layout(entry: &SoundEntry) -> Option<Layout> {
    let channels = entry.channels;
    let rate = entry.rate.round();
    if channels == 0 || !(1.0..=768_000.0).contains(&rate) {
        return None;
    }
    // Version 1 states its sample size; version 0 states bits.
    let bytes = if entry.version == 1 && entry.bytes_per_sample > 0 {
        u8::try_from(entry.bytes_per_sample).ok()?
    } else {
        u8::try_from(entry.sample_bits / 8).ok()?
    };
    let big_unless_enda = !entry.little_endian.unwrap_or(false);
    let sample = match &entry.format {
        b"raw " if bytes == 1 => Sample::U8,
        b"twos" | b"NONE" if bytes == 1 => Sample::Int {
            bytes: 1,
            little: false,
        },
        b"twos" | b"NONE" if bytes == 2 => Sample::Int {
            bytes: 2,
            little: false,
        },
        b"sowt" if bytes == 1 || bytes == 2 => Sample::Int {
            bytes,
            little: true,
        },
        b"in24" => Sample::Int {
            bytes: 3,
            little: !big_unless_enda,
        },
        b"in32" => Sample::Int {
            bytes: 4,
            little: !big_unless_enda,
        },
        b"fl32" => Sample::Float {
            bytes: 4,
            little: !big_unless_enda,
        },
        b"fl64" => Sample::Float {
            bytes: 8,
            little: !big_unless_enda,
        },
        b"lpcm" if entry.version == 2 => {
            let bits = entry.lpcm_bits;
            let little = entry.lpcm_flags & LPCM_BIG_ENDIAN == 0;
            match (entry.lpcm_flags & LPCM_FLOAT != 0, bits) {
                (true, 32) => Sample::Float { bytes: 4, little },
                (true, 64) => Sample::Float { bytes: 8, little },
                (false, 8 | 16 | 24 | 32) => Sample::Int {
                    bytes: (bits / 8) as u8,
                    little,
                },
                _ => return None,
            }
        }
        _ => return None,
    };
    let sample_bytes = match sample {
        Sample::U8 => 1,
        Sample::Int { bytes, .. } | Sample::Float { bytes, .. } => usize::from(bytes),
    };
    let packed = sample_bytes * usize::from(channels);
    // A stated frame size (versions 1 and 2) wins; it may hold padding.
    let bytes_per_frame = match entry.version {
        1 | 2 if entry.bytes_per_frame > 0 => {
            let per_packet = entry.bytes_per_frame as usize;
            if entry.version == 2 {
                per_packet / entry.frames_per_packet.max(1) as usize
            } else {
                per_packet
            }
        }
        _ => packed,
    };
    if bytes_per_frame < packed {
        return None;
    }
    Some(Layout {
        sample,
        channels,
        bytes_per_frame,
        rate: rate as u32,
    })
}

/// Converts whole frames of `data` to interleaved `f32`, appending to `out`.
pub(crate) fn convert(layout: &Layout, data: &[u8], out: &mut Vec<f32>) {
    let channels = usize::from(layout.channels);
    for frame in data.chunks_exact(layout.bytes_per_frame) {
        match layout.sample {
            Sample::U8 => out.extend(
                frame[..channels]
                    .iter()
                    .map(|&b| (f32::from(b) - 128.0) / 128.0),
            ),
            Sample::Int { bytes, little } => {
                let n = usize::from(bytes);
                out.extend(
                    frame[..n * channels]
                        .chunks_exact(n)
                        .map(|s| int(s, little)),
                );
            }
            Sample::Float { bytes: 4, little } => {
                out.extend(frame[..4 * channels].chunks_exact(4).map(|s| {
                    let b = [s[0], s[1], s[2], s[3]];
                    if little {
                        f32::from_le_bytes(b)
                    } else {
                        f32::from_be_bytes(b)
                    }
                }));
            }
            Sample::Float { little, .. } => {
                out.extend(frame[..8 * channels].chunks_exact(8).map(|s| {
                    let b = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
                    let v = if little {
                        f64::from_le_bytes(b)
                    } else {
                        f64::from_be_bytes(b)
                    };
                    v as f32
                }));
            }
        }
    }
}

/// A signed integer sample of 1 to 4 bytes, scaled to -1..1.
fn int(s: &[u8], little: bool) -> f32 {
    let mut v: i32 = 0;
    let n = s.len();
    for i in 0..n {
        let byte = if little { s[n - 1 - i] } else { s[i] };
        v = (v << 8) | i32::from(byte);
    }
    // Sign-extend from n bytes, then scale by the full range of n bytes.
    let shift = 32 - 8 * n as u32;
    let v = (v << shift) >> shift;
    v as f32 / (1u64 << (8 * n - 1)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_of_each_size_and_order_scale_to_one() {
        assert_eq!(int(&[0x80], false), -1.0);
        assert_eq!(int(&[0x40, 0x00], false), 0.5);
        assert_eq!(int(&[0x00, 0x40], true), 0.5);
        assert_eq!(int(&[0xC0, 0x00, 0x00], false), -0.5);
        assert_eq!(int(&[0x00, 0x00, 0xC0], true), -0.5);
        assert_eq!(int(&[0x40, 0, 0, 0], false), 0.5);
    }

    #[test]
    fn padding_after_the_samples_is_skipped() {
        let layout = Layout {
            sample: Sample::Int {
                bytes: 2,
                little: true,
            },
            channels: 1,
            bytes_per_frame: 4,
            rate: 8000,
        };
        let mut out = Vec::new();
        convert(&layout, &[0x00, 0x40, 9, 9, 0x00, 0xC0, 9, 9], &mut out);
        assert_eq!(out, vec![0.5, -0.5]);
    }
}
