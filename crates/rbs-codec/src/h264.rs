//! Safe-Rust Annex B splitting and SPS parsing, shared by the live decoder adapters
//! (ADR-0139 decision 11), so untrusted parameter sets are parsed in one place.
//!
//! Only what a decoder needs to refuse a stream early: NAL boundaries, profile, level,
//! chroma format, bit depth and the cropped picture size, plus two VUI hints (colour
//! and the picture reordering a stream states, ADR-0275 decision 7). It never reads
//! outside its input and never panics; every failure is a [`SpsError`].

use rbs_core::media::Size;

/// Iterates the NAL units of an Annex B buffer (without start codes), lazily and
/// without allocating. A buffer with no start code yields nothing.
pub fn nal_units(data: &[u8]) -> NalUnits<'_> {
    NalUnits {
        data,
        next: find_start(data, 0),
    }
}

/// Iterator returned by [`nal_units`].
#[derive(Debug, Clone)]
pub struct NalUnits<'a> {
    data: &'a [u8],
    /// Payload start of the next NAL, if a start code was found.
    next: Option<usize>,
}

fn find_start(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 3 <= data.len() {
        if data[i + 2] > 1 {
            i += 3;
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            return Some(i + 3);
        } else {
            i += 1;
        }
    }
    None
}

impl<'a> Iterator for NalUnits<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        loop {
            let begin = self.next?;
            let following = find_start(self.data, begin);
            let mut end = following.map_or(self.data.len(), |p| p - 3);
            self.next = following;
            // Trailing zero bytes belong to the next start code (4-byte form) or padding.
            while end > begin && self.data[end - 1] == 0 {
                end -= 1;
            }
            if end > begin {
                return Some(&self.data[begin..end]);
            }
        }
    }
}

/// NAL unit type (the low five bits of the header byte).
pub fn nal_type(nal: &[u8]) -> Option<u8> {
    nal.first().map(|b| b & 0x1f)
}

/// NAL type of a sequence parameter set.
pub const NAL_SPS: u8 = 7;
/// NAL type of a picture parameter set.
pub const NAL_PPS: u8 = 8;
/// NAL type of an IDR slice.
pub const NAL_IDR: u8 = 5;

/// Why an SPS was refused.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpsError {
    /// Truncated or malformed.
    Malformed,
    /// A value outside what the parser accepts (sizes, profiles it cannot read).
    Unsupported(&'static str),
}

/// The fields of an SPS a decoder checks.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sps {
    /// `profile_idc` (66 Baseline, 77 Main, 100 High, ...).
    pub profile_idc: u8,
    /// Constraint flags byte.
    pub constraint_flags: u8,
    /// `level_idc` (40 = level 4.0, 52 = 5.2).
    pub level_idc: u8,
    /// 0 monochrome, 1 for 4:2:0, 2 for 4:2:2, 3 for 4:4:4.
    pub chroma_format_idc: u8,
    /// Luma bit depth.
    pub bit_depth: u8,
    /// Chroma bit depth.
    pub chroma_bit_depth: u8,
    /// `seq_parameter_set_id` (0 to 31).
    pub id: u8,
    /// Cropped (display) size.
    pub size: Size,
    /// Coded size (macroblock multiples).
    pub coded_size: Size,
    /// Left edge of the cropped picture inside the coded one, in pixels.
    pub crop_left: u32,
    /// Top edge of the cropped picture inside the coded one, in pixels.
    pub crop_top: u32,
    /// VUI colour description, when the stream states one.
    pub color: Option<SpsColor>,
    /// VUI `bitstream_restriction`, when the stream states one and it reads cleanly.
    /// A hint like `color`: an absent or unreadable restriction is `None`, never a
    /// reason to refuse the SPS.
    pub restriction: Option<SpsRestriction>,
}

/// The picture reordering an SPS states in its VUI `bitstream_restriction` (H.264
/// E.2.1). x264 writes it for every profile: `max_num_reorder_frames` 0 for Baseline,
/// 1 for `bframes=3` without b-pyramid and 2 with it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsRestriction {
    /// `max_num_reorder_frames`: the most pictures that precede another in decode
    /// order and follow it in output order (0 to 16, at most
    /// `max_dec_frame_buffering`).
    pub max_num_reorder_frames: u8,
    /// `max_dec_frame_buffering`: the decoded picture buffer the stream needs, in
    /// frames (0 to 16).
    pub max_dec_frame_buffering: u8,
}

/// Colour fields of the VUI (H.264 Table E-3 code points, as in the bitstream).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsColor {
    /// `colour_primaries`.
    pub primaries: u8,
    /// `transfer_characteristics`.
    pub transfer: u8,
    /// `matrix_coefficients`.
    pub matrix: u8,
    /// `video_full_range_flag`.
    pub full_range: bool,
}

impl Sps {
    /// True for Constrained Baseline, Main or High, 4:2:0, 8-bit: the allow list of
    /// ADR-0139 decision 11, level at most 5.2; the size check is the caller's.
    pub fn is_allowed_profile(&self) -> bool {
        // Baseline only as Constrained Baseline (constraint_set1_flag).
        let profile = match self.profile_idc {
            66 => self.constraint_flags & 0x40 != 0,
            77 | 100 => true,
            _ => false,
        };
        profile
            && self.chroma_format_idc == 1
            && self.bit_depth == 8
            && self.chroma_bit_depth == 8
            && self.level_idc <= 52
    }
}

/// Parses an SPS NAL unit (with its header byte).
pub fn parse_sps(nal: &[u8]) -> Result<Sps, SpsError> {
    if nal_type(nal) != Some(NAL_SPS) || nal.len() < 5 {
        return Err(SpsError::Malformed);
    }
    parse_rbsp(&unescape(&nal[1..])).map(|(sps, _)| sps)
}

