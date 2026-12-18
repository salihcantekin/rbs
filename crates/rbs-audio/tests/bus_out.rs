//! The bus out (audio graph spec, "Bus out"): copies its input with its timestamp,
//! meters only while it has a meter, publishes nothing without an input, counts a
//! wrong format and allocates nothing per block.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rbs_audio::{AudioGraphConfig, BusOutNode, BusOutParams, BusOutStats, LevelMeter};
use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::AudioFormat;
use rbs_core::time::Timestamp;
use rbs_core::timing::Cadence;
use rbs_graph::description::{GraphDescription, NodeId};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::param::ParamSender;
use rbs_graph::runtime::{
    Controller, Executor, Node, NodeError, PrepareCtx, ProcessCtx, Tick, channel,
};

const FRAMES: usize = 480;

/// Channel 0 and timestamp of every block recorded, per tick (`None`: no block).
type Seen = Arc<Mutex<Vec<Option<(Vec<f32>, Timestamp)>>>>;

/// A constant on both channels on the ticks it is told to play, in `format`.
struct Const {
    desc: NodeDescriptor,
    value: f32,
    format: AudioFormat,
    silent: Arc<Mutex<bool>>,
}

impl Node<()> for Const {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }
    fn prepare(&mut self, _: &mut PrepareCtx<'_, ()>) -> Result<(), NodeError> {
        Ok(())
    }
    fn release(&mut self, _: &mut PrepareCtx<'_, ()>) {}
    fn process(&mut self, ctx: &mut ProcessCtx<'_, ()>) -> Result<(), NodeError> {
        if *self.silent.lock().unwrap() {
            return Ok(());
        }
        let Some(t) = AudioGraphConfig::default().block_time(ctx.tick()) else {
            return Ok(());
        };
        let mut out = ctx.outputs().audio(0)?;
        for ch in out.channels_mut(self.format.channels.channels()) {
            ch[..FRAMES].fill(self.value);
        }
        out.commit(self.format, t, FRAMES)?;
        Ok(())
    }
}

struct Rec {
    desc: NodeDescriptor,
    seen: Seen,
    /// Off: the recorder only reads the block, so it allocates nothing itself.
    keep: Arc<AtomicBool>,
}

impl Node<()> for Rec {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }
    fn prepare(&mut self, _: &mut PrepareCtx<'_, ()>) -> Result<(), NodeError> {
        Ok(())
    }
    fn release(&mut self, _: &mut PrepareCtx<'_, ()>) {}
    fn process(&mut self, ctx: &mut ProcessCtx<'_, ()>) -> Result<(), NodeError> {
        let input = ctx.inputs().audio(0, 0);
        if !self.keep.load(Ordering::Relaxed) {
            return Ok(());
        }
        let block = input.map(|b| (b.channel(0).unwrap().to_vec(), b.timestamp()));
        self.seen.lock().unwrap().push(block);
        Ok(())
    }
}

fn active(g: &mut GraphDescription, d: &NodeDescriptor) -> NodeId {
    let id = g.add_node(Arc::new(d.clone())).unwrap();
    g.set_state(id, Lifecycle::Standby).unwrap();
    g.set_state(id, Lifecycle::Active).unwrap();
    id
}

/// A constant source -> bus out -> recorder.
struct Rig {
    exec: Executor<()>,
    _ctl: Controller<()>,
    params: ParamSender<BusOutParams>,
    stats: Arc<BusOutStats>,
    seen: Seen,
    keep: Arc<AtomicBool>,
    silent: Arc<Mutex<bool>>,
    cadence: Cadence,
    tick: u64,
}

