//! Suggesting the voice filters and proving them on the recording (ADR-0236
//! decision 8).

use rbs_audio_filters::{AudioFilterType, DspSetup, registry};
use rbs_params::{Value, Values};

use crate::measure::level;
use crate::{
    Advice, Goals, Managed, Measured, NoiseGoal, Prediction, RAISE_INPUT_ABOVE_DB, Reason,
    Recording, SpeechGoal, SuggestError, Suggested, Suggestion,
};

/// Close enough to the target, LU.
const TOLERANCE_LU: f32 = 0.3;
/// Most runs of gain, compressor and limiter.
const MAX_RUNS: usize = 4;
/// Noise louder than this after the gain is heard, LUFS.
const AUDIBLE_NOISE_LUFS: f32 = -60.0;
/// Where automatic noise suppression aims the noise, LUFS.
const QUIET_NOISE_LUFS: f32 = -75.0;
/// The gain filter's range, dB.
const GAIN_RANGE: f32 = 30.0;
/// The compressor's makeup range, dB.
const MAKEUP_MAX: f32 = 24.0;
/// Speech with this much energy below 60 Hz, or noise with this much, has rumble, dB.
const SPEECH_RUMBLE_DB: f32 = -20.0;
const NOISE_RUMBLE_DB: f32 = -6.0;
/// The only rate noise suppression runs at (ADR-0130 decision 5).
const NOISE_RATE: u32 = 48_000;

/// The settings of the source's managed filters now: the first filter of each type,
/// `None` when the source has none (ADR-0236 decision 8). Indexed by
/// [`Managed::index`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Current(pub [Option<Values>; 5]);

impl Current {
    /// The current settings of `kind`.
    pub fn get(&self, kind: Managed) -> Option<Values> {
        self.0[kind.index()]
    }
}

/// Suggests the managed filters for `rec`, measured as `measured`, to meet `goals`,
/// starting from the source's `current` settings, and proves them by running their DSP
/// over the recording in blocks of `block_frames` (ADR-0236 decision 8).
pub fn suggest(
    rec: &Recording,
    measured: &Measured,
    goals: &Goals,
    current: &Current,
    block_frames: u32,
) -> Result<Suggestion, SuggestError> {
    let format = rec.format().ok_or(SuggestError::Format)?;
    let setup = DspSetup::new(format, block_frames.max(1));
    let mut filters = Vec::new();
    let mut off = Vec::new();
    let gain_needed = goals.target - measured.speech_lufs;

    // Noise suppression.
    let noise_after = measured.noise_lufs.map(|n| n + gain_needed);
    let noise: Option<(Vec<(&str, Value)>, Reason)> = match goals.noise {
        NoiseGoal::Off => {
            off.push((Managed::NoiseSuppression, Reason::NoiseOff));
            None
        }
        _ if rec.rate() != NOISE_RATE => {
            off.push((Managed::NoiseSuppression, Reason::RateUnsupported));
            None
        }
        NoiseGoal::Light => Some((light_noise(), Reason::NoiseRequested)),
        NoiseGoal::Strong => Some((strong_noise(), Reason::NoiseRequested)),
        NoiseGoal::Auto => match noise_after {
            Some(n) if n > AUDIBLE_NOISE_LUFS => {
                let reduction = (n - QUIET_NOISE_LUFS).clamp(12.0, 40.0).round();
                Some((
                    vec![
                        ("max_reduction", Value::Number(reduction)),
                        ("voice_gate", Value::Toggle(false)),
                    ],
                    Reason::NoiseAudible,
                ))
            }
            _ => {
                off.push((Managed::NoiseSuppression, Reason::QuietRoom));
                None
            }
        },
    };
    if let Some((pairs, reason)) = noise {
        filters.push(make(
            Managed::NoiseSuppression,
            current,
            &pairs,
            vec![reason],
        )?);
    }

    // Equaliser: the low cut.
    let rumble = measured.speech_low_db > SPEECH_RUMBLE_DB
        || (measured.noise_low_db > NOISE_RUMBLE_DB && measured.noise_lufs.is_some());
    let (cut, reason) = if rumble {
        (100.0, Reason::Rumble)
    } else {
        (80.0, Reason::LowCut)
    };
    filters.push(make(
        Managed::Equaliser,
        current,
        &[
            ("low_cut", Value::Toggle(true)),
            ("low_cut_freq", Value::Number(cut)),
        ],
        vec![reason],
    )?);

    // Noise suppression and the equaliser do not depend on the gain: run them once.
    let mut first = rec.channels().to_vec();
    for f in &filters {
        run(f.kind, &f.values, setup, &mut first)?;
    }
    let base = Recording::new(rec.rate(), first, rec.phases()).ok_or(SuggestError::Format)?;
    let start = level(&base).speech_lufs;
    let mut gain = clamp_gain(if start.is_finite() {
        goals.target - start
    } else {
        gain_needed
    });

    // Compressor and limiter.
    let (threshold, ratio, attack, release, reason) = match goals.speech {
        SpeechGoal::Natural => (
            goals.target - 2.0,
            2.0,
            10.0,
            150.0,
            Reason::CompressNatural,
        ),
        SpeechGoal::Even => (goals.target - 10.0, 4.0, 5.0, 120.0, Reason::CompressEven),
    };
    let ratio = if goals.speech == SpeechGoal::Natural && measured.dynamics_lu > 12.0 {
        2.5
    } else {
        ratio
    };
    let mut comp_reasons = vec![reason];
    if keyed(current) {
        comp_reasons.push(Reason::KeyCleared);
    }
    let comp_pairs = |makeup: f32| {
        vec![
            ("key_source", Value::Source(None)),
            ("threshold", Value::Number(threshold.clamp(-60.0, 0.0))),
            ("ratio", Value::Number(ratio)),
            ("attack", Value::Number(attack)),
            ("release", Value::Number(release)),
            ("makeup", Value::Number(makeup)),
        ]
    };
    let limiter = make(
        Managed::Limiter,
        current,
        &[("ceiling", Value::Number(goals.peak_limit.clamp(-30.0, 0.0)))],
        vec![Reason::PeakLimit],
    )?;

    let mut makeup = 0.0f32;
    let mut predicted;
    let mut runs = 0;
    loop {
        let g = make(
            Managed::Gain,
            current,
            &[("gain", Value::Number(round_half(gain)))],
            vec![Reason::ToTarget],
        )?;
        let c = make(
            Managed::Compressor,
            current,
            &comp_pairs(round_half(makeup)),
            comp_reasons.clone(),
        )?;
        let mut out = base.channels().to_vec();
        for f in [&g, &c, &limiter] {
            run(f.kind, &f.values, setup, &mut out)?;
        }
        let rec_out = Recording::new(rec.rate(), out, rec.phases()).ok_or(SuggestError::Format)?;
        predicted = level(&rec_out);
        runs += 1;
        let miss = goals.target - predicted.speech_lufs;
        if !miss.is_finite() || miss.abs() < TOLERANCE_LU || runs >= MAX_RUNS {
            filters.push(g);
            filters.push(c);
            break;
        }
        if miss > 0.0 {
            let add = miss.min(MAKEUP_MAX - makeup);
            makeup += add;
            gain = clamp_gain(gain + miss - add);
        } else {
            let take = (-miss).min(makeup);
            makeup -= take;
            gain = clamp_gain(gain - (-miss - take));
        }
    }
    filters.push(limiter);

    let mut advice = Vec::new();
    if gain_needed > RAISE_INPUT_ABOVE_DB {
        advice.push(Advice::RaiseInput);
    }
    if measured.clipped > 0 {
        advice.push(Advice::LowerInput);
    }
    filters.sort_by_key(|f| f.kind);
    Ok(Suggestion {
        filters,
        off,
        predicted,
        advice,
    })
}

