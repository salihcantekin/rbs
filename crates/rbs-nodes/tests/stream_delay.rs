//! The output node's stream delay stage (ADR-0250 decisions 3, 4 and 8): a delayed
//! output writes each packet one delay after its time, and a safe cut drops what is
//! queued and sends the join keyframe at once. Ticks are driven by hand (60 per
//! second of tick time), no clock and no sleep.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

mod support;

use std::sync::Arc;
use std::time::Duration;

use rbs_core::media::{
    BitstreamFormat, Bytes, CodecId, EncodedPacket, StreamDescriptor, StreamParams,
};
use rbs_core::time::Timestamp;
use rbs_core::timing::FrameRate;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx};
use rbs_nodes::OutputNode;
use rbs_nodes::delay::{DelayLimits, DelayMode};
use rbs_nodes::output_delay::{DelayHandle, PacketDelay};
use rbs_transport::{TransportConfig, TransportInput};
use support::{FakeTransportFactory, Got, Rig, TransportState, nv12};

fn ms(v: u64) -> Timestamp {
    Timestamp::from_nanos(v * 1_000_000)
}

/// One video packet per tick: tick `n` carries pts `16 n` ms (at or before the tick's
/// time), a keyframe where `key(n)`.
struct Frames {
    desc: NodeDescriptor,
    last: u64,
    key: fn(u64) -> bool,
}

impl Node<()> for Frames {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }
    fn prepare(&mut self, _: &mut PrepareCtx<'_, ()>) -> Result<(), NodeError> {
        Ok(())
    }
    fn process(&mut self, ctx: &mut ProcessCtx<'_, ()>) -> Result<(), NodeError> {
        let n = ctx.tick().index;
        if n <= self.last {
            let packet = EncodedPacket::new(
                CodecId::H264,
                BitstreamFormat::AnnexB,
                ms(16 * n),
                ms(16 * n),
                (self.key)(n),
                Bytes::from_static(&[0, 0, 0, 1, 0x65]),
            )
            .unwrap();
            ctx.outputs().push_packet(0, packet).unwrap();
        }
        Ok(())
    }
    fn release(&mut self, _: &mut PrepareCtx<'_, ()>) {}
}

fn rig(
    delay_ms: u64,
    last: u64,
    key: fn(u64) -> bool,
) -> (Rig, Arc<TransportState>, Arc<DelayHandle>) {
    let tx = TransportState::logging();
    let mut rig = Rig::new();
    let frames = rig.add(Box::new(Frames {
        desc: NodeDescriptor::new(
            NodeTypeId::new_static("org.rbs.test.frames"),
            NodeKind::Source,
            Vec::new(),
            vec![Pin::named("p0", LinkKind::Packets, false)],
        ),
        last,
        key,
    }));
    let stream = StreamDescriptor::new(
        CodecId::H264,
        BitstreamFormat::AnnexB,
        Bytes::new(),
        StreamParams::video(nv12(), FrameRate::FPS_60),
    );
    let delay = PacketDelay::new(DelayLimits {
        delay: Duration::from_millis(delay_ms),
        memory_limit: 1 << 20,
        capacity: 256,
        frame: Duration::from_millis(16),
    });
    let handle = delay.handle();
    let output = OutputNode::new(
        vec![stream],
        Arc::new(FakeTransportFactory(Arc::clone(&tx))),
        TransportConfig::new("rtmp://never.invalid/x", TransportInput::Packets),
    )
    .with_delay(delay);
    let output = rig.add(Box::new(output));
    rig.graph.connect(frames, "p0", output, "s0").unwrap();
    let report = rig.apply();
    assert!(report.failed.is_empty(), "{report:?}");
    (rig, tx, handle)
}

fn pts_ms(got: &[Got]) -> Vec<u64> {
    got.iter()
        .filter_map(|g| match g {
            Got::Packet { pts, .. } => Some(pts.as_nanos() / 1_000_000),
            _ => None,
        })
        .collect()
}

#[test]
fn a_delayed_output_writes_each_packet_one_delay_after_its_time() {
    let (mut rig, tx, _) = rig(100, 9, |n| n == 0);
    // Tick 5 is at 83 ms: the first packet (0 ms) is due at 100 ms.
    rig.ticks(6);
    assert!(pts_ms(&tx.got()).is_empty());
    rig.ticks(24);
    assert_eq!(
        pts_ms(&tx.got()),
        (0..10).map(|n| 16 * n).collect::<Vec<_>>()
    );
    rig.drain();
}

#[test]
fn a_safe_cut_drops_the_queue_and_sends_the_join_keyframe_at_once() {
    let (mut rig, tx, handle) = rig(1_000, 39, |n| n % 10 == 0 || n == 25);
    rig.ticks(20);
    assert!(pts_ms(&tx.got()).is_empty(), "nothing is due before 1 s");
    // J = 400 ms: the packet of tick 25, a keyframe.
    handle.request_safe_cut(ms(400), Duration::ZERO);
    rig.ticks(20);
    let got = pts_ms(&tx.got());
    assert_eq!(got.first(), Some(&400), "the join keyframe goes first");
    assert_eq!(got.len(), 15, "ticks 25..=39 leave at once");
    assert!(
        got.iter().all(|&t| t >= 400),
        "nothing before J reaches viewers"
    );
    let snap = handle.snapshot();
    assert_eq!(snap.mode, DelayMode::Safe);
    // Ticks 0..=24: 20 queued at the request and 5 that arrived before the keyframe.
    assert_eq!(snap.dropped, 25);
    assert_eq!(snap.inline_frees, 0);
    rig.drain();
}
