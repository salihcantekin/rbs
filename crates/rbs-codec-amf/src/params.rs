//! Maps the shared [`Plan`] to AMF encoder properties. Pure (no runtime calls), so
//! the mapping is unit-tested on every Linux and Windows build.

use rbs_codec_hw::plan::{Plan, Preset, Profile, Rc};
use rbs_core::media::CodecId;
use rbs_media_format::h273::ColorCodes;

use crate::sys::{self, Name, Names};

/// A property value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Value {
    Int(i64),
    Bool(bool),
    Size(i32, i32),
    Rate(u32, u32),
}

/// The property names of `codec`'s encoder.
pub(crate) fn names(codec: CodecId) -> &'static Names {
    if codec == CodecId::Hevc {
        &sys::HEVC
    } else {
        &sys::H264
    }
}

/// The AMF colour profile (matrix and range) of `color`, or `None` for a matrix AMF
/// cannot signal (it has BT.601, BT.709 and BT.2020 non-constant luminance).
pub(crate) fn color_profile(color: &ColorCodes) -> Option<i64> {
    let profile = match (color.matrix, color.full_range) {
        (1, false) => sys::AMF_VIDEO_CONVERTER_COLOR_PROFILE_709,
        (1, true) => sys::AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_709,
        (5 | 6, false) => sys::AMF_VIDEO_CONVERTER_COLOR_PROFILE_601,
        (5 | 6, true) => sys::AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_601,
        (9, false) => sys::AMF_VIDEO_CONVERTER_COLOR_PROFILE_2020,
        (9, true) => sys::AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_2020,
        _ => return None,
    };
    Some(i64::from(profile))
}

/// The B pictures an H.264 encoder for `plan` is asked for: `plan.b_frames`, or 0 for
/// HEVC (AMF's HEVC encoder has none) and for a low-latency plan (a B picture waits for
/// the reference after it). The engine reads the pattern back after setting it.
pub(crate) fn b_pictures(plan: &Plan) -> u32 {
    if plan.codec == CodecId::H264 && !plan.low_latency {
        plan.b_frames
    } else {
        0
    }
}

/// The rate-control properties of `rc` for `plan`'s codec: CBR with target = peak,
/// peak-constrained VBR, or constant QP with I, P and (H.264 with B-frames) B pictures
/// at `level`. The VBV is
/// [`Plan::vbv_bits`] of the peak: one second, or two frame intervals for a
/// low-latency plan (a guest share), so a keyframe does not hold the frames behind it
/// back for up to a second. The VBV starts full.
///
/// With `running`, only the values a running encoder takes (rates and VBV size, or
/// the QPs): the method and initial fullness are static.
pub(crate) fn rate_properties(plan: &Plan, rc: Rc, running: bool) -> Vec<(Name, Value)> {
    let codec = plan.codec;
    let n = names(codec);
    let hevc = codec == CodecId::Hevc;
    let method = |cbr: bool| -> i64 {
        match (hevc, cbr) {
            (false, true) => sys::AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR as i64,
            (false, false) => {
                sys::AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR as i64
            }
            (true, true) => sys::AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR as i64,
            (true, false) => {
                sys::AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR as i64
            }
        }
    };
    let rates = |cbr: bool, target: u32, peak: u32| {
        let mut list = Vec::with_capacity(5);
        if !running {
            list.push((n.rate_control, Value::Int(method(cbr))));
        }
        list.extend([
            (n.target_bitrate, Value::Int(i64::from(target))),
            (n.peak_bitrate, Value::Int(i64::from(peak))),
            (n.vbv_size, Value::Int(i64::from(plan.vbv_bits(peak)))),
        ]);
        if !running {
            // 64 = 100 %.
            list.push((n.vbv_fullness, Value::Int(64)));
        }
        list
    };
    match rc {
        Rc::Cbr { bitrate } => rates(true, bitrate, bitrate),
        Rc::Vbr { average, max } => rates(false, average, max),
        Rc::Quality { level } => {
            let cqp = if hevc {
                sys::AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CONSTANT_QP as i64
            } else {
                sys::AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP as i64
            };
            let mut list = Vec::with_capacity(4);
            if !running {
                list.push((n.rate_control, Value::Int(cqp)));
            }
            list.extend([
                (n.qp_i, Value::Int(i64::from(level))),
                (n.qp_p, Value::Int(i64::from(level))),
            ]);
            if b_pictures(plan) > 0 {
                list.push((sys::H264_QP_B, Value::Int(i64::from(level))));
            }
            list
        }
    }
}

