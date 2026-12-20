//! The recording's output settings in the app (glossary: output profile): folder,
//! format, encoder, output size, and every encoder setting that changes the
//! recording's quality (rate control and bitrates, quality level, keyframe interval,
//! profile, preset, B-frames, CBR padding). Kept in the `recording` section of the
//! output profile in use (ADR-0051, `user_session`); `recording.toml`, which older
//! versions kept, is read once to make the first profile. Toolkit-free and tested
//! without a window.

use rbs_ui::text::Message;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rbs_codec::{EncoderPreset, KeyframeInterval, RateControl};
use rbs_core::media::{CodecId, ColorSpace, ContainerId};
use rbs_record::VideoSettings;
use rbs_scene::model::{MAIN_BUS_NAME, MAX_BUSES};
use serde::{Deserialize, Serialize};

/// The file format version this build writes and reads.
const FORMAT: u32 = 1;

/// Audio bitrates the AAC encoders take, in kbit/s (Media Foundation AAC accepts only
/// these).
pub const AUDIO_KBPS: [u32; 4] = [96, 128, 160, 192];

/// Video bitrates offered, in kbit/s.
pub const VIDEO_KBPS: [u32; 8] = [2_500, 4_000, 6_000, 8_000, 12_000, 20_000, 40_000, 80_000];

/// H.264 video bitrate recommended at 30 fps and below, by pixel count
/// (width times height). The next step starts above that count. See
/// [`recommended_video_kbps`].
const RECOMMENDED_H264_30: [(u64, u32); 4] = [
    (1_280 * 720, 2_500),
    (1_920 * 1_080, 6_000),
    (2_560 * 1_440, 9_000),
    (u64::MAX, 20_000),
];

/// The video bitrate (kbit/s) recommended for an encoded picture of `width` by
/// `height` at `fps`, for `codec`. This is the warning under Video bitrate
/// (design system, Settings, Recording): it does not change the saved rate.
/// `None` when a side or the frame rate is zero.
///
/// H.264 at 30 fps and below uses `RECOMMENDED_H264_30`. Above 30 fps the
/// figure is that value times `(30 + fps) / 60`, and 60 fps and above stay at
/// 1.5 times (the fps used in the scale is capped at 60). HEVC is two thirds
/// of the H.264 figure and AV1 is half, rounded down.
pub fn recommended_video_kbps(width: u32, height: u32, fps: u32, codec: VideoCodec) -> Option<u32> {
    if width == 0 || height == 0 || fps == 0 {
        return None;
    }
    let pixels = u64::from(width) * u64::from(height);
    let base = RECOMMENDED_H264_30
        .iter()
        .find(|(limit, _)| pixels <= *limit)
        .map(|(_, kbps)| *kbps)
        .unwrap_or(20_000);
    let scaled = if fps <= 30 {
        u64::from(base)
    } else {
        let fps = u64::from(fps.min(60));
        u64::from(base) * (30 + fps) / 60
    };
    let (num, den) = match codec {
        VideoCodec::H264 => (1, 1),
        VideoCodec::Hevc => (2, 3),
        VideoCodec::Av1 => (1, 2),
    };
    u32::try_from(scaled * num / den).ok()
}

/// Constant-quality levels offered (0 best ..= 51).
pub const QUALITY_LEVELS: [u8; 10] = [14, 16, 18, 20, 22, 23, 25, 28, 32, 36];

/// Keyframe intervals offered, in seconds.
pub const KEYFRAME_SECONDS: [u32; 6] = [1, 2, 3, 4, 5, 10];

/// Most B-frames a profile may ask for.
pub const MAX_B_FRAMES: u32 = 4;

/// B-frames of a new recording profile (owner, 2026-12-02, ADR-0211).
pub const RECORD_B_FRAMES: u32 = 3;

/// Smallest side of an explicit output size (ADR-0102 decision 7).
pub const OUTPUT_SIZE_MIN: u32 = 2;
/// Largest side of an explicit output size. A canvas may be taller; an absent size
/// keeps that canvas.
pub const OUTPUT_SIZE_MAX: u32 = 7680;
/// Long sides Settings offers, each fitted to the canvas (ADR-0102 decision 4).
pub const OUTPUT_LONG_SIDES: [u32; 4] = [1280, 1920, 2560, 3840];

/// Encoded picture size of one recording or one stream (ADR-0102). Absent in a file
/// and on the wire means the same as that output's canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSize {
    /// Width in pixels. Even, from [`OUTPUT_SIZE_MIN`] to [`OUTPUT_SIZE_MAX`].
    pub width: u32,
    /// Height in pixels. Even, from [`OUTPUT_SIZE_MIN`] to [`OUTPUT_SIZE_MAX`].
    pub height: u32,
}

