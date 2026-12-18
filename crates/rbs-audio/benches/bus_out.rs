//! Cost per block of a bus out (recording spec, "Bus filter chains"; hot path: audio
//! worker, every 10 ms): a block source feeding a meter sink (the baseline), the same
//! with a bus out between them (one block copy, what every read bus pays after this
//! change), and a bus out that also meters (a bus with a chain while meters are on;
//! the mixer then skips that bus's meter, so this is a move, not an addition).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)] // Benches fail by panicking.

use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use rbs_audio::{AudioGraphConfig, BusOutNode, BusOutParams, LevelMeter, MeterSinkNode};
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

fn run(c: &mut Criterion, name: &str, middle: Option<Box<dyn Node<()>>>) {
    let config = AudioGraphConfig::default();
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
    let sink: Box<dyn Node<()>> = Box::new(MeterSinkNode::new());
    let mut g = GraphDescription::new();
    let b = active(&mut g, &block.0, AUDIO);
    let s = active(&mut g, sink.descriptor(), AUDIO);
    let m = middle
        .as_ref()
        .map(|n| active(&mut g, n.descriptor(), AUDIO));
    match m {
        Some(m) => {
            g.connect(b, "out", m, "in").unwrap();
            g.connect(m, "out", s, "in").unwrap();
        }
        None => {
            g.connect(b, "out", s, "in").unwrap();
        }
    }
    let mut lowering = Lowering::new();
    let lowered = lowering.lower(&g);
    assert!(lowered.problems.is_empty());
    let mut audio = channel::<()>(Arc::new(()), ());
    audio.0.set_audio_block_frames(config.block_frames);
    audio.0.adopt(b, Box::new(block)).unwrap();
    audio.0.adopt(s, sink).unwrap();
    if let (Some(m), Some(node)) = (m, middle) {
        audio.0.adopt(m, node).unwrap();
    }
    for part in lowered.parts.values() {
        audio.0.apply(part).unwrap();
        audio.1.swap_pending();
        audio.0.collect().unwrap().unwrap();
    }
    let cadence = config.cadence(Timestamp::ZERO);
    let mut i = 0u64;
    c.bench_function(name, |bench| {
        bench.iter(|| {
            audio.1.run_tick(Tick::of(&cadence, i));
            i += 1;
        })
    });
}

fn bus_out(c: &mut Criterion) {
    let config = AudioGraphConfig::default();
    run(c, "bus_out_block/baseline_meter_sink", None);
    let (node, _params, _) = BusOutNode::new(config.format, config.block_frames as usize);
    run(c, "bus_out_block/bus_out", Some(Box::new(node)));
    let (node, mut params, _) = BusOutNode::new(config.format, config.block_frames as usize);
    params.send(BusOutParams::with_meter(Some(Arc::new(LevelMeter::new(2)))));
    run(c, "bus_out_block/bus_out_metered", Some(Box::new(node)));
}

criterion_group!(benches, bus_out);
criterion_main!(benches);
