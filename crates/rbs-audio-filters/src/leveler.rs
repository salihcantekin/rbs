//! Leveler: a slow gain ride toward a loudness target (ADR-0092 decisions 5 and 6, as
//! changed by ADR-0271: the leveler carries its own target and has no ceiling; a
//! Limiter after it guarantees the peaks). No latency.
//!
//! The leveler measures its own input with a BS.1770 short-term estimate: K-weighting
//! per channel, the mean square over 100 ms steps, the mean of the last 30 steps (3 s).
//! Once per step it compares that loudness with the target. The error is smoothed with
//! the *Speed* time constant, and the gain moves toward the smoothed value no faster than
//! the *Speed* slew limit, between *Max reduction* and *Max boost*. While the momentary
//! loudness (400 ms) is below the *Gate*, the smoothed value holds, so silence and room
//! noise are not pumped up (the gain still finishes its slew toward it). Within a step the gain
//! moves linearly in dB, sample by sample (a constant ratio per sample), so there are no
//! steps and no clicks.

use std::sync::Arc;

use rbs_core::media::MAX_CHANNELS;
use rbs_graph::node::NodeTypeId;
use rbs_params::{Field, ParamError, Values};

use crate::{AudioDsp, AudioFilterType, DspSetup, FilterMeter, amp_to_db, clean, db_to_amp};

/// Type id of [`Leveler`].
pub const LEVELER: &str = "org.rbs.audio-filter.leveler";

/// Steps per second of the loudness estimate (100 ms, BS.1770).
const STEPS_PER_SECOND: u32 = 10;
/// Steps of the short-term window (3 s).
const SHORT_TERM_STEPS: usize = 30;
/// Steps of the momentary window (400 ms), which the gate reads.
const MOMENTARY_STEPS: usize = 4;

const TARGET: usize = 0;
const MAX_BOOST: usize = 1;
const MAX_REDUCTION: usize = 2;
const SPEED: usize = 3;
const GATE: usize = 4;

static SPEEDS: [(&str, &str); 3] = [("slow", "Slow"), ("medium", "Medium"), ("fast", "Fast")];

static FIELDS: [Field; 5] = [
    Field::number("target", "Target", -40.0, -5.0, -14.0, 0.5, "LUFS")
        .with_help("The loudness the leveler rides toward: −14 for streaming, −16 for podcasts."),
    Field::number("max_boost", "Max boost", 0.0, 20.0, 0.0, 0.5, "dB").with_help(
        "The most it raises a quiet passage. Put a Limiter after it when you raise this.",
    ),
    Field::number("max_reduction", "Max reduction", 0.0, 30.0, 12.0, 0.5, "dB")
        .with_help("The most it lowers a loud passage."),
    Field::choice("speed", "Speed", &SPEEDS, "slow").with_help(
        "How fast the level follows: Slow 10 s and 1 dB/s, Medium 3 s and 3 dB/s, Fast 1 s and 6 dB/s.",
    ),
    Field::number("gate", "Gate", -70.0, -20.0, -50.0, 1.0, "LUFS")
        .with_help("Below this the leveler holds its gain, so silence is not raised."),
];

/// The *Speed* presets: the smoothing time constant (s) and the slew limit (dB/s).
fn speed(choice: u8) -> (f32, f32) {
    match choice {
        1 => (3.0, 3.0),
        2 => (1.0, 6.0),
        _ => (10.0, 1.0),
    }
}

/// The Leveler filter type.
#[derive(Debug, Clone, Copy, Default)]
pub struct Leveler;

impl AudioFilterType for Leveler {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new(LEVELER)
    }
    fn name(&self) -> &str {
        "Leveler"
    }
    fn fields(&self) -> &[Field] {
        &FIELDS
    }
    fn make(&self, setup: DspSetup, values: &Values) -> Result<Box<dyn AudioDsp>, ParamError> {
        Ok(Box::new(LevelerDsp::new(setup, values)))
    }
}

/// One second-order section of the K-weighting, `a0` normalised to 1.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

