//! Voice check (ADR-0236): measures a short recording of a microphone and suggests the
//! source's voice filters.
//!
//! A check records the source's raw sound (before its filters and fader) in two
//! phases: [`Phases::quiet`] seconds of silence, then [`Phases::speak`] seconds of the
//! user reading a text. [`measure`] turns the [`Recording`] into a [`Measured`];
//! [`suggest`] picks values for the managed filters ([`Managed`]) from that and the
//! user's [`Goals`], runs the real DSP of those filters over the recording, corrects
//! the gain until the result meets the target, and returns a [`Suggestion`] with the
//! predicted result.
//!
//! Everything here is plain computation on owned buffers: no graph, no thread, no
//! clock. The studio host runs it on a worker thread (ADR-0236 decision 5); it takes
//! a fraction of a second.

#![forbid(unsafe_code)]

mod measure;
mod suggest;

pub use measure::{measure, momentary_values};
pub use suggest::{Current, suggest};

use rbs_audio_filters::{compressor, equaliser, gain, limiter, noise};
use rbs_core::media::{AudioFormat, ChannelLayout};
use rbs_params::Values;

/// How long each phase is, in seconds (ADR-0236 decision 1). Tests use shorter ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Phases {
    /// Silence, for the room's noise.
    pub quiet: f32,
    /// Speech.
    pub speak: f32,
    /// The start of the quiet phase that is not measured (a click of the Start button,
    /// the end of a word).
    pub settle: f32,
}

impl Phases {
    /// The phases of a check: 3 s quiet, 10 s speech, 0.5 s settling.
    pub const CHECK: Self = Self {
        quiet: 3.0,
        speak: 10.0,
        settle: 0.5,
    };

    /// Frames of the quiet phase at `rate` Hz.
    pub fn quiet_frames(&self, rate: u32) -> usize {
        frames(self.quiet, rate)
    }

    /// Frames of the speak phase at `rate` Hz.
    pub fn speak_frames(&self, rate: u32) -> usize {
        frames(self.speak, rate)
    }

    /// Frames of both phases at `rate` Hz: a full recording.
    pub fn total_frames(&self, rate: u32) -> usize {
        self.quiet_frames(rate) + self.speak_frames(rate)
    }

    /// Frames not measured at the start of the quiet phase.
    pub fn settle_frames(&self, rate: u32) -> usize {
        frames(self.settle, rate).min(self.quiet_frames(rate))
    }
}

fn frames(seconds: f32, rate: u32) -> usize {
    (f64::from(seconds) * f64::from(rate)).round() as usize
}

/// A recording of one or two channels, planar, both phases back to back.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    rate: u32,
    channels: Vec<Vec<f32>>,
    phases: Phases,
}

impl Recording {
    /// A recording at `rate` Hz. `channels` holds one or two channels of equal length;
    /// extra channels are dropped, and a shorter one is padded with silence. `None`
    /// without a channel or at rate 0.
    pub fn new(rate: u32, mut channels: Vec<Vec<f32>>, phases: Phases) -> Option<Self> {
        if rate == 0 || channels.is_empty() {
            return None;
        }
        channels.truncate(2);
        let len = channels.iter().map(Vec::len).max().unwrap_or(0);
        for c in &mut channels {
            c.resize(len, 0.0);
        }
        Some(Self {
            rate,
            channels,
            phases,
        })
    }

    /// The sample rate, Hz.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The phases the recording was made with.
    pub fn phases(&self) -> Phases {
        self.phases
    }

    /// The recorded channels.
    pub fn channels(&self) -> &[Vec<f32>] {
        &self.channels
    }

    /// Frames recorded.
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    /// The recording's format: its rate and one or two channels.
    pub fn format(&self) -> Option<AudioFormat> {
        let rate = rbs_core::timing::SampleRate::new(self.rate)?;
        let layout = if self.channels.len() == 1 {
            ChannelLayout::Mono
        } else {
            ChannelLayout::Stereo
        };
        AudioFormat::new(rate, layout).ok()
    }

