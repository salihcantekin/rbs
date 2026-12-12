//! Echo canceller port (ADR-0207, spec `docs/specs/echo-canceller-port.md`).
//!
//! A guest on speakers hears the host's return sound (ADR-0206), and their microphone
//! picks it up again. An [`EchoCanceller`] removes that echo from the microphone signal,
//! using the return playback as its reference. The port knows no library (principle
//! P1): adapters such as `rbs-aec-sonora` implement [`EchoCancellerFactory`].
//!
//! Audio is mono `f32` in `-1.0..=1.0`, in blocks of exactly 10 ms
//! ([`block_len`]). [`EchoCanceller::analyze_reference`] and
//! [`EchoCanceller::cancel`] never allocate, block or panic (rule 5, rule 8).

#![forbid(unsafe_code)]

use std::fmt;

#[cfg(feature = "conformance")]
pub mod conformance;

/// Sample rates a canceller must accept.
pub const SUPPORTED_RATES: [u32; 3] = [16_000, 32_000, 48_000];

/// Samples in one 10 ms block at `sample_rate_hz`.
pub const fn block_len(sample_rate_hz: u32) -> usize {
    (sample_rate_hz / 100) as usize
}

/// Settings of one canceller. Mono: a stereo microphone is mixed down upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct AecSettings {
    /// One of [`SUPPORTED_RATES`].
    pub sample_rate_hz: u32,
}

impl AecSettings {
    /// Settings at `sample_rate_hz`.
    pub const fn new(sample_rate_hz: u32) -> Self {
        Self { sample_rate_hz }
    }

    /// Samples in one block.
    pub const fn block_len(&self) -> usize {
        block_len(self.sample_rate_hz)
    }

    /// Checks the rate.
    pub fn check(&self) -> Result<(), AecError> {
        if SUPPORTED_RATES.contains(&self.sample_rate_hz) {
            Ok(())
        } else {
            Err(AecError::UnsupportedRate(self.sample_rate_hz))
        }
    }
}

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AecError {
    /// The sample rate is not in [`SUPPORTED_RATES`].
    UnsupportedRate(u32),
    /// A slice was not exactly one block long.
    BadBlock {
        /// Samples expected.
        expected: usize,
        /// Samples given.
        got: usize,
    },
    /// The adapter failed; the text is for the log, never for a decision.
    Adapter(String),
}

impl fmt::Display for AecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedRate(r) => write!(f, "unsupported sample rate {r} Hz"),
            Self::BadBlock { expected, got } => {
                write!(f, "block of {got} samples, expected {expected}")
            }
            Self::Adapter(why) => write!(f, "echo canceller failed: {why}"),
        }
    }
}

impl std::error::Error for AecError {}

/// What the canceller measured, read on a cold thread.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct AecStats {
    /// Echo return loss enhancement in dB, when known.
    pub erle_db: Option<f64>,
    /// Delay between reference and echo in milliseconds, when known.
    pub delay_ms: Option<i32>,
    /// Likelihood in `0.0..=1.0` that echo is left in the output, when known.
    pub residual_echo_likelihood: Option<f64>,
}

impl AecStats {
    /// All three measurements.
    pub const fn new(
        erle_db: Option<f64>,
        delay_ms: Option<i32>,
        residual_echo_likelihood: Option<f64>,
    ) -> Self {
        Self {
            erle_db,
            delay_ms,
            residual_echo_likelihood,
        }
    }
}

/// One canceller for one microphone. Made on a cold thread, then used on the audio
/// thread from `Node::process`.
pub trait EchoCanceller: Send {
    /// The settings it was made with.
    fn settings(&self) -> AecSettings;

    /// Gives the canceller one block of what was played (the reference), before or with
    /// the microphone block that hears it. Real time: no allocation, lock or panic.
    fn analyze_reference(&mut self, reference: &[f32]) -> Result<(), AecError>;

    /// Removes the echo from one microphone block into `out` (same length). Real time:
    /// no allocation, lock or panic.
    fn cancel(&mut self, mic: &[f32], out: &mut [f32]) -> Result<(), AecError>;

    /// How many samples later the cleaned microphone is than the microphone, fixed for
    /// the life of the canceller (the filter reports it, ADR-0130 decision 2).
    fn latency_samples(&self) -> u32 {
        0
    }

    /// Measurements; may allocate, call from a cold thread only.
    fn stats(&self) -> AecStats;
}

/// A type of canceller (ADR-0162 registry style), such as `org.rbs.aec.webrtc`.
pub trait EchoCancellerFactory: Send + Sync {
    /// The type id.
    fn type_id(&self) -> &'static str;
    /// Makes a canceller; allocates, so call from a cold thread.
    fn create(&self, settings: &AecSettings) -> Result<Box<dyn EchoCanceller>, AecError>;
}

/// Checks both slices are one block of `settings`.
pub fn check_block(settings: &AecSettings, a: &[f32], b: Option<&[f32]>) -> Result<(), AecError> {
    let expected = settings.block_len();
    for s in std::iter::once(a).chain(b) {
        if s.len() != expected {
            return Err(AecError::BadBlock {
                expected,
                got: s.len(),
            });
        }
    }
    Ok(())
}
