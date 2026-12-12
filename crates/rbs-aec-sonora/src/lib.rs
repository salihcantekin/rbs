//! Echo canceller adapter on `sonora`, a pure-Rust port of WebRTC's AEC3 (ADR-0207).
//!
//! Only the echo canceller is switched on: no noise suppression, no gain control, no
//! high-pass filter (the microphone's own filter chain does those, ADR-0130). One
//! `sonora::AudioProcessing` is made in [`SonoraAecFactory::create`] and owns all its
//! buffers; the block path hands it slices and touches no allocator (checked by a test).
//! The library's own frame path is not ours and has `unwrap`, `assert!` and `unsafe`
//! SIMD in it. Rule 8 is met at this boundary: each call runs under `catch_unwind` (no
//! cost when nothing panics), a panic poisons the canceller, and a poisoned canceller
//! copies the microphone to the output and returns [`AecError::Adapter`], so the audio
//! thread never unwinds and the microphone is never silenced.

#![forbid(unsafe_code)]

use rbs_aec::{AecError, AecSettings, AecStats, EchoCanceller, EchoCancellerFactory, check_block};
use std::panic::{AssertUnwindSafe, catch_unwind};

use sonora::config::EchoCanceller as SonoraAec;
use sonora::{AudioProcessing, Config, StreamConfig};

/// The type id of this adapter.
pub const TYPE_ID: &str = "org.rbs.aec.webrtc";

/// Makes cancellers on sonora's AEC3.
#[derive(Debug, Default, Clone, Copy)]
pub struct SonoraAecFactory;

impl EchoCancellerFactory for SonoraAecFactory {
    fn type_id(&self) -> &'static str {
        TYPE_ID
    }

    fn create(&self, settings: &AecSettings) -> Result<Box<dyn EchoCanceller>, AecError> {
        settings.check()?;
        let stream = StreamConfig::new(settings.sample_rate_hz, 1);
        let config = Config {
            echo_canceller: Some(SonoraAec::default()),
            ..Default::default()
        };
        let apm = AudioProcessing::builder()
            .config(config)
            .capture_config(stream)
            .render_config(stream)
            .build();
        let n = settings.block_len();
        Ok(Box::new(SonoraAecCanceller {
            settings: *settings,
            apm,
            // The library writes the (unmodified) render block to an output; keep one
            // buffer for it so no block allocates.
            reference_out: vec![0.0; n],
            poisoned: false,
        }))
    }
}

struct SonoraAecCanceller {
    settings: AecSettings,
    apm: AudioProcessing,
    reference_out: Vec<f32>,
    /// Set when the library panicked; the canceller then only passes audio through.
    poisoned: bool,
}

fn poisoned() -> AecError {
    AecError::Adapter("the echo canceller library panicked; passing audio through".to_string())
}

fn adapter(e: impl std::fmt::Debug) -> AecError {
    AecError::Adapter(format!("{e:?}"))
}

impl EchoCanceller for SonoraAecCanceller {
    fn settings(&self) -> AecSettings {
        self.settings
    }

    fn analyze_reference(&mut self, reference: &[f32]) -> Result<(), AecError> {
        check_block(&self.settings, reference, None)?;
        if self.poisoned {
            return Err(poisoned());
        }
        let (apm, sink) = (&mut self.apm, self.reference_out.as_mut_slice());
        match catch_unwind(AssertUnwindSafe(|| {
            apm.process_render_f32(&[reference], &mut [sink])
        })) {
            Ok(result) => result.map_err(adapter),
            Err(_) => {
                self.poisoned = true;
                Err(poisoned())
            }
        }
    }

    fn cancel(&mut self, mic: &[f32], out: &mut [f32]) -> Result<(), AecError> {
        check_block(&self.settings, mic, Some(out))?;
        if self.poisoned {
            out.copy_from_slice(mic);
            return Err(poisoned());
        }
        let apm = &mut self.apm;
        match catch_unwind(AssertUnwindSafe(|| {
            apm.process_capture_f32(&[mic], &mut [&mut *out])
        })) {
            Ok(result) => result.map_err(adapter),
            Err(_) => {
                self.poisoned = true;
                out.copy_from_slice(mic);
                Err(poisoned())
            }
        }
    }

    fn latency_samples(&self) -> u32 {
        // Measured with an impulse: 436 samples at 48 kHz, scaled to the rate.
        436 * self.settings.sample_rate_hz / 48_000
    }

    fn stats(&self) -> AecStats {
        let s = self.apm.statistics();
        AecStats::new(
            s.echo_return_loss_enhancement,
            s.delay_median_ms,
            s.residual_echo_likelihood,
        )
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
impl SonoraAecCanceller {
    fn poison_for_test(&mut self) {
        self.poisoned = true;
    }
}
