//! Safe-Rust AAC framing shared by the live AAC decoder adapters (ADR-0275 decision 7),
//! so untrusted ADTS headers and `AudioSpecificConfig`s are parsed in one place, as
//! [`crate::h264`] does for parameter sets.
//!
//! - [`AdtsHeader`]: the 7 or 9-byte ADTS header of one frame.
//! - [`AacStream`]: what a decoder session is set up for (object type, core rate,
//!   channels, SBR), from an `AudioSpecificConfig` or an ADTS header, and the
//!   `AudioSpecificConfig` an adapter hands its platform decoder
//!   ([`AacStream::decoder_asc`]).
//! - [`AacInput`]: checks a decoder configuration and splits each packet into its raw
//!   access unit and the stream it belongs to. A packet is either one whole ADTS frame
//!   ([`BitstreamFormat::Adts`]) or one raw access unit ([`BitstreamFormat::Raw`]) of
//!   the stream the configuration's `extradata` (an `AudioSpecificConfig`) or, when it
//!   is empty, its format describes.
//! - [`Concealer`]: the fade to silence of `conceal`.
//!
//! Implicit SBR: ADTS cannot signal SBR, and HE-AAC senders put the core rate (at most
//! 24 kHz) in the header. A stream whose core rate is at most 24 kHz is therefore
//! decoded as HE-AAC with SBR signalled explicitly to the platform decoder: its output
//! is at twice the core rate, 2048 frames per packet. An LC stream without SBR data at
//! such a rate decodes to the same output, upsampled by the SBR tool. The rate is
//! known before the first decode, and both platform decoders give the same answer.
//!
//! Nothing here allocates except [`Concealer::new`]. Nothing panics on any input.

use std::fmt;

use rbs_core::media::{AudioFormat, BitstreamFormat, ChannelLayout, CodecId, EncodedPacket};
use rbs_core::timing::SampleRate;

use crate::decoder::{AudioDecoderConfig, DecodeError};
use crate::error::CreateError;

/// Sampling frequencies indexed by `samplingFrequencyIndex` (ISO/IEC 14496-3).
pub const SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// Sample frames of one AAC access unit at the coded (core) rate.
pub const CORE_FRAMES: usize = 1024;

/// Most sample frames one access unit decodes to (SBR doubles [`CORE_FRAMES`]).
pub const MAX_FRAMES: usize = 2 * CORE_FRAMES;

/// Most channels the decoders take (ADR-0275 decision 1).
pub const MAX_CHANNELS: usize = 2;

/// Highest core rate decoded as HE-AAC (see the module doc).
pub const SBR_MAX_CORE_RATE: u32 = 24_000;

/// Audio object type of AAC LC.
pub const AOT_LC: u8 = 2;
/// Audio object type of SBR (HE-AAC).
pub const AOT_SBR: u8 = 5;
/// Audio object type of parametric stereo (HE-AAC v2).
pub const AOT_PS: u8 = 29;

/// Why an AAC header or configuration was refused.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AacError {
    /// Fewer bytes than the structure needs.
    TooShort,
    /// No ADTS sync word.
    NoSync,
    /// ADTS layer is not 0.
    BadLayer,
    /// Reserved or unknown sampling frequency index, or an explicit rate not in the table.
    BadSampleRate,
    /// ADTS frame length shorter than its header.
    BadLength,
    /// Valid but outside what the decoders take (object type, channel configuration,
    /// 960-sample frames).
    Unsupported(String),
}

impl fmt::Display for AacError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AacError::TooShort => f.write_str("AAC header too short"),
            AacError::NoSync => f.write_str("no ADTS sync word"),
            AacError::BadLayer => f.write_str("ADTS layer is not 0"),
            AacError::BadSampleRate => f.write_str("unknown AAC sample rate"),
            AacError::BadLength => f.write_str("ADTS frame length shorter than its header"),
            AacError::Unsupported(what) => write!(f, "unsupported AAC stream: {what}"),
        }
    }
}

impl std::error::Error for AacError {}

