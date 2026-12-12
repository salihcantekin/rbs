//! Measuring a recording (ADR-0236 decision 6).

use rbs_audio::LoudnessMeter;
use rbs_core::media::AudioFormat;

use crate::{
    FLOOR_LUFS, MIN_SPEECH_LUFS, MIN_SPEECH_OVER_NOISE, MeasureError, Measured, Prediction,
    Recording, SILENT_DBFS, db_power, percentile,
};

/// The percentile of the quiet phase's windows taken as the noise: low enough to skip
/// a click or a breath, high enough not to read a lucky gap.
const NOISE_PERCENTILE: f32 = 0.2;
/// Momentary values more than this below the speech's integrated loudness are pauses
/// (the relative gate of BS.1770).
const SPEECH_GATE_LU: f32 = 10.0;
/// The low band's edge, Hz: below the fundamental of nearly every voice, so the band
/// holds rumble, hum and handling noise.
const LOW_EDGE_HZ: f32 = 60.0;
/// A sample at or above this is clipped.
const CLIP: f32 = 0.999;

/// Measures `rec` (ADR-0236 decision 6).
pub fn measure(rec: &Recording) -> Result<Measured, MeasureError> {
    let format = rec.format().ok_or(MeasureError::NoSound)?;
    let rate = rec.rate();
    if rec.frames() < rec.phases().total_frames(rate) / 2
        || rec.channels().iter().all(|c| c.iter().all(|&s| s == 0.0))
    {
        return Err(MeasureError::NoSound);
    }
    let quiet = rec.quiet();
    let speak = rec.speak();

    let window = (rate / 10).max(1) as usize;
    let mut powers: Vec<f32> = windows(&quiet, window).map(db_power).collect();
    let noise_dbfs = percentile(&mut powers, NOISE_PERCENTILE).unwrap_or(SILENT_DBFS);
    let mut noise_m: Vec<f32> = momentary_values(format, &quiet)
        .into_iter()
        .filter(|v| v.is_finite())
        .collect();
    let noise_lufs = percentile(&mut noise_m, NOISE_PERCENTILE).filter(|v| *v >= FLOOR_LUFS);

    let mut meter = LoudnessMeter::new(format);
    let momentary = feed(&mut meter, &speak, rate);
    let loud = meter.loudness();
    let speech_lufs = loud.integrated;
    let noise_ref = noise_lufs.unwrap_or(FLOOR_LUFS);
    if !speech_lufs.is_finite()
        || speech_lufs < MIN_SPEECH_LUFS
        || speech_lufs < noise_ref + MIN_SPEECH_OVER_NOISE
    {
        return Err(MeasureError::NoSpeech);
    }
    let mut gated: Vec<f32> = momentary
        .into_iter()
        .filter(|v| v.is_finite() && *v >= speech_lufs - SPEECH_GATE_LU)
        .collect();
    let low = percentile(&mut gated, 0.10).unwrap_or(speech_lufs);
    let high = percentile(&mut gated, 0.95).unwrap_or(speech_lufs);

    let clipped = rec
        .channels()
        .iter()
        .flat_map(|c| c.iter())
        .filter(|s| s.abs() >= CLIP)
        .count();
    Ok(Measured {
        noise_dbfs,
        noise_lufs,
        speech_lufs,
        true_peak: loud.true_peak,
        dynamics_lu: (high - low).max(0.0),
        speech_low_db: low_share_db(&speak, rate),
        noise_low_db: low_share_db(&quiet, rate),
        clipped: u32::try_from(clipped).unwrap_or(u32::MAX),
    })
}

/// The momentary loudness (400 ms, LUFS) after each 100 ms of `channels`, from the
/// first full window on; negative infinity for silence.
pub fn momentary_values(format: AudioFormat, channels: &[&[f32]]) -> Vec<f32> {
    let mut meter = LoudnessMeter::new(format);
    feed(&mut meter, channels, format.sample_rate.hz())
}