    /// Frames `[from, to)` of each channel, clamped to the recording.
    fn span(&self, from: usize, to: usize) -> Vec<&[f32]> {
        let len = self.frames();
        let (from, to) = (from.min(len), to.min(len));
        self.channels.iter().map(|c| &c[from..to]).collect()
    }

    /// The measured part of the quiet phase.
    fn quiet(&self) -> Vec<&[f32]> {
        self.span(
            self.phases.settle_frames(self.rate),
            self.phases.quiet_frames(self.rate),
        )
    }

    /// The speak phase.
    fn speak(&self) -> Vec<&[f32]> {
        self.span(
            self.phases.quiet_frames(self.rate),
            self.phases.total_frames(self.rate),
        )
    }
}

/// What a check measured on the raw sound (ADR-0236 decision 6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    /// Background noise, dBFS RMS (20th percentile of the quiet phase's 100 ms
    /// windows); at least [`SILENT_DBFS`].
    pub noise_dbfs: f32,
    /// Background noise, LUFS (K-weighted, the same percentile of 400 ms values);
    /// `None` when the room is quieter than the meter's −70 LUFS floor.
    pub noise_lufs: Option<f32>,
    /// Speech loudness: gated integrated LUFS of the speak phase.
    pub speech_lufs: f32,
    /// Highest true peak of the speak phase, dBTP.
    pub true_peak: f32,
    /// LU between the 10th and 95th percentile of the gated 400 ms speech values.
    pub dynamics_lu: f32,
    /// Share of the speech's energy below 60 Hz, dB.
    pub speech_low_db: f32,
    /// Share of the noise's energy below 60 Hz, dB.
    pub noise_low_db: f32,
    /// Samples at or above full scale in the whole recording.
    pub clipped: u32,
}

/// The quietest level reported, dBFS.
pub const SILENT_DBFS: f32 = -120.0;
/// The meter's floor (the absolute gate of BS.1770), LUFS.
pub const FLOOR_LUFS: f32 = -70.0;
/// Speech must be louder than this, LUFS.
pub const MIN_SPEECH_LUFS: f32 = -60.0;
/// Speech must be this much louder than the noise, LU.
pub const MIN_SPEECH_OVER_NOISE: f32 = 6.0;

/// Why a recording could not be measured.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasureError {
    /// Every sample is zero, or nothing was recorded.
    NoSound,
    /// The speak phase is not louder than −60 LUFS and 6 LU above the noise.
    NoSpeech,
}

/// How much background noise to remove (ADR-0236 decision 7).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoiseGoal {
    /// As the measurement says: only when the noise is audible after the gain.
    #[default]
    Auto,
    /// None.
    Off,
    /// Some, keeping the voice natural.
    Light,
    /// As much as possible, and mute between words.
    Strong,
}

/// How even the speech should be (ADR-0236 decision 7).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpeechGoal {
    /// Light compression.
    #[default]
    Natural,
    /// More compression: quiet and loud words closer together.
    Even,
}

/// What the user wants (ADR-0236 decision 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Goals {
    /// Speech loudness, LUFS.
    pub target: f32,
    /// How much noise to remove.
    pub noise: NoiseGoal,
    /// How even the speech should be.
    pub speech: SpeechGoal,
    /// The highest true peak, dBTP: the limiter's ceiling.
    pub peak_limit: f32,
}

impl Default for Goals {
    /// Streaming (−14 LUFS, −1 dBTP), automatic noise, natural speech.
    fn default() -> Self {
        Self {
            target: -14.0,
            noise: NoiseGoal::Auto,
            speech: SpeechGoal::Natural,
            peak_limit: -1.0,
        }
    }
}

/// The filter types a voice check manages, in the order it runs them (ADR-0236
/// decisions 8 and 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Managed {
    /// Noise suppression (RNNoise).
    NoiseSuppression,
    /// The equaliser (its low cut).
    Equaliser,
    /// Gain.
    Gain,
    /// The compressor.
    Compressor,
    /// The limiter.
    Limiter,
}

impl Managed {
    /// Every managed type, in chain order.
    pub const ALL: [Self; 5] = [
        Self::NoiseSuppression,
        Self::Equaliser,
        Self::Gain,
        Self::Compressor,
        Self::Limiter,
    ];