/// The fields of one ADTS header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdtsHeader {
    /// Audio object type: profile + 1 (2 = AAC LC).
    pub object_type: u8,
    /// Index into [`SAMPLE_RATES`].
    pub sample_rate_index: u8,
    /// Channel configuration (0 = in a PCE, 1 = mono, 2 = stereo, ...).
    pub channel_config: u8,
    /// Whole frame length in bytes, header included.
    pub frame_length: usize,
    /// Header length: 7, or 9 with a CRC.
    pub header_length: usize,
    /// Raw data blocks in the frame minus one.
    pub raw_blocks: u8,
}

impl AdtsHeader {
    /// Parses the header at the start of `bytes`.
    pub fn parse(bytes: &[u8]) -> Result<Self, AacError> {
        let b = bytes.get(..7).ok_or(AacError::TooShort)?;
        if b[0] != 0xff || b[1] & 0xf0 != 0xf0 {
            return Err(AacError::NoSync);
        }
        if (b[1] >> 1) & 0x3 != 0 {
            return Err(AacError::BadLayer);
        }
        let header_length = if b[1] & 1 == 1 { 7 } else { 9 };
        let sample_rate_index = (b[2] >> 2) & 0xf;
        if usize::from(sample_rate_index) >= SAMPLE_RATES.len() {
            return Err(AacError::BadSampleRate);
        }
        let frame_length =
            (usize::from(b[3] & 0x3) << 11) | (usize::from(b[4]) << 3) | usize::from(b[5] >> 5);
        if frame_length < header_length {
            return Err(AacError::BadLength);
        }
        Ok(Self {
            object_type: (b[2] >> 6) + 1,
            sample_rate_index,
            channel_config: ((b[2] & 0x1) << 2) | (b[3] >> 6),
            frame_length,
            header_length,
            raw_blocks: b[6] & 0x3,
        })
    }

    /// The sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        rate_of(self.sample_rate_index)
    }
}

fn rate_of(index: u8) -> u32 {
    SAMPLE_RATES
        .get(usize::from(index))
        .copied()
        .unwrap_or(SAMPLE_RATES[3])
}

fn index_of(rate: u32) -> Option<u8> {
    SAMPLE_RATES
        .iter()
        .position(|r| *r == rate)
        .map(|i| i as u8)
}

/// What one decoder session is set up for. Two streams are the same when their core
/// rate, channel configuration and SBR use match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AacStream {
    /// Index of the core (coded) rate into [`SAMPLE_RATES`].
    pub core_rate_index: u8,
    /// Channel configuration: 1 or 2.
    pub channels: u8,
    /// SBR: signalled explicitly, or assumed for a core rate of at most
    /// [`SBR_MAX_CORE_RATE`] (see the module doc).
    pub sbr: bool,
}

impl AacStream {
    fn new(core_rate_index: u8, channels: u8, explicit_sbr: bool) -> Result<Self, AacError> {
        if !(1..=MAX_CHANNELS as u8).contains(&channels) {
            return Err(AacError::Unsupported(format!(
                "channel configuration {channels} (1 or 2 channels are decoded)"
            )));
        }
        if usize::from(core_rate_index) >= SAMPLE_RATES.len() {
            return Err(AacError::BadSampleRate);
        }
        let sbr = explicit_sbr || rate_of(core_rate_index) <= SBR_MAX_CORE_RATE;
        Ok(Self {
            core_rate_index,
            channels,
            sbr,
        })
    }

    /// The stream of an ADTS frame: AAC LC, 1 or 2 channels.
    pub fn from_adts(header: &AdtsHeader) -> Result<Self, AacError> {
        if header.object_type != AOT_LC {
            return Err(AacError::Unsupported(format!(
                "audio object type {} in ADTS (AAC LC or HE-AAC is decoded)",
                header.object_type
            )));
        }
        Self::new(header.sample_rate_index, header.channel_config, false)
    }