/// Feeds `channels` to `meter` in 100 ms steps and returns the momentary value after
/// each step once the 400 ms window is full.
fn feed(meter: &mut LoudnessMeter, channels: &[&[f32]], rate: u32) -> Vec<f32> {
    let step = (rate as usize / 10).max(1);
    let len = channels.first().map_or(0, |c| c.len());
    let mut out = Vec::with_capacity(len / step + 1);
    let mut from = 0;
    let mut steps = 0;
    while from < len {
        let to = (from + step).min(len);
        let block: Vec<&[f32]> = channels.iter().map(|c| &c[from..to]).collect();
        meter.process(&block, to - from);
        steps += 1;
        if steps >= 4 {
            out.push(meter.loudness().momentary);
        }
        from = to;
    }
    out
}

/// Mean square of each window of `window` frames, over all channels.
fn windows<'a>(channels: &'a [&'a [f32]], window: usize) -> impl Iterator<Item = f64> + 'a {
    let len = channels.first().map_or(0, |c| c.len());
    (0..len / window).map(move |w| {
        let (from, to) = (w * window, (w + 1) * window);
        mean_square(channels.iter().map(|c| &c[from..to]))
    })
}

fn mean_square<'a>(channels: impl Iterator<Item = &'a [f32]>) -> f64 {
    let (mut sum, mut n) = (0.0f64, 0usize);
    for c in channels {
        sum += c.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>();
        n += c.len();
    }
    if n == 0 { 0.0 } else { sum / n as f64 }
}

/// Energy below [`LOW_EDGE_HZ`] over all energy, dB; [`SILENT_DBFS`] for silence.
fn low_share_db(channels: &[&[f32]], rate: u32) -> f32 {
    let total = mean_square(channels.iter().copied());
    if total <= 0.0 {
        return SILENT_DBFS;
    }
    let mut low = 0.0f64;
    let mut n = 0usize;
    for c in channels {
        // Two sections: 24 dB per octave, so a 100 Hz voice adds little.
        let (mut a, mut b) = (
            LowPass::new(LOW_EDGE_HZ, rate),
            LowPass::new(LOW_EDGE_HZ, rate),
        );
        for &s in *c {
            let y = f64::from(b.run(a.run(s)));
            low += y * y;
        }
        n += c.len();
    }
    db_power(low / n.max(1) as f64 / total)
}

/// A second-order Butterworth low pass (RBJ cookbook).
struct LowPass {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl LowPass {
    fn new(edge: f32, rate: u32) -> Self {
        let w = 2.0 * std::f64::consts::PI * f64::from(edge) / f64::from(rate.max(1));
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let b1 = (1.0 - cos) / a0;
        Self {
            b: [b1 / 2.0, b1, b1 / 2.0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    fn run(&mut self, s: f32) -> f32 {
        let x = f64::from(s);
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y as f32
    }
}

/// The speech loudness and true peak of the speak phase and the noise of the quiet
/// phase of a recording that went through a chain (the prediction, ADR-0236 decision
/// 8).
pub(crate) fn level(rec: &Recording) -> Prediction {
    let Some(format) = rec.format() else {
        return Prediction {
            speech_lufs: f32::NEG_INFINITY,
            true_peak: f32::NEG_INFINITY,
            noise_dbfs: SILENT_DBFS,
        };
    };
    let window = (rec.rate() / 10).max(1) as usize;
    let quiet = rec.quiet();
    let mut powers: Vec<f32> = windows(&quiet, window).map(db_power).collect();
    let mut meter = LoudnessMeter::new(format);
    let speak = rec.speak();
    let frames = speak.first().map_or(0, |c| c.len());
    meter.process(&speak, frames);
    let loud = meter.loudness();
    Prediction {
        speech_lufs: loud.integrated,
        true_peak: loud.true_peak,
        noise_dbfs: percentile(&mut powers, NOISE_PERCENTILE).unwrap_or(SILENT_DBFS),
    }
}
