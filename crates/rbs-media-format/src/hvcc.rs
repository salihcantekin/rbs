//! `HEVCDecoderConfigurationRecord` (ISO/IEC 14496-15, "hvcC"): the HEVC extradata
//! carried by MP4 and Matroska.
//!
//! Parsing reads the NAL length size and the VPS, SPS and PPS. It does not interpret
//! the profile fields; the encoder wrote those. Building (for Annex B encoders, which
//! give the parameter sets but no record) reads those fields from the SPS and VPS.

use crate::FormatError;
use crate::nal::{self, hevc};

/// A parsed hvcC record. Parameter sets borrow from the parsed buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hvcc<'a> {
    /// Bytes per NAL length prefix (1, 2 or 4).
    pub length_size: u8,
    /// VPS, SPS and PPS, without start codes or lengths.
    pub parameter_sets: Vec<&'a [u8]>,
}

impl<'a> Hvcc<'a> {
    /// Parses an hvcC record. Not for hot paths (allocates the parameter-set list).
    pub fn parse(data: &'a [u8]) -> Result<Self, FormatError> {
        if data.first() != Some(&1) {
            return Err(FormatError::Unsupported("hvcC version"));
        }
        let marker = *data.get(21).ok_or(FormatError::Truncated("hvcC"))?;
        let length_size = (marker & 0x3) + 1;
        if length_size == 3 {
            return Err(FormatError::Invalid("hvcC NAL length size"));
        }
        let arrays = usize::from(*data.get(22).ok_or(FormatError::Truncated("hvcC arrays"))?);
        let mut pos = 23;
        let mut parameter_sets = Vec::new();
        for _ in 0..arrays {
            let kind = data.get(pos).ok_or(FormatError::Truncated("hvcC array"))? & 0x3f;
            pos += 1;
            let count_bytes = data
                .get(pos..pos + 2)
                .ok_or(FormatError::Truncated("hvcC NAL count"))?;
            let count = usize::from(u16::from_be_bytes([count_bytes[0], count_bytes[1]]));
            pos += 2;
            for _ in 0..count {
                let len_bytes = data
                    .get(pos..pos + 2)
                    .ok_or(FormatError::Truncated("hvcC NAL length"))?;
                let len = usize::from(u16::from_be_bytes([len_bytes[0], len_bytes[1]]));
                pos += 2;
                let nal = data
                    .get(pos..pos + len)
                    .ok_or(FormatError::Truncated("hvcC NAL"))?;
                pos += len;
                // 32 VPS, 33 SPS, 34 PPS.
                if matches!(kind, 32..=34) {
                    parameter_sets.push(nal);
                }
            }
        }
        if parameter_sets.is_empty() {
            return Err(FormatError::Invalid("hvcC without parameter sets"));
        }
        Ok(Self {
            length_size,
            parameter_sets,
        })
    }

    /// Writes the record (4-byte lengths, one complete array each for the VPS, SPS and
    /// PPS). Profile, tier, level, chroma format and bit depths come from the first
    /// SPS; the temporal layers from the first SPS and VPS. Spatial segmentation,
    /// parallelism and frame rate are written as unknown (0). On error `out` is left
    /// as it was. Session set-up only; not for hot paths.
    pub fn build(
        vps: &[&[u8]],
        sps: &[&[u8]],
        pps: &[&[u8]],
        out: &mut Vec<u8>,
    ) -> Result<(), FormatError> {
        let first_vps = vps.first().ok_or(FormatError::Invalid("no VPS"))?;
        let first_sps = sps.first().ok_or(FormatError::Invalid("no SPS"))?;
        if pps.is_empty() {
            return Err(FormatError::Invalid("no PPS"));
        }
        for sets in [vps, sps, pps] {
            if u16::try_from(sets.len()).is_err() || sets.iter().any(|s| s.len() > 0xffff) {
                return Err(FormatError::Invalid("parameter set size"));
            }
        }
        let info = SpsInfo::parse(first_sps)?;
        let layers = info.sub_layers.max(vps_sub_layers(first_vps)?);
        out.push(1);
        out.extend_from_slice(&info.general);
        out.extend_from_slice(&[
            0xf0, // reserved 1111, min_spatial_segmentation_idc 0 (12 bits) ...
            0x00,
            0xfc, // reserved 111111, parallelismType 0
            0xfc | info.chroma_format,
            0xf8 | info.bit_depth_luma_minus8,
            0xf8 | info.bit_depth_chroma_minus8,
            0, // avgFrameRate 0 (16 bits)
            0,
            // constantFrameRate 0, numTemporalLayers, temporalIdNested,
            // lengthSizeMinusOne 3.
            (layers << 3) | (u8::from(info.temporal_id_nested) << 2) | 3,
            3, // numOfArrays
        ]);
        for (kind, sets) in [(hevc::VPS, vps), (hevc::SPS, sps), (hevc::PPS, pps)] {
            // array_completeness 1: every set of this type is in the array.
            out.push(0x80 | kind);
            out.extend_from_slice(&(sets.len() as u16).to_be_bytes());
            for set in sets {
                out.extend_from_slice(&(set.len() as u16).to_be_bytes());
                out.extend_from_slice(set);
            }
        }
        Ok(())
    }

