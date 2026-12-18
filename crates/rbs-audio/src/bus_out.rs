//! The bus out: the stable last node of one mixer bus (ADR-0097 decision 6, ADR-0092
//! decision 2; recording spec "Bus filter chains", audio graph spec "Bus out").
//!
//! Every reader of a bus links its bus out, never the mixer pin or a filter, so a
//! chain edit upstream relinks only nodes inside the audio partition and never replaces
//! a reader's cross-partition queue. It copies its input to its output and, while it is
//! given a meter, records each channel's peak and power into it (the bus's meter after
//! its filters).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rbs_core::media::AudioFormat;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::param::{ParamReceiver, ParamSender, channel};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, Runtime};

use crate::meter::LevelMeter;

/// Node type id of [`BusOutNode`].
pub const BUS_OUT_NODE_TYPE: &str = "org.rbs.audio.bus-out";

/// The descriptor of bus outs: kind `AudioFilter`, audio input "in", audio output "out".
pub fn bus_out_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(BUS_OUT_NODE_TYPE),
        NodeKind::AudioFilter,
        vec![Pin::one("in", LinkKind::Audio)],
        vec![Pin::one("out", LinkKind::Audio)],
    )
}

/// What a bus out is told while it runs (latest wins, ADR-0023).
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct BusOutParams {
    /// The meter it fills: the bus's meter while the bus has filters and meters are
    /// on; `None` otherwise (the mixer meters a bus without filters).
    pub meter: Option<Arc<LevelMeter>>,
}

impl BusOutParams {
    /// Parameters that fill `meter`, or nothing.
    pub fn with_meter(meter: Option<Arc<LevelMeter>>) -> Self {
        Self { meter }
    }
}

/// What a bus out shares with the control thread.
#[derive(Debug, Default)]
pub struct BusOutStats {
    invalid_inputs: AtomicU64,
}

impl BusOutStats {
    /// Input blocks dropped because their format or length was not the graph's.
    pub fn invalid_inputs(&self) -> u64 {
        self.invalid_inputs.load(Ordering::Relaxed)
    }
}

/// The peak magnitude and the sum of squares of `samples`, in eight independent lanes so
/// the compiler can vectorise the loop (one chain of float adds cannot be reordered).
fn peak_and_sum_sq(samples: &[f32]) -> (f32, f32) {
    const LANES: usize = 8;
    let mut peak = [0.0f32; LANES];
    let mut sum = [0.0f32; LANES];
    let mut chunks = samples.chunks_exact(LANES);
    for chunk in &mut chunks {
        for i in 0..LANES {
            peak[i] = peak[i].max(chunk[i].abs());
            sum[i] += chunk[i] * chunk[i];
        }
    }
    for (i, &s) in chunks.remainder().iter().enumerate() {
        peak[i] = peak[i].max(s.abs());
        sum[i] += s * s;
    }
    (peak.iter().fold(0.0f32, |a, &b| a.max(b)), sum.iter().sum())
}

/// The stable last node of one bus. See the module docs.
pub struct BusOutNode {
    desc: NodeDescriptor,
    format: AudioFormat,
    frames: usize,
    params: ParamReceiver<BusOutParams>,
    stats: Arc<BusOutStats>,
}

impl BusOutNode {
    /// A bus out for blocks of `frames` frames in `format`, with its parameter sender and
    /// stats.
    pub fn new(
        format: AudioFormat,
        frames: usize,
    ) -> (Self, ParamSender<BusOutParams>, Arc<BusOutStats>) {
        let (tx, rx) = channel(BusOutParams::default());
        let stats = Arc::new(BusOutStats::default());
        let node = Self {
            desc: bus_out_descriptor(),
            format,
            frames,
            params: rx,
            stats: Arc::clone(&stats),
        };
        (node, tx, stats)
    }
}

impl<X: Runtime> Node<X> for BusOutNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }

    fn prepare(&mut self, _ctx: &mut PrepareCtx<'_, X>) -> Result<(), NodeError> {
        Ok(())
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, X>) -> Result<(), NodeError> {
        // Latest parameters; one relaxed load when nothing is pending.
        let _ = self.params.update();
        let Some(block) = ctx.inputs().audio(0, 0) else {
            // No input block: publish nothing. An encoder's queue reader fills the
            // missing time with silence (audio graph spec, "Audio queue").
            return Ok(());
        };
        if block.format() != self.format || block.frames() != self.frames {
            self.stats.invalid_inputs.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        if let Some(meter) = self.params.get().meter.as_deref() {
            let n = self.format.channels.channels().min(meter.channels());
            for c in 0..n {
                let Some(samples) = block.channel(c) else {
                    continue;
                };
                let samples = &samples[..self.frames.min(samples.len())];
                let (peak, sum_sq) = peak_and_sum_sq(samples);
                meter.record_block(c, peak, sum_sq, samples.len() as u32);
            }
        }
        let mut out = ctx.outputs().audio(0)?;
        out.write(&block)?;
        Ok(())
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, X>) {}
}
