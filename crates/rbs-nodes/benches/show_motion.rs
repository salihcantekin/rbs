//! Appear and Disappear on the render tick (ADR-0252 decision 9, hot path, P15): one
//! render tick of nine stills -> compositor -> sink at 1080p, GPU waited on each tick.
//! The first still fills the canvas, eight 480x270 tiles sit over it.
//!
//! - `still`: no layer moves; after the first draw the compositor draws nothing
//!   (render on change), the per-tick cost of a canvas whose items have a show style
//!   but are not moving.
//! - `fading_8`: the eight tiles fade (a running Fade forces a draw every tick).
//! - `moving_8`: the eight tiles fade and slide (the `sliding` path).
//!
//! The motions are an hour long, so they never end during the run. Runs on any
//! adapter, software included; the numbers compare variants on one machine.
//!
//! Run: `cargo bench -p rbs-nodes --bench show_motion` (on a device, release bench
//! profile; in the cloud never `-p` for a crate under rbs-app, see CLAUDE.md).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)] // Benchmark harness.

use std::hint::black_box;
use std::sync::Arc;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use rbs_core::lifecycle::Lifecycle;
use rbs_core::time::Timestamp;
use rbs_core::timing::{Cadence, FrameRate};
use rbs_gpu::Affine2;
use rbs_gpu::node::{CompositorNode, Easing, Fade, GpuRuntime, NodeLayer, RenderLocal, Slide};
use rbs_gpu::{CanvasDesc, GpuContext, GpuRequest};
use rbs_graph::description::{GraphDescription, NodeId};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{
    Controller, Executor, Node, NodeError, PrepareCtx, ProcessCtx, Tick, channel,
};
use rbs_nodes::StillSourceNode;

const W: u32 = 1920;
const H: u32 = 1080;

/// Takes the canvas and lets it go.
struct Sink {
    desc: NodeDescriptor,
}

impl Node<GpuRuntime> for Sink {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }
    fn prepare(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        Ok(())
    }
    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        black_box(ctx.inputs().video(0, 0).map(|f| f.timestamp()));
        Ok(())
    }
    fn release(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) {}
}

struct Rig {
    graph: GraphDescription,
    ctl: Controller<GpuRuntime>,
    exec: Executor<GpuRuntime>,
    ctx: Arc<GpuContext>,
    tick: u64,
}

impl Rig {
    fn add(&mut self, node: Box<dyn Node<GpuRuntime>>) -> NodeId {
        let id = self
            .graph
            .add_node(Arc::new(node.descriptor().clone()))
            .unwrap();
        self.graph.set_state(id, Lifecycle::Standby).unwrap();
        self.graph.set_state(id, Lifecycle::Active).unwrap();
        self.ctl.adopt(id, node).unwrap();
        id
    }

    fn tick(&mut self) {
        let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_60);
        self.exec.run_tick(Tick::of(&cadence, self.tick));
        self.ctx.wait_idle().unwrap();
        self.ctx.poll();
        self.tick += 1;
        let _ = self.ctl.collect();
    }
}

#[derive(Clone, Copy)]
enum Motion {
    Still,
    Fading,
    Moving,
}

fn rig(ctx: &Arc<GpuContext>, motion: Motion) -> Rig {
    let (ctl, exec) = channel::<GpuRuntime>(Arc::clone(ctx), RenderLocal::default());
    let mut rig = Rig {
        graph: GraphDescription::new(),
        ctl,
        exec,
        ctx: Arc::clone(ctx),
        tick: 0,
    };
    let producers: Vec<NodeId> = (0..9u8)
        .map(|i| {
            let still = StillSourceNode::new(64, 64, vec![20 + i * 25; 64 * 64 * 4]).unwrap();
            rig.add(Box::new(still))
        })
        .collect();
    let hour = Duration::from_secs(3_600);
    let layers = producers
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            if i == 0 {
                return NodeLayer::new(p, i, 0.0, 0.0, W as f32, H as f32);
            }
            let (x, y) = (((i - 1) % 4) as f32 * 480.0, ((i - 1) / 4) as f32 * 270.0);
            let mut layer = NodeLayer::new(p, i, x, y, 480.0, 270.0);
            if !matches!(motion, Motion::Still) {
                layer.fade = Some(Fade {
                    from: 0.0,
                    start: Timestamp::ZERO,
                    duration: hour,
                    easing: Easing::EaseInOut,
                });
            }
            if matches!(motion, Motion::Moving) {
                layer.slide = Some(Slide {
                    from: Affine2::rect(W as f32, y, 480.0, 270.0),
                    start: Timestamp::ZERO,
                    duration: hour,
                    easing: Easing::EaseInOut,
                    from_crop: None,
                });
            }
            layer
        })
        .collect();
    let (comp, _) = CompositorNode::new(
        CanvasDesc {
            width: W,
            height: H,
        },
        16,
        layers,
    );
    let comp = rig.add(Box::new(comp));
    let sink = rig.add(Box::new(Sink {
        desc: NodeDescriptor::new(
            NodeTypeId::new_static("org.rbs.bench.sink"),
            NodeKind::Output,
            vec![Pin::one("in", LinkKind::Video)],
            vec![],
        ),
    }));
    for &p in &producers {
        rig.graph.connect(p, "video", comp, "layers").unwrap();
    }
    rig.graph.connect(comp, "canvas", sink, "in").unwrap();
    rig.ctl.apply(&rig.graph).unwrap();
    rig.exec.swap_pending();
    let _ = rig.ctl.collect();
    for _ in 0..8 {
        rig.tick();
    }
    rig
}

fn ticks(c: &mut Criterion) {
    let Ok(ctx) = GpuContext::new(&GpuRequest {
        allow_software: true,
        ..GpuRequest::default()
    }) else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    eprintln!("adapter: {}", ctx.adapter_name());
    let ctx = Arc::new(ctx);
    let mut group = c.benchmark_group("show_motion_tick_1080p");
    for (name, motion) in [
        ("still", Motion::Still),
        ("fading_8", Motion::Fading),
        ("moving_8", Motion::Moving),
    ] {
        let mut r = rig(&ctx, motion);
        group.bench_function(name, |b| b.iter(|| r.tick()));
    }
    group.finish();
}

criterion_group!(benches, ticks);
criterion_main!(benches);