/// Where the VUI of an SPS starts, for [`sps_without_reordering`].
#[derive(Debug, Clone, Copy)]
struct VuiAt {
    /// Bit position of `vui_parameters_present_flag` in the RBSP.
    flag_bit: usize,
    max_num_ref_frames: u32,
}

fn parse_rbsp(rbsp: &[u8]) -> Result<(Sps, VuiAt), SpsError> {
    let mut r = Bits::new(rbsp);
    let profile_idc = r.u(8)? as u8;
    let constraint_flags = r.u(8)? as u8;
    let level_idc = r.u(8)? as u8;
    let id = r.ue()?;
    if id > 31 {
        return Err(SpsError::Malformed);
    }
    let mut chroma_format_idc = 1;
    let mut bit_depth = 8;
    let mut chroma_bit_depth = 8;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = r.ue()?;
        if chroma_format_idc > 3 {
            return Err(SpsError::Malformed);
        }
        if chroma_format_idc == 3 {
            r.u(1)?;
        }
        let luma_minus8 = r.ue()?;
        let chroma_minus8 = r.ue()?;
        if luma_minus8 > 6 || chroma_minus8 > 6 {
            return Err(SpsError::Malformed);
        }
        bit_depth = 8 + luma_minus8;
        chroma_bit_depth = 8 + chroma_minus8;
        r.u(1)?; // qpprime_y_zero_transform_bypass_flag
        if r.u(1)? == 1 {
            let lists = if chroma_format_idc != 3 { 8 } else { 12 };
            for i in 0..lists {
                if r.u(1)? == 1 {
                    skip_scaling_list(&mut r, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    if r.ue()? > 12 {
        return Err(SpsError::Malformed); // log2_max_frame_num_minus4
    }
    match r.ue()? {
        0 => {
            if r.ue()? > 12 {
                return Err(SpsError::Malformed); // log2_max_pic_order_cnt_lsb_minus4
            }
        }
        1 => {
            r.u(1)?;
            r.se()?;
            r.se()?;
            let n = r.ue()?;
            if n > 255 {
                return Err(SpsError::Malformed);
            }
            for _ in 0..n {
                r.se()?;
            }
        }
        2 => {}
        _ => return Err(SpsError::Malformed),
    }
    let max_num_ref_frames = r.ue()?;
    if max_num_ref_frames > 16 {
        return Err(SpsError::Malformed);
    }
    r.u(1)?; // gaps_in_frame_num_value_allowed_flag
    let width_mbs = r.ue()?.checked_add(1).ok_or(SpsError::Malformed)?;
    let height_map_units = r.ue()?.checked_add(1).ok_or(SpsError::Malformed)?;
    let frame_mbs_only = r.u(1)?;
    if frame_mbs_only == 0 {
        return Err(SpsError::Unsupported("interlaced"));
    }
    r.u(1)?; // direct_8x8_inference_flag
    if width_mbs > 1024 || height_map_units > 1024 {
        return Err(SpsError::Unsupported("picture size"));
    }
    let height_mbs = height_map_units * (2 - frame_mbs_only);
    let coded = Size::new(width_mbs * 16, height_mbs * 16);
    let (mut left, mut right, mut top, mut bottom) = (0, 0, 0, 0);
    if r.u(1)? == 1 {
        left = r.ue()?;
        right = r.ue()?;
        top = r.ue()?;
        bottom = r.ue()?;
    }
    let vui = VuiAt {
        flag_bit: r.pos,
        max_num_ref_frames,
    };
    let (color, restriction) = if r.u(1)? == 1 {
        parse_vui(&mut r)
    } else {
        (None, None)
    };
    let (unit_x, unit_y) = match chroma_format_idc {
        0 | 3 => (1, 2 - frame_mbs_only),
        2 => (2, 2 - frame_mbs_only),
        _ => (2, 2 * (2 - frame_mbs_only)),
    };
    let crop_w = left.saturating_add(right).saturating_mul(unit_x);
    let crop_h = top.saturating_add(bottom).saturating_mul(unit_y);
    if crop_w >= coded.width || crop_h >= coded.height {
        return Err(SpsError::Malformed);
    }
    let sps = Sps {
        profile_idc,
        constraint_flags,
        level_idc,
        chroma_format_idc: chroma_format_idc as u8,
        bit_depth: bit_depth.min(255) as u8,
        chroma_bit_depth: chroma_bit_depth.min(255) as u8,
        id: id as u8,
        size: Size::new(coded.width - crop_w, coded.height - crop_h),
        coded_size: coded,
        crop_left: left.saturating_mul(unit_x),
        crop_top: top.saturating_mul(unit_y),
        color,
        restriction,
    };
    Ok((sps, vui))
}

/// Rewrites an SPS NAL unit (with its header byte) so that its VUI states that no
/// picture is reordered: `bitstream_restriction` with `max_num_reorder_frames` 0 and
/// `max_dec_frame_buffering` equal to `max_num_ref_frames`, as WebRTC's SPS VUI
/// rewriter does. Without it a decoder may keep up to a full DPB of pictures before
/// output, which delays every picture of a live stream (spec `backend-ports.md`, video
/// decoder invariant 5). Every other field is copied bit for bit.
///
/// Only for the live case, a stream sent without picture reordering: a stream with
/// B-frames would then come out in decode order. Returns `None` when the SPS already
/// states no reordering.
pub fn sps_without_reordering(nal: &[u8]) -> Result<Option<Vec<u8>>, SpsError> {
    sps_with_reordering(nal, 0)
}

/// [`sps_without_reordering`] for any `max_num_reorder_frames`, with
/// `max_dec_frame_buffering` the larger of it and `max_num_ref_frames`. Tests use it
/// to make a stream that tells the decoder to wait. `None` when the SPS already states
/// `frames`.
pub fn sps_with_reordering(nal: &[u8], frames: u32) -> Result<Option<Vec<u8>>, SpsError> {
    if frames > 16 {
        return Err(SpsError::Unsupported("more than 16 reordered frames"));
    }
    if nal_type(nal) != Some(NAL_SPS) || nal.len() < 5 {
        return Err(SpsError::Malformed);
    }
    let rbsp = unescape(&nal[1..]);
    let (_, at) = parse_rbsp(&rbsp)?;
    let mut copy = VuiCopy {
        r: Bits::new(&rbsp),
        w: BitWriter::default(),
    };
    copy.bits(at.flag_bit)?;
    copy.w.put(1, 1); // vui_parameters_present_flag
    // motion_vectors_over_pic_boundaries_flag, max_bytes_per_pic_denom,
    // max_bits_per_mb_denom, log2_max_mv_length_horizontal and _vertical: the values
    // a decoder infers when the restriction is absent (H.264 E.2.1).
    let mut limits = (1, 2, 1, 16, 16);
    if copy.r.u(1)? == 1 {
        if copy.copy(1)? == 1 && copy.copy(8)? == 255 {
            copy.copy(32)?; // sar_width, sar_height
        }
        if copy.copy(1)? == 1 {
            copy.copy(1)?; // overscan_appropriate_flag
        }
        if copy.copy(1)? == 1 {
            copy.copy(4)?; // video_format, video_full_range_flag
            if copy.copy(1)? == 1 {
                copy.copy(24)?; // colour description
            }
        }
        if copy.copy(1)? == 1 {
            copy.copy_ue()?; // chroma_sample_loc_type_top_field
            copy.copy_ue()?; // and _bottom_field
        }
        if copy.copy(1)? == 1 {
            copy.copy(32)?; // num_units_in_tick
            copy.copy(32)?; // time_scale
            copy.copy(1)?; // fixed_frame_rate_flag
        }
        let nal_hrd = copy.copy(1)?;
        if nal_hrd == 1 {
            copy.hrd()?;
        }
        let vcl_hrd = copy.copy(1)?;
        if vcl_hrd == 1 {
            copy.hrd()?;
        }
        if nal_hrd == 1 || vcl_hrd == 1 {
            copy.copy(1)?; // low_delay_hrd_flag
        }
        copy.copy(1)?; // pic_struct_present_flag
        if copy.r.u(1)? == 1 {
            let r = &mut copy.r;
            limits = (r.u(1)?, r.ue()?, r.ue()?, r.ue()?, r.ue()?);
            if r.ue()? == frames {
                return Ok(None); // max_num_reorder_frames already as asked
            }
            r.ue()?; // max_dec_frame_buffering
        }
    } else {
        // aspect ratio, overscan, video signal, chroma location, timing, NAL HRD,
        // VCL HRD and pic_struct: all absent.
        copy.w.put(0, 8);
    }
    let w = &mut copy.w;
    w.put(1, 1); // bitstream_restriction_flag
    w.put(limits.0, 1);
    let buffering = at.max_num_ref_frames.max(frames);
    for v in [limits.1, limits.2, limits.3, limits.4, frames, buffering] {
        w.ue(v);
    }
    w.put(1, 1); // rbsp_stop_one_bit, then alignment zeros
    let mut out = Vec::with_capacity(nal.len() + 8);
    out.push(nal[0]);
    escape(&copy.w.bytes(), &mut out);
    Ok(Some(out))
}

/// An Annex B packet with each SPS rewritten by [`sps_without_reordering`], or `None`
/// when no SPS changes (so packets without an SPS never allocate). An SPS the rewrite
/// cannot read is kept as it is: the decoder's own checks judge it.
pub fn annex_b_without_reordering(data: &[u8]) -> Option<Vec<u8>> {
    let rewrite = |nal: &[u8]| match nal_type(nal) {
        Some(NAL_SPS) => sps_without_reordering(nal).ok().flatten(),
        _ => None,
    };
    if !nal_units(data).any(|nal| nal_type(nal) == Some(NAL_SPS)) {
        return None;
    }
    let mut changed = false;
    let mut out = Vec::with_capacity(data.len() + 16);
    for nal in nal_units(data) {
        out.extend_from_slice(&[0, 0, 0, 1]);
        match rewrite(nal) {
            Some(sps) => {
                out.extend_from_slice(&sps);
                changed = true;
            }
            None => out.extend_from_slice(nal),
        }
    }
    changed.then_some(out)
}

/// Reads from `r` and writes what it read to `w`.
struct VuiCopy<'a> {
    r: Bits<'a>,
    w: BitWriter,
}

impl VuiCopy<'_> {
    fn copy(&mut self, n: u32) -> Result<u32, SpsError> {
        let v = self.r.u(n)?;
        self.w.put(v, n);
        Ok(v)
    }

    fn bits(&mut self, n: usize) -> Result<(), SpsError> {
        for _ in 0..n {
            self.copy(1)?;
        }
        Ok(())
    }

    fn copy_ue(&mut self) -> Result<u32, SpsError> {
        let v = self.r.ue()?;
        self.w.ue(v);
        Ok(v)
    }

    /// `hrd_parameters()` (H.264 E.1.2).
    fn hrd(&mut self) -> Result<(), SpsError> {
        let cpb_cnt = self.copy_ue()?;
        if cpb_cnt > 31 {
            return Err(SpsError::Malformed);
        }
        self.copy(8)?; // bit_rate_scale, cpb_size_scale
        for _ in 0..=cpb_cnt {
            self.copy_ue()?; // bit_rate_value_minus1
            self.copy_ue()?; // cpb_size_value_minus1
            self.copy(1)?; // cbr_flag
        }
        self.copy(20)?; // four delay and offset lengths, 5 bits each
        Ok(())
    }
}

/// Writes bits MSB first.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    bits: u32,
}

impl BitWriter {
    fn put(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (v >> i) & 1 == 1 {
                if let Some(last) = self.bytes.last_mut() {
                    *last |= 0x80 >> (self.bits % 8);
                }
            }
            self.bits += 1;
        }
    }

    fn ue(&mut self, v: u32) {
        let x = u64::from(v) + 1;
        let len = 64 - x.leading_zeros();
        self.put(0, len - 1);
        for i in (0..len).rev() {
            self.put(((x >> i) & 1) as u32, 1);
        }
    }

    /// The bytes written; the last one is padded with zero bits.
    fn bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// Adds emulation prevention bytes (`00 00 0x` with x <= 3 -> `00 00 03 0x`).
fn escape(rbsp: &[u8], out: &mut Vec<u8>) {
    let mut zeros = 0;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
}

/// Largest PPS NAL unit accepted (header byte included).
pub const MAX_PPS_BYTES: usize = 256;

/// The ids of a picture parameter set.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pps {
    /// `pic_parameter_set_id` (0 to 255).
    pub id: u8,
    /// `seq_parameter_set_id` of the SPS it refers to (0 to 31).
    pub sps_id: u8,
}

