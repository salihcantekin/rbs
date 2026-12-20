//! The choices the Recording settings offer for the video encoder's quality settings,
//! built from the saved profile and what the picked encoder can do (its capabilities),
//! so the form never offers a setting the encoder refuses. Toolkit-free and tested
//! without a window; the window shows the labels and maps a picked index back.

use crate::record_profile::{
    Encoding, KEYFRAME_SECONDS, MAX_B_FRAMES, Preset, QUALITY_LEVELS, RateMode, VIDEO_KBPS,
    VideoCodec,
};
use crate::studio_host::EncoderOptions;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    crate::host_text::text(message)
}

/// Options of one field and the one in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices<T> {
    /// Label and value of each option, in the order shown.
    pub items: Vec<(String, T)>,
    /// The option in use.
    pub index: usize,
}

impl<T: Clone + PartialEq> Choices<T> {
    /// `items`, with `current` added (labelled by `label`) when it is not one of them,
    /// so the field always shows what the profile holds.
    fn with_current(mut items: Vec<(String, T)>, current: T, label: impl Fn(&T) -> String) -> Self {
        let index = match items.iter().position(|(_, v)| *v == current) {
            Some(i) => i,
            None => {
                items.push((label(&current), current));
                items.len() - 1
            }
        };
        Self { items, index }
    }

    /// The labels, for the window.
    pub fn labels(&self) -> impl Iterator<Item = String> + '_ {
        self.items.iter().map(|(l, _)| l.clone())
    }

    /// The value at `i`, if there is one.
    pub fn get(&self, i: i32) -> Option<T> {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.items.get(i))
            .map(|(_, v)| v.clone())
    }
}

/// Everything the encoder part of the Recording settings shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderForm {
    /// CBR, VBR, constant quality: the modes the encoder has.
    pub rate_modes: Choices<RateMode>,
    /// The bitrate field's label: the CBR rate or the VBR target.
    pub bitrate_label: String,
    /// VBR peak: automatic (1.5 x the target) or a rate at least the target.
    pub peaks: Choices<Option<u32>>,
    /// Constant-quality levels.
    pub qualities: Choices<u8>,
    /// Keyframe intervals in seconds.
    pub keyframes: Choices<u32>,
    /// Automatic, or one of the encoder's H.264 profiles.
    pub profiles: Choices<Option<String>>,
    /// Quality, balanced, speed.
    pub presets: Choices<Preset>,
    /// 0 up to the encoder's most B-frames.
    pub b_frames: Choices<u32>,
    /// Why B-frames cannot be changed, or `None`.
    pub b_frames_note: Option<String>,
    /// The encoder can pad CBR with filler data.
    pub padding_available: bool,
}

fn profile_label(p: &str) -> String {
    match p {
        "high" => "High".into(),
        "main" => "Main".into(),
        "baseline" => "Baseline".into(), // tr: none (an H.264 profile name)
        other => other.to_owned(),
    }
}

impl EncoderForm {
    /// The form for a recording's `profile` with an encoder that can do `options`.
    pub fn new(profile: &Encoding, options: &EncoderOptions) -> Self {
        Self::build(profile, options, true)
    }

    /// The form for a stream: as [`EncoderForm::new`] without constant quality, since
    /// streaming services need a bitrate (a saved one is still shown).
    pub fn for_stream(profile: &Encoding, options: &EncoderOptions) -> Self {
        Self::build(profile, options, false)
    }