impl OutputSize {
    /// Both sides.
    pub fn pair(self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// One row of the Output size list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputSizeOption {
    /// `None`: same as this output's canvas. Nothing is stored.
    pub size: Option<OutputSize>,
    /// The words in the list.
    pub label: String,
}

/// Why `size` cannot be stored, or `None` when it is absent or both sides are even
/// and in range. Matching the canvas aspect is [`output_size_matches`].
pub fn output_size_problem(size: Option<OutputSize>) -> Option<Message> {
    let size = size?;
    let even = size.width.is_multiple_of(2) && size.height.is_multiple_of(2);
    let in_range = (OUTPUT_SIZE_MIN..=OUTPUT_SIZE_MAX).contains(&size.width)
        && (OUTPUT_SIZE_MIN..=OUTPUT_SIZE_MAX).contains(&size.height);
    if even && in_range {
        None
    } else {
        Some(Message::recording_output_size_x_must_have(
            size.width,
            size.height,
            &OUTPUT_SIZE_MIN,
            &OUTPUT_SIZE_MAX,
        ))
    }
}

/// The picture for long side `long` on `canvas`. The long side stays on the canvas's
/// long axis (a square canvas stays square). The short side is the even integer
/// closest to the canvas aspect (ADR-0102 decision 4). `None` when a side is outside
/// 2..=7680 or the canvas has a zero side.
pub fn fit_output_size(long: u32, canvas: (u32, u32)) -> Option<OutputSize> {
    if canvas.0 == 0 || canvas.1 == 0 || long == 0 {
        return None;
    }
    let size = if canvas.0 == canvas.1 {
        OutputSize {
            width: long,
            height: long,
        }
    } else if canvas.0 > canvas.1 {
        OutputSize {
            width: long,
            height: fit_short_side(long, canvas.1, canvas.0)?,
        }
    } else {
        OutputSize {
            width: fit_short_side(long, canvas.0, canvas.1)?,
            height: long,
        }
    };
    let in_range = (OUTPUT_SIZE_MIN..=OUTPUT_SIZE_MAX).contains(&size.width)
        && (OUTPUT_SIZE_MIN..=OUTPUT_SIZE_MAX).contains(&size.height);
    let even = size.width.is_multiple_of(2) && size.height.is_multiple_of(2);
    if in_range && even { Some(size) } else { None }
}

/// Even short side for `long` on a canvas whose short and long sides are
/// `canvas_short` and `canvas_long`. A half rounds away from zero; an odd nearest
/// integer takes the closer even neighbour, and a tie keeps the smaller one.
fn fit_short_side(long: u32, canvas_short: u32, canvas_long: u32) -> Option<u32> {
    if canvas_long == 0 {
        return None;
    }
    let num = u64::from(long) * u64::from(canvas_short);
    let den = u64::from(canvas_long);
    let nearest = (2 * num + den) / (2 * den);
    let short = if nearest.is_multiple_of(2) {
        nearest
    } else if num > nearest * den {
        nearest + 1
    } else {
        nearest.saturating_sub(1)
    };
    u32::try_from(short).ok()
}

/// True when `size` is the canvas-aspect fit of its long side and both sides are in
/// range (ADR-0102 decisions 4 and 7).
pub fn output_size_matches(size: (u32, u32), canvas: (u32, u32)) -> bool {
    let long = size.0.max(size.1);
    fit_output_size(long, canvas).is_some_and(|fitted| fitted.pair() == size)
}

/// Output size rows for `canvas`: "Same as canvas", then the long sides
/// [`OUTPUT_LONG_SIDES`] fitted to the canvas. A result equal to the canvas, or
/// outside 2..=7680, is left out. A saved size that is neither is appended so the
/// list still shows it. Fewer pixels than the canvas is "downscale"; more is
/// "upscale".
pub fn output_size_options(canvas: (u32, u32), saved: Option<OutputSize>) -> Vec<OutputSizeOption> {
    let mut options = vec![OutputSizeOption {
        size: None,
        label: rbs_ui::text::show(&Message::app_w_same_as_canvas()),
    }];
    let canvas_pixels = u64::from(canvas.0) * u64::from(canvas.1);
    for long in OUTPUT_LONG_SIDES {
        let Some(size) = fit_output_size(long, canvas) else {
            continue;
        };
        if size.pair() == canvas {
            continue;
        }
        options.push(OutputSizeOption {
            size: Some(size),
            label: output_size_label(size, canvas_pixels),
        });
    }
    if let Some(size) = saved
        && size.pair() != canvas
        && !options.iter().any(|o| o.size == Some(size))
    {
        options.push(OutputSizeOption {
            size: Some(size),
            label: output_size_label(size, canvas_pixels),
        });
    }
    options
}

/// The chip's title and detail for an explicit output size. A preset long side
/// that keeps the canvas shape is 720p, 1080p, 1440p or 4K; any other size is
/// named by its pixels. The detail carries the pixels and downscale or upscale.
pub fn output_choice_copy(size: OutputSize, canvas: (u32, u32)) -> (String, String) {
    let long = size.width.max(size.height);
    let named = output_size_matches(size.pair(), canvas).then_some(match long {
        1280 => Some("720p"),
        1920 => Some("1080p"),
        2560 => Some("1440p"),
        3840 => Some("4K"),
        _ => None,
    });
    let pixels = format!("{} × {}", size.width, size.height);
    let canvas_pixels = u64::from(canvas.0) * u64::from(canvas.1);
    let area = u64::from(size.width) * u64::from(size.height);
    let scale = if area < canvas_pixels {
        rbs_ui::text::show(&Message::app_w_downscale())
    } else if area > canvas_pixels {
        rbs_ui::text::show(&Message::app_w_upscale())
    } else {
        String::new()
    };
    match named.flatten() {
        Some(name) if scale.is_empty() => (name.to_owned(), pixels),
        Some(name) => (name.to_owned(), format!("{pixels} · {scale}")),
        None if scale.is_empty() => (pixels, String::new()),
        None => (pixels, scale),
    }
}

fn output_size_label(size: OutputSize, canvas_pixels: u64) -> String {
    let pixels = u64::from(size.width) * u64::from(size.height);
    let scale = if pixels < canvas_pixels {
        rbs_ui::text::show(&Message::app_w_downscale())
    } else if pixels > canvas_pixels {
        rbs_ui::text::show(&Message::app_w_upscale())
    } else {
        return format!("{} x {}", size.width, size.height);
    };
    format!("{} x {} ({scale})", size.width, size.height)
}

/// The first `recording-vertical` section: the main recording section, with no
/// output size. A size fitted to the horizontal canvas is not stored on the
/// vertical one (ADR-0102 decision 1).
pub fn vertical_recording_from_main(main: &RecordProfile) -> RecordProfile {
    let mut copied = main.clone();
    copied.output_size = None;
    copied
}

/// How the encoder spends bits, as the user picks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateMode {
    /// Constant bitrate.
    #[default]
    Cbr,
    /// Variable bitrate with a peak.
    Vbr,
    /// Constant quality.
    ConstantQuality,
}

impl RateMode {
    /// All, in the order the UI lists them.
    pub const ALL: [RateMode; 3] = [RateMode::Cbr, RateMode::Vbr, RateMode::ConstantQuality];

    /// The name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            RateMode::Cbr => "CBR",
            RateMode::Vbr => "VBR",
            RateMode::ConstantQuality => "Constant quality",
        }
    }

    /// The `codec.video.rate_control` value.
    pub fn capability(self) -> &'static str {
        match self {
            RateMode::Cbr => "cbr",
            RateMode::Vbr => "vbr",
            RateMode::ConstantQuality => "constant_quality",
        }
    }
}

/// Speed versus quality, as the user picks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Best quality the machine sustains.
    Quality,
    /// The default.
    #[default]
    Balanced,
    /// Least GPU use.
    Speed,
}

impl Preset {
    /// All, in the order the UI lists them.
    pub const ALL: [Preset; 3] = [Preset::Quality, Preset::Balanced, Preset::Speed];

    /// The name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Preset::Quality => "Quality",
            Preset::Balanced => "Balanced",
            Preset::Speed => "Speed",
        }
    }

    fn encoder(self) -> EncoderPreset {
        match self {
            Preset::Quality => EncoderPreset::Quality,
            Preset::Balanced => EncoderPreset::Balanced,
            Preset::Speed => EncoderPreset::Speed,
        }
    }
}

fn default_quality() -> u8 {
    23
}

fn default_keyframe_seconds() -> u32 {
    2
}

/// PCM widths a WAV recording offers, in the order Settings lists them.
pub const PCM_BITS: [u16; 3] = [16, 24, 32];

/// Labels for [`PCM_BITS`].
pub const PCM_LABELS: [&str; 3] = ["16-bit", "24-bit", "32-bit float"];

/// Integer widths a FLAC recording offers. FLAC has no float samples.
pub const FLAC_BITS: [u16; 2] = [16, 24];

/// Labels for [`FLAC_BITS`].
pub const FLAC_LABELS: [&str; 2] = ["16-bit", "24-bit"];

fn default_pcm_bits() -> u16 {
    16
}

fn default_video_format() -> Format {
    Format::Mkv
}

fn default_audio_format() -> Format {
    Format::Wav
}

fn is_pcm_16(bits: &u16) -> bool {
    *bits == 16
}

/// The recording's container, as the user picks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Matroska (`.mkv`): survives a crash.
    Mkv,
    /// Fragmented MP4 (`.mp4`).
    Mp4,
    /// WAV (`.wav`): the mix as PCM, with no picture (ADR-0085).
    Wav,
    /// FLAC (`.flac`): the mix, lossless, with no picture (ADR-0085).
    Flac,
    /// QuickTime (`.mov`, ADR-0085), written fragmented like MP4: survives a crash.
    Mov,
}