    /// AAC LC at `format`'s rate and channels (the stream a configuration without
    /// extradata describes).
    pub fn from_format(format: AudioFormat) -> Result<Self, AacError> {
        let index = index_of(format.sample_rate.hz()).ok_or(AacError::BadSampleRate)?;
        let channels = match format.channels {
            ChannelLayout::Mono => 1,
            ChannelLayout::Stereo => 2,
            other => {
                return Err(AacError::Unsupported(format!(
                    "channel layout {other:?} (1 or 2 channels are decoded)"
                )));
            }
        };
        Self::new(index, channels, false)
    }

    /// Parses an `AudioSpecificConfig`: AAC LC, or HE-AAC (v1 or v2) with an LC core,
    /// signalled hierarchically (object type 5 or 29) or backward compatibly (the
    /// `0x2b7` sync extension), 1 or 2 channels, 1024-sample frames.
    pub fn from_asc(asc: &[u8]) -> Result<Self, AacError> {
        let mut r = Bits::new(asc);
        let mut object = read_object_type(&mut r)?;
        let core_index = read_rate_index(&mut r)?;
        let channels = r.read(4).ok_or(AacError::TooShort)? as u8;
        let mut sbr = false;
        if object == AOT_SBR || object == AOT_PS {
            sbr = true;
            read_rate_index(&mut r)?; // extension rate: twice the core rate
            object = read_object_type(&mut r)?;
        }
        if object != AOT_LC {
            return Err(AacError::Unsupported(format!(
                "audio object type {object} (AAC LC or HE-AAC is decoded)"
            )));
        }
        // GASpecificConfig.
        let frame_length_flag = r.read(1).ok_or(AacError::TooShort)?;
        if frame_length_flag != 0 {
            return Err(AacError::Unsupported("960-sample frames".into()));
        }
        if r.read(1).ok_or(AacError::TooShort)? == 1 {
            r.read(14).ok_or(AacError::TooShort)?; // coreCoderDelay
        }
        r.read(1).ok_or(AacError::TooShort)?; // extensionFlag (0 for LC)
        // Backward-compatible explicit SBR signalling.
        if !sbr && r.left() >= 16 && r.peek(11) == Some(0x2b7) {
            r.read(11);
            if r.read(5) == Some(u32::from(AOT_SBR)) && r.read(1) == Some(1) {
                sbr = true;
            }
        }
        if channels == 0 {
            return Err(AacError::Unsupported(
                "channel configuration 0 (a program config element)".into(),
            ));
        }
        Self::new(core_index, channels, sbr)
    }

    /// The core (coded) rate in Hz.
    pub fn core_rate(&self) -> u32 {
        rate_of(self.core_rate_index)
    }

    /// The decoded rate in Hz: twice the core rate with SBR.
    pub fn output_rate(&self) -> u32 {
        if self.sbr {
            self.core_rate() * 2
        } else {
            self.core_rate()
        }
    }

    /// Sample frames one access unit decodes to: 1024, or 2048 with SBR.
    pub fn frames_per_packet(&self) -> usize {
        if self.sbr { MAX_FRAMES } else { CORE_FRAMES }
    }

    /// The decoded format this stream is expected to give (the platform decoder has the
    /// last word, read after the first decode).
    pub fn output_format(&self) -> AudioFormat {
        let channels = if self.channels == 1 {
            ChannelLayout::Mono
        } else {
            ChannelLayout::Stereo
        };
        let mut format = AudioFormat::STEREO_48K;
        // Every table rate and its double are non-zero.
        format.sample_rate = SampleRate::new(self.output_rate()).unwrap_or(SampleRate::HZ_48000);
        format.channels = channels;
        format
    }

    /// The coded format: the core rate and the channels, as an ADTS header states them
    /// (what a caller passes in [`AudioDecoderConfig::format`]).
    pub fn core_format(&self) -> AudioFormat {
        let mut format = self.output_format();
        format.sample_rate = SampleRate::new(self.core_rate()).unwrap_or(SampleRate::HZ_48000);
        format
    }

