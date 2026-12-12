//! `voice_check.*`: measure a microphone and suggest its voice filters (protocol 1.142,
//! ADR-0236 decision 10).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A call of the `voice_check` namespace.
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceCheckCommand {
    /// `voice_check.start`.
    Start(VoiceCheckStart),
    /// `voice_check.set_goals`.
    SetGoals(VoiceCheckSetGoals),
    /// `voice_check.apply`.
    Apply(VoiceCheckRef),
    /// `voice_check.cancel`.
    Cancel(VoiceCheckRef),
    /// `voice_check.status`.
    Status,
}

impl VoiceCheckCommand {
    /// The method's wire name.
    pub fn method(&self) -> &'static str {
        match self {
            Self::Start(_) => "voice_check.start",
            Self::SetGoals(_) => "voice_check.set_goals",
            Self::Apply(_) => "voice_check.apply",
            Self::Cancel(_) => "voice_check.cancel",
            Self::Status => "voice_check.status",
        }
    }
}

/// How much background noise to remove.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VoiceNoise {
    /// As measured: only when the noise would be heard after the gain.
    #[default]
    Auto,
    /// None.
    Off,
    /// Some, keeping the voice natural.
    Light,
    /// As much as possible, muting between words.
    Strong,
}

/// How even the speech should be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VoiceSpeech {
    /// Light compression.
    #[default]
    Natural,
    /// More compression.
    Even,
}

/// What the user wants; an absent goal takes its default (ADR-0236 decision 7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VoiceCheckGoals {
    /// Speech loudness, LUFS, -40 to -5. Default: the Loudness card's target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<f32>,
    /// Default `auto`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise: Option<VoiceNoise>,
    /// Default `natural`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech: Option<VoiceSpeech>,
    /// The highest true peak, dBTP, -9 to 0. Default: the Loudness card's limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_limit: Option<f32>,
}

/// The goals a suggestion was made for, every one resolved.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceGoalsUsed {
    /// LUFS.
    pub target: f32,
    /// Noise removal.
    pub noise: VoiceNoise,
    /// Evenness.
    pub speech: VoiceSpeech,
    /// dBTP.
    pub peak_limit: f32,
}

/// `voice_check.start` (protocol 1.142).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VoiceCheckStart {
    /// The audio source to check.
    pub source: u32,
    /// The goals; absent ones take their defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goals: Option<VoiceCheckGoals>,
}

/// `voice_check.start`'s answer (protocol 1.142).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceCheckStarted {
    /// The check's id, as `voice_check.changed` names it.
    pub check: String,
}

/// `voice_check.set_goals` (protocol 1.142).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VoiceCheckSetGoals {
    /// The id `voice_check.start` answered.
    pub check: String,
    /// The new goals; absent ones take their defaults.
    pub goals: VoiceCheckGoals,
}

/// `voice_check.apply` and `voice_check.cancel` (protocol 1.142).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VoiceCheckRef {
    /// The id `voice_check.start` answered.
    pub check: String,
}

/// `voice_check.apply`'s answer (protocol 1.142).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceCheckApplied {
    /// Whether anything changed (false when the filters already were so).
    pub changed: bool,
}

/// `voice_check.status`'s answer (protocol 1.142): the last state published, `null`
/// before the first check, and the microphones a check can take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceCheckStatusInfo {
    /// The last `voice_check.changed`.
    pub last: Option<VoiceCheckChanged>,
    /// Every audio input source of the collection, in any scene or none, in the
    /// collection's order.
    #[serde(default)]
    pub sources: Vec<VoiceCheckSource>,
}

/// A source a voice check can take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceCheckSource {
    /// Its id.
    pub source: u32,
    /// Its name.
    pub name: String,
}

/// Why a check ended without a result. A client reads an unknown reason as `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VoiceCheckFailure {
    /// Nothing was recorded for 3 s: the microphone sends no sound.
    NoSound,
    /// The speech was not louder than -60 LUFS and 6 LU above the noise.
    NoSpeech,
    /// The source was replaced or removed while recording.
    SourceChanged,
    /// The studio restarted (a canvas change, a collection switch).
    StudioRestarted,
    /// `voice_check.cancel`, or a new check replaced this one.
    Cancelled,
    /// The suggestion could not be computed.
    Failed,
    /// A reason this client does not know.
    #[serde(other)]
    Other,
}