    fn build(profile: &Encoding, options: &EncoderOptions, constant_quality: bool) -> Self {
        let has = |r: &str| options.rate_controls.iter().any(|c| c == r);
        let modes = RateMode::ALL
            .into_iter()
            .filter(|m| constant_quality || *m != RateMode::ConstantQuality)
            .filter(|m| options.rate_controls.is_empty() || has(m.capability()))
            .map(|m| (mode_label(m), m))
            .collect();
        let rate_modes = Choices::with_current(modes, profile.rate_control, |m| mode_label(*m));

        let auto = t(&Msg::app_ef_auto_peak(
            profile.video_kbps.saturating_mul(3) / 2,
        ));
        let mut peaks = vec![(auto, None)];
        peaks.extend(
            VIDEO_KBPS
                .iter()
                .filter(|k| **k >= profile.video_kbps)
                .map(|k| (t(&Msg::app_audio_kbps(*k)), Some(*k))),
        );
        let peaks = Choices::with_current(peaks, profile.max_video_kbps, |k| {
            k.map_or_else(String::new, |k| t(&Msg::app_audio_kbps(k)))
        });

        let qualities = QUALITY_LEVELS
            .iter()
            .map(|q| {
                let label = match q {
                    14 => t(&Msg::app_w_quality_best()),
                    23 => t(&Msg::app_w_quality_default()),
                    36 => t(&Msg::app_w_quality_smallest()),
                    q => q.to_string(),
                };
                (label, *q)
            })
            .collect();
        let qualities = Choices::with_current(qualities, profile.quality, u8::to_string);

        let keyframes = KEYFRAME_SECONDS
            .iter()
            .map(|s| {
                let label = if *s == 2 {
                    t(&Msg::app_w_keyframe_default())
                } else {
                    t(&Msg::app_len_s(*s))
                };
                (label, *s)
            })
            .collect();
        let keyframes = Choices::with_current(keyframes, profile.keyframe_seconds, |s| {
            t(&Msg::app_len_s(*s))
        });

        let mut profiles = vec![(
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_automatic()).to_owned(),
            None,
        )];
        match profile.video_codec {
            VideoCodec::Hevc | VideoCodec::Av1 => {
                profiles.push(("Main".to_owned(), Some("main".to_owned())));
            }
            VideoCodec::H264 => {}
        }
        if profile.video_codec == VideoCodec::H264 {
            for p in ["high", "main", "baseline"] {
                if options.h264_profiles.iter().any(|h| h == p) {
                    profiles.push((profile_label(p), Some(p.to_owned())));
                }
            }
        }
        let profiles = Choices::with_current(profiles, profile.profile.clone(), |p| {
            p.as_deref().map_or_else(String::new, profile_label)
        });

        let presets = Preset::ALL
            .into_iter()
            .map(|p| (preset_label(p), p))
            .collect();
        let presets = Choices::with_current(presets, profile.preset, |p| preset_label(*p));

        let most = options
            .b_frames_for(profile.video_codec.id().as_str())
            .min(MAX_B_FRAMES);
        let b_frames = (0..=most).map(|n| (n.to_string(), n)).collect();
        let b_frames = Choices::with_current(b_frames, profile.b_frames, |n| {
            t(&Msg::app_ef_b_frames(n, most))
        });

        Self {
            rate_modes,
            bitrate_label: if profile.rate_control == RateMode::Vbr {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_target_bitrate())
            } else {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_video_bitrate())
            },
            peaks,
            qualities,
            keyframes,
            profiles,
            presets,
            b_frames,
            b_frames_note: (most == 0).then_some(rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_this_encoder_makes_no_b_frames(),
            )),
            padding_available: options.cbr_padding,
        }
    }
}

/// A rate control's name in the language shown (CBR and VBR stay as they are).
fn mode_label(m: RateMode) -> String {
    match m {
        RateMode::ConstantQuality => t(&Msg::app_w_constant_quality()),
        m => m.label().to_owned(),
    }
}