/// Parses the ids at the start of a PPS NAL unit (with its header byte): at most
/// [`MAX_PPS_BYTES`], ids in range. Whether the named SPS is known is the caller's
/// check. The rest of the PPS is left to the decoder.
pub fn parse_pps(nal: &[u8]) -> Result<Pps, SpsError> {
    if nal_type(nal) != Some(NAL_PPS) || nal.len() < 2 {
        return Err(SpsError::Malformed);
    }
    if nal.len() > MAX_PPS_BYTES {
        return Err(SpsError::Unsupported("PPS size"));
    }
    let rbsp = unescape(&nal[1..]);
    let mut r = Bits::new(&rbsp);
    let id = r.ue()?;
    let sps_id = r.ue()?;
    if id > 255 || sps_id > 31 {
        return Err(SpsError::Malformed);
    }
    Ok(Pps {
        id: id as u8,
        sps_id: sps_id as u8,
    })
}

/// Reads the VUI hints: the colour description and the bitstream restriction. Any
/// failure or absence is `None` for that hint (a colour read before a later failure is
/// kept): hints are never a reason to refuse a stream.
fn parse_vui(r: &mut Bits<'_>) -> (Option<SpsColor>, Option<SpsRestriction>) {
    let mut color = None;
    let restriction = parse_vui_fields(r, &mut color);
    (color, restriction)
}