impl Format {
    /// All of them, in the order the UI lists them.
    pub const ALL: [Format; 5] = [
        Format::Mkv,
        Format::Mp4,
        Format::Mov,
        Format::Wav,
        Format::Flac,
    ];

    /// The container.
    pub fn container(self) -> ContainerId {
        match self {
            Format::Mkv => ContainerId::Matroska,
            Format::Mp4 => ContainerId::Mp4Fragmented,
            Format::Wav => ContainerId::Wav,
            Format::Flac => ContainerId::Flac,
            Format::Mov => ContainerId::Mov,
        }
    }

    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Mkv => "mkv",
            Format::Mp4 => "mp4",
            Format::Wav => "wav",
            Format::Flac => "flac",
            Format::Mov => "mov",
        }
    }

    /// The name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Format::Mkv => "MKV",
            Format::Mp4 => "MP4",
            Format::Wav => "WAV",
            Format::Flac => "FLAC",
            Format::Mov => "MOV",
        }
    }

    /// WAV and FLAC are one audio file of the mix. MKV, MP4 and MOV carry a picture.
    pub fn is_audio_only(self) -> bool {
        matches!(self, Format::Wav | Format::Flac)
    }

    /// Video containers, in the order the container menu lists them.
    pub const VIDEO: [Format; 3] = [Format::Mkv, Format::Mp4, Format::Mov];

    /// Audio containers, in the order the container menu lists them.
    pub const AUDIO: [Format; 2] = [Format::Wav, Format::Flac];

    /// The containers of this format's category.
    pub fn category(self) -> &'static [Format] {
        if self.is_audio_only() {
            &Self::AUDIO
        } else {
            &Self::VIDEO
        }
    }

    /// This format's place in [`Format::category`].
    pub fn category_index(self) -> usize {
        self.category().iter().position(|f| *f == self).unwrap_or(0)
    }

    /// Sample widths this format offers, in UI order. MKV and MP4 do not use them.
    pub fn widths(self) -> &'static [u16] {
        match self {
            Format::Flac => &FLAC_BITS,
            _ => &PCM_BITS,
        }
    }

    /// Labels for [`Format::widths`].
    pub fn width_labels(self) -> &'static [&'static str] {
        match self {
            Format::Flac => &FLAC_LABELS,
            _ => &PCM_LABELS,
        }
    }

    /// [`Format::width_labels`] in the language the window shows.
    pub fn shown_width_labels(self) -> Vec<String> {
        self.widths()
            .iter()
            .map(|b| {
                rbs_ui::text::show(&if *b == 32 {
                    Message::app_bits_float()
                } else {
                    Message::app_bits(*b)
                })
            })
            .collect()
    }

    /// The audio codec an audio-only recording of this format opens.
    pub fn audio_codec(self) -> CodecId {
        match self {
            Format::Flac => CodecId::Flac,
            _ => CodecId::Pcm,
        }
    }
}

/// The words for an audio-only recording's width on the output card.
/// WAV reads "PCM 16-bit". FLAC reads "16-bit" or "24-bit".
pub fn audio_fact(format: Format, bits: u16) -> String {
    rbs_ui::text::show(&match (format, bits) {
        (Format::Flac, 24) => Message::app_bits(24),
        (Format::Flac, _) => Message::app_bits(16),
        (_, 32) => Message::app_pcm_float(),
        (_, 24) => Message::app_pcm_bits(24),
        _ => Message::app_pcm_bits(16),
    })
}

/// The video codec a recording asks for. H.264 is the default and is omitted from
/// saved files. HEVC and AV1 are offered only where an encoder lists them. A stream
/// stays H.264: RTMP and MPEG-TS do not carry AV1 yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    /// H.264.
    #[default]
    H264,
    /// HEVC (H.265), 8-bit.
    Hevc,
    /// AV1 Main, 8-bit.
    Av1,
}

impl VideoCodec {
    /// All of them, in the order the UI lists them.
    pub const ALL: [VideoCodec; 3] = [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1];

    /// True for [`VideoCodec::H264`], so a saved file can omit the field.
    pub fn is_h264(self) -> bool {
        self == Self::H264
    }

    /// The name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
        }
    }

    /// The codec id the encoder and the muxer take.
    pub fn id(self) -> CodecId {
        match self {
            VideoCodec::H264 => CodecId::H264,
            VideoCodec::Hevc => CodecId::Hevc,
            VideoCodec::Av1 => CodecId::Av1,
        }
    }

    /// True when `profile` is a name this codec can ask an encoder for. `None` is
    /// automatic and always allowed.
    pub fn allows_profile(self, profile: Option<&str>) -> bool {
        matches!(
            (self, profile),
            (_, None)
                | (VideoCodec::H264, Some("high" | "main" | "baseline"))
                | (VideoCodec::Hevc, Some("main" | "main10"))
                | (VideoCodec::Av1, Some("main"))
        )
    }
}

/// The editor project a recording writes when it stops (ADR-0089 decision 10).
/// Absent in a saved profile means none: the recording's outputs keep no timing
/// (P13), and only a take with separate files can be exported later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorProject {
    /// FCPXML 1.9 (Final Cut Pro).
    Fcpxml,
    /// FCP7 XML (DaVinci Resolve, Premiere Pro): Resolve reads its markers.
    Xmeml,
}

impl EditorProject {
    /// The control API's name for it.
    pub fn to_api(self) -> rbs_api::types::ProjectFormat {
        match self {
            Self::Fcpxml => rbs_api::types::ProjectFormat::Fcpxml,
            Self::Xmeml => rbs_api::types::ProjectFormat::Xmeml,
        }
    }

    /// From the control API's name.
    pub fn from_api(f: rbs_api::types::ProjectFormat) -> Self {
        match f {
            rbs_api::types::ProjectFormat::Fcpxml => Self::Fcpxml,
            rbs_api::types::ProjectFormat::Xmeml => Self::Xmeml,
        }
    }
}

/// How an output encodes colour. Absent in a saved profile means [`Delivery::Video`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    /// Rec. 709 camera encoding, limited range. YouTube, TV and streams.
    #[default]
    Video,
    /// sRGB transfer, full range. Matches a desktop display.
    Screen,
}

impl Delivery {
    /// True for [`Delivery::Video`], so a saved profile can omit the field.
    pub fn is_video(self) -> bool {
        self == Self::Video
    }

    /// The colour description the export and the encoder signal.
    pub fn color_space(self) -> ColorSpace {
        match self {
            Self::Video => ColorSpace::BT709_LIMITED,
            Self::Screen => ColorSpace::SRGB_VIDEO,
        }
    }
}

