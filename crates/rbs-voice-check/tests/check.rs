//! Voice check measurement and suggestion on synthetic recordings (ADR-0236).
//! Short phases keep each test in milliseconds; the logic does not depend on length.

#![allow(clippy::expect_used)] // Tests fail by panicking.

use rbs_audio_filters::{AudioFilterType, registry};
use rbs_params::{Value, Values};
use rbs_voice_check::{
    Advice, Current, Goals, Managed, MeasureError, NoiseGoal, Phases, Reason, Recording,
    SpeechGoal, measure, suggest,
};

const RATE: u32 = 48_000;
const PHASES: Phases = Phases {
    quiet: 1.0,
    speak: 3.0,
    settle: 0.2,
};
const BLOCK: u32 = 480;

/// A small deterministic noise source.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}

/// Silence with `noise_db` white noise, then speech-like bursts (a 150 Hz voice with
/// harmonics, four syllables a second) peaking near `voice_db`, over the same noise.
fn recording(voice_db: f32, noise_db: f32, rate: u32) -> Recording {
    let quiet = PHASES.quiet_frames(rate);
    let total = PHASES.total_frames(rate);
    let mut rng = Lcg(7);
    let (v, n) = (db(voice_db), db(noise_db));
    let samples: Vec<f32> = (0..total)
        .map(|i| {
            let noise = n * rng.next();
            if i < quiet {
                return noise;
            }
            let t = (i - quiet) as f32 / rate as f32;
            let syllable = (t * 4.0).fract();
            let env = if syllable < 0.7 {
                (std::f32::consts::PI * syllable / 0.7).sin()
            } else {
                0.0
            };
            let mut voice = 0.0;
            for h in 1..=8 {
                let f = 150.0 * h as f32;
                voice += (2.0 * std::f32::consts::PI * f * t).sin() / h as f32;
            }
            (v * env * voice / 2.0 + noise).clamp(-1.0, 1.0)
        })
        .collect();
    Recording::new(rate, vec![samples], PHASES).expect("a recording")
}

fn goals(target: f32) -> Goals {
    Goals {
        target,
        ..Goals::default()
    }
}

#[test]
fn a_quiet_room_reads_its_noise_and_speech() {
    let rec = recording(-20.0, -80.0, RATE);
    let m = measure(&rec).expect("measured");
    // Uniform white noise of peak -80 dBFS has an RMS 4.8 dB lower.
    assert!((m.noise_dbfs + 84.8).abs() < 1.0, "{m:?}");
    assert!(m.noise_lufs.is_none(), "{m:?}");
    assert!(m.speech_lufs > -40.0 && m.speech_lufs < -15.0, "{m:?}");
    assert_eq!(m.clipped, 0);
}

#[test]
fn silence_and_noise_alone_are_refused() {
    let silent = Recording::new(RATE, vec![vec![0.0; PHASES.total_frames(RATE)]], PHASES)
        .expect("a recording");
    assert_eq!(measure(&silent), Err(MeasureError::NoSound));
    let noise_only = recording(-200.0, -40.0, RATE);
    assert_eq!(measure(&noise_only), Err(MeasureError::NoSpeech));
}

#[test]
fn the_suggestion_meets_the_target_in_a_quiet_room() {
    let rec = recording(-26.0, -80.0, RATE);
    let m = measure(&rec).expect("measured");
    let s = suggest(&rec, &m, &goals(-16.0), &Current::default(), BLOCK).expect("suggested");
    assert!(
        (s.predicted.speech_lufs + 16.0).abs() < 0.6,
        "{:?}",
        s.predicted
    );
    assert!(s.predicted.true_peak <= -1.0 + 0.5, "{:?}", s.predicted);
    assert!(s.filter(Managed::NoiseSuppression).is_none());
    assert_eq!(s.off, vec![(Managed::NoiseSuppression, Reason::QuietRoom)]);
    let kinds: Vec<Managed> = s.filters.iter().map(|f| f.kind).collect();
    assert_eq!(
        kinds,
        [
            Managed::Equaliser,
            Managed::Gain,
            Managed::Compressor,
            Managed::Limiter
        ]
    );
    assert!(s.advice.is_empty());
}

#[test]
fn audible_noise_brings_noise_suppression_and_lowers_the_noise() {
    let rec = recording(0.0, -35.0, RATE);
    let m = measure(&rec).expect("measured");
    let s = suggest(&rec, &m, &goals(-16.0), &Current::default(), BLOCK).expect("suggested");
    let nr = s
        .filter(Managed::NoiseSuppression)
        .expect("noise suppression");
    assert_eq!(nr.reasons, vec![Reason::NoiseAudible]);
    assert!(
        s.predicted.noise_dbfs < m.noise_dbfs,
        "{:?} {m:?}",
        s.predicted
    );
}