    /// The `AudioSpecificConfig` to hand a platform decoder, and its length: two bytes
    /// of AAC LC, or four bytes of HE-AAC signalled hierarchically (object type 5, the
    /// doubled extension rate, then AAC LC). Use `&bytes[..len]`.
    pub fn decoder_asc(&self) -> ([u8; 4], usize) {
        let mut w = BitWriter::default();
        if self.sbr {
            let ext = index_of(self.output_rate()).unwrap_or(self.core_rate_index);
            w.put(u32::from(AOT_SBR), 5);
            w.put(u32::from(self.core_rate_index), 4);
            w.put(u32::from(self.channels), 4);
            w.put(u32::from(ext), 4);
            w.put(u32::from(AOT_LC), 5);
        } else {
            w.put(u32::from(AOT_LC), 5);
            w.put(u32::from(self.core_rate_index), 4);
            w.put(u32::from(self.channels), 4);
        }
        w.put(0, 3); // GASpecificConfig: 1024 frames, no core coder, no extension
        w.finish()
    }

    /// The two-byte AAC LC `AudioSpecificConfig` of the core stream, without SBR (for
    /// a platform decoder that refuses the explicit form).
    pub fn core_asc(&self) -> [u8; 2] {
        [
            (AOT_LC << 3) | (self.core_rate_index >> 1),
            ((self.core_rate_index & 1) << 7) | (self.channels << 3),
        ]
    }
}

fn read_object_type(r: &mut Bits<'_>) -> Result<u8, AacError> {
    let t = r.read(5).ok_or(AacError::TooShort)?;
    let t = if t == 31 {
        32 + r.read(6).ok_or(AacError::TooShort)?
    } else {
        t
    };
    Ok(t.min(255) as u8)
}

fn read_rate_index(r: &mut Bits<'_>) -> Result<u8, AacError> {
    let index = r.read(4).ok_or(AacError::TooShort)?;
    if index == 15 {
        let rate = r.read(24).ok_or(AacError::TooShort)?;
        return index_of(rate).ok_or(AacError::BadSampleRate);
    }
    if index as usize >= SAMPLE_RATES.len() {
        return Err(AacError::BadSampleRate);
    }
    Ok(index as u8)
}

/// MSB-first bit reader that never reads past its input.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn left(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.pos)
    }

    fn peek(&self, n: usize) -> Option<u32> {
        if n > 32 || self.left() < n {
            return None;
        }
        let mut v = 0u32;
        for i in 0..n {
            let bit = self.pos + i;
            let byte = *self.data.get(bit / 8)?;
            v = (v << 1) | u32::from((byte >> (7 - bit % 8)) & 1);
        }
        Some(v)
    }

    fn read(&mut self, n: usize) -> Option<u32> {
        let v = self.peek(n)?;
        self.pos += n;
        Some(v)
    }
}

/// MSB-first writer into four bytes (enough for every ASC this module writes).
#[derive(Default)]
struct BitWriter {
    bytes: [u8; 4],
    pos: usize,
}

impl BitWriter {
    fn put(&mut self, value: u32, n: usize) {
        for i in (0..n).rev() {
            if self.pos >= 32 {
                return;
            }
            if (value >> i) & 1 == 1 {
                self.bytes[self.pos / 8] |= 0x80 >> (self.pos % 8);
            }
            self.pos += 1;
        }
    }

    fn finish(self) -> ([u8; 4], usize) {
        (self.bytes, self.pos.div_ceil(8))
    }
}

/// One packet split by [`AacInput::split`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AacUnit<'a> {
    /// The raw access unit, without an ADTS header.
    pub payload: &'a [u8],
    /// The stream the packet belongs to (from its ADTS header, or the session's).
    pub stream: AacStream,
}

/// The checked configuration of an AAC decoder session and its packet splitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AacInput {
    stream: AacStream,
}

impl AacInput {
    /// Checks a decoder configuration: codec `aac`; the stream from `extradata` (an
    /// `AudioSpecificConfig`) or, when it is empty, AAC LC at `format`'s rate (the coded
    /// rate, as the ADTS header states it) and channels. Adapter options are refused.
    pub fn new(config: &AudioDecoderConfig) -> Result<Self, CreateError> {
        if config.codec != CodecId::Aac {
            return Err(CreateError::Unsupported {
                what: format!("{} (this adapter reads aac)", config.codec),
            });
        }
        if let Some((key, _)) = config.adapter_options.first() {
            return Err(CreateError::Unsupported {
                what: format!("adapter option {key}"),
            });
        }
        let stream = if config.extradata.is_empty() {
            AacStream::from_format(config.format)
        } else {
            AacStream::from_asc(&config.extradata)
        }
        .map_err(|e| match e {
            AacError::Unsupported(what) => CreateError::Unsupported { what },
            other => CreateError::InvalidConfig(other.to_string()),
        })?;
        Ok(Self { stream })
    }