/// Every property of `plan`, in the order they must be set (usage first: it resets
/// the others to its defaults). `Err` names what AMF cannot signal.
///
/// IDR pictures are placed by the engine, not by AMF (H.264 `IDRPeriod = 0`, HEVC
/// `GOPSPerIDR = 0`): it forces one with parameter sets every `gop` frames and on
/// request, so the GOP needs no AMF limit (H.264's is 1000 frames).
pub(crate) fn properties(plan: &Plan) -> Result<Vec<(Name, Value)>, String> {
    let n = names(plan.codec);
    let hevc = plan.codec == CodecId::Hevc;
    let profile = color_profile(&plan.color)
        .ok_or_else(|| format!("matrix coefficients {} with AMF", plan.color.matrix))?;
    let usage = match (hevc, plan.low_latency) {
        (false, false) => sys::AMF_VIDEO_ENCODER_USAGE_TRANSCODING as i64,
        (false, true) => sys::AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY as i64,
        (true, false) => sys::AMF_VIDEO_ENCODER_HEVC_USAGE_TRANSCODING as i64,
        (true, true) => sys::AMF_VIDEO_ENCODER_HEVC_USAGE_LOW_LATENCY as i64,
    };
    let codec_profile = i64::from(match plan.profile {
        Profile::H264Baseline => sys::AMF_VIDEO_ENCODER_PROFILE_CONSTRAINED_BASELINE,
        Profile::H264Main => sys::AMF_VIDEO_ENCODER_PROFILE_MAIN,
        Profile::H264High => sys::AMF_VIDEO_ENCODER_PROFILE_HIGH,
        Profile::HevcMain => sys::AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN,
        Profile::HevcMain10 => sys::AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN_10,
        // The probe does not list AV1, so `plan` does not produce this profile.
        Profile::Av1Main => return Err("AV1 is not encoded by this adapter".into()),
    });
    let preset = i64::from(match (hevc, plan.preset) {
        (false, Preset::Speed) => sys::AMF_VIDEO_ENCODER_QUALITY_PRESET_SPEED,
        (false, Preset::Balanced) => sys::AMF_VIDEO_ENCODER_QUALITY_PRESET_BALANCED,
        (false, Preset::Quality) => sys::AMF_VIDEO_ENCODER_QUALITY_PRESET_QUALITY,
        (true, Preset::Speed) => sys::AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_SPEED,
        (true, Preset::Balanced) => sys::AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_BALANCED,
        (true, Preset::Quality) => sys::AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_QUALITY,
    });
    let side = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
    let mut list = vec![
        (n.usage, Value::Int(usage)),
        (n.profile, Value::Int(codec_profile)),
        (n.quality_preset, Value::Int(preset)),
        (
            n.frame_size,
            Value::Size(side(plan.width), side(plan.height)),
        ),
        (n.frame_rate, Value::Rate(plan.fps.0, plan.fps.1)),
    ];
    if hevc {
        list.extend([
            (
                sys::HEVC_GOP_SIZE,
                Value::Int(i64::from(plan.gop.min(MAX_HEVC_GOP))),
            ),
            (sys::HEVC_GOPS_PER_IDR, Value::Int(0)),
            (
                sys::HEVC_HEADER_MODE,
                Value::Int(sys::AMF_VIDEO_ENCODER_HEVC_HEADER_INSERTION_MODE_IDR_ALIGNED as i64),
            ),
            (
                n.bit_depth,
                Value::Int(if plan.ten_bit {
                    sys::AMF_COLOR_BIT_DEPTH_10 as i64
                } else {
                    sys::AMF_COLOR_BIT_DEPTH_8 as i64
                }),
            ),
            (
                sys::HEVC_NOMINAL_RANGE,
                Value::Int(i64::from(plan.color.full_range)),
            ),
        ]);
    } else {
        let b = b_pictures(plan);
        // Without B pictures the output is in input order; with them, in decode order,
        // a reference ahead of the B pictures shown before it (ADR-0211).
        if b > 0 {
            // Before the pattern: AMF clamps the pattern to it (seen on a Ryzen 9 7950X
            // iGPU, driver 32.0.21042.62: without it the stream had no B pictures).
            list.push((sys::H264_MAX_CONSECUTIVE_B, Value::Int(i64::from(b))));
        }
        list.push((sys::H264_B_PIC_PATTERN, Value::Int(i64::from(b))));
        if b > 0 {
            // No B-pyramid: the reorder depth is then the B-picture count.
            list.push((sys::H264_B_REFERENCE_ENABLE, Value::Bool(false)));
        }
        list.extend([
            (sys::H264_IDR_PERIOD, Value::Int(0)),
            (sys::H264_HEADER_SPACING, Value::Int(0)),
            (sys::H264_FULL_RANGE, Value::Bool(plan.color.full_range)),
        ]);
    }
    list.extend([
        (n.output_color_profile, Value::Int(profile)),
        (
            n.output_transfer,
            Value::Int(i64::from(plan.color.transfer)),
        ),
        (
            n.output_primaries,
            Value::Int(i64::from(plan.color.primaries)),
        ),
    ]);
    list.extend(rate_properties(plan, plan.rc, false));
    if !plan.low_latency && !matches!(plan.rc, Rc::Quality { .. }) {
        // Variance-based adaptive quantisation (perf audit E-08, owner 2026-12-16):
        // more bits for flat areas, where banding shows, at the same bitrate. Only
        // with a bitrate (constant QP has no rate to spread) and not for low latency.
        // Pre-analysis stays off: it holds frames back.
        list.push((n.vbaq, Value::Bool(true)));
    }
    if plan.cbr_padding {
        // Only set for `cbr_padded`, so plain CBR never depends on them. AMF writes
        // filler data only while it enforces the HRD buffer model (seen on hardware:
        // `FillerDataEnable` alone is accepted and has no effect).
        list.push((n.enforce_hrd, Value::Bool(true)));
        list.push((n.filler_data, Value::Bool(true)));
    }
    Ok(list)
}