fn is_video(delivery: &Delivery) -> bool {
    delivery.is_video()
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_h264(codec: &VideoCodec) -> bool {
    codec.is_h264()
}

/// The encoder settings of one output, a recording or a stream: the encoder and every
/// setting that changes the output's quality. `stream.toml` keeps them as its
/// `[encoding]` table; `recording.toml` keeps the same fields at its top level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Encoding {
    /// The video encoder's adapter id, or `None` for the best one this system has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
    /// H.264, or HEVC or AV1 where an encoder lists it. Omitted when H.264.
    #[serde(default, skip_serializing_if = "is_h264")]
    pub video_codec: VideoCodec,
    /// How the encoder spends bits.
    #[serde(default)]
    pub rate_control: RateMode,
    /// Video bitrate in kbit/s: the CBR rate, or the VBR target.
    pub video_kbps: u32,
    /// VBR peak in kbit/s; `None` is 1.5 times the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_video_kbps: Option<u32>,
    /// Constant-quality level, 0 (best) ..= 51.
    #[serde(default = "default_quality")]
    pub quality: u8,
    /// Seconds between keyframes.
    #[serde(default = "default_keyframe_seconds")]
    pub keyframe_seconds: u32,
    /// Codec profile (`high`, `main`, `baseline`); `None` lets the encoder pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Speed versus quality.
    #[serde(default)]
    pub preset: Preset,
    /// Most B-frames; encoders with fewer use fewer.
    #[serde(default)]
    pub b_frames: u32,
    /// With CBR, pad the video to its full bitrate (filler data).
    #[serde(default)]
    pub cbr_padding: bool,
    /// Audio bitrate in kbit/s, one of [`AUDIO_KBPS`].
    pub audio_kbps: u32,
    /// Colour encoding. Omitted when [`Delivery::Video`].
    #[serde(default, skip_serializing_if = "is_video")]
    pub delivery: Delivery,
    /// Lifts only the darkest tones on a Video encode. Omitted when off. Has no
    /// effect while [`Delivery::Screen`] is selected; the choice is kept.
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_shadows: bool,
}

impl Encoding {
    /// The best encoder, CBR at `video_kbps` without padding, a keyframe every 2 s, the
    /// encoder's profile, the balanced preset, no B-frames and 160 kbit/s audio.
    pub fn new(video_kbps: u32) -> Self {
        Self {
            encoder: None,
            video_codec: VideoCodec::H264,
            rate_control: RateMode::Cbr,
            video_kbps,
            max_video_kbps: None,
            quality: default_quality(),
            keyframe_seconds: default_keyframe_seconds(),
            profile: None,
            preset: Preset::Balanced,
            b_frames: 0,
            cbr_padding: false,
            audio_kbps: 160,
            delivery: Delivery::Video,
            open_shadows: false,
        }
    }

    /// The VBR peak in kbit/s: the saved one, or 1.5 times the target.
    pub fn peak_kbps(&self) -> u32 {
        self.max_video_kbps
            .unwrap_or(self.video_kbps.saturating_mul(3) / 2)
    }

    /// The video encoding these settings ask for. Padding makes CBR `cbr_padded`; it
    /// stays saved while another mode is picked and does nothing there.
    pub fn video_settings(&self) -> VideoSettings {
        let mut v = VideoSettings::default();
        v.codec = self.video_codec.id();
        let bps = |kbps: u32| u64::from(kbps) * 1000;
        v.rate_control = match self.rate_control {
            RateMode::Cbr if self.cbr_padding => RateControl::CbrPadded {
                bitrate_bps: bps(self.video_kbps),
            },
            RateMode::Cbr => RateControl::Cbr {
                bitrate_bps: bps(self.video_kbps),
            },
            RateMode::Vbr => RateControl::Vbr {
                target_bps: bps(self.video_kbps),
                max_bps: bps(self.peak_kbps()),
            },
            RateMode::ConstantQuality => RateControl::ConstantQuality {
                level: self.quality,
            },
        };
        v.keyframe_interval =
            KeyframeInterval::Duration(Duration::from_secs(u64::from(self.keyframe_seconds)));
        v.max_b_frames = self.b_frames;
        v.profile = self.profile.clone();
        v.preset = self.preset.encoder();
        v.color = self.delivery.color_space();
        v.open_shadows = self.delivery.is_video() && self.open_shadows;
        v
    }

    /// The audio bitrate in bit/s.
    pub fn audio_bps(&self) -> u64 {
        u64::from(self.audio_kbps) * 1000
    }

    /// The summary's video part: "video 12000 kbit/s", "video 12000 kbit/s padded",
    /// "video VBR 12000 kbit/s, up to 18000" or "video quality 23".
    pub fn video_summary(&self) -> String {
        rbs_ui::text::show(&match self.rate_control {
            RateMode::Cbr if self.cbr_padding => Message::app_video_cbr_padded(self.video_kbps),
            RateMode::Cbr => Message::app_video_cbr(self.video_kbps),
            RateMode::Vbr => Message::app_video_vbr(self.video_kbps, self.peak_kbps()),
            RateMode::ConstantQuality => Message::app_video_quality(self.quality),
        })
    }

    /// Why these settings cannot be used, in words, or `None`.
    pub fn problem(&self) -> Option<Message> {
        if !AUDIO_KBPS.contains(&self.audio_kbps) {
            return Some(Message::recording_audio_bitrate_kbit_s_supported(
                &self.audio_kbps,
            ));
        }
        if !(500..=200_000).contains(&self.video_kbps) {
            return Some(Message::recording_video_bitrate_kbit_s_outside(
                &self.video_kbps,
            ));
        }
        if self.rate_control == RateMode::Vbr && self.peak_kbps() < self.video_kbps {
            return Some(Message::recording_maximum_bitrate_kbit_s_below(
                &self.peak_kbps(),
                &self.video_kbps,
            ));
        }
        if self.quality > 51 {
            return Some(Message::recording_quality_level_outside_0_best(
                &self.quality,
            ));
        }
        if !(1..=60).contains(&self.keyframe_seconds) {
            return Some(Message::recording_keyframe_every_s_outside_1(
                &self.keyframe_seconds,
            ));
        }
        if self.b_frames > MAX_B_FRAMES {
            return Some(Message::recording_b_frames_too_many(
                MAX_B_FRAMES,
                self.b_frames,
            ));
        }
        None
    }
}

/// The output profile section of the Separate files settings (ADR-0086 decision 4),
/// kept apart from `recording` so an older build keeps reading that one.
pub const SEPARATE_FILES_SECTION: &str = "recording.iso";

/// The section's own format version; a higher one was written by a newer RBS.
pub const SEPARATE_FILES_FORMAT: u32 = 1;

/// Separate files settings of the main recording (Settings › Recording › Separate
/// files). The switch and the hardware limit policy for now; quality, container and
/// the encoder choice come with later steps of ADR-0086 and ADR-0119.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeparateFiles {
    /// The section's format version.
    pub format_version: u32,
    /// Record and `record.start` without `iso` write the marked sources' files.
    pub enabled: bool,
    /// What a `record.start` with the 1.54 parameters does with video files past
    /// their encoder's capacity when it does not say (ADR-0087 decision 5): `ask` or
    /// `skip`. Kept as read, so a value a later build wrote (`cpu`) is saved back
    /// unchanged; this build treats it as `ask` ([`SeparateFiles::limit_policy`]).
    pub on_hardware_limit: String,
}

impl Default for SeparateFiles {
    fn default() -> Self {
        Self {
            format_version: SEPARATE_FILES_FORMAT,
            enabled: true,
            on_hardware_limit: HARDWARE_LIMIT_ASK.to_owned(),
        }
    }
}