    /// Builds a record from the VPS, SPS and PPS among `units` (NAL units without
    /// start codes or lengths; other types are skipped, repeats kept once). `None` if
    /// any of the three is missing.
    pub fn from_units<'u>(
        units: impl IntoIterator<Item = &'u [u8]>,
        out: &mut Vec<u8>,
    ) -> Option<Result<(), FormatError>> {
        let mut sets: [Vec<&[u8]>; 3] = Default::default();
        for unit in units {
            let slot = match nal::hevc_type(unit) {
                Some(hevc::VPS) => 0,
                Some(hevc::SPS) => 1,
                Some(hevc::PPS) => 2,
                _ => continue,
            };
            if !sets[slot].contains(&unit) {
                sets[slot].push(unit);
            }
        }
        if sets.iter().any(Vec::is_empty) {
            return None;
        }
        Some(Self::build(&sets[0], &sets[1], &sets[2], out))
    }

    /// Builds a record from the VPS, SPS and PPS of an Annex B buffer (an encoder's
    /// extradata or first keyframe). `None` if any of the three is missing.
    pub fn from_annexb(access_unit: &[u8], out: &mut Vec<u8>) -> Option<Result<(), FormatError>> {
        Self::from_units(nal::annexb_units(access_unit), out)
    }
}

/// The SPS fields an hvcC record repeats.
struct SpsInfo {
    /// general_profile_space, tier, profile_idc, compatibility flags, the 48
    /// constraint bits and level_idc: bytes 1..13 of the SPS payload, byte-aligned.
    general: [u8; 12],
    /// sps_max_sub_layers_minus1 + 1.
    sub_layers: u8,
    temporal_id_nested: bool,
    chroma_format: u8,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
}

impl SpsInfo {
    /// Reads an SPS NAL unit (with its 2-byte header) up to the bit depths.
    fn parse(unit: &[u8]) -> Result<Self, FormatError> {
        const TRUNCATED: FormatError = FormatError::Truncated("HEVC SPS");
        if nal::hevc_type(unit) != Some(hevc::SPS) {
            return Err(FormatError::Invalid("HEVC SPS type"));
        }
        let rbsp = unescape(unit.get(2..).ok_or(TRUNCATED)?);
        // sps_video_parameter_set_id (4), sps_max_sub_layers_minus1 (3),
        // sps_temporal_id_nesting_flag (1), then the general profile_tier_level.
        let first = *rbsp.first().ok_or(TRUNCATED)?;
        let general: [u8; 12] = rbsp
            .get(1..13)
            .and_then(|b| b.try_into().ok())
            .ok_or(TRUNCATED)?;
        let max_sub_layers_minus1 = usize::from((first >> 1) & 0x7);
        if max_sub_layers_minus1 > 6 {
            return Err(FormatError::Invalid("HEVC SPS sub-layers"));
        }
        let mut bits = Bits {
            data: &rbsp,
            pos: 13 * 8,
        };
        let mut present = [(false, false); 6];
        for p in present.iter_mut().take(max_sub_layers_minus1) {
            *p = (bits.flag()?, bits.flag()?);
        }
        if max_sub_layers_minus1 > 0 {
            bits.skip(2 * (8 - max_sub_layers_minus1))?; // reserved_zero_2bits
        }
        for &(profile, level) in present.iter().take(max_sub_layers_minus1) {
            if profile {
                bits.skip(88)?;
            }
            if level {
                bits.skip(8)?;
            }
        }
        bits.ue()?; // sps_seq_parameter_set_id
        let chroma_format = bits.ue()?;
        if chroma_format > 3 {
            return Err(FormatError::Invalid("HEVC chroma_format_idc"));
        }
        if chroma_format == 3 {
            bits.skip(1)?; // separate_colour_plane_flag
        }
        bits.ue()?; // pic_width_in_luma_samples
        bits.ue()?; // pic_height_in_luma_samples
        if bits.flag()? {
            for _ in 0..4 {
                bits.ue()?; // conformance window offsets
            }
        }
        let luma = bits.ue()?;
        let chroma = bits.ue()?;
        if luma > 7 || chroma > 7 {
            return Err(FormatError::Invalid("HEVC bit depth"));
        }
        Ok(Self {
            general,
            sub_layers: max_sub_layers_minus1 as u8 + 1,
            temporal_id_nested: first & 1 == 1,
            chroma_format: chroma_format as u8,
            bit_depth_luma_minus8: luma as u8,
            bit_depth_chroma_minus8: chroma as u8,
        })
    }
}