/// Largest `HevcGOPSize` set; a longer interval still gets its IDR pictures from the
/// engine (AMF may add non-IDR I pictures in between).
pub(crate) const MAX_HEVC_GOP: u32 = 1000;

/// Whether a refused `name` is ignored when the encoder is created: properties
/// some encoders or firmware lack, whose default is acceptable. `BPicturesPattern`
/// is read back instead: the engine's reorder depth is what the encoder kept, and
/// it must not be above the plan's. `BReferenceEnable` and `QPB` are set only with
/// B pictures, and are required then.
pub(crate) fn optional(name: Name) -> bool {
    let n = [&sys::H264, &sys::HEVC];
    [
        sys::H264_B_PIC_PATTERN,
        sys::H264_MAX_CONSECUTIVE_B,
        sys::H264_HEADER_SPACING,
        sys::H264_FULL_RANGE,
        sys::HEVC_NOMINAL_RANGE,
        sys::HEVC_GOP_SIZE,
    ]
    .contains(&name)
        || n.iter().any(|n| {
            [
                n.output_color_profile,
                n.output_transfer,
                n.output_primaries,
                n.vbv_fullness,
                n.vbaq,
            ]
            .contains(&name)
        })
}

/// True for the properties `cbr_padded` sets on `codec`'s encoder (filler data and
/// HRD enforcement).
pub(crate) fn is_filler(codec: CodecId, name: Name) -> bool {
    let n = names(codec);
    name == n.filler_data || name == n.enforce_hrd
}