/// `on_hardware_limit = "ask"`.
pub const HARDWARE_LIMIT_ASK: &str = "ask";
/// `on_hardware_limit = "skip"`.
pub const HARDWARE_LIMIT_SKIP: &str = "skip";

/// The policy this build follows for a saved `on_hardware_limit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitPolicy {
    /// Refuse the start and say which files do not fit.
    Ask,
    /// Start without the files that do not fit.
    Skip,
}

impl SeparateFiles {
    /// The policy of the saved `on_hardware_limit`, and whether this build knows the
    /// value (an unknown one behaves as `ask`).
    pub fn limit_policy(&self) -> (LimitPolicy, bool) {
        match self.on_hardware_limit.as_str() {
            HARDWARE_LIMIT_SKIP => (LimitPolicy::Skip, true),
            HARDWARE_LIMIT_ASK => (LimitPolicy::Ask, true),
            _ => (LimitPolicy::Ask, false),
        }
    }

    /// The settings a saved section gives: the defaults when it is absent, does not
    /// load, or was written by a newer RBS.
    pub fn from_section<E>(saved: Result<Option<Self>, E>) -> Self {
        match saved {
            Ok(Some(s)) if s.format_version <= SEPARATE_FILES_FORMAT => s,
            _ => Self::default(),
        }
    }
}

/// The output profile section of the Cursor as a separate track settings (ADR-0247
/// decision 2, ADR-0249), kept apart from `recording` like `recording.iso`.
pub const CURSOR_TRACK_SECTION: &str = "recording.cursor";

/// The section's own format version; a higher one was written by a newer RBS.
/// 2 added `layer_size` (2026-12-18); a format 1 section loads with its default.
pub const CURSOR_TRACK_FORMAT: u32 = 2;

/// The cursor's size in the layer when none is saved, in percent.
pub const CURSOR_LAYER_SIZE_DEFAULT: u32 = 100;

/// The cursor sizes the layer can draw, in percent (the renderer's 0.25 to 4); the
/// control API takes any whole percent in it, Settings offers `option_lists`
/// `CURSOR_SIZES`.
pub const CURSOR_LAYER_SIZE_RANGE: std::ops::RangeInclusive<u32> = 25..=400;

/// Cursor as a separate track (Settings › Recording): the main recording writes a
/// cursor file, and the cursor layer is rendered when it stops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CursorTrack {
    /// The section's format version.
    pub format_version: u32,
    /// The feature is on: the cursor is off in every output (ADR-0249 decision 1)
    /// and the main recording writes a cursor track.
    pub enabled: bool,
    /// Render the cursor layer in the background when the recording stops (ADR-0247
    /// decision 6).
    pub render_at_stop: bool,
    /// The cursor's size in the layer, in percent, scaled around its hot spot
    /// (ADR-0247 decision 9). Format 2.
    pub layer_size: u32,
}

impl Default for CursorTrack {
    fn default() -> Self {
        Self {
            format_version: CURSOR_TRACK_FORMAT,
            enabled: false,
            render_at_stop: true,
            layer_size: CURSOR_LAYER_SIZE_DEFAULT,
        }
    }
}

impl CursorTrack {
    /// The settings a saved section gives: the defaults when it is absent, does not
    /// load, or was written by a newer RBS.
    pub fn from_section<E>(saved: Result<Option<Self>, E>) -> Self {
        match saved {
            Ok(Some(s)) if s.format_version <= CURSOR_TRACK_FORMAT => Self {
                format_version: CURSOR_TRACK_FORMAT,
                layer_size: if CURSOR_LAYER_SIZE_RANGE.contains(&s.layer_size) {
                    s.layer_size
                } else {
                    CURSOR_LAYER_SIZE_DEFAULT
                },
                ..s
            },
            _ => Self::default(),
        }
    }
}

/// What [`RecordProfile::recording_start`] asks a recording to open.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingStart {
    /// The container.
    pub container: ContainerId,
    /// `None`: audio only, no picture encoder.
    pub video: Option<VideoSettings>,
    /// Audio bitrate in bit/s. Zero for PCM.
    pub audio_bitrate_bps: u64,
    /// PCM width when `video` is `None`.
    pub bit_depth: Option<u16>,
    /// The video encoder to try alone. `None` for WAV, or for the best encoder.
    pub encoder: Option<String>,
    /// Encoded picture size. `None` for WAV, and for "same as canvas".
    pub size: Option<(u32, u32)>,
}

/// What the next recording uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordProfile {
    /// File format version (1).
    pub format_version: u32,
    /// Where recordings are written. A profile exported from another computer has
    /// none (ADR-0051): this computer's default is used.
    #[serde(default = "default_folder")]
    pub folder: PathBuf,
    /// The container of the next recording.
    pub format: Format,
    /// The video container to restore when the category returns to Video.
    #[serde(default = "default_video_format")]
    pub video_format: Format,
    /// The audio container to restore when the category returns to Audio.
    #[serde(default = "default_audio_format")]
    pub audio_format: Format,
    /// The video encoder's adapter id, or `None` for the best one this system has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
    /// H.264, or HEVC or AV1 where an encoder lists it. Omitted when H.264.
    #[serde(default, skip_serializing_if = "is_h264")]
    pub video_codec: VideoCodec,
    /// How the encoder spends bits. Fields below that a file from an earlier version
    /// lacks take their defaults.
    #[serde(default)]
    pub rate_control: RateMode,
    /// Video bitrate in kbit/s: the CBR rate, or the VBR target.
    pub video_kbps: u32,
    /// VBR peak in kbit/s; `None` is 1.5 times the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_video_kbps: Option<u32>,
    /// Constant-quality level, 0 (best) ..= 51.
    #[serde(default = "default_quality")]
    pub quality: u8,
    /// Seconds between keyframes.
    #[serde(default = "default_keyframe_seconds")]
    pub keyframe_seconds: u32,
    /// Codec profile (`high`, `main`, `baseline`); `None` lets the encoder pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Speed versus quality.
    #[serde(default)]
    pub preset: Preset,
    /// Most B-frames; encoders with fewer use fewer.
    #[serde(default)]
    pub b_frames: u32,
    /// With CBR, pad the video to its full bitrate (filler data).
    #[serde(default)]
    pub cbr_padding: bool,
    /// Audio bitrate in kbit/s, one of [`AUDIO_KBPS`]. Unused while the format is WAV.
    pub audio_kbps: u32,
    /// PCM sample width of a WAV recording: 16, 24 or 32 (float). Omitted when 16,
    /// so an older file stays 16-bit. Ignored for MKV and MP4, and kept when the
    /// format changes back.
    #[serde(default = "default_pcm_bits", skip_serializing_if = "is_pcm_16")]
    pub bit_depth: u16,
    /// Colour encoding. Omitted when [`Delivery::Video`].
    #[serde(default, skip_serializing_if = "is_video")]
    pub delivery: Delivery,
    /// Lifts only the darkest tones on a Video encode. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_shadows: bool,
    /// Encoded picture size. Omitted until the user picks one: absent means this
    /// recording's canvas (ADR-0102).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_size: Option<OutputSize>,
    /// Write an editor project when the recording stops. Omitted when off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_project: Option<EditorProject>,
    /// Markers (ADR-0089 decisions 3 and 4): the reaction-time offset and the
    /// automatic markers. A file without the section takes the defaults.
    #[serde(default)]
    pub markers: MarkerSettings,
    /// The buses the recording writes as audio tracks, by name, track 1 first
    /// (ADR-0170 decision 3). Omitted when `["main"]`, the default. One track for now:
    /// several are refused until multi-track recording is built (stage c).
    #[serde(default = "main_tracks", skip_serializing_if = "is_main_tracks")]
    pub audio_tracks: Vec<String>,
}