    /// The stream the configuration describes. The first ADTS frame may name another;
    /// an adapter follows it until its first successful decode.
    pub fn stream(&self) -> AacStream {
        self.stream
    }

    /// Splits a packet into its raw access unit and stream. An ADTS packet must be
    /// exactly one frame with one raw data block; its header names the stream. A raw
    /// packet belongs to the configured stream, unless it is exactly one whole ADTS
    /// frame, which is read as an ADTS packet. Wrong codec, framing or length is
    /// `InvalidInput`; a header that does not parse is `Corrupt`.
    pub fn split<'a>(&self, packet: &'a EncodedPacket) -> Result<AacUnit<'a>, DecodeError> {
        if packet.codec() != CodecId::Aac {
            return Err(DecodeError::InvalidInput(format!(
                "{} packet in an aac decoder",
                packet.codec()
            )));
        }
        let data: &'a [u8] = packet.data();
        if data.is_empty() {
            return Err(DecodeError::InvalidInput("empty packet".into()));
        }
        let adts = match packet.bitstream() {
            BitstreamFormat::Adts => true,
            // A raw access unit never starts with the twelve set bits of an ADTS sync
            // word (its first syntax element would be the end element), so a "raw"
            // packet that is exactly one ADTS frame is read as one.
            BitstreamFormat::Raw => {
                AdtsHeader::parse(data).is_ok_and(|h| h.frame_length == data.len())
            }
            other => {
                return Err(DecodeError::InvalidInput(format!(
                    "aac packets must be ADTS or raw, not {other:?}"
                )));
            }
        };
        if !adts {
            return Ok(AacUnit {
                payload: data,
                stream: self.stream,
            });
        }
        let header = AdtsHeader::parse(data).map_err(|e| match e {
            AacError::TooShort => DecodeError::InvalidInput(e.to_string()),
            other => DecodeError::Corrupt(other.to_string()),
        })?;
        if header.frame_length != data.len() {
            return Err(DecodeError::InvalidInput(format!(
                "packet of {} bytes holds an ADTS frame of {} (one frame per packet)",
                data.len(),
                header.frame_length
            )));
        }
        if header.raw_blocks != 0 {
            return Err(DecodeError::InvalidInput(
                "ADTS frame with several raw data blocks".into(),
            ));
        }
        let stream =
            AacStream::from_adts(&header).map_err(|e| DecodeError::InvalidInput(e.to_string()))?;
        let payload = data.get(header.header_length..).unwrap_or_default();
        if payload.is_empty() {
            return Err(DecodeError::Corrupt("ADTS frame without payload".into()));
        }
        Ok(AacUnit { payload, stream })
    }
}

/// The error for a packet of another stream after the first successful decode.
pub fn stream_changed(from: AacStream, to: AacStream) -> DecodeError {
    DecodeError::InvalidInput(format!(
        "the stream changed from {} Hz, {} channel(s) to {} Hz, {} channel(s); recreate the decoder",
        from.core_rate(),
        from.channels,
        to.core_rate(),
        to.channels
    ))
}

/// The concealment of an AAC session: the last decoded packet again, faded linearly to
/// silence, then silence. Holds one packet of samples, allocated at [`Concealer::new`].
#[derive(Debug, Clone)]
pub struct Concealer {
    last: Vec<f32>,
    channels: usize,
}

impl Concealer {
    /// A concealer with room for one packet of [`MAX_FRAMES`] frames of
    /// [`MAX_CHANNELS`] channels.
    pub fn new() -> Self {
        Self {
            last: Vec::with_capacity(MAX_FRAMES * MAX_CHANNELS),
            channels: 1,
        }
    }