/// vps_max_sub_layers_minus1 + 1 of a VPS NAL unit (with its 2-byte header). The field
/// sits in the payload's first two bytes, after vps_video_parameter_set_id (4),
/// vps_base_layer_internal_flag, vps_base_layer_available_flag and
/// vps_max_layers_minus1 (6); no emulation prevention byte can come before it.
fn vps_sub_layers(unit: &[u8]) -> Result<u8, FormatError> {
    if nal::hevc_type(unit) != Some(hevc::VPS) {
        return Err(FormatError::Invalid("HEVC VPS type"));
    }
    let byte = *unit.get(3).ok_or(FormatError::Truncated("HEVC VPS"))?;
    Ok(((byte >> 1) & 0x7).min(6) + 1)
}

/// The RBSP of a NAL unit payload: `00 00 03` becomes `00 00`.
fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &byte in data {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    out
}

/// A big-endian bit reader over an RBSP.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn skip(&mut self, n: usize) -> Result<(), FormatError> {
        if self.pos + n > self.data.len() * 8 {
            return Err(FormatError::Truncated("HEVC SPS"));
        }
        self.pos += n;
        Ok(())
    }

    fn flag(&mut self) -> Result<bool, FormatError> {
        let byte = *self
            .data
            .get(self.pos / 8)
            .ok_or(FormatError::Truncated("HEVC SPS"))?;
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(bit == 1)
    }

    /// ue(v), Exp-Golomb.
    fn ue(&mut self) -> Result<u32, FormatError> {
        let mut zeros = 0u32;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return Err(FormatError::Invalid("HEVC Exp-Golomb code"));
            }
        }
        let mut rest = 0u32;
        for _ in 0..zeros {
            rest = (rest << 1) | u32::from(self.flag()?);
        }
        Ok(((1u64 << zeros) - 1 + u64::from(rest)).min(u64::from(u32::MAX)) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_length_size_and_the_parameter_sets() {
        // version, 20 profile bytes, lengthSizeMinusOne = 3, one VPS array.
        let mut data = vec![1];
        data.extend(std::iter::repeat_n(0u8, 20));
        data.push(0x03);
        data.push(1);
        data.push(0x80 | 32); // array completeness, VPS
        data.extend_from_slice(&1u16.to_be_bytes());
        data.extend_from_slice(&3u16.to_be_bytes());
        data.extend_from_slice(&[0x40, 0x01, 0x0c]);
        let parsed = Hvcc::parse(&data).unwrap();
        assert_eq!(parsed.length_size, 4);
        assert_eq!(parsed.parameter_sets, vec![&[0x40, 0x01, 0x0c][..]]);
    }

    // Parameter sets of a 64x64 x265 Main stream (libx265, `info=0`), as FFmpeg wrote
    // them. SPS: one temporal layer, temporal id nesting, Main profile (idc 1,
    // compatible with Main and Main 10), Main tier, progressive and frame-only
    // constraint flags, level 30 (1.0), 4:2:0, 8-bit. Its profile_tier_level holds
    // three emulation prevention bytes.
    const VPS: &[u8] = &[
        0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00,
        0x03, 0x00, 0x00, 0x03, 0x00, 0x1e, 0x92, 0x80, 0x90,
    ];
    const SPS: &[u8] = &[
        0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x1e, 0xa0, 0x20, 0x81, 0x05, 0x96, 0x4a, 0x92, 0x4c, 0xaf, 0x01, 0x68, 0x08,
        0x00, 0x00, 0x03, 0x00, 0x08, 0x00, 0x00, 0x03, 0x00, 0xf0, 0x40,
    ];
    const PPS: &[u8] = &[0x44, 0x01, 0xc1, 0x72, 0xb4, 0x22, 0x40];
    /// The same picture as Main 10 (profile idc 2, compatible with Main 10 only).
    const SPS_MAIN10: &[u8] = &[
        0x42, 0x01, 0x01, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x1e, 0xa0, 0x20, 0x81, 0x04, 0xd9, 0x64, 0xa9, 0x24, 0xca, 0xf0, 0x16, 0x80,
        0x80, 0x00, 0x00, 0x03, 0x00, 0x80, 0x00, 0x00, 0x0f, 0x04,
    ];

    #[test]
    fn builds_the_record_ffmpeg_writes_for_the_same_parameter_sets() {
        let mut record = Vec::new();
        Hvcc::build(&[VPS], &[SPS], &[PPS], &mut record).unwrap();
        // The 23 fixed bytes of FFmpeg's hvcC for this stream.
        assert_eq!(
            record[..23],
            [
                0x01, // configurationVersion
                0x01, // profile space 0, Main tier, profile idc 1
                0x60, 0x00, 0x00, 0x00, // compatibility: Main, Main 10
                0x90, 0x00, 0x00, 0x00, 0x00, 0x00, // progressive, frame only
                0x1e, // level 30
                0xf0, 0x00, // min_spatial_segmentation_idc 0
                0xfc, // parallelismType 0
                0xfd, // chroma_format_idc 1
                0xf8, 0xf8, // 8-bit luma and chroma
                0x00, 0x00, // avgFrameRate 0
                0x0f, // one temporal layer, nested, 4-byte lengths
                0x03, // three arrays
            ]
        );
        let mut arrays = vec![0xa0, 0x00, 0x01, 0x00, VPS.len() as u8];
        arrays.extend_from_slice(VPS);
        arrays.extend_from_slice(&[0xa1, 0x00, 0x01, 0x00, SPS.len() as u8]);
        arrays.extend_from_slice(SPS);
        arrays.extend_from_slice(&[0xa2, 0x00, 0x01, 0x00, PPS.len() as u8]);
        arrays.extend_from_slice(PPS);
        assert_eq!(record[23..], arrays[..]);
        let parsed = Hvcc::parse(&record).unwrap();
        assert_eq!(parsed.length_size, 4);
        assert_eq!(parsed.parameter_sets, [VPS, SPS, PPS]);
    }

    #[test]
    fn reads_profile_and_bit_depth_of_main_10() {
        let mut record = Vec::new();
        Hvcc::build(&[VPS], &[SPS_MAIN10], &[PPS], &mut record).unwrap();
        assert_eq!(record[1], 0x02);
        assert_eq!(record[2..6], [0x20, 0, 0, 0]);
        assert_eq!(record[17..19], [0xfa, 0xfa]);
    }

    #[test]
    fn builds_from_annexb_with_repeats_and_other_units() {
        let mut au = Vec::new();
        for unit in [
            &[0x46, 0x01, 0x10][..],
            VPS,
            SPS,
            PPS,
            VPS,
            &[0x28, 0x01, 0xaf][..],
        ] {
            au.extend_from_slice(&[0, 0, 0, 1]);
            au.extend_from_slice(unit);
        }
        let mut record = Vec::new();
        Hvcc::from_annexb(&au, &mut record).unwrap().unwrap();
        let mut expected = Vec::new();
        Hvcc::build(&[VPS], &[SPS], &[PPS], &mut expected).unwrap();
        assert_eq!(record, expected);
        // Without a VPS there is no record.
        let mut no_vps = vec![0, 0, 1];
        no_vps.extend_from_slice(SPS);
        no_vps.extend_from_slice(&[0, 0, 1]);
        no_vps.extend_from_slice(PPS);
        assert!(Hvcc::from_annexb(&no_vps, &mut Vec::new()).is_none());
    }

    #[test]
    fn refuses_bad_parameter_sets_and_leaves_the_buffer() {
        let mut out = vec![7];
        assert!(Hvcc::build(&[VPS], &[&SPS[..10]], &[PPS], &mut out).is_err());
        assert!(Hvcc::build(&[VPS], &[PPS], &[PPS], &mut out).is_err());
        assert!(Hvcc::build(&[], &[SPS], &[PPS], &mut out).is_err());
        assert!(Hvcc::build(&[VPS], &[SPS], &[], &mut out).is_err());
        assert_eq!(out, [7]);
    }
}