/// 100-nanosecond ticks per frame at `fps` (AMF timestamps), at least 1.
pub(crate) fn frame_duration(fps: (u32, u32)) -> i64 {
    (10_000_000 * i64::from(fps.1) / i64::from(fps.0.max(1))).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_core::media::ColorSpace;

    fn plan(codec: CodecId, rc: Rc) -> Plan {
        Plan {
            codec,
            width: 1920,
            height: 1080,
            ten_bit: codec == CodecId::Hevc,
            fps: (60, 1),
            preset: Preset::Quality,
            low_latency: false,
            profile: if codec == CodecId::Hevc {
                Profile::HevcMain10
            } else {
                Profile::H264High
            },
            rc,
            cbr_padding: false,
            gop: 2000,
            b_frames: 0,
            color: ColorCodes::of(&ColorSpace::BT709_LIMITED).unwrap(),
        }
    }

    fn get(list: &[(Name, Value)], name: Name) -> Value {
        list.iter().find(|(n, _)| *n == name).unwrap().1
    }

    #[test]
    fn h264_streaming_properties() {
        let list = properties(&plan(CodecId::H264, Rc::Cbr { bitrate: 6_000_000 })).unwrap();
        assert_eq!(list[0].0, sys::H264.usage, "usage comes first");
        assert_eq!(get(&list, sys::H264.profile), Value::Int(100));
        assert_eq!(get(&list, sys::H264.quality_preset), Value::Int(2));
        assert_eq!(get(&list, sys::H264.frame_size), Value::Size(1920, 1080));
        assert_eq!(get(&list, sys::H264_IDR_PERIOD), Value::Int(0));
        assert_eq!(get(&list, sys::H264_B_PIC_PATTERN), Value::Int(0));
        assert_eq!(get(&list, sys::H264.target_bitrate), Value::Int(6_000_000));
        assert_eq!(get(&list, sys::H264.peak_bitrate), Value::Int(6_000_000));
        assert_eq!(get(&list, sys::H264.output_color_profile), Value::Int(1));
        assert_eq!(get(&list, sys::H264_FULL_RANGE), Value::Bool(false));
        assert!(
            list.iter()
                .all(|(n, _)| *n != sys::H264.filler_data && *n != sys::H264.enforce_hrd)
        );
    }

    #[test]
    fn cbr_padding_enables_filler_data() {
        for codec in [CodecId::H264, CodecId::Hevc] {
            let mut p = plan(codec, Rc::Cbr { bitrate: 6_000_000 });
            p.cbr_padding = true;
            let list = properties(&p).unwrap();
            assert_eq!(get(&list, names(codec).filler_data), Value::Bool(true));
            assert_eq!(get(&list, names(codec).enforce_hrd), Value::Bool(true));
            assert!(!optional(names(codec).filler_data));
            assert!(is_filler(codec, names(codec).filler_data));
            assert!(!is_filler(codec, names(codec).usage));
        }
    }

    #[test]
    fn bitrate_sessions_get_vbaq_but_not_constant_qp_or_low_latency() {
        for codec in [CodecId::H264, CodecId::Hevc] {
            let n = names(codec);
            let has = |p: &Plan| properties(p).unwrap().iter().any(|(m, _)| *m == n.vbaq);
            let mut p = plan(codec, Rc::Cbr { bitrate: 6_000_000 });
            assert_eq!(get(&properties(&p).unwrap(), n.vbaq), Value::Bool(true));
            assert!(optional(n.vbaq), "older firmware may lack it");
            p.rc = Rc::Vbr {
                average: 6_000_000,
                max: 9_000_000,
            };
            assert!(has(&p));
            p.low_latency = true;
            assert!(!has(&p));
            assert!(!has(&plan(codec, Rc::Quality { level: 20 })));
        }
    }

    #[test]
    fn hevc_main10_constant_quality() {
        let list = properties(&plan(CodecId::Hevc, Rc::Quality { level: 20 })).unwrap();
        assert_eq!(list[0].0, sys::HEVC.usage);
        assert_eq!(get(&list, sys::HEVC.profile), Value::Int(2));
        assert_eq!(get(&list, sys::HEVC.bit_depth), Value::Int(10));
        assert_eq!(get(&list, sys::HEVC_GOP_SIZE), Value::Int(1000));
        assert_eq!(get(&list, sys::HEVC_GOPS_PER_IDR), Value::Int(0));
        assert_eq!(get(&list, sys::HEVC.qp_i), Value::Int(20));
        assert_eq!(get(&list, sys::HEVC.qp_p), Value::Int(20));
        assert_eq!(get(&list, sys::HEVC.quality_preset), Value::Int(0));
    }

    #[test]
    fn low_latency_vbv_holds_two_frames() {
        for codec in [CodecId::H264, CodecId::Hevc] {
            let mut p = plan(codec, Rc::Cbr { bitrate: 6_000_000 });
            assert_eq!(
                get(&properties(&p).unwrap(), names(codec).vbv_size),
                Value::Int(6_000_000),
                "a recording keeps the one-second VBV"
            );
            p.low_latency = true;
            // Two frame intervals at 60 fps: 6 Mbit/s * 2 / 60.
            assert_eq!(
                get(&properties(&p).unwrap(), names(codec).vbv_size),
                Value::Int(200_000)
            );
            let running = rate_properties(&p, Rc::Cbr { bitrate: 3_000_000 }, true);
            assert_eq!(
                get(&running, names(codec).vbv_size),
                Value::Int(100_000),
                "a rate change keeps the low-latency VBV"
            );
        }
    }

    #[test]
    fn vbr_and_colour() {
        let r = rate_properties(
            &plan(CodecId::Hevc, Rc::Quality { level: 20 }),
            Rc::Vbr {
                average: 4_000_000,
                max: 8_000_000,
            },
            false,
        );
        assert_eq!(get(&r, sys::HEVC.rate_control), Value::Int(2));
        assert_eq!(get(&r, sys::HEVC.vbv_size), Value::Int(8_000_000));
        let running = rate_properties(
            &plan(CodecId::H264, Rc::Quality { level: 20 }),
            Rc::Cbr { bitrate: 2_000_000 },
            true,
        );
        assert!(
            running
                .iter()
                .all(|(n, _)| *n != sys::H264.rate_control && *n != sys::H264.vbv_fullness)
        );
        assert_eq!(
            get(&running, sys::H264.target_bitrate),
            Value::Int(2_000_000)
        );
        assert!(optional(sys::HEVC.output_primaries));
        assert!(optional(sys::H264_B_PIC_PATTERN));
        assert!(!optional(sys::H264.usage));
        assert!(!optional(sys::HEVC.target_bitrate));
        let mut p = plan(CodecId::H264, Rc::Cbr { bitrate: 1 });
        p.color.matrix = 0;
        assert!(properties(&p).is_err());
        assert_eq!(frame_duration((60000, 1001)), 166_833);
    }

    #[test]
    fn h264_b_pictures_follow_the_plan() {
        let mut p = plan(CodecId::H264, Rc::Quality { level: 23 });
        p.b_frames = 2;
        let list = properties(&p).unwrap();
        assert_eq!(get(&list, sys::H264_B_PIC_PATTERN), Value::Int(2));
        let at = |name| list.iter().position(|(n, _)| *n == name).unwrap();
        assert!(at(sys::H264_MAX_CONSECUTIVE_B) < at(sys::H264_B_PIC_PATTERN));
        assert_eq!(get(&list, sys::H264_MAX_CONSECUTIVE_B), Value::Int(2));
        assert_eq!(get(&list, sys::H264_B_REFERENCE_ENABLE), Value::Bool(false));
        assert_eq!(get(&list, sys::H264_QP_B), Value::Int(23));
        assert!(!optional(sys::H264_B_REFERENCE_ENABLE) && !optional(sys::H264_QP_B));
        let running = rate_properties(&p, Rc::Quality { level: 30 }, true);
        assert_eq!(get(&running, sys::H264_QP_B), Value::Int(30));
        // A low-latency plan and HEVC get none, and set no B-picture property.
        p.low_latency = true;
        let list = properties(&p).unwrap();
        assert_eq!(get(&list, sys::H264_B_PIC_PATTERN), Value::Int(0));
        assert!(
            list.iter()
                .all(|(n, _)| *n != sys::H264_QP_B && *n != sys::H264_B_REFERENCE_ENABLE)
        );
        let mut h = plan(CodecId::Hevc, Rc::Quality { level: 23 });
        h.b_frames = 2;
        assert_eq!(b_pictures(&h), 0);
        assert!(
            properties(&h)
                .unwrap()
                .iter()
                .all(|(n, _)| *n != sys::H264_QP_B && *n != sys::H264_B_PIC_PATTERN)
        );
    }

    #[test]
    fn wide_names_are_nul_terminated() {
        let name = sys::H264.component;
        assert_eq!(name.len(), "AMFVideoEncoderVCE_AVC".len() + 1);
        assert_eq!(name[0], b'A' as sys::wchar_t);
        assert_eq!(*name.last().unwrap(), 0);
    }
}