fn main_tracks() -> Vec<String> {
    vec![MAIN_BUS_NAME.to_owned()]
}

fn is_main_tracks(tracks: &[String]) -> bool {
    tracks.len() == 1 && tracks[0] == MAIN_BUS_NAME
}

/// Why an output's bus name cannot be used, in words, or `None` (ADR-0170).
pub fn bus_name_problem(name: &str) -> Option<Message> {
    name.trim()
        .is_empty()
        .then(Message::recording_audio_bus_name_empty)
}

/// Why a recording's audio tracks cannot be used, in words, or `None`.
fn tracks_problem(tracks: &[String]) -> Option<Message> {
    if tracks.is_empty() || tracks.len() > MAX_BUSES {
        return Some(Message::recording_recording_writes_1_audio_tracks(
            &MAX_BUSES,
            tracks.len(),
        ));
    }
    if let Some(why) = tracks.iter().find_map(|t| bus_name_problem(t)) {
        return Some(why);
    }
    if let Some((i, t)) = tracks
        .iter()
        .enumerate()
        .find(|(i, t)| tracks[..*i].contains(t))
    {
        return Some(Message::recording_audio_track_repeats_bus(&(i + 1), t));
    }
    None
}

/// The `[markers]` section of a recording profile (ADR-0089 decisions 3 and 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkerSettings {
    /// Moves a manual marker this many milliseconds earlier, 0 to 30 000: a person
    /// presses the key after the moment.
    pub lead_ms: u32,
    /// A marker, named after the scene, each time the program scene changes.
    pub scene_changes: bool,
    /// A marker when a stream starts and when it ends during the recording.
    pub stream_events: bool,
    /// One marker per pause, on its join, in the editor project (ADR-0124 decision
    /// 10): "Pauses become markers in the editor project".
    pub pause_markers: bool,
}

/// The longest reaction-time offset, in milliseconds.
pub const MAX_MARKER_LEAD_MS: u32 = 30_000;

impl Default for MarkerSettings {
    /// No offset, scene changes on, stream events off (ADR-0089 decision 3), pause
    /// markers on (ADR-0124 decision 10).
    fn default() -> Self {
        Self {
            lead_ms: 0,
            scene_changes: true,
            stream_events: false,
            pause_markers: true,
        }
    }
}

impl MarkerSettings {
    /// The control API's form.
    pub fn to_api(self) -> rbs_api::types::RecordingMarkers {
        rbs_api::types::RecordingMarkers {
            lead_ms: self.lead_ms,
            scene_changes: self.scene_changes,
            stream_events: self.stream_events,
            pause_markers: self.pause_markers,
        }
    }

    /// From the control API's form.
    pub fn from_api(m: rbs_api::types::RecordingMarkers) -> Self {
        Self {
            lead_ms: m.lead_ms,
            scene_changes: m.scene_changes,
            stream_events: m.stream_events,
            pause_markers: m.pause_markers,
        }
    }

    /// The offset as a duration.
    pub fn lead(self) -> std::time::Duration {
        std::time::Duration::from_millis(u64::from(self.lead_ms))
    }
}

impl RecordProfile {
    /// MKV in the user's videos folder, the best encoder, constant quality 23 (the
    /// 12 Mbit/s rate stays saved for a switch to CBR), a keyframe every 2 s, the
    /// encoder's profile, the balanced preset, up to [`RECORD_B_FRAMES`] B-frames and
    /// 160 kbit/s audio.
    pub fn new() -> Self {
        let mut p = Self {
            format_version: FORMAT,
            folder: default_folder(),
            format: Format::Mkv,
            video_format: Format::Mkv,
            audio_format: Format::Wav,
            encoder: None,
            video_codec: VideoCodec::H264,
            rate_control: RateMode::Cbr,
            video_kbps: 0,
            max_video_kbps: None,
            quality: 0,
            keyframe_seconds: 0,
            profile: None,
            preset: Preset::Balanced,
            b_frames: 0,
            cbr_padding: false,
            audio_kbps: 0,
            bit_depth: default_pcm_bits(),
            delivery: Delivery::Video,
            open_shadows: false,
            output_size: None,
            editor_project: None,
            markers: MarkerSettings::default(),
            audio_tracks: main_tracks(),
        };
        p.set_encoding(Encoding::new(12_000));
        // A recording is for the file, not for a link with a fixed rate: constant quality
        // keeps a still screen small and spends bits where the picture needs them.
        p.rate_control = RateMode::ConstantQuality;
        // Reordered frames make the file smaller at the same quality (17 % with AV1 at
        // quality 23, ADR-0211); an encoder that has fewer uses fewer. Saved profiles
        // keep their value.
        p.b_frames = RECORD_B_FRAMES;
        p
    }

    /// The encoder settings.
    pub fn encoding(&self) -> Encoding {
        Encoding {
            encoder: self.encoder.clone(),
            video_codec: self.video_codec,
            rate_control: self.rate_control,
            video_kbps: self.video_kbps,
            max_video_kbps: self.max_video_kbps,
            quality: self.quality,
            keyframe_seconds: self.keyframe_seconds,
            profile: self.profile.clone(),
            preset: self.preset,
            b_frames: self.b_frames,
            cbr_padding: self.cbr_padding,
            audio_kbps: self.audio_kbps,
            delivery: self.delivery,
            open_shadows: self.open_shadows,
        }
    }

    /// Replaces the encoder settings.
    pub fn set_encoding(&mut self, e: Encoding) {
        let Encoding {
            encoder,
            video_codec,
            rate_control,
            video_kbps,
            max_video_kbps,
            quality,
            keyframe_seconds,
            profile,
            preset,
            b_frames,
            cbr_padding,
            audio_kbps,
            delivery,
            open_shadows,
        } = e;
        self.encoder = encoder;
        self.video_codec = video_codec;
        self.rate_control = rate_control;
        self.video_kbps = video_kbps;
        self.max_video_kbps = max_video_kbps;
        self.quality = quality;
        self.keyframe_seconds = keyframe_seconds;
        self.profile = profile;
        self.preset = preset;
        self.b_frames = b_frames;
        self.cbr_padding = cbr_padding;
        self.audio_kbps = audio_kbps;
        self.delivery = delivery;
        self.open_shadows = open_shadows;
    }

    /// The VBR peak in kbit/s: the saved one, or 1.5 times the target.
    pub fn peak_kbps(&self) -> u32 {
        self.encoding().peak_kbps()
    }

    /// The video encoding these settings ask for (see [`Encoding::video_settings`]).
    pub fn video_settings(&self) -> VideoSettings {
        self.encoding().video_settings()
    }