#[test]
fn noise_goals_off_and_other_rates() {
    let rec = recording(-20.0, -50.0, RATE);
    let m = measure(&rec).expect("measured");
    let off = Goals {
        noise: NoiseGoal::Off,
        ..goals(-16.0)
    };
    let s = suggest(&rec, &m, &off, &Current::default(), BLOCK).expect("suggested");
    assert_eq!(s.off, vec![(Managed::NoiseSuppression, Reason::NoiseOff)]);

    let rec = recording(-20.0, -50.0, 44_100);
    let m = measure(&rec).expect("measured");
    let strong = Goals {
        noise: NoiseGoal::Strong,
        ..goals(-16.0)
    };
    let s = suggest(&rec, &m, &strong, &Current::default(), 441).expect("suggested");
    assert_eq!(
        s.off,
        vec![(Managed::NoiseSuppression, Reason::RateUnsupported)]
    );
}

#[test]
fn a_quiet_microphone_and_a_clipping_one_get_advice() {
    let rec = recording(-42.0, -90.0, RATE);
    let m = measure(&rec).expect("measured");
    let s = suggest(&rec, &m, &goals(-14.0), &Current::default(), BLOCK).expect("suggested");
    assert!(s.advice.contains(&Advice::RaiseInput), "{m:?}");

    let rec = recording(6.0, -80.0, RATE);
    let m = measure(&rec).expect("measured");
    assert!(m.clipped > 0);
    let s = suggest(&rec, &m, &goals(-14.0), &Current::default(), BLOCK).expect("suggested");
    assert!(s.advice.contains(&Advice::LowerInput));
}

#[test]
fn even_speech_compresses_harder_than_natural() {
    let rec = recording(-20.0, -80.0, RATE);
    let m = measure(&rec).expect("measured");
    let ratio = |speech| {
        let g = Goals {
            speech,
            ..goals(-16.0)
        };
        let s = suggest(&rec, &m, &g, &Current::default(), BLOCK).expect("suggested");
        let c = s.filter(Managed::Compressor).expect("compressor");
        number(Managed::Compressor, &c.values, "ratio")
    };
    assert!(ratio(SpeechGoal::Even) > ratio(SpeechGoal::Natural));
}

#[test]
fn current_settings_are_kept_and_a_sidechain_key_is_cleared() {
    let rec = recording(-20.0, -80.0, RATE);
    let m = measure(&rec).expect("measured");
    let eq = values(
        Managed::Equaliser,
        &[("high_shelf_gain", Value::Number(3.0))],
    );
    let comp = values(
        Managed::Compressor,
        &[("key_source", Value::Source(Some(9)))],
    );
    let mut current = Current::default();
    current.0[Managed::Equaliser.index()] = Some(eq);
    current.0[Managed::Compressor.index()] = Some(comp);
    let s = suggest(&rec, &m, &goals(-16.0), &current, BLOCK).expect("suggested");
    let e = s.filter(Managed::Equaliser).expect("equaliser");
    assert_eq!(
        number(Managed::Equaliser, &e.values, "high_shelf_gain"),
        3.0
    );
    let c = s.filter(Managed::Compressor).expect("compressor");
    assert!(c.reasons.contains(&Reason::KeyCleared));
    let t = ty(Managed::Compressor);
    let key = t
        .fields()
        .iter()
        .position(|f| f.key == "key_source")
        .expect("key field");
    assert_eq!(c.values.source(key), None);
}

fn ty(kind: Managed) -> &'static dyn AudioFilterType {
    registry().find(kind.type_id()).expect("registered")
}

fn values(kind: Managed, pairs: &[(&str, Value)]) -> Values {
    Values::from_pairs(ty(kind), pairs.iter().copied()).expect("valid")
}

fn number(kind: Managed, v: &Values, key: &str) -> f32 {
    let i = ty(kind)
        .fields()
        .iter()
        .position(|f| f.key == key)
        .expect("field");
    v.number(i)
}

#[test]
fn a_voice_is_not_rumble_but_a_low_hum_is() {
    let rec = recording(-20.0, -80.0, RATE);
    let m = measure(&rec).expect("measured");
    let s = suggest(&rec, &m, &goals(-16.0), &Current::default(), BLOCK).expect("suggested");
    assert_eq!(
        s.filter(Managed::Equaliser).expect("eq").reasons,
        vec![Reason::LowCut]
    );

    // A 40 Hz hum under the same voice.
    let hum: Vec<f32> = rec.channels()[0]
        .iter()
        .enumerate()
        .map(|(i, x)| {
            x + db(-30.0) * (2.0 * std::f32::consts::PI * 40.0 * i as f32 / RATE as f32).sin()
        })
        .collect();
    let rec = Recording::new(RATE, vec![hum], PHASES).expect("a recording");
    let m = measure(&rec).expect("measured");
    let s = suggest(&rec, &m, &goals(-16.0), &Current::default(), BLOCK).expect("suggested");
    assert_eq!(
        s.filter(Managed::Equaliser).expect("eq").reasons,
        vec![Reason::Rumble],
        "{m:?}"
    );
}
