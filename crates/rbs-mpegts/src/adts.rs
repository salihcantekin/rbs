//! ADTS headers (ISO/IEC 13818-7 and 14496-3 section 1.A.2).

use std::fmt;

/// Sample rates by `sampling_frequency_index`; indices 13 to 15 are reserved.
const SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// The longest ADTS frame: `frame_length` is 13 bits.
pub const MAX_FRAME: usize = (1 << 13) - 1;

/// Samples per raw data block of AAC.
pub const SAMPLES_PER_BLOCK: u32 = 1024;

/// Why bytes are not a valid ADTS header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdtsError {
    /// Fewer than 7 bytes (9 with CRC).
    TooShort,
    /// No 12-bit sync word `0xfff`.
    NoSync,
    /// The layer field is not 0.
    BadLayer,
    /// A reserved sample rate index (13 to 15).
    BadSampleRate,
    /// `frame_length` does not exceed the header: the frame carries no raw data.
    BadLength,
}

impl fmt::Display for AdtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooShort => "ADTS header too short",
            Self::NoSync => "no ADTS sync word",
            Self::BadLayer => "ADTS layer is not 0",
            Self::BadSampleRate => "reserved ADTS sample rate index",
            Self::BadLength => "ADTS frame with no data after its header",
        })
    }
}

impl std::error::Error for AdtsError {}

/// A parsed ADTS header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdtsHeader {
    /// Audio object type: the header's profile plus 1 (2 is AAC LC).
    pub object_type: u8,
    /// `sampling_frequency_index` (0 to 12).
    pub sample_rate_index: u8,
    /// The sample rate the index stands for, in Hz.
    pub sample_rate: u32,
    /// `channel_configuration`; 0 means the channels are described in the payload.
    pub channel_config: u8,
    /// Bytes of the whole frame, header included.
    pub frame_length: usize,
    /// Bytes of the header: 7, or 9 with a CRC.
    pub header_len: usize,
    /// Raw data blocks in the frame (`number_of_raw_data_blocks_in_frame + 1`).
    pub raw_blocks: u8,
}

impl AdtsHeader {
    /// Parses and checks the header at the start of `bytes`.
    pub fn parse(bytes: &[u8]) -> Result<Self, AdtsError> {
        let Some(h) = bytes.get(..7) else {
            return Err(AdtsError::TooShort);
        };
        if h[0] != 0xff || h[1] & 0xf0 != 0xf0 {
            return Err(AdtsError::NoSync);
        }
        if h[1] & 0x06 != 0 {
            return Err(AdtsError::BadLayer);
        }
        let protection_absent = h[1] & 0x01 != 0;
        let header_len = if protection_absent { 7 } else { 9 };
        if bytes.len() < header_len {
            return Err(AdtsError::TooShort);
        }
        let profile = h[2] >> 6;
        let sample_rate_index = (h[2] >> 2) & 0x0f;
        let Some(&sample_rate) = SAMPLE_RATES.get(usize::from(sample_rate_index)) else {
            return Err(AdtsError::BadSampleRate);
        };
        let channel_config = ((h[2] & 0x01) << 2) | (h[3] >> 6);
        let frame_length =
            (usize::from(h[3] & 0x03) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
        // A frame must carry raw data: a header-only frame decodes to nothing, and
        // accepting it would let 7 input bytes make one event (mpegts-demux invariant 1).
        if frame_length <= header_len {
            return Err(AdtsError::BadLength);
        }
        Ok(Self {
            object_type: profile + 1,
            sample_rate_index,
            sample_rate,
            channel_config,
            frame_length,
            header_len,
            raw_blocks: (h[6] & 0x03) + 1,
        })
    }

    /// Samples the frame decodes to at the header's rate (before any SBR doubling).
    pub fn samples(&self) -> u32 {
        SAMPLES_PER_BLOCK * u32::from(self.raw_blocks)
    }

    /// The two-byte `AudioSpecificConfig` this header describes (object type, rate
    /// index, channel configuration), as a decoder's extradata.
    pub fn audio_specific_config(&self) -> [u8; 2] {
        [
            (self.object_type << 3) | (self.sample_rate_index >> 1),
            ((self.sample_rate_index & 1) << 7) | (self.channel_config << 3),
        ]
    }
}

/// An ADTS header for AAC LC, for the demuxer tests.
#[cfg(test)]
pub(crate) fn tests_header(rate_index: u8, channels: u8, frame_length: usize) -> [u8; 7] {
    tests::header(rate_index, channels, frame_length)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ADTS header for AAC LC.
    pub(crate) fn header(rate_index: u8, channels: u8, frame_length: usize) -> [u8; 7] {
        let len = frame_length as u16;
        [
            0xff,
            0xf1,
            (1 << 6) | (rate_index << 2) | (channels >> 2),
            ((channels & 3) << 6) | ((len >> 11) as u8 & 0x03),
            (len >> 3) as u8,
            (((len & 7) as u8) << 5) | 0x1f,
            0xfc,
        ]
    }

    #[test]
    fn parses_lc_stereo_48k() {
        let h = AdtsHeader::parse(&header(3, 2, 300)).unwrap();
        assert_eq!(h.object_type, 2);
        assert_eq!(h.sample_rate, 48_000);
        assert_eq!(h.channel_config, 2);
        assert_eq!(h.frame_length, 300);
        assert_eq!(h.header_len, 7);
        assert_eq!(h.raw_blocks, 1);
        assert_eq!(h.samples(), 1024);
        assert_eq!(h.audio_specific_config(), [0x11, 0x90]);
    }

    #[test]
    fn rejects_bad_headers() {
        assert_eq!(AdtsHeader::parse(&[0xff, 0xf1]), Err(AdtsError::TooShort));
        let mut h = header(3, 2, 300);
        h[1] = 0xe1;
        assert_eq!(AdtsHeader::parse(&h), Err(AdtsError::NoSync));
        let mut h = header(3, 2, 300);
        h[1] |= 0x02;
        assert_eq!(AdtsHeader::parse(&h), Err(AdtsError::BadLayer));
        assert_eq!(
            AdtsHeader::parse(&header(13, 2, 300)),
            Err(AdtsError::BadSampleRate)
        );
        assert_eq!(
            AdtsHeader::parse(&header(3, 2, 6)),
            Err(AdtsError::BadLength)
        );
        // A header-only frame carries no raw data.
        assert_eq!(
            AdtsHeader::parse(&header(3, 2, 7)),
            Err(AdtsError::BadLength)
        );
        assert_eq!(AdtsHeader::parse(&header(3, 2, 8)).unwrap().frame_length, 8);
        // CRC present: the header is 9 bytes, so 7 are too short and length 9 too.
        let mut h = header(3, 2, 9).to_vec();
        h[1] = 0xf0;
        assert_eq!(AdtsHeader::parse(&h), Err(AdtsError::TooShort));
        h.extend_from_slice(&[0, 0]);
        assert_eq!(AdtsHeader::parse(&h), Err(AdtsError::BadLength));
    }
}