impl Rig {
    fn new(value: f32, format: AudioFormat) -> Self {
        let (mut ctl, exec) = channel::<()>(Arc::new(()), ());
        let mut graph = GraphDescription::new();
        let silent = Arc::new(Mutex::new(false));
        let source = Const {
            desc: NodeDescriptor::new(
                NodeTypeId::new("org.rbs.test.const"),
                NodeKind::Source,
                vec![],
                vec![Pin::one("out", LinkKind::Audio)],
            ),
            value,
            format,
            silent: Arc::clone(&silent),
        };
        let (bus_out, params, stats) = BusOutNode::new(AudioFormat::STEREO_48K, FRAMES);
        let rec = Rec {
            desc: NodeDescriptor::new(
                NodeTypeId::new("org.rbs.test.rec"),
                NodeKind::Output,
                vec![Pin::one("in", LinkKind::Audio)],
                vec![],
            ),
            seen: Arc::default(),
            keep: Arc::new(AtomicBool::new(true)),
        };
        let seen = Arc::clone(&rec.seen);
        let keep = Arc::clone(&rec.keep);
        let s = active(&mut graph, &source.desc);
        let b = active(&mut graph, Node::<()>::descriptor(&bus_out));
        let r = active(&mut graph, &rec.desc);
        graph.connect(s, "out", b, "in").unwrap();
        graph.connect(b, "out", r, "in").unwrap();
        ctl.adopt(s, Box::new(source)).unwrap();
        ctl.adopt(b, Box::new(bus_out)).unwrap();
        ctl.adopt(r, Box::new(rec)).unwrap();
        ctl.apply(&graph).unwrap();
        let mut exec = exec;
        exec.swap_pending();
        ctl.collect().unwrap().unwrap();
        Self {
            exec,
            _ctl: ctl,
            params,
            stats,
            seen,
            keep,
            silent,
            cadence: AudioGraphConfig::default().cadence(Timestamp::ZERO),
            tick: 5,
        }
    }

    fn run(&mut self, n: u64) {
        for _ in 0..n {
            self.exec.run_tick(Tick::of(&self.cadence, self.tick));
            self.tick += 1;
        }
    }

    fn last(&self) -> Option<(Vec<f32>, Timestamp)> {
        self.seen.lock().unwrap().last().cloned().flatten()
    }
}

#[test]
fn a_block_passes_unchanged_with_its_timestamp() {
    let mut r = Rig::new(0.25, AudioFormat::STEREO_48K);
    r.run(3);
    let (samples, t) = r.last().unwrap();
    assert!(samples[..FRAMES].iter().all(|&s| s == 0.25));
    let expected = AudioGraphConfig::default()
        .block_time(Tick::of(&r.cadence, r.tick - 1))
        .unwrap();
    assert_eq!(t, expected);
    assert_eq!(r.stats.invalid_inputs(), 0);
}

#[test]
fn it_meters_only_while_it_has_a_meter() {
    let mut r = Rig::new(0.5, AudioFormat::STEREO_48K);
    let meter = Arc::new(LevelMeter::new(2));
    r.run(2);
    assert_eq!(meter.take().peak(0), 0.0);
    r.params
        .send(BusOutParams::with_meter(Some(Arc::clone(&meter))));
    r.run(2);
    assert!((meter.take().peak(0) - 0.5).abs() < 1e-6);
    r.params.send(BusOutParams::with_meter(None));
    r.run(1);
    let _ = meter.take();
    r.run(2);
    assert_eq!(meter.take().peak(0), 0.0);
}

#[test]
fn without_an_input_block_it_publishes_nothing() {
    let mut r = Rig::new(0.25, AudioFormat::STEREO_48K);
    r.run(2);
    *r.silent.lock().unwrap() = true;
    r.run(1);
    assert_eq!(r.seen.lock().unwrap().last().cloned().flatten(), None);
    *r.silent.lock().unwrap() = false;
    r.run(1);
    assert!(r.last().is_some());
}

#[test]
fn a_block_of_another_format_is_dropped_and_counted() {
    let mut r = Rig::new(
        0.25,
        AudioFormat::new(
            AudioFormat::STEREO_48K.sample_rate,
            rbs_core::media::ChannelLayout::Mono,
        )
        .unwrap(),
    );
    r.run(3);
    assert_eq!(r.last(), None);
    assert_eq!(r.stats.invalid_inputs(), 3);
}

#[test]
fn processing_does_not_allocate() {
    let mut r = Rig::new(0.25, AudioFormat::STEREO_48K);
    r.params
        .send(BusOutParams::with_meter(Some(Arc::new(LevelMeter::new(2)))));
    r.run(4);
    // The recorder copies what it keeps; stop it so only the bus out is measured.
    r.keep.store(false, Ordering::Relaxed);
    let counts = allocation_counter::measure(|| r.run(8));
    assert_eq!(counts.count_total, 0, "{counts:?}");
}