/// The VUI fields in bitstream order (H.264 E.1.1); sets `color` on the way and
/// returns the restriction.
fn parse_vui_fields(r: &mut Bits<'_>, color: &mut Option<SpsColor>) -> Option<SpsRestriction> {
    if r.u(1).ok()? == 1 && r.u(8).ok()? == 255 {
        r.u(32).ok()?; // sar_width, sar_height
    }
    if r.u(1).ok()? == 1 {
        r.u(1).ok()?; // overscan_appropriate_flag
    }
    if r.u(1).ok()? == 1 {
        r.u(3).ok()?; // video_format
        let full_range = r.u(1).ok()? == 1;
        if r.u(1).ok()? == 1 {
            *color = Some(SpsColor {
                primaries: r.u(8).ok()? as u8,
                transfer: r.u(8).ok()? as u8,
                matrix: r.u(8).ok()? as u8,
                full_range,
            });
        }
    }
    if r.u(1).ok()? == 1 {
        r.ue().ok()?; // chroma_sample_loc_type_top_field
        r.ue().ok()?; // and _bottom_field
    }
    if r.u(1).ok()? == 1 {
        r.u(32).ok()?; // num_units_in_tick
        r.u(32).ok()?; // time_scale
        r.u(1).ok()?; // fixed_frame_rate_flag
    }
    let nal_hrd = r.u(1).ok()? == 1;
    if nal_hrd {
        skip_hrd(r).ok()?;
    }
    let vcl_hrd = r.u(1).ok()? == 1;
    if vcl_hrd {
        skip_hrd(r).ok()?;
    }
    if nal_hrd || vcl_hrd {
        r.u(1).ok()?; // low_delay_hrd_flag
    }
    r.u(1).ok()?; // pic_struct_present_flag
    if r.u(1).ok()? == 0 {
        return None; // bitstream_restriction_flag
    }
    r.u(1).ok()?; // motion_vectors_over_pic_boundaries_flag
    r.ue().ok()?; // max_bytes_per_pic_denom
    r.ue().ok()?; // max_bits_per_mb_denom
    r.ue().ok()?; // log2_max_mv_length_horizontal
    r.ue().ok()?; // log2_max_mv_length_vertical
    let reorder = r.ue().ok()?;
    let buffering = r.ue().ok()?;
    // H.264 E.2.1: reorder <= buffering <= MaxDpbFrames (at most 16).
    if reorder > buffering || buffering > 16 {
        return None;
    }
    Some(SpsRestriction {
        max_num_reorder_frames: reorder as u8,
        max_dec_frame_buffering: buffering as u8,
    })
}