    /// The filter type id.
    pub fn type_id(self) -> &'static str {
        match self {
            Self::NoiseSuppression => noise::NOISE_SUPPRESSION,
            Self::Equaliser => equaliser::EQUALISER,
            Self::Gain => gain::GAIN,
            Self::Compressor => compressor::COMPRESSOR,
            Self::Limiter => limiter::LIMITER,
        }
    }

    /// The managed type with this type id.
    pub fn of(type_id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.type_id() == type_id)
    }

    /// The position in [`Managed::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Why a filter is suggested, changed or left out.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The room's noise would be heard after the gain.
    NoiseAudible,
    /// The user asked for noise removal.
    NoiseRequested,
    /// The room is quiet enough: no noise suppression.
    QuietRoom,
    /// The user turned noise removal off.
    NoiseOff,
    /// Noise suppression runs at 48 kHz only.
    RateUnsupported,
    /// The low cut removes rumble and handling noise below 80 Hz.
    LowCut,
    /// Strong low rumble: the low cut is at 100 Hz.
    Rumble,
    /// The gain brings the speech to the target.
    ToTarget,
    /// Light compression keeps the voice natural.
    CompressNatural,
    /// More compression evens the speech.
    CompressEven,
    /// The compressor's sidechain key was cleared: the check measures this source only.
    KeyCleared,
    /// The limiter keeps peaks under the true-peak limit.
    PeakLimit,
}

/// What the filters cannot fix.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    /// The microphone is so quiet that more than [`RAISE_INPUT_ABOVE_DB`] of gain is
    /// needed: raise its input level on the device or in the system.
    RaiseInput,
    /// The microphone clips: lower its input level; filters cannot undo it.
    LowerInput,
}

/// Gain above which the device's input level should be raised, dB.
pub const RAISE_INPUT_ABOVE_DB: f32 = 24.0;

/// One suggested filter: its type, its full settings and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggested {
    /// The type.
    pub kind: Managed,
    /// Its complete settings (the current ones with the suggested fields replaced).
    pub values: Values,
    /// Why, most important first.
    pub reasons: Vec<Reason>,
}

/// The result the suggested chain gives on the recording, at the end of the filter
/// chain before the fader (ADR-0236 decision 8).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prediction {
    /// Speech loudness, LUFS.
    pub speech_lufs: f32,
    /// Highest true peak, dBTP.
    pub true_peak: f32,
    /// Background noise, dBFS RMS.
    pub noise_dbfs: f32,
}

/// A suggestion (ADR-0236 decision 8).
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    /// The filters to have on, in chain order.
    pub filters: Vec<Suggested>,
    /// The managed types to turn off, with why.
    pub off: Vec<(Managed, Reason)>,
    /// The predicted result.
    pub predicted: Prediction,
    /// What the filters cannot fix.
    pub advice: Vec<Advice>,
}

impl Suggestion {
    /// The suggested filter of `kind`.
    pub fn filter(&self, kind: Managed) -> Option<&Suggested> {
        self.filters.iter().find(|f| f.kind == kind)
    }
}

/// Why no suggestion could be made.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestError {
    /// The recording has no usable format.
    Format,
    /// A filter refused its settings or the format; the message is English.
    Filter(String),
}

impl std::fmt::Display for SuggestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Format => f.write_str("the recording has no usable format"),
            Self::Filter(why) => write!(f, "a filter could not run: {why}"),
        }
    }
}

impl std::error::Error for SuggestError {}

/// Power in dB, [`SILENT_DBFS`] for none.
fn db_power(mean_square: f64) -> f32 {
    if mean_square <= 0.0 {
        SILENT_DBFS
    } else {
        ((10.0 * mean_square.log10()) as f32).max(SILENT_DBFS)
    }
}

/// The `p`-th percentile (0..=1) of `values`, sorted in place; `None` when empty.
fn percentile(values: &mut [f32], p: f32) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f32::total_cmp);
    let i = ((values.len() - 1) as f32 * p.clamp(0.0, 1.0)).round() as usize;
    values.get(i).copied()
}