    /// Selects `format` and remembers it for its category. FLAC has no 32-bit float,
    /// so a WAV width of 32 becomes 16. Video settings are left as they are.
    pub fn use_format(&mut self, format: Format) {
        self.format = format;
        if format == Format::Flac && !FLAC_BITS.contains(&self.bit_depth) {
            self.bit_depth = default_pcm_bits();
        }
        self.remember_active();
    }

    /// Video (`false`) or Audio (`true`). The other category comes back as it was.
    pub fn use_media(&mut self, audio: bool) {
        if audio == self.format.is_audio_only() {
            return;
        }
        let next = if audio {
            self.audio_format
        } else {
            self.video_format
        };
        let next = if next.is_audio_only() == audio {
            next
        } else if audio {
            Format::Wav
        } else {
            Format::Mkv
        };
        self.use_format(next);
    }

    /// The active container is the one its category restores.
    pub fn remember_active(&mut self) {
        if self.format.is_audio_only() {
            self.audio_format = self.format;
        } else {
            self.video_format = self.format;
        }
    }

    /// Why this profile cannot be used, in words, or `None`.
    pub fn problem(&self) -> Option<Message> {
        if self.format_version != FORMAT {
            return Some(Message::setting_error_newer_version(self.format_version));
        }
        if !self.folder.is_absolute() {
            return Some(Message::recording_folder_must_full_path_example());
        }
        if self.markers.lead_ms > MAX_MARKER_LEAD_MS {
            return Some(Message::recording_marker_offset_ms_more_than(
                &self.markers.lead_ms,
            ));
        }
        if let Some(why) = tracks_problem(&self.audio_tracks) {
            return Some(why);
        }
        if self.format == Format::Flac {
            return (!FLAC_BITS.contains(&self.bit_depth))
                .then(|| Message::recording_flac_width_16_bit_24(&self.bit_depth));
        }
        if self.format == Format::Wav {
            return (!PCM_BITS.contains(&self.bit_depth))
                .then(|| Message::recording_pcm_width_16_bit_24(&self.bit_depth));
        }
        self.encoding()
            .problem()
            .or_else(|| output_size_problem(self.output_size))
    }

    /// What a recording of this profile opens. WAV is PCM of the mix and FLAC is
    /// the same mix compressed: no picture, no video encoder and no output size.
    /// `encoder` is the video encoder the UI picked; an audio-only format does not
    /// use it.
    pub fn recording_start(
        &self,
        encoder: Option<String>,
        size: Option<(u32, u32)>,
    ) -> RecordingStart {
        if self.format.is_audio_only() {
            RecordingStart {
                container: self.format.container(),
                video: None,
                audio_bitrate_bps: 0,
                bit_depth: Some(self.bit_depth),
                encoder: None,
                size: None,
            }
        } else {
            RecordingStart {
                container: self.format.container(),
                video: Some(self.video_settings()),
                audio_bitrate_bps: u64::from(self.audio_kbps) * 1000,
                bit_depth: None,
                encoder,
                size,
            }
        }
    }

    /// The file a recording started at `now` (local time) is written to:
    /// `RBS 2026-11-03 21-30-05.mkv` in the folder.
    pub fn file_for(&self, now: chrono::NaiveDateTime) -> PathBuf {
        self.folder.join(format!(
            "RBS {}.{}",
            now.format("%Y-%m-%d %H-%M-%S"),
            self.format.extension()
        ))
    }

    /// The file of a vertical canvas's recording started at `now` (ADR-0093
    /// decision 6): `RBS <date> <time> vertical.<ext>` in the folder.
    pub fn vertical_file_for(&self, now: chrono::NaiveDateTime) -> PathBuf {
        self.folder.join(format!(
            "RBS {} vertical.{}",
            now.format("%Y-%m-%d %H-%M-%S"),
            self.format.extension()
        ))
    }
}

/// The id of the one recording profile the app has today, in the control API.
pub const API_PROFILE_ID: &str = "default";

impl RecordProfile {
    /// These settings as the control API's recording profile.
    pub fn to_api(&self) -> rbs_api::types::RecordingProfile {
        use rbs_api::types as api;
        api::RecordingProfile {
            id: API_PROFILE_ID.into(),
            name: "Recording".into(),
            folder: self.folder.display().to_string(),
            container: match self.format {
                Format::Mkv => api::Container::Mkv,
                Format::Mp4 => api::Container::Mp4,
                Format::Wav => api::Container::Wav,
                Format::Flac => api::Container::Flac,
                Format::Mov => api::Container::Mov,
            },
            encoder: self.encoder.clone(),
            video_codec: match self.video_codec {
                VideoCodec::H264 => api::VideoCodec::H264,
                VideoCodec::Hevc => api::VideoCodec::Hevc,
                VideoCodec::Av1 => api::VideoCodec::Av1,
            },
            rate_control: match self.rate_control {
                RateMode::Cbr => api::RateMode::Cbr,
                RateMode::Vbr => api::RateMode::Vbr,
                RateMode::ConstantQuality => api::RateMode::ConstantQuality,
            },
            video_kbps: self.video_kbps,
            max_video_kbps: self.max_video_kbps,
            quality: self.quality,
            keyframe_seconds: self.keyframe_seconds,
            profile: self.profile.clone(),
            preset: match self.preset {
                Preset::Quality => api::Preset::Quality,
                Preset::Balanced => api::Preset::Balanced,
                Preset::Speed => api::Preset::Speed,
            },
            b_frames: self.b_frames,
            cbr_padding: self.cbr_padding,
            audio_kbps: self.audio_kbps,
            bit_depth: self.bit_depth,
            delivery: match self.delivery {
                Delivery::Video => api::Delivery::Video,
                Delivery::Screen => api::Delivery::Screen,
            },
            open_shadows: self.open_shadows,
            output_size: self.output_size.map(|s| api::Dimensions {
                width: s.width,
                height: s.height,
            }),
            editor_project: self.editor_project.map(EditorProject::to_api),
            markers: self.markers.to_api(),
            audio_tracks: (!is_main_tracks(&self.audio_tracks)).then(|| self.audio_tracks.clone()),
        }
    }

    /// The listing `output.profiles` shows (no folder: that needs `admin`).
    pub fn to_api_listing(&self) -> rbs_api::types::OutputProfile {
        let p = self.to_api();
        rbs_api::types::OutputProfile {
            id: p.id,
            name: p.name,
            container: p.container,
            encoder: p.encoder,
            rate_control: p.rate_control,
            video_kbps: p.video_kbps,
            audio_kbps: p.audio_kbps,
        }
    }

    /// Settings from the control API's recording profile over `current`: what the
    /// API leaves out (`audio_tracks` from a client before protocol 1.103) stays as
    /// `current` has it. The caller checks [`RecordProfile::problem`].
    pub fn from_api_over(p: &rbs_api::types::RecordingProfile, current: &Self) -> Self {
        let mut profile = Self::from_api(p);
        if p.audio_tracks.is_none() {
            profile.audio_tracks.clone_from(&current.audio_tracks);
        }
        profile
    }