/// What the check measured on the raw sound (ADR-0236 decision 6).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceMeasured {
    /// Background noise, dBFS RMS.
    pub noise_dbfs: f32,
    /// Background noise, LUFS; `null` below -70 LUFS.
    pub noise_lufs: Option<f32>,
    /// Speech loudness, LUFS.
    pub speech_lufs: f32,
    /// Highest true peak of the speech, dBTP.
    pub true_peak: f32,
    /// How far apart quiet and loud speech are, LU.
    pub dynamics_lu: f32,
    /// Samples at full scale.
    pub clipped: u32,
}

/// Why a filter is suggested or left out. A client reads an unknown reason as
/// `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VoiceReason {
    /// The room's noise would be heard after the gain.
    NoiseAudible,
    /// The user asked for noise removal.
    NoiseRequested,
    /// The room is quiet enough.
    QuietRoom,
    /// The user turned noise removal off.
    NoiseOff,
    /// Noise suppression runs at 48 kHz only.
    RateUnsupported,
    /// The low cut removes rumble below 80 Hz.
    LowCut,
    /// Strong low rumble: the low cut is at 100 Hz.
    Rumble,
    /// The gain brings the speech to the target.
    ToTarget,
    /// Light compression keeps the voice natural.
    CompressNatural,
    /// More compression evens the speech.
    CompressEven,
    /// The compressor's sidechain key was cleared.
    KeyCleared,
    /// The limiter keeps peaks under the true-peak limit.
    PeakLimit,
    /// A reason this client does not know.
    #[serde(other)]
    Other,
}

/// What the filters cannot fix. A client reads an unknown value as `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VoiceAdvice {
    /// Raise the microphone's input level on the device or in the system.
    RaiseInput,
    /// Lower the microphone's input level: it clips.
    LowerInput,
    /// The source's fader is not at 0 dB: the program differs by that much.
    FaderNotZero,
    /// Advice this client does not know.
    #[serde(other)]
    Other,
}

/// One suggested filter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceSuggestedFilter {
    /// The filter type id.
    pub type_id: String,
    /// Its complete settings, as `filter.set_settings` takes them.
    pub settings: BTreeMap<String, serde_json::Value>,
    /// Why, most important first.
    pub reasons: Vec<VoiceReason>,
    /// The source has a filter of this type now (it is changed, not added).
    pub exists: bool,
}

/// A managed filter type the suggestion turns off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceFilterOff {
    /// The filter type id.
    pub type_id: String,
    /// Why.
    pub reason: VoiceReason,
    /// The source has a filter of this type now (it is turned off).
    pub exists: bool,
}

/// The result the suggested filters give on the recording, before the fader.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoicePrediction {
    /// Speech loudness, LUFS.
    pub speech_lufs: f32,
    /// Highest true peak, dBTP.
    pub true_peak: f32,
    /// Background noise, dBFS RMS.
    pub noise_dbfs: f32,
}

/// A suggestion (ADR-0236 decision 8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceSuggestion {
    /// The goals it was made for.
    pub goals: VoiceGoalsUsed,
    /// The filters to have on, in chain order.
    pub filters: Vec<VoiceSuggestedFilter>,
    /// The managed types to turn off.
    pub off: Vec<VoiceFilterOff>,
    /// The predicted result.
    pub predicted: VoicePrediction,
    /// What the filters cannot fix.
    pub advice: Vec<VoiceAdvice>,
}

/// Where a voice check is (`voice_check.changed`, protocol 1.142).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum VoiceCheckState {
    /// The source is opening: nothing recorded yet.
    Waiting,
    /// The user stays quiet; `progress` 0 to 1.
    Quiet {
        /// How much of the phase is recorded.
        progress: f32,
    },
    /// The user reads the text; `progress` 0 to 1.
    Speak {
        /// How much of the phase is recorded.
        progress: f32,
    },
    /// The recording is measured and the suggestion computed.
    Analysing,
    /// Measured and suggested. Nothing was applied.
    Done {
        /// The measurement of the raw sound.
        measured: VoiceMeasured,
        /// The suggestion for the current goals.
        suggestion: VoiceSuggestion,
    },
    /// Ended without a result; nothing changed.
    Failed {
        /// Why.
        reason: VoiceCheckFailure,
    },
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// The topic `voice_check.changed` (protocol 1.142).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VoiceCheckChanged {
    /// The id `voice_check.start` answered.
    pub check: String,
    /// The checked source.
    pub source: u32,
    /// Where it is.
    #[serde(flatten)]
    pub state: VoiceCheckState,
}