/// The two K-weighting stages of BS.1770-4 for `rate` Hz, from their analogue
/// prototypes by the bilinear transform with prewarping (the same derivation and
/// constants as the loudness meter in `rbs-audio`, which this crate may not depend on,
/// ADR-0082 decision 3; a test checks the published 48 kHz coefficients).
fn k_weighting(rate: f64) -> [Biquad; 2] {
    const SHELF_F0: f64 = 1_681.974_450_955_533;
    const SHELF_GAIN_DB: f64 = 3.999_843_853_973_347;
    const SHELF_Q: f64 = 0.707_175_236_955_419_6;
    const HIGH_PASS_F0: f64 = 38.135_470_876_024_44;
    const HIGH_PASS_Q: f64 = 0.500_327_037_323_877_3;
    let k = (std::f64::consts::PI * SHELF_F0 / rate).tan();
    let vh = 10f64.powf(SHELF_GAIN_DB / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / SHELF_Q + k * k;
    let shelf = Biquad {
        b0: ((vh + vb * k / SHELF_Q + k * k) / a0) as f32,
        b1: (2.0 * (k * k - vh) / a0) as f32,
        b2: ((vh - vb * k / SHELF_Q + k * k) / a0) as f32,
        a1: (2.0 * (k * k - 1.0) / a0) as f32,
        a2: ((1.0 - k / SHELF_Q + k * k) / a0) as f32,
    };
    let k = (std::f64::consts::PI * HIGH_PASS_F0 / rate).tan();
    let a0 = 1.0 + k / HIGH_PASS_Q + k * k;
    let high_pass = Biquad {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: (2.0 * (k * k - 1.0) / a0) as f32,
        a2: ((1.0 - k / HIGH_PASS_Q + k * k) / a0) as f32,
    };
    [shelf, high_pass]
}

/// The state of both stages for one channel (transposed direct form II).
#[derive(Debug, Clone, Copy, Default)]
struct KState {
    s: [[f32; 2]; 2],
}

impl KState {
    /// Filters `x` and returns the sum of squares of the K-weighted signal. A sample
    /// that is not finite counts as silence.
    fn sum_squares(&mut self, f: &[Biquad; 2], x: &[f32]) -> f64 {
        let [p, q] = f;
        let [mut s0, mut s1] = self.s[0];
        let [mut t0, mut t1] = self.s[1];
        let mut acc = 0.0f64;
        for &v in x {
            let v = if v.is_finite() { v } else { 0.0 };
            let y = p.b0 * v + s0;
            s0 = p.b1 * v - p.a1 * y + s1;
            s1 = p.b2 * v - p.a2 * y;
            let z = q.b0 * y + t0;
            t0 = q.b1 * y - q.a1 * z + t1;
            t1 = q.b2 * y - q.a2 * z;
            let z = f64::from(z);
            acc += z * z;
        }
        let flush = |v: f32| if v.abs() < 1.0e-30 { 0.0 } else { v };
        self.s = [[flush(s0), flush(s1)], [flush(t0), flush(t1)]];
        // A huge input can overflow the state; NaN would latch, so start again.
        if !self.s.iter().flatten().all(|v| v.is_finite()) || !acc.is_finite() {
            self.s = [[0.0; 2]; 2];
            return 0.0;
        }
        acc
    }
}

/// LUFS of a mean square.
fn lufs(energy: f64) -> f32 {
    if energy > 0.0 {
        (-0.691 + 10.0 * energy.log10()) as f32
    } else {
        f32::NEG_INFINITY
    }
}

/// The leveler DSP.
#[derive(Debug)]
pub struct LevelerDsp {
    /// Frames per 100 ms step.
    step_frames: usize,
    filter: [Biquad; 2],
    k: Vec<KState>,
    /// Frames of the current step so far, and their summed K-weighted squares.
    in_step: usize,
    step_sum: f64,
    /// The mean square of the last [`SHORT_TERM_STEPS`] steps, a ring; `filled` of them
    /// hold data.
    steps: [f64; SHORT_TERM_STEPS],
    pos: usize,
    filled: usize,
    target: f32,
    max_boost: f32,
    max_reduction: f32,
    gate: f32,
    /// Per step: the smoothing factor and the largest gain change (dB).
    smooth: f32,
    slew_step: f32,
    /// The smoothed gain the leveler wants (dB).
    wanted: f32,
    /// The gain reached at the end of the current step (dB), and where it started.
    gain_to: f32,
    gain_from: f32,
    /// The applied gain as an amplitude and its ratio per sample within the step, in
    /// f64 so a step of thousands of products does not drift.
    amp: f64,
    ratio: f64,
    /// The last short-term loudness (LUFS), for the meter.
    short_term: f32,
    meter: Arc<FilterMeter>,
}

impl LevelerDsp {
    /// A leveler with `values` for `setup`, at 0 dB with no history.
    pub fn new(setup: DspSetup, values: &Values) -> Self {
        let rate = setup.format.sample_rate.hz().max(1);
        let channels = setup.format.channels.channels().clamp(1, MAX_CHANNELS);
        let step_frames = (rate / STEPS_PER_SECOND).max(1) as usize;
        let mut dsp = Self {
            step_frames,
            filter: k_weighting(f64::from(rate)),
            k: vec![KState::default(); channels],
            in_step: 0,
            step_sum: 0.0,
            steps: [0.0; SHORT_TERM_STEPS],
            pos: 0,
            filled: 0,
            target: -14.0,
            max_boost: 0.0,
            max_reduction: 12.0,
            gate: -50.0,
            smooth: 0.0,
            slew_step: 0.0,
            wanted: 0.0,
            gain_to: 0.0,
            gain_from: 0.0,
            amp: 1.0,
            ratio: 1.0,
            short_term: f32::NEG_INFINITY,
            meter: Arc::new(FilterMeter::default()),
        };
        dsp.set(values);
        dsp
    }

    /// The gain in dB at the end of the current step (positive: a boost).
    pub fn gain_db(&self) -> f32 {
        self.gain_to
    }

    /// The last short-term loudness of the input, LUFS (`-inf` before any sound).
    pub fn short_term(&self) -> f32 {
        self.short_term
    }

    /// The end of a step: its mean square joins the short-term window, and the gain
    /// for the next step is chosen.
    fn end_step(&mut self) {
        let mean = self.step_sum / (self.step_frames as f64);
        self.steps[self.pos] = mean;
        self.pos = (self.pos + 1) % SHORT_TERM_STEPS;
        self.filled = (self.filled + 1).min(SHORT_TERM_STEPS);
        self.in_step = 0;
        self.step_sum = 0.0;
        let energy = self.steps[..self.filled].iter().sum::<f64>() / self.filled as f64;
        self.short_term = lufs(energy);
        // The gate reads the momentary loudness (the last 400 ms), so the gain does not
        // swell while the 3 s window falls after the programme stops.
        let recent = self.filled.min(MOMENTARY_STEPS);
        let momentary = (1..=recent)
            .map(|back| self.steps[(self.pos + SHORT_TERM_STEPS - back) % SHORT_TERM_STEPS])
            .sum::<f64>()
            / recent as f64;
        self.gain_from = self.gain_to;
        // The amplitude reached exactly, so the per-sample ratio never drifts.
        self.amp = 10f64.powf(f64::from(self.gain_from) / 20.0);
        if lufs(momentary) >= self.gate {
            let error = (self.target - self.short_term).clamp(-self.max_reduction, self.max_boost);
            self.wanted += (error - self.wanted) * self.smooth;
        }
        let wanted = self.wanted.clamp(-self.max_reduction, self.max_boost);
        let step = (wanted - self.gain_from).clamp(-self.slew_step, self.slew_step);
        self.gain_to = self.gain_from + step;
        self.ratio = 10f64.powf(f64::from(step) / 20.0 / self.step_frames as f64);
    }
}

impl AudioDsp for LevelerDsp {
    fn set(&mut self, values: &Values) {
        self.target = values.number(TARGET).clamp(-40.0, -5.0);
        self.max_boost = values.number(MAX_BOOST).clamp(0.0, 20.0);
        self.max_reduction = values.number(MAX_REDUCTION).clamp(0.0, 30.0);
        self.gate = values.number(GATE).clamp(-70.0, -20.0);
        let (tau, slew) = speed(values.choice(SPEED));
        let step_s = 1.0 / STEPS_PER_SECOND as f32;
        self.smooth = 1.0 - (-step_s / tau).exp();
        self.slew_step = slew * step_s;
    }

    fn reset(&mut self) {
        self.k.fill(KState::default());
        self.in_step = 0;
        self.step_sum = 0.0;
        self.steps = [0.0; SHORT_TERM_STEPS];
        self.pos = 0;
        self.filled = 0;
        self.wanted = 0.0;
        self.gain_to = 0.0;
        self.gain_from = 0.0;
        self.amp = 1.0;
        self.ratio = 1.0;
        self.short_term = f32::NEG_INFINITY;
        self.meter.store(crate::FLOOR_DB, 0.0);
    }

    fn process(&mut self, channels: &mut [&mut [f32]], frames: usize) {
        let mut peak = 0.0f32;
        let mut start = 0;
        while start < frames {
            let end = (start + self.step_frames - self.in_step).min(frames);
            // Measure the input, then apply the gain ramp to the same frames.
            for (ch, k) in channels.iter().zip(self.k.iter_mut()) {
                let part = ch.get(start..end.min(ch.len())).unwrap_or(&[]);
                self.step_sum += k.sum_squares(&self.filter, part);
                peak = part
                    .iter()
                    .fold(peak, |m, x| if x.is_finite() { m.max(x.abs()) } else { m });
            }
            let (amp, ratio) = (self.amp, self.ratio);
            for ch in channels.iter_mut() {
                let len = ch.len();
                let part = ch.get_mut(start..end.min(len)).unwrap_or(&mut []);
                let mut a = amp;
                for x in part.iter_mut() {
                    a *= ratio;
                    *x = clean(*x * a as f32);
                }
            }
            // The ramp advances by the frames of the part, whatever a channel held.
            self.amp = amp * ratio.powi((end - start) as i32);
            self.in_step += end - start;
            if self.in_step >= self.step_frames {
                self.end_step();
            }
            start = end;
        }
        // The meter's "reduction" is the gain's negative: below 0 is a boost.
        self.meter.store(amp_to_db(peak), -self.gain_to);
    }

    fn meter(&self) -> Option<Arc<FilterMeter>> {
        Some(Arc::clone(&self.meter))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k_weighting_matches_the_published_48k_coefficients() {
        let [shelf, hp] = k_weighting(48_000.0);
        let close = |a: f32, b: f64| (f64::from(a) - b).abs() < 1.0e-6;
        assert!(close(shelf.b0, 1.535_124_859_586_97));
        assert!(close(shelf.b1, -2.691_696_189_406_38));
        assert!(close(shelf.b2, 1.198_392_810_852_85));
        assert!(close(shelf.a1, -1.690_659_293_182_41));
        assert!(close(shelf.a2, 0.732_480_774_215_85));
        assert!(close(hp.a1, -1.990_047_454_833_98));
        assert!(close(hp.a2, 0.990_072_250_366_21));
    }
}