/// An encoder preset's name in the language shown.
fn preset_label(p: Preset) -> String {
    let m = match p {
        Preset::Quality => rbs_ui::text::Message::app_w_preset_quality(),
        Preset::Balanced => rbs_ui::text::Message::app_w_preset_balanced(),
        Preset::Speed => rbs_ui::text::Message::app_w_preset_speed(),
    };
    rbs_ui::text::show(&m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_profile::RecordProfile;

    fn gpu() -> EncoderOptions {
        EncoderOptions {
            rate_controls: ["cbr", "cbr_padded", "vbr", "constant_quality"]
                .map(str::to_owned)
                .to_vec(),
            h264_profiles: ["baseline", "high", "main"].map(str::to_owned).to_vec(),
            b_frames_max: 0,
            b_frames_by_codec: Vec::new(),
            cbr_padding: true,
            codecs: vec!["h264".into(), "hevc".into()],
        }
    }

    #[test]
    fn the_defaults_on_a_full_encoder() {
        let f = EncoderForm::new(&RecordProfile::new().encoding(), &gpu());
        assert_eq!(
            f.rate_modes.labels().collect::<Vec<_>>(),
            ["CBR", "VBR", "Constant quality"]
        );
        assert_eq!(
            f.rate_modes.index, 2,
            "a new recording profile uses constant quality"
        );
        assert_eq!(f.bitrate_label, "Video bitrate");
        assert_eq!(f.peaks.index, 0, "automatic");
        assert_eq!(
            f.peaks.items[0].0,
            "Automatic (18000 kbit/s, 1.5 x the target bitrate)"
        );
        assert!(f.peaks.items[1..].iter().all(|(_, k)| k.unwrap() >= 12_000));
        assert_eq!(f.qualities.items[f.qualities.index].1, 23);
        assert_eq!(f.keyframes.items[f.keyframes.index].1, 2);
        assert_eq!(
            f.profiles.labels().collect::<Vec<_>>(),
            ["Automatic", "High", "Main", "Baseline"]
        );
        assert_eq!(f.presets.items[f.presets.index].1, Preset::Balanced);
        // A new recording profile asks for 3 B-frames (ADR-0211 decision 8); this
        // encoder makes none, so the form says what it uses.
        assert_eq!(
            f.b_frames.labels().collect::<Vec<_>>(),
            ["0", "3 (this encoder uses 0)"]
        );
        assert!(f.b_frames_note.is_some());
        assert!(f.padding_available);
    }

    #[test]
    fn only_what_the_encoder_has_is_offered() {
        let mut o = gpu();
        o.rate_controls = vec!["cbr".into(), "vbr".into()];
        o.h264_profiles = vec!["main".into()];
        o.b_frames_max = 2;
        o.cbr_padding = false;
        let mut p = RecordProfile::new();
        p.rate_control = RateMode::Cbr;
        let f = EncoderForm::new(&p.encoding(), &o);
        assert_eq!(f.rate_modes.labels().collect::<Vec<_>>(), ["CBR", "VBR"]);
        assert_eq!(
            f.profiles.labels().collect::<Vec<_>>(),
            ["Automatic", "Main"]
        );
        assert_eq!(
            f.b_frames.labels().collect::<Vec<_>>(),
            ["0", "1", "2", "3 (this encoder uses 2)"]
        );
        assert_eq!(f.b_frames_note, None);
        assert!(!f.padding_available);
    }

    #[test]
    fn b_frames_follow_the_profile_codec() {
        use rbs_codec::caps;
        use rbs_core::capability::{CapabilitySet, CapabilityValue};
        // Pascal-shaped (ADR-0219): H.264 B-frames, none for HEVC; the old key is 0.
        let pascal = CapabilitySet::new()
            .with(
                caps::VIDEO_ENCODE,
                CapabilityValue::Set(vec!["h264".into(), "hevc".into()]),
            )
            .with(caps::VIDEO_B_FRAMES_MAX, CapabilityValue::Int(0))
            .with(
                caps::video_b_frames_max_for("h264"),
                CapabilityValue::Int(3),
            )
            .with(
                caps::video_b_frames_max_for("hevc"),
                CapabilityValue::Int(0),
            );
        // An encoder that knows only the old key.
        let old = CapabilitySet::new()
            .with(
                caps::VIDEO_ENCODE,
                CapabilityValue::Set(vec!["hevc".into()]),
            )
            .with(caps::VIDEO_B_FRAMES_MAX, CapabilityValue::Int(2));
        let a = EncoderOptions::from_caps(&pascal);
        let b = EncoderOptions::from_caps(&old);
        assert_eq!((a.b_frames_for("h264"), a.b_frames_for("hevc")), (3, 0));
        assert_eq!(b.b_frames_for("hevc"), 2, "falls back to the old key");
        let auto = EncoderOptions::union([&a, &b]);
        assert_eq!(
            (auto.b_frames_for("h264"), auto.b_frames_for("hevc")),
            (3, 2)
        );

        let mut p = RecordProfile::new();
        p.video_codec = VideoCodec::H264;
        let f = EncoderForm::new(&p.encoding(), &a);
        assert_eq!(f.b_frames.labels().count(), 4, "0 to 3 for H.264");
        p.video_codec = VideoCodec::Hevc;
        let f = EncoderForm::new(&p.encoding(), &a);
        assert!(f.b_frames_note.is_some(), "no B-frames for HEVC");
    }

    #[test]
    fn saved_values_the_encoder_lacks_are_still_shown() {
        let mut p = RecordProfile::new();
        p.rate_control = RateMode::ConstantQuality;
        p.profile = Some("baseline".into());
        p.b_frames = 3;
        p.quality = 30;
        p.keyframe_seconds = 7;
        let mut o = gpu();
        o.rate_controls = vec!["cbr".into()];
        o.h264_profiles = vec!["high".into()];
        let f = EncoderForm::new(&p.encoding(), &o);
        assert_eq!(
            f.rate_modes.get(f.rate_modes.index as i32),
            Some(RateMode::ConstantQuality)
        );
        assert_eq!(f.profiles.items[f.profiles.index].0, "Baseline");
        assert_eq!(
            f.b_frames.items[f.b_frames.index].0,
            "3 (this encoder uses 0)"
        );
        assert_eq!(f.qualities.items[f.qualities.index].1, 30);
        assert_eq!(f.keyframes.items[f.keyframes.index].0, "7 s");
        assert_eq!(f.rate_modes.get(9), None);
        assert_eq!(f.rate_modes.get(-1), None);
    }

    #[test]
    fn vbr_names_the_target_and_offers_peaks_above_it() {
        let mut p = RecordProfile::new();
        p.rate_control = RateMode::Vbr;
        p.video_kbps = 20_000;
        p.max_video_kbps = Some(40_000);
        let f = EncoderForm::new(&p.encoding(), &gpu());
        assert_eq!(f.bitrate_label, "Target bitrate");
        assert_eq!(f.peaks.get(f.peaks.index as i32), Some(Some(40_000)));
        assert!(f.peaks.items[1..].iter().all(|(_, k)| k.unwrap() >= 20_000));
    }

    #[test]
    fn streams_offer_no_constant_quality_unless_saved() {
        let f = EncoderForm::for_stream(&Encoding::new(6_000), &gpu());
        assert_eq!(f.rate_modes.labels().collect::<Vec<_>>(), ["CBR", "VBR"]);
        let mut e = Encoding::new(6_000);
        e.rate_control = RateMode::ConstantQuality;
        let f = EncoderForm::for_stream(&e, &gpu());
        assert_eq!(
            f.rate_modes.get(f.rate_modes.index as i32),
            Some(RateMode::ConstantQuality),
            "a saved value is never changed silently"
        );
    }

    #[test]
    fn no_encoder_info_offers_every_mode() {
        let f = EncoderForm::new(&RecordProfile::new().encoding(), &EncoderOptions::default());
        assert_eq!(f.rate_modes.items.len(), 3);
        assert_eq!(f.profiles.items.len(), 1);
    }
}