    /// **Hot.** Keeps a copy of the decoded packet `samples` (interleaved, `channels`
    /// channels). Never allocates: a longer packet keeps only what fits.
    pub fn remember(&mut self, samples: &[f32], channels: usize) {
        self.last.clear();
        let room = self.last.capacity();
        let take = samples.len().min(room) / channels.max(1) * channels.max(1);
        self.last.extend_from_slice(&samples[..take]);
        self.channels = channels.max(1);
    }

    /// Forgets the remembered packet.
    pub fn clear(&mut self) {
        self.last.clear();
    }

    /// **Hot.** Fills `out` with `frames` frames of `channels` channels: the remembered
    /// packet faded to silence, then silence. `frames` must be a positive multiple of
    /// `granule` (the frames of one packet) and at most `max_frames`, otherwise
    /// `InvalidInput`. Never allocates when `out` has `max_frames * channels` capacity.
    pub fn conceal(
        &mut self,
        frames: usize,
        granule: usize,
        max_frames: usize,
        channels: usize,
        out: &mut Vec<f32>,
    ) -> Result<usize, DecodeError> {
        out.clear();
        if frames == 0 || granule == 0 || !frames.is_multiple_of(granule) || frames > max_frames {
            return Err(DecodeError::InvalidInput(format!(
                "cannot conceal {frames} sample frames (multiples of {granule} up to {max_frames})"
            )));
        }
        out.resize(frames * channels, 0.0);
        if self.channels == channels && !self.last.is_empty() {
            let fade = (self.last.len() / channels).min(frames);
            for f in 0..fade {
                let gain = 1.0 - (f as f32 + 1.0) / fade as f32;
                for c in 0..channels {
                    out[f * channels + c] = self.last[f * channels + c] * gain;
                }
            }
        }
        // Once faded, further concealment is silence.
        self.last.clear();
        Ok(frames)
    }
}