/// Skips `hrd_parameters()` (H.264 E.1.2).
fn skip_hrd(r: &mut Bits<'_>) -> Result<(), SpsError> {
    let cpb_cnt = r.ue()?;
    if cpb_cnt > 31 {
        return Err(SpsError::Malformed);
    }
    r.u(8)?; // bit_rate_scale, cpb_size_scale
    for _ in 0..=cpb_cnt {
        r.ue()?; // bit_rate_value_minus1
        r.ue()?; // cpb_size_value_minus1
        r.u(1)?; // cbr_flag
    }
    r.u(20)?; // four delay and offset lengths, 5 bits each
    Ok(())
}

fn skip_scaling_list(r: &mut Bits<'_>, size: usize) -> Result<(), SpsError> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..size {
        if next != 0 {
            next = (last + i64::from(r.se()?) + 256) % 256;
        }
        last = if next == 0 { last } else { next };
    }
    Ok(())
}

/// Removes emulation prevention bytes (`00 00 03` -> `00 00`).
fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn bit(&mut self) -> Result<u32, SpsError> {
        let byte = self.data.get(self.pos / 8).ok_or(SpsError::Malformed)?;
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(u32::from(bit))
    }

    fn u(&mut self, n: u32) -> Result<u32, SpsError> {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Ok(v)
    }

    fn ue(&mut self) -> Result<u32, SpsError> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return Err(SpsError::Malformed);
            }
        }
        if zeros == 0 {
            return Ok(0);
        }
        let rest = self.u(zeros)?;
        Ok(((1u64 << zeros) - 1 + u64::from(rest)).min(u64::from(u32::MAX)) as u32)
    }

    fn se(&mut self) -> Result<i32, SpsError> {
        let k = i64::from(self.ue()?);
        let v = if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) };
        Ok(v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A common 1920x1080 High profile level 4.0 SPS (coded 1088, cropped to 1080).
    const SPS_1080: &[u8] = &[
        0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00,
        0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
    ];

    #[test]
    fn parses_a_1080p_high_sps() {
        let sps = parse_sps(SPS_1080).expect("sps");
        assert_eq!(sps.profile_idc, 100);
        assert_eq!(sps.level_idc, 40);
        assert_eq!(sps.size, Size::new(1920, 1080));
        assert_eq!(sps.coded_size, Size::new(1920, 1088));
        assert!(sps.is_allowed_profile());
    }

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        let data = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65, 9];
        let nals: Vec<&[u8]> = nal_units(&data).collect();
        assert_eq!(
            nals,
            vec![&[0x67, 1, 2][..], &[0x68, 3][..], &[0x65, 9][..]]
        );
        assert_eq!(nal_units(&[1, 2, 3]).count(), 0);
    }

    #[test]
    fn every_truncation_and_garbage_is_an_error_not_a_panic() {
        for n in 0..SPS_1080.len() {
            let _ = parse_sps(&SPS_1080[..n]);
        }
        let mut junk = SPS_1080.to_vec();
        for i in 1..junk.len() {
            let keep = junk[i];
            junk[i] = 0xff;
            let _ = parse_sps(&junk);
            junk[i] = 0;
            let _ = parse_sps(&junk);
            junk[i] = keep;
        }
        assert!(parse_sps(&[0x68, 0, 0, 0, 0]).is_err());
    }

    struct W(Vec<bool>);
    impl W {
        fn u(&mut self, v: u32, n: u32) {
            for i in (0..n).rev() {
                self.0.push((v >> i) & 1 == 1);
            }
        }
        fn ue(&mut self, v: u32) {
            let x = u64::from(v) + 1;
            let len = 64 - x.leading_zeros();
            for _ in 0..len - 1 {
                self.0.push(false);
            }
            for i in (0..len).rev() {
                self.0.push((x >> i) & 1 == 1);
            }
        }
        fn nal(mut self) -> Vec<u8> {
            self.0.push(true);
            while !self.0.len().is_multiple_of(8) {
                self.0.push(false);
            }
            let mut out = vec![0x67];
            for c in self.0.chunks(8) {
                out.push(c.iter().fold(0, |a, &b| (a << 1) | u8::from(b)));
            }
            out
        }
    }

    /// 64x48 High profile SPS with a left crop of 2 pixels and a BT.709 limited VUI.
    fn sps_with_vui() -> Vec<u8> {
        let mut w = W(Vec::new());
        w.u(100, 8);
        w.u(0, 8);
        w.u(30, 8);
        w.ue(0); // sps id
        w.ue(1); // chroma 4:2:0
        w.ue(0);
        w.ue(0); // bit depths
        w.u(0, 1);
        w.u(0, 1); // no scaling matrix
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(2); // poc type 2
        w.ue(1); // refs
        w.u(0, 1);
        w.ue(3); // 4 MBs wide
        w.ue(2); // 3 MBs high
        w.u(1, 1); // frame_mbs_only
        w.u(1, 1); // direct_8x8
        w.u(1, 1); // cropping
        w.ue(1);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.u(1, 1); // vui
        w.u(0, 1); // aspect
        w.u(0, 1); // overscan
        w.u(1, 1); // video signal
        w.u(5, 3);
        w.u(0, 1); // limited
        w.u(1, 1);
        w.u(1, 8);
        w.u(1, 8);
        w.u(1, 8);
        w.nal()
    }

    #[test]
    fn reads_the_sps_id_and_refuses_10_bit_chroma() {
        let sps = parse_sps(&sps_with_vui()).expect("sps");
        assert_eq!((sps.id, sps.chroma_bit_depth), (0, 8));
        let mut w = W(Vec::new());
        w.u(100, 8);
        w.u(0, 8);
        w.u(30, 8);
        w.ue(3); // sps id
        w.ue(1);
        w.ue(0);
        w.ue(2); // chroma 10 bit
        w.u(0, 1);
        w.u(0, 1);
        w.ue(0);
        w.ue(2);
        w.ue(1);
        w.u(0, 1);
        w.ue(3);
        w.ue(2);
        w.u(1, 1);
        w.u(1, 1);
        w.u(0, 1);
        w.u(0, 1);
        let sps = parse_sps(&w.nal()).expect("sps");
        assert_eq!((sps.id, sps.bit_depth, sps.chroma_bit_depth), (3, 8, 10));
        assert!(!sps.is_allowed_profile());
    }

    #[test]
    fn reads_pps_ids_and_bounds_its_size() {
        let mut w = W(Vec::new());
        w.ue(5);
        w.ue(3);
        let mut pps = w.nal();
        pps[0] = 0x68;
        assert_eq!(parse_pps(&pps), Ok(Pps { id: 5, sps_id: 3 }));
        let mut w = W(Vec::new());
        w.ue(0);
        w.ue(32);
        let mut bad = w.nal();
        bad[0] = 0x68;
        assert!(parse_pps(&bad).is_err());
        let mut long = vec![0x68, 0x80];
        long.resize(MAX_PPS_BYTES + 1, 0x11);
        assert!(parse_pps(&long).is_err());
        assert!(parse_pps(&SPS_1080[..4]).is_err());
        for n in 0..pps.len() {
            let _ = parse_pps(&pps[..n]);
        }
    }

    #[test]
    fn reads_crop_offsets_and_vui_colour() {
        let sps = parse_sps(&sps_with_vui()).expect("sps");
        assert_eq!(sps.coded_size, Size::new(64, 48));
        assert_eq!(sps.size, Size::new(62, 48));
        assert_eq!(sps.crop_left, 2);
        assert_eq!(sps.crop_top, 0);
        let c = sps.color.expect("colour");
        assert_eq!(
            (c.primaries, c.transfer, c.matrix, c.full_range),
            (1, 1, 1, false)
        );
    }

    #[test]
    fn an_absurd_bit_depth_is_malformed_not_an_overflow() {
        let mut w = W(Vec::new());
        w.u(100, 8);
        w.u(0, 8);
        w.u(30, 8);
        w.ue(0);
        w.ue(1);
        w.ue(u32::MAX - 1); // bit_depth_luma_minus8
        assert_eq!(parse_sps(&w.nal()), Err(SpsError::Malformed));
    }

    #[test]
    fn a_repeated_start_code_costs_no_allocation_and_ends() {
        let data = [0u8, 0, 1].repeat(10_000);
        assert_eq!(nal_units(&data).count(), 0);
    }

    /// The fields of an SPS up to the VUI: 64x48 Main, `refs` reference frames.
    fn sps_head(refs: u32) -> W {
        let mut w = W(Vec::new());
        w.u(77, 8);
        w.u(0, 8);
        w.u(31, 8);
        w.ue(0); // sps id
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(0); // poc type 0
        w.ue(2);
        w.ue(refs);
        w.u(0, 1);
        w.ue(3); // 4 MBs wide
        w.ue(2); // 3 MBs high
        w.u(1, 1); // frame_mbs_only
        w.u(1, 1); // direct_8x8
        w.u(0, 1); // no cropping
        w
    }

    /// A full VUI: aspect, signal and colour, chroma location, timing, a NAL HRD with
    /// two CPBs, pic_struct, and the given restriction (reorder, dec buffering).
    fn full_vui(w: &mut W, restriction: Option<(u32, u32)>) {
        w.u(1, 1); // vui
        w.u(1, 1);
        w.u(255, 8);
        w.u(16, 16);
        w.u(9, 16); // SAR 16:9
        w.u(1, 1);
        w.u(0, 1); // overscan
        w.u(1, 1);
        w.u(5, 3);
        w.u(1, 1); // full range
        w.u(1, 1);
        w.u(1, 8);
        w.u(1, 8);
        w.u(1, 8);
        w.u(1, 1);
        w.ue(1);
        w.ue(2); // chroma location
        w.u(1, 1);
        w.u(1001, 32);
        w.u(60_000, 32);
        w.u(1, 1); // timing
        w.u(1, 1); // NAL HRD
        w.ue(1); // two CPBs
        w.u(4, 4);
        w.u(3, 4);
        for i in 0..2 {
            w.ue(1000 + i);
            w.ue(2000 + i);
            w.u(i, 1);
        }
        w.u(23, 5);
        w.u(23, 5);
        w.u(23, 5);
        w.u(24, 5);
        w.u(0, 1); // no VCL HRD
        w.u(1, 1); // low_delay_hrd_flag
        w.u(1, 1); // pic_struct
        match restriction {
            Some((reorder, buffering)) => {
                w.u(1, 1);
                w.u(0, 1); // motion vectors stay inside
                w.ue(3);
                w.ue(4);
                w.ue(13);
                w.ue(11);
                w.ue(reorder);
                w.ue(buffering);
            }
            None => w.u(0, 1),
        }
    }

    #[test]
    fn a_full_vui_keeps_every_field_and_states_no_reordering() {
        let mut given = sps_head(3);
        full_vui(&mut given, Some((2, 4)));
        let mut wanted = sps_head(3);
        full_vui(&mut wanted, None);
        wanted.0.pop(); // the absent restriction's flag
        wanted.u(1, 1);
        wanted.u(0, 1);
        for v in [3, 4, 13, 11, 0, 3] {
            wanted.ue(v);
        }
        let rewritten = sps_without_reordering(&given.nal()).expect("rewrite");
        assert_eq!(rewritten, Some(wanted.nal()));
    }

    #[test]
    fn a_vui_without_a_restriction_gets_the_inferred_limits() {
        let mut given = sps_head(1);
        full_vui(&mut given, None);
        let mut wanted = sps_head(1);
        full_vui(&mut wanted, None);
        wanted.0.pop();
        wanted.u(1, 1);
        wanted.u(1, 1);
        for v in [2, 1, 16, 16, 0, 1] {
            wanted.ue(v);
        }
        assert_eq!(
            sps_without_reordering(&given.nal()).expect("rewrite"),
            Some(wanted.nal())
        );
    }

    #[test]
    fn an_sps_without_a_vui_gets_one_with_only_the_restriction() {
        let mut wanted = sps_head(2);
        wanted.u(1, 1); // vui
        wanted.u(0, 8);
        wanted.u(1, 1);
        wanted.u(1, 1);
        for v in [2, 1, 16, 16, 0, 2] {
            wanted.ue(v);
        }
        let mut given = sps_head(2);
        given.u(0, 1);
        let given = given.nal();
        let rewritten = sps_without_reordering(&given).expect("rewrite");
        assert_eq!(rewritten, Some(wanted.nal()));
        let rewritten = rewritten.expect("rewritten");
        assert_eq!(stated(&rewritten), stated(&given));
    }

    #[test]
    fn a_stream_without_reordering_is_left_as_it_is() {
        let mut given = sps_head(1);
        full_vui(&mut given, Some((0, 1)));
        assert_eq!(sps_without_reordering(&given.nal()), Ok(None));
    }

    #[test]
    fn a_real_sps_rewritten_parses_the_same_and_is_stable() {
        let rewritten = sps_without_reordering(SPS_1080)
            .expect("rewrite")
            .expect("no restriction before");
        assert_eq!(stated(&rewritten), stated(SPS_1080));
        // The emulation prevention bytes of the timing info are back in place.
        assert!(rewritten.windows(3).any(|w| w == [0, 0, 3]));
        assert!(
            !rewritten
                .windows(3)
                .any(|w| w[0] == 0 && w[1] == 0 && w[2] <= 2)
        );
        assert_eq!(sps_without_reordering(&rewritten), Ok(None));
    }

    #[test]
    fn a_truncated_vui_is_malformed_and_not_rewritten() {
        assert_eq!(
            sps_without_reordering(&sps_with_vui()),
            Err(SpsError::Malformed)
        );
        assert_eq!(
            sps_without_reordering(&[0x68, 1, 2, 3, 4]),
            Err(SpsError::Malformed)
        );
    }

    #[test]
    fn escaping_inserts_a_byte_before_every_start_code_pattern() {
        let mut out = Vec::new();
        escape(&[0, 0, 0, 0, 0, 1, 0, 0, 4, 0, 0], &mut out);
        assert_eq!(out, [0, 0, 3, 0, 0, 3, 0, 1, 0, 0, 4, 0, 0]);
        assert_eq!(unescape(&out), [0, 0, 0, 0, 0, 1, 0, 0, 4, 0, 0]);
    }

    #[test]
    fn a_packet_with_an_sps_gets_it_rewritten_and_the_rest_unchanged() {
        let mut sps = sps_head(1);
        sps.u(0, 1);
        let sps = sps.nal();
        let pps = [0x68, 0xCE, 0x38, 0x80];
        let idr = [0x65, 0x88, 0x84, 0x00, 0x33];
        let mut packet = vec![0, 0, 0, 1];
        packet.extend_from_slice(&sps);
        packet.extend_from_slice(&[0, 0, 1]);
        packet.extend_from_slice(&pps);
        packet.extend_from_slice(&[0, 0, 0, 1]);
        packet.extend_from_slice(&idr);
        let out = annex_b_without_reordering(&packet).expect("rewritten");
        let nals: Vec<&[u8]> = nal_units(&out).collect();
        assert_eq!(nals.len(), 3);
        assert_eq!(
            Some(nals[0].to_vec()),
            sps_without_reordering(&sps).expect("sps")
        );
        assert_eq!((nals[1], nals[2]), (&pps[..], &idr[..]));
        assert_eq!(annex_b_without_reordering(&out), None);
        let mut slice = vec![0, 0, 0, 1];
        slice.extend_from_slice(&idr);
        assert_eq!(annex_b_without_reordering(&slice), None);
    }

    #[test]
    fn a_stated_reordering_is_written_with_enough_buffering() {
        let mut given = sps_head(1);
        given.u(0, 1);
        let given = given.nal();
        let waits = sps_with_reordering(&given, 4)
            .expect("ok")
            .expect("changed");
        assert_eq!(sps_with_reordering(&waits, 4), Ok(None));
        let mut wanted = sps_head(1);
        wanted.u(1, 1);
        wanted.u(0, 8);
        wanted.u(1, 1);
        wanted.u(1, 1);
        for v in [2, 1, 16, 16, 4, 4] {
            wanted.ue(v);
        }
        assert_eq!(waits, wanted.nal());
        let back = sps_without_reordering(&waits)
            .expect("ok")
            .expect("changed");
        assert_eq!(stated(&back), stated(&given));
    }

    /// The SPS a Mac's VideoToolbox wrote for a 1080p recording (2026-11-29): High,
    /// POC type 0, one reference, a VUI with colour only and no restriction.
    const MAC_VT_SPS: &[u8] = &[
        0x27, 0x64, 0x00, 0x28, 0xac, 0x56, 0x80, 0x78, 0x02, 0x27, 0xe5, 0x9a, 0x80, 0x80, 0x80,
        0x81,
    ];

    #[test]
    fn a_videotoolbox_sps_is_rewritten_to_state_no_reordering() {
        let rewritten = sps_without_reordering(MAC_VT_SPS)
            .expect("parsed")
            .expect("changed");
        assert_eq!(stated(&rewritten), stated(MAC_VT_SPS));
        assert_eq!(
            sps_without_reordering(&rewritten).expect("parsed"),
            None,
            "states no reordering now"
        );
        let mut annex_b = vec![0, 0, 0, 1];
        annex_b.extend_from_slice(MAC_VT_SPS);
        annex_b.extend_from_slice(&[0, 0, 0, 1, 0x28, 0xee, 0x3c, 0xb0]);
        let out = annex_b_without_reordering(&annex_b).expect("rewritten");
        assert!(out.windows(rewritten.len()).any(|w| w == &rewritten[..]));
        eprintln!("{rewritten:02x?}");
    }

    /// SPSs written by x264 (ffmpeg 6 libx264, 128x96, `-preset veryfast`), each with a
    /// VUI `bitstream_restriction`. Made with
    /// `ffmpeg -f lavfi -i testsrc=size=128x96:rate=30 -frames:v 12 -c:v libx264
    /// -preset veryfast -x264-params <params> out.h264` and read back with the
    /// `trace_headers` bitstream filter.
    /// `bframes=3` (x264's default, with b-pyramid): reorder 2, buffering 4.
    const X264_B_PYRAMID_SPS: &[u8] = &[
        0x67, 0x64, 0x00, 0x0a, 0xac, 0xd9, 0x42, 0x0d, 0xb0, 0x11, 0x00, 0x00, 0x03, 0x00, 0x01,
        0x00, 0x00, 0x03, 0x00, 0x3c, 0x0f, 0x12, 0x25, 0x96,
    ];
    /// `bframes=3:b-pyramid=none`: reorder 1, buffering 2.
    const X264_NO_PYRAMID_SPS: &[u8] = &[
        0x67, 0x64, 0x00, 0x0a, 0xac, 0xd3, 0x08, 0x36, 0xc0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04,
        0x00, 0x00, 0x03, 0x00, 0xf0, 0x3c, 0x48, 0x94, 0xe0,
    ];
    /// `-profile:v baseline` (no B-frames): reorder 0, buffering 3.
    const X264_BASELINE_SPS: &[u8] = &[
        0x67, 0x42, 0xc0, 0x0a, 0xd9, 0x02, 0x0d, 0xb0, 0x11, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00,
        0x00, 0x03, 0x00, 0x3c, 0x0f, 0x12, 0x26, 0x48,
    ];

    /// The parsed SPS without its restriction: what a rewrite keeps unchanged.
    fn stated(nal: &[u8]) -> Result<Sps, SpsError> {
        parse_sps(nal).map(|sps| Sps {
            restriction: None,
            ..sps
        })
    }

    fn restriction(nal: &[u8]) -> Option<(u8, u8)> {
        parse_sps(nal)
            .expect("sps")
            .restriction
            .map(|r| (r.max_num_reorder_frames, r.max_dec_frame_buffering))
    }

    #[test]
    fn reads_the_reordering_x264_states() {
        assert_eq!(restriction(X264_B_PYRAMID_SPS), Some((2, 4)));
        assert_eq!(restriction(X264_NO_PYRAMID_SPS), Some((1, 2)));
        assert_eq!(restriction(X264_BASELINE_SPS), Some((0, 3)));
        for sps in [X264_B_PYRAMID_SPS, X264_NO_PYRAMID_SPS, X264_BASELINE_SPS] {
            let parsed = parse_sps(sps).expect("sps");
            assert_eq!(parsed.size, Size::new(128, 96));
            assert!(parsed.is_allowed_profile());
        }
    }

    #[test]
    fn reads_the_restriction_after_a_full_vui() {
        let sps = parse_sps(&w_nal(3, Some((2, 4)))).expect("sps");
        assert_eq!(restriction(&w_nal(3, Some((2, 4)))), Some((2, 4)));
        // The colour before it is still read.
        let c = sps.color.expect("colour");
        assert_eq!((c.primaries, c.full_range), (1, true));
        assert_eq!(restriction(&w_nal(3, None)), None);
    }

    fn w_nal(refs: u32, restriction: Option<(u32, u32)>) -> Vec<u8> {
        let mut w = sps_head(refs);
        full_vui(&mut w, restriction);
        w.nal()
    }

    #[test]
    fn an_absent_or_impossible_restriction_is_none_and_not_refused() {
        // No VUI, a VUI with colour only, a truncated VUI.
        let mut no_vui = sps_head(2);
        no_vui.u(0, 1);
        assert_eq!(restriction(&no_vui.nal()), None);
        assert_eq!(restriction(MAC_VT_SPS), None);
        assert_eq!(restriction(SPS_1080), Some((2, 4)));
        let truncated = parse_sps(&sps_with_vui()).expect("sps");
        assert_eq!(truncated.restriction, None);
        assert!(truncated.color.is_some());
        // Reorder above buffering, and buffering above 16.
        assert_eq!(restriction(&w_nal(3, Some((3, 2)))), None);
        assert_eq!(restriction(&w_nal(3, Some((2, 17)))), None);
    }

    #[test]
    fn the_rewrite_states_what_the_parser_reads() {
        let rewritten = sps_without_reordering(X264_B_PYRAMID_SPS)
            .expect("parsed")
            .expect("changed");
        assert_eq!(restriction(&rewritten), Some((0, 4)));
        let mut no_vui = sps_head(1);
        no_vui.u(0, 1);
        let waits = sps_with_reordering(&no_vui.nal(), 3)
            .expect("parsed")
            .expect("changed");
        assert_eq!(restriction(&waits), Some((3, 3)));
    }
}
