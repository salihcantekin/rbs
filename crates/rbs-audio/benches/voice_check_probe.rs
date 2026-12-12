//! Cost per block of the voice check probe (ADR-0236, hot path: audio worker, every
//! 10 ms, only while a voice check records): a block source feeding a meter sink (the
//! baseline: a node that does nothing) and the same source feeding a probe that records
//! every block, on one partition. The difference is the probe's `process`. Each run is
//! one check's 1350 blocks into a fresh probe, so every measured block is written, never
//! dropped. Plain timing (no criterion): a probe fills up, so it cannot be iterated
//! without bound.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)] // Benches fail by panicking.

use std::sync::Arc;

use rbs_audio::{AudioGraphConfig, MeterSinkNode, VoiceCheckProbeNode};
use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::AudioFormat;
use rbs_core::time::Timestamp;
use rbs_graph::description::{GraphDescription, NodeId, PartitionId};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::partition::Lowering;
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, Tick, channel};

const AUDIO: PartitionId = PartitionId(10);

/// Writes a pre-filled stereo block.
struct Block(NodeDescriptor, [Vec<f32>; 2]);

impl Node<()> for Block {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.0
    }
    fn prepare(&mut self, _: &mut PrepareCtx<'_, ()>) -> Result<(), NodeError> {
        Ok(())
    }
    fn release(&mut self, _: &mut PrepareCtx<'_, ()>) {}
    fn process(&mut self, ctx: &mut ProcessCtx<'_, ()>) -> Result<(), NodeError> {
        let time = ctx.tick().time;
        let frames = self.1[0].len();
        let mut out = ctx.outputs().audio(0)?;
        for (c, dst) in out.channels_mut(2).enumerate() {
            dst[..frames].copy_from_slice(&self.1[c]);
        }
        out.commit(AudioFormat::STEREO_48K, time, frames)?;
        Ok(())
    }
}

fn active(g: &mut GraphDescription, d: &NodeDescriptor, p: PartitionId) -> NodeId {
    let id = g.add_node(Arc::new(d.clone())).unwrap();
    g.set_state(id, Lifecycle::Standby).unwrap();
    g.set_state(id, Lifecycle::Active).unwrap();
    g.set_partition(id, p).unwrap();
    id
}

/// Blocks of one check: 13.5 s of 10 ms blocks.
const CHECK_BLOCKS: u64 = 1_350;
/// Checks measured.
const RUNS: u32 = 30;

/// The mean time per block over `RUNS` fresh graphs of `CHECK_BLOCKS` blocks each.
fn run(name: &str, probe: bool) {
    let mut total = std::time::Duration::ZERO;
    for _ in 0..RUNS {
        total += blocks(probe, CHECK_BLOCKS);
    }
    let per_block = total.as_nanos() as f64 / f64::from(RUNS) / CHECK_BLOCKS as f64;
    println!("{name}: {per_block:.0} ns per block");
}

/// Runs `n` blocks on a fresh graph; the time they took.
fn blocks(probe: bool, n: u64) -> std::time::Duration {
    let config = AudioGraphConfig::default();
    let sink: Box<dyn Node<()>> = if probe {
        let frames = (CHECK_BLOCKS as usize + 1) * config.block_frames as usize;
        Box::new(VoiceCheckProbeNode::new(config, frames).0)
    } else {
        Box::new(MeterSinkNode::new())
    };
    let frames = config.block_frames as usize;
    let tone: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
    let block = Block(
        NodeDescriptor::new(
            NodeTypeId::new("org.rbs.bench.block"),
            NodeKind::Source,
            vec![],
            vec![Pin::one("out", LinkKind::Audio)],
        ),
        [tone.clone(), tone],
    );
    let mut g = GraphDescription::new();
    let b = active(&mut g, &block.0, AUDIO);
    let s = active(&mut g, sink.descriptor(), AUDIO);
    g.connect(b, "out", s, "in").unwrap();
    let mut lowering = Lowering::new();
    let lowered = lowering.lower(&g);
    assert!(lowered.problems.is_empty());
    let mut audio = channel::<()>(Arc::new(()), ());
    audio.0.set_audio_block_frames(config.block_frames);
    audio.0.adopt(b, Box::new(block)).unwrap();
    audio.0.adopt(s, sink).unwrap();
    for part in lowered.parts.values() {
        audio.0.apply(part).unwrap();
        audio.1.swap_pending();
        audio.0.collect().unwrap().unwrap();
    }
    let cadence = config.cadence(Timestamp::ZERO);
    let began = std::time::Instant::now();
    for i in 0..n {
        audio.1.run_tick(Tick::of(&cadence, i));
    }
    began.elapsed()
}

fn main() {
    // Twice, so the second pair runs warm.
    for _ in 0..2 {
        run("voice_check_probe_block/baseline_meter_sink", false);
        run("voice_check_probe_block/probe", true);
    }
}