impl Default for Concealer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests fail by panicking.

    use super::*;
    use rbs_core::media::Bytes;
    use rbs_core::time::Timestamp;

    const LC_48K_STEREO: &[u8] = include_bytes!("../fixtures/aac-lc-48k-stereo.adts");

    fn packet(bitstream: BitstreamFormat, data: &[u8]) -> EncodedPacket {
        EncodedPacket::new(
            CodecId::Aac,
            bitstream,
            Timestamp::ZERO,
            Timestamp::ZERO,
            true,
            Bytes::copy_from_slice(data),
        )
        .unwrap()
    }

    #[test]
    fn parses_the_fixture_adts_header() {
        let h = AdtsHeader::parse(LC_48K_STEREO).unwrap();
        assert_eq!(h.object_type, AOT_LC);
        assert_eq!(h.sample_rate(), 48_000);
        assert_eq!(h.channel_config, 2);
        assert_eq!(h.header_length, 7);
        assert!(h.frame_length > 7 && h.frame_length <= LC_48K_STEREO.len());
        assert_eq!(h.raw_blocks, 0);
    }

    #[test]
    fn refuses_bad_adts_headers_without_panicking() {
        assert_eq!(AdtsHeader::parse(&[0xff, 0xf1]), Err(AacError::TooShort));
        assert_eq!(
            AdtsHeader::parse(&[0, 0, 0, 0, 0, 0, 0]),
            Err(AacError::NoSync)
        );
        assert_eq!(
            AdtsHeader::parse(&[0xff, 0xf3, 0x4c, 0x80, 0x1d, 0x7f, 0xfc]),
            Err(AacError::BadLayer)
        );
        assert_eq!(
            AdtsHeader::parse(&[0xff, 0xf1, 0x7c, 0x80, 0x1d, 0x7f, 0xfc]),
            Err(AacError::BadSampleRate)
        );
        assert_eq!(
            AdtsHeader::parse(&[0xff, 0xf1, 0x4c, 0x80, 0x00, 0x1f, 0xfc]),
            Err(AacError::BadLength)
        );
        for len in 0..16 {
            for seed in 0..=255u8 {
                let bytes: Vec<u8> = (0..len)
                    .map(|i| seed.wrapping_mul(31).wrapping_add(i))
                    .collect();
                let _ = AdtsHeader::parse(&bytes);
                let _ = AacStream::from_asc(&bytes);
            }
        }
    }

    #[test]
    fn lc_and_he_aac_configs_parse_and_round_trip() {
        let lc = AacStream::from_asc(&[0x11, 0x90]).unwrap();
        assert_eq!((lc.core_rate(), lc.channels, lc.sbr), (48_000, 2, false));
        assert_eq!(lc.frames_per_packet(), 1024);
        assert_eq!(lc.decoder_asc(), ([0x11, 0x90, 0, 0], 2));
        assert_eq!(lc.core_asc(), [0x11, 0x90]);
        // HE-AAC, hierarchical: object 5, 24 kHz core, stereo, 48 kHz extension, LC.
        let (he_bytes, len) = AacStream {
            core_rate_index: 6,
            channels: 2,
            sbr: true,
        }
        .decoder_asc();
        assert_eq!(len, 4);
        let he = AacStream::from_asc(&he_bytes[..len]).unwrap();
        assert_eq!(
            (he.core_rate(), he.output_rate(), he.sbr),
            (24_000, 48_000, true)
        );
        assert_eq!(he.frames_per_packet(), 2048);
        assert_eq!(he.output_format().sample_rate.hz(), 48_000);
        // The usual HE-AAC v1 ASC (FFmpeg / fdk): 0x2b 0x11 0x88 0x00 (24 kHz stereo, 48 kHz).
        let fdk = AacStream::from_asc(&[0x2b, 0x11, 0x88, 0x00]).unwrap();
        assert_eq!(
            (fdk.core_rate(), fdk.output_rate(), fdk.channels),
            (24_000, 48_000, 2)
        );
        // Backward-compatible SBR signalling: LC 22.05 kHz then 0x2b7, object 5, present.
        let bc = AacStream::from_asc(&[0x13, 0x90, 0x56, 0xe5, 0x98]).unwrap();
        assert!(bc.sbr);
        assert_eq!(bc.core_rate(), 22_050);
    }

    #[test]
    fn low_core_rates_assume_sbr_and_others_do_not() {
        let at = |rate, ch| {
            AacStream::from_format(AudioFormat::new(SampleRate::new(rate).unwrap(), ch).unwrap())
        };
        let s = at(24_000, ChannelLayout::Mono).unwrap();
        assert!(s.sbr);
        assert_eq!(s.output_rate(), 48_000);
        assert!(!at(44_100, ChannelLayout::Stereo).unwrap().sbr);
        assert!(matches!(
            at(44_000, ChannelLayout::Stereo),
            Err(AacError::BadSampleRate)
        ));
    }

    #[test]
    fn refuses_what_is_not_decoded() {
        // Main profile, 960 frames, channel configuration 0 and 6, other objects.
        assert!(matches!(
            AacStream::from_asc(&[0x09, 0x90]),
            Err(AacError::Unsupported(_))
        ));
        assert!(matches!(
            AacStream::from_asc(&[0x11, 0x94]),
            Err(AacError::Unsupported(_))
        ));
        assert!(matches!(
            AacStream::from_asc(&[0x11, 0x80]),
            Err(AacError::Unsupported(_))
        ));
        assert!(matches!(
            AacStream::from_asc(&[0x11, 0xb0]),
            Err(AacError::Unsupported(_))
        ));
        assert!(matches!(
            AacStream::from_asc(&[0x11]),
            Err(AacError::TooShort)
        ));
    }

    #[test]
    fn input_splits_adts_and_raw_packets() {
        let config = AudioDecoderConfig::new(CodecId::Aac, AudioFormat::STEREO_48K);
        let input = AacInput::new(&config).unwrap();
        let h = AdtsHeader::parse(LC_48K_STEREO).unwrap();
        let frame = &LC_48K_STEREO[..h.frame_length];
        let p = packet(BitstreamFormat::Adts, frame);
        let unit = input.split(&p).unwrap();
        assert_eq!(unit.payload, &frame[7..]);
        assert_eq!(unit.stream, input.stream());
        let raw = packet(BitstreamFormat::Raw, &frame[7..]);
        assert_eq!(input.split(&raw).unwrap().payload, &frame[7..]);
        // A whole ADTS frame labelled raw is read as ADTS.
        let labelled_raw = packet(BitstreamFormat::Raw, frame);
        assert_eq!(input.split(&labelled_raw).unwrap().payload, &frame[7..]);
        // Two frames in one packet, a cut frame, a wrong codec, an empty packet.
        let two = &LC_48K_STEREO[..h.frame_length + 7];
        assert!(matches!(
            input.split(&packet(BitstreamFormat::Adts, two)),
            Err(DecodeError::InvalidInput(_))
        ));
        assert!(matches!(
            input.split(&packet(BitstreamFormat::Adts, &frame[..20])),
            Err(DecodeError::InvalidInput(_))
        ));
        let opus = EncodedPacket::new(
            CodecId::Opus,
            BitstreamFormat::Raw,
            Timestamp::ZERO,
            Timestamp::ZERO,
            true,
            Bytes::from_static(&[1, 2, 3]),
        )
        .unwrap();
        assert!(matches!(
            input.split(&opus),
            Err(DecodeError::InvalidInput(_))
        ));
        assert!(matches!(
            input.split(&packet(BitstreamFormat::Raw, &[])),
            Err(DecodeError::InvalidInput(_))
        ));
        assert!(matches!(
            input.split(&packet(BitstreamFormat::Adts, &[0x12; 40])),
            Err(DecodeError::Corrupt(_))
        ));
    }

    #[test]
    fn input_refuses_other_codecs_channels_and_options() {
        let opus = AudioDecoderConfig::new(CodecId::Opus, AudioFormat::STEREO_48K);
        assert!(matches!(
            AacInput::new(&opus),
            Err(CreateError::Unsupported { .. })
        ));
        let six = AudioDecoderConfig::new(CodecId::Aac, AudioFormat::STEREO_48K)
            .with_extradata(Bytes::from_static(&[0x11, 0xb0]));
        assert!(matches!(
            AacInput::new(&six),
            Err(CreateError::Unsupported { .. })
        ));
        let options = AudioDecoderConfig::new(CodecId::Aac, AudioFormat::STEREO_48K)
            .with_adapter_option("x", "y");
        assert!(AacInput::new(&options).is_err());
        let he = AudioDecoderConfig::new(CodecId::Aac, AudioFormat::STEREO_48K)
            .with_extradata(Bytes::from_static(&[0x2b, 0x11, 0x88, 0x00]));
        assert_eq!(AacInput::new(&he).unwrap().stream().output_rate(), 48_000);
    }

    #[test]
    fn concealment_fades_then_is_silent_and_checks_lengths() {
        let mut c = Concealer::new();
        let mut out = Vec::with_capacity(MAX_FRAMES * 2);
        let ptr = out.as_ptr();
        let packet: Vec<f32> = vec![0.5; 1024 * 2];
        c.remember(&packet, 2);
        assert_eq!(c.conceal(1024, 1024, MAX_FRAMES, 2, &mut out), Ok(1024));
        assert_eq!(out.len(), 2048);
        assert!((out[0] - 0.5).abs() < 0.01);
        assert!(out[2047].abs() < 1e-6);
        let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        assert!(left.windows(2).all(|w| w[1] <= w[0] + 1e-6));
        assert_eq!(c.conceal(2048, 1024, MAX_FRAMES, 2, &mut out), Ok(2048));
        assert!(out.iter().all(|s| *s == 0.0));
        assert_eq!(out.as_ptr(), ptr);
        for bad in [0, 1000, 3072] {
            assert!(matches!(
                c.conceal(bad, 1024, MAX_FRAMES, 2, &mut out),
                Err(DecodeError::InvalidInput(_))
            ));
        }
        assert!(c.conceal(1024, 2048, MAX_FRAMES, 2, &mut out).is_err());
    }
}