fn light_noise() -> Vec<(&'static str, Value)> {
    vec![
        ("max_reduction", Value::Number(20.0)),
        ("voice_gate", Value::Toggle(false)),
    ]
}

fn strong_noise() -> Vec<(&'static str, Value)> {
    vec![
        ("max_reduction", Value::Number(45.0)),
        ("voice_gate", Value::Toggle(true)),
    ]
}

fn clamp_gain(g: f32) -> f32 {
    g.clamp(-GAIN_RANGE, GAIN_RANGE)
}

/// To the half dB the filters' fields step by.
fn round_half(v: f32) -> f32 {
    (v * 2.0).round() / 2.0
}

fn ty(kind: Managed) -> Result<&'static dyn AudioFilterType, SuggestError> {
    registry()
        .find(kind.type_id())
        .ok_or_else(|| SuggestError::Filter(format!("{} is not registered", kind.type_id())))
}

/// The current compressor has a sidechain key.
fn keyed(current: &Current) -> bool {
    let (Ok(t), Some(v)) = (ty(Managed::Compressor), current.get(Managed::Compressor)) else {
        return false;
    };
    t.fields()
        .iter()
        .position(|f| f.key == "key_source")
        .and_then(|i| v.source(i))
        .is_some()
}

/// `kind` with `pairs` over its current settings, or over its defaults.
fn make(
    kind: Managed,
    current: &Current,
    pairs: &[(&str, Value)],
    reasons: Vec<Reason>,
) -> Result<Suggested, SuggestError> {
    let t = ty(kind)?;
    let base = current.get(kind).unwrap_or_else(|| Values::defaults(t));
    let values = base
        .with(t, pairs.iter().copied())
        .map_err(|e| SuggestError::Filter(e.to_string()))?;
    Ok(Suggested {
        kind,
        values,
        reasons,
    })
}

/// Runs `kind`'s DSP with `values` over `channels` in place, block by block.
fn run(
    kind: Managed,
    values: &Values,
    setup: DspSetup,
    channels: &mut [Vec<f32>],
) -> Result<(), SuggestError> {
    let mut dsp = ty(kind)?
        .make(setup, values)
        .map_err(|e| SuggestError::Filter(e.to_string()))?;
    let len = channels.first().map_or(0, Vec::len);
    let block = setup.block_frames as usize;
    let mut from = 0;
    while from < len {
        let to = (from + block).min(len);
        let mut slices: Vec<&mut [f32]> = channels.iter_mut().map(|c| &mut c[from..to]).collect();
        dsp.process(&mut slices, to - from);
        from = to;
    }
    Ok(())
}

/// What a chain's output gives: used for [`Prediction`].
impl Prediction {
    /// The prediction of a recording that already went through the chain.
    pub fn of(rec: &Recording) -> Self {
        level(rec)
    }
}