    /// Settings from the control API's recording profile (`audio_tracks` absent is
    /// `["main"]`). The caller checks [`RecordProfile::problem`].
    pub fn from_api(p: &rbs_api::types::RecordingProfile) -> Self {
        use rbs_api::types as api;
        let mut profile = Self {
            format_version: FORMAT,
            folder: PathBuf::from(&p.folder),
            format: match p.container {
                api::Container::Mkv => Format::Mkv,
                api::Container::Mp4 => Format::Mp4,
                api::Container::Wav => Format::Wav,
                api::Container::Flac => Format::Flac,
                api::Container::Mov => Format::Mov,
            },
            video_format: Format::Mkv,
            audio_format: Format::Wav,
            encoder: p.encoder.clone(),
            video_codec: match p.video_codec {
                api::VideoCodec::H264 => VideoCodec::H264,
                api::VideoCodec::Hevc => VideoCodec::Hevc,
                api::VideoCodec::Av1 => VideoCodec::Av1,
            },
            rate_control: match p.rate_control {
                api::RateMode::Cbr => RateMode::Cbr,
                api::RateMode::Vbr => RateMode::Vbr,
                api::RateMode::ConstantQuality => RateMode::ConstantQuality,
            },
            video_kbps: p.video_kbps,
            max_video_kbps: p.max_video_kbps,
            quality: p.quality,
            keyframe_seconds: p.keyframe_seconds,
            profile: p.profile.clone(),
            preset: match p.preset {
                api::Preset::Quality => Preset::Quality,
                api::Preset::Balanced => Preset::Balanced,
                api::Preset::Speed => Preset::Speed,
            },
            b_frames: p.b_frames,
            cbr_padding: p.cbr_padding,
            audio_kbps: p.audio_kbps,
            bit_depth: p.bit_depth,
            delivery: match p.delivery {
                api::Delivery::Video => Delivery::Video,
                api::Delivery::Screen => Delivery::Screen,
            },
            open_shadows: p.open_shadows,
            output_size: p.output_size.map(|s| OutputSize {
                width: s.width,
                height: s.height,
            }),
            editor_project: p.editor_project.map(EditorProject::from_api),
            markers: MarkerSettings::from_api(p.markers),
            audio_tracks: p.audio_tracks.clone().unwrap_or_else(main_tracks),
        };
        profile.remember_active();
        profile
    }
}

impl Default for RecordProfile {
    fn default() -> Self {
        Self::new()
    }
}

impl Encoding {
    /// These settings as the control API's encoding (stream settings).
    pub fn to_api(&self) -> rbs_api::types::Encoding {
        use rbs_api::types as api;
        api::Encoding {
            encoder: self.encoder.clone(),
            video_codec: match self.video_codec {
                VideoCodec::H264 => api::VideoCodec::H264,
                VideoCodec::Hevc => api::VideoCodec::Hevc,
                VideoCodec::Av1 => api::VideoCodec::Av1,
            },
            rate_control: match self.rate_control {
                RateMode::Cbr => api::RateMode::Cbr,
                RateMode::Vbr => api::RateMode::Vbr,
                RateMode::ConstantQuality => api::RateMode::ConstantQuality,
            },
            video_kbps: self.video_kbps,
            max_video_kbps: self.max_video_kbps,
            quality: self.quality,
            keyframe_seconds: self.keyframe_seconds,
            profile: self.profile.clone(),
            preset: match self.preset {
                Preset::Quality => api::Preset::Quality,
                Preset::Balanced => api::Preset::Balanced,
                Preset::Speed => api::Preset::Speed,
            },
            b_frames: self.b_frames,
            cbr_padding: self.cbr_padding,
            audio_kbps: self.audio_kbps,
            delivery: match self.delivery {
                Delivery::Video => api::Delivery::Video,
                Delivery::Screen => api::Delivery::Screen,
            },
            open_shadows: self.open_shadows,
        }
    }

    /// Settings from the control API's encoding. The caller checks
    /// [`Encoding::problem`].
    pub fn from_api(e: &rbs_api::types::Encoding) -> Self {
        use rbs_api::types as api;
        Self {
            encoder: e.encoder.clone(),
            video_codec: match e.video_codec {
                api::VideoCodec::H264 => VideoCodec::H264,
                api::VideoCodec::Hevc => VideoCodec::Hevc,
                api::VideoCodec::Av1 => VideoCodec::Av1,
            },
            rate_control: match e.rate_control {
                api::RateMode::Cbr => RateMode::Cbr,
                api::RateMode::Vbr => RateMode::Vbr,
                api::RateMode::ConstantQuality => RateMode::ConstantQuality,
            },
            video_kbps: e.video_kbps,
            max_video_kbps: e.max_video_kbps,
            quality: e.quality,
            keyframe_seconds: e.keyframe_seconds,
            profile: e.profile.clone(),
            preset: match e.preset {
                api::Preset::Quality => Preset::Quality,
                api::Preset::Balanced => Preset::Balanced,
                api::Preset::Speed => Preset::Speed,
            },
            b_frames: e.b_frames,
            cbr_padding: e.cbr_padding,
            audio_kbps: e.audio_kbps,
            delivery: match e.delivery {
                api::Delivery::Video => Delivery::Video,
                api::Delivery::Screen => Delivery::Screen,
            },
            open_shadows: e.open_shadows,
        }
    }
}

/// The system's videos folder, set once by the app before profiles load (Windows: the
/// Videos known folder, which the user may have moved to another drive).
static VIDEOS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Gives [`default_folder`] the system's videos folder. Only the first call counts.
pub fn set_videos_folder(path: PathBuf) {
    let _ = VIDEOS.set(path);
}

/// The user's videos folder: the one [`set_videos_folder`] gave, else
/// `%USERPROFILE%\Videos` on Windows, `~/Movies` on macOS, `~/Videos` elsewhere; the
/// current directory if no home is known.
pub fn default_folder() -> PathBuf {
    if let Some(videos) = VIDEOS.get() {
        return videos.clone();
    }
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")
    } else {
        std::env::var_os("HOME")
    };
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return std::env::current_dir().unwrap_or_default();
    };
    let sub = if cfg!(target_os = "macos") {
        "Movies" // tr: none (a folder name)
    } else {
        "Videos" // tr: none (a folder name)
    };
    PathBuf::from(home).join(sub)
}

fn file(config: &Path) -> PathBuf {
    config.join("recording.toml")
}

/// The saved profile; the defaults when there is none. A file that cannot be read gives
/// the defaults and the reason.
pub fn load(config: &Path) -> (RecordProfile, Option<rbs_ui::text::Message>) {
    let path = file(config);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (RecordProfile::new(), None),
        Err(e) => {
            return (
                RecordProfile::new(),
                Some(crate::error_text::file_note_io(&path, &e)),
            );
        }
    };
    match toml::from_str::<RecordProfile>(&text) {
        Ok(mut p) => {
            p.remember_active();
            match p.problem() {
                None => (p, None),
                Some(why) => (
                    RecordProfile::new(),
                    Some(crate::error_text::file_note(&path, why)),
                ),
            }
        }
        Err(e) => (
            RecordProfile::new(),
            Some(crate::error_text::file_note_syntax(&path, &e)),
        ),
    }
}

/// Writes the profile (replacing the file in one step).
pub fn save(config: &Path, profile: &RecordProfile) -> std::io::Result<()> {
    std::fs::create_dir_all(config)?;
    let text = toml::to_string(profile).map_err(std::io::Error::other)?;
    let path = file(config);
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests;
