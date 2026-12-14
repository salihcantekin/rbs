//! The mixer's bus outputs: post-fader send levels, the bus fader and meter, `main`
//! sends, `Only` leaving every bus, unread buses doing nothing and ramp state
//! surviving the link swap (audio graph spec "Mixer", ADR-0097 decisions 6, 9 and 10,
//! ADR-0170 decisions 1 and 2).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::{Arc, Mutex};

use rbs_audio::{
    AudioGraphConfig, BUS_PINS, LevelMeter, MixerNode, MixerParams, MonitorMode, RETURN_PINS,
    SEND_PINS, Strip,
};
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

/// Channel 0 of every block recorded, per tick (`None`: no block).
type Seen = Arc<Mutex<Vec<Option<Vec<f32>>>>>;

/// A constant on both channels every tick.
struct Const {
    desc: NodeDescriptor,
    value: f32,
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
        let Some(t) = AudioGraphConfig::default().block_time(ctx.tick()) else {
            return Ok(());
        };
        let mut out = ctx.outputs().audio(0)?;
        for ch in out.channels_mut(2) {
            ch[..FRAMES].fill(self.value);
        }
        out.commit(AudioFormat::STEREO_48K, t, FRAMES)?;
        Ok(())
    }
}

struct Rec {
    desc: NodeDescriptor,
    seen: Seen,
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
        let block = ctx
            .inputs()
            .audio(0, 0)
            .map(|b| b.channel(0).unwrap().to_vec());
        self.seen.lock().unwrap().push(block);
        Ok(())
    }
}

fn rec() -> Rec {
    Rec {
        desc: NodeDescriptor::new(
            NodeTypeId::new("org.rbs.test.rec"),
            NodeKind::Output,
            vec![Pin::one("in", LinkKind::Audio)],
            vec![],
        ),
        seen: Arc::default(),
    }
}

fn active(g: &mut GraphDescription, d: &NodeDescriptor) -> NodeId {
    let id = g.add_node(Arc::new(d.clone())).unwrap();
    g.set_state(id, Lifecycle::Standby).unwrap();
    g.set_state(id, Lifecycle::Active).unwrap();
    id
}

/// Constant sources into a mixer with `main`, `monitor` and bus slot 0 and 4
/// recorders; buses and the monitor are linked on demand.
struct Rig {
    ctl: Controller<()>,
    exec: Executor<()>,
    graph: GraphDescription,
    sources: Vec<NodeId>,
    mixer: NodeId,
    monitor: NodeId,
    buses: [NodeId; 2],
    links: Vec<(&'static str, rbs_graph::description::Link)>,
    params: ParamSender<MixerParams>,
    main: Seen,
    mon: Seen,
    bus: [Seen; 2],
    cadence: Cadence,
    tick: u64,
}

/// The bus slots the rig records.
const SLOTS: [usize; 2] = [0, 4];

impl Rig {
    fn new(values: &[f32], params: impl FnOnce(&[NodeId]) -> MixerParams) -> Self {
        let config = AudioGraphConfig::default();
        let (mut ctl, exec) = channel::<()>(Arc::new(()), ());
        let mut graph = GraphDescription::new();
        let mut sources = Vec::new();
        for &value in values {
            let c = Const {
                desc: NodeDescriptor::new(
                    NodeTypeId::new("org.rbs.test.const"),
                    NodeKind::Source,
                    vec![],
                    vec![Pin::one("out", LinkKind::Audio)],
                ),
                value,
            };
            let id = active(&mut graph, &c.desc);
            ctl.adopt(id, Box::new(c)).unwrap();
            sources.push(id);
        }
        let (mixer, tx, _) = MixerNode::new(config, 16, MixerParams::default());
        let mid = active(&mut graph, Node::<()>::descriptor(&mixer));
        let (main, mon, b0, b4) = (rec(), rec(), rec(), rec());
        let seen = [&main, &mon, &b0, &b4].map(|r| Arc::clone(&r.seen));
        let ids = [&main, &mon, &b0, &b4].map(|r| active(&mut graph, &r.desc));
        for &s in &sources {
            graph.connect(s, "out", mid, "in").unwrap();
        }
        graph.connect(mid, "main", ids[0], "in").unwrap();
        ctl.adopt(mid, Box::new(mixer)).unwrap();
        for (id, r) in ids.into_iter().zip([main, mon, b0, b4]) {
            ctl.adopt(id, Box::new(r)).unwrap();
        }
        let [main_seen, mon_seen, b0_seen, b4_seen] = seen;
        let mut rig = Self {
            ctl,
            exec,
            graph,
            sources: sources.clone(),
            mixer: mid,
            monitor: ids[1],
            buses: [ids[2], ids[3]],
            links: Vec::new(),
            params: tx,
            main: main_seen,
            mon: mon_seen,
            bus: [b0_seen, b4_seen],
            cadence: config.cadence(Timestamp::ZERO),
            tick: 5,
        };
        rig.params.send(params(&sources));
        rig.apply();
        rig
    }

    fn apply(&mut self) {
        self.ctl.apply(&self.graph).unwrap();
        self.exec.swap_pending();
        self.ctl.collect().unwrap().unwrap();
    }

    /// Links (or unlinks) pin `pin` of the mixer to its recorder.
    fn link(&mut self, pin: &'static str, on: bool) {
        if on {
            let to = match pin {
                "monitor" => self.monitor,
                p if p == BUS_PINS[SLOTS[0]]
                    || p == RETURN_PINS[0]
                    || p == RETURN_PINS[1]
                    || p == SEND_PINS[0] =>
                {
                    self.buses[0]
                }
                _ => self.buses[1],
            };
            let link = self.graph.connect(self.mixer, pin, to, "in").unwrap();
            self.links.push((pin, link));
        } else {
            let at = self.links.iter().position(|(p, _)| *p == pin).unwrap();
            let (_, link) = self.links.remove(at);
            assert!(self.graph.disconnect(link));
        }
        self.apply();
    }

    fn run(&mut self, n: u64) {
        for _ in 0..n {
            self.exec.run_tick(Tick::of(&self.cadence, self.tick));
            self.tick += 1;
        }
    }

    fn last(seen: &Seen) -> Option<Vec<f32>> {
        seen.lock().unwrap().last().cloned().flatten()
    }
}

fn all(v: &[f32], x: f32) -> bool {
    v.iter().all(|&y| (y - x).abs() < 1e-5)
}

/// Strips at fader 0.5: source 0 sends 1.0 to slot 0, source 1 sends 0.5 to slot 0 and
/// 1.0 to slot 4 and nothing to `main`.
fn sends(s: &[NodeId]) -> MixerParams {
    MixerParams::new(vec![
        Strip::new(s[0], 0.5).with_send(0, 1.0),
        Strip::new(s[1], 0.5)
            .with_send(0, 0.5)
            .with_send(4, 1.0)
            .with_main_send(0.0),
        Strip::new(s[2], 0.5),
    ])
    .with_master(2.0)
    .with_bus(4, 0.5, None)
}

#[test]
fn an_unread_bus_gives_nothing_and_main_takes_its_sends() {
    let mut r = Rig::new(&[0.1, 0.2, 0.4], sends);
    r.run(3);
    // Main: 2 x 0.5 x (0.1 + 0 + 0.4); no bus block.
    assert!(all(&Rig::last(&r.main).unwrap(), 0.5));
    assert_eq!(Rig::last(&r.bus[0]), None);
    assert_eq!(Rig::last(&r.bus[1]), None);
}

#[test]
fn a_read_bus_sums_post_fader_sends_after_its_own_fader() {
    let mut r = Rig::new(&[0.1, 0.2, 0.4], sends);
    r.run(2);
    r.link(BUS_PINS[0], true);
    r.link(BUS_PINS[4], true);
    r.run(3);
    // Slot 0: 0.5 x (0.1 x 1 + 0.2 x 0.5); slot 4: bus fader 0.5 x 0.5 x 0.2 x 1.
    let b0 = Rig::last(&r.bus[0]).unwrap();
    assert!(all(&b0, 0.1), "{}", b0[0]);
    let b4 = Rig::last(&r.bus[1]).unwrap();
    assert!(all(&b4, 0.05), "{}", b4[0]);
    // Main is unchanged by reading buses, and the master is not on a bus.
    assert!(all(&Rig::last(&r.main).unwrap(), 0.5));
}

#[test]
fn a_send_change_ramps_and_reading_a_bus_keeps_the_fader_ramp() {
    let mut r = Rig::new(&[0.4], |s| {
        MixerParams::new(vec![Strip::new(s[0], 0.5).with_send(0, 1.0)])
            .with_ramp(std::time::Duration::from_millis(20))
    });
    r.run(2);
    r.link(BUS_PINS[0], true);
    r.run(2);
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.2));
    let from = r.bus[0].lock().unwrap().len();
    r.params.send(
        MixerParams::new(vec![Strip::new(r.sources[0], 0.5).with_send(0, 0.0)])
            .with_ramp(std::time::Duration::from_millis(20)),
    );
    r.run(3);
    let blocks = r.bus[0].lock().unwrap()[from..].to_vec();
    let samples: Vec<f32> = blocks.into_iter().flat_map(|b| b.unwrap()).collect();
    // Two blocks of ramp, falling every frame, then silence: no step.
    assert!(samples.windows(2).take(2 * FRAMES - 1).all(|w| w[1] < w[0]));
    assert!(all(&samples[2 * FRAMES..], 0.0));
}

#[test]
fn only_leaves_every_bus_while_the_monitor_is_read() {
    let mut r = Rig::new(&[0.4], |s| {
        MixerParams::new(vec![
            Strip::new(s[0], 0.5)
                .with_send(0, 1.0)
                .with_monitor(MonitorMode::Only),
        ])
    });
    r.link(BUS_PINS[0], true);
    r.run(3);
    // Without a monitor, `Only` is `Off`: the strip is on the bus.
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.2));
    r.link("monitor", true);
    r.run(3);
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.0));
    assert!(all(&Rig::last(&r.mon).unwrap(), 0.2));
}

#[test]
fn a_bus_meter_reads_the_bus_after_its_fader() {
    let meter = Arc::new(LevelMeter::new(2));
    let m = Arc::clone(&meter);
    let mut r = Rig::new(&[0.4], move |s| {
        MixerParams::new(vec![Strip::new(s[0], 1.0).with_send(4, 1.0)]).with_bus(4, 0.5, Some(m))
    });
    r.link(BUS_PINS[4], true);
    r.run(3);
    let peak = meter.take().peak(0);
    assert!((peak - 0.2).abs() < 1e-5, "{peak}");
}

#[test]
fn reading_buses_does_not_allocate() {
    let mut r = Rig::new(&[0.1, 0.2, 0.4], sends);
    r.link(BUS_PINS[0], true);
    r.link(BUS_PINS[4], true);
    r.run(2);
    let reserve = |r: &Rig| {
        for seen in [&r.main, &r.bus[0], &r.bus[1]] {
            seen.lock().unwrap().reserve(100);
        }
    };
    reserve(&r);
    let base = allocation_counter::measure(|| r.run(10));
    // A send change taken up in `process`, ramping every bus send.
    let s = r.sources.clone();
    r.params.send(MixerParams::new(vec![
        Strip::new(s[0], 0.5).with_send(4, 1.0),
        Strip::new(s[1], 0.5).with_send(0, 1.0),
    ]));
    reserve(&r);
    let changed = allocation_counter::measure(|| r.run(10));
    assert_eq!(changed.count_total, base.count_total);
}

/// Every sample of `seen` from block `from` on, in order.
fn since(seen: &Seen, from: usize) -> Vec<f32> {
    seen.lock().unwrap()[from..]
        .iter()
        .flat_map(|b| b.clone().unwrap())
        .collect()
}

fn steps_smoothly(v: &[f32], max_step: f32) -> bool {
    v.windows(2).all(|w| (w[1] - w[0]).abs() <= max_step)
}

#[test]
fn a_fader_move_and_a_bus_gain_change_ramp_on_the_bus() {
    let ramp = std::time::Duration::from_millis(20);
    let mut r = Rig::new(&[0.4], |s| {
        MixerParams::new(vec![Strip::new(s[0], 1.0).with_send(0, 1.0)]).with_ramp(ramp)
    });
    r.link(BUS_PINS[0], true);
    r.run(2);
    let from = r.bus[0].lock().unwrap().len();
    // Fader 1 -> 0.5 and bus gain 1 -> 0.5 at once: 0.4 -> 0.1 over two blocks.
    let s = r.sources.clone();
    r.params.send(
        MixerParams::new(vec![Strip::new(s[0], 0.5).with_send(0, 1.0)])
            .with_ramp(ramp)
            .with_bus(0, 0.5, None),
    );
    r.run(3);
    let v = since(&r.bus[0], from);
    assert!(steps_smoothly(&v, 0.001), "a step in the bus");
    assert!(all(&v[2 * FRAMES..], 0.1), "{}", v[2 * FRAMES]);
}

#[test]
fn a_muted_strip_adds_nothing_to_a_bus() {
    let mut r = Rig::new(&[0.4, 0.2], |s| {
        MixerParams::new(vec![
            Strip::new(s[0], 1.0).with_send(0, 1.0).with_muted(true),
            Strip::new(s[1], 1.0).with_send(0, 1.0),
        ])
    });
    r.link(BUS_PINS[0], true);
    r.run(3);
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.2));
}

#[test]
fn unlinking_and_relinking_a_bus_mid_ramp_continues_the_ramp() {
    let ramp = std::time::Duration::from_millis(40);
    let mut r = Rig::new(&[0.4], |s| {
        MixerParams::new(vec![Strip::new(s[0], 1.0).with_send(0, 1.0)]).with_ramp(ramp)
    });
    r.link(BUS_PINS[0], true);
    r.run(2);
    let s = r.sources.clone();
    r.params
        .send(MixerParams::new(vec![Strip::new(s[0], 1.0).with_send(0, 0.0)]).with_ramp(ramp));
    r.run(1);
    r.link(BUS_PINS[0], false);
    r.run(1);
    r.link(BUS_PINS[0], true);
    let from = r.bus[0].lock().unwrap().len();
    r.run(3);
    let v = since(&r.bus[0], from);
    // Two of the four ramp blocks were run or skipped: the rest falls to 0 from about
    // half way, not from the start again.
    assert!(v[0] < 0.21 && v[0] > 0.19, "{}", v[0]);
    assert!(v.windows(2).take(2 * FRAMES - 1).all(|w| w[1] <= w[0]));
    assert!(all(&v[2 * FRAMES..], 0.0));
}

// The return tap (ADR-0206 decision 5): a bus-like pin with its own send per strip.

/// Strip 0 is the guest (left out of the return), strip 1 the host's microphone,
/// strip 2 another source; faders 0.5, master 2.
fn return_params(s: &[NodeId]) -> MixerParams {
    MixerParams::new(vec![
        Strip::new(s[0], 0.5),
        Strip::new(s[1], 0.5).with_return_send(0, 1.0),
        Strip::new(s[2], 0.5),
    ])
    .with_master(2.0)
}

#[test]
fn an_unread_return_gives_nothing() {
    let mut r = Rig::new(&[0.4, 0.2, 0.1], return_params);
    r.run(3);
    assert_eq!(Rig::last(&r.bus[0]), None);
    // Main is the whole mix; the return does not change it.
    assert!(all(&Rig::last(&r.main).unwrap(), 0.7));
}

#[test]
fn the_return_holds_only_the_strips_sent_to_it_and_never_the_guest() {
    let mut r = Rig::new(&[0.4, 0.2, 0.1], return_params);
    r.run(2);
    r.link(RETURN_PINS[0], true);
    r.run(3);
    // Only the microphone: 0.5 x 0.2, no master (the return has its own gain).
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.1));
    assert!(all(&Rig::last(&r.main).unwrap(), 0.7));
}

#[test]
fn a_whole_mix_return_is_the_master_without_the_excluded_strips() {
    // Every strip but the guest (0) sends to the return as to `main`; the return
    // fader is the master's.
    let mut r = Rig::new(&[0.4, 0.2, 0.1], |s| {
        MixerParams::new(vec![
            Strip::new(s[0], 0.5),
            Strip::new(s[1], 0.5).with_return_send(0, 1.0),
            Strip::new(s[2], 0.5).with_return_send(0, 1.0),
        ])
        .with_master(2.0)
        .with_return_output(0, 2.0, None)
    });
    r.link(RETURN_PINS[0], true);
    r.run(3);
    // 2 x 0.5 x (0.2 + 0.1); the guest's 0.4 is absent.
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.3));
}

#[test]
fn moving_the_exclusion_to_another_strip_ramps_without_a_step() {
    let mut r = Rig::new(&[0.4, 0.2], |s| {
        MixerParams::new(vec![
            Strip::new(s[0], 0.5),
            Strip::new(s[1], 0.5).with_return_send(0, 1.0),
        ])
        .with_ramp(std::time::Duration::from_millis(20))
    });
    r.link(RETURN_PINS[0], true);
    r.run(2);
    let from = r.bus[0].lock().unwrap().len();
    // The sound moves: strip 1 is now the guest, strip 0 goes to the return.
    r.params.send(
        MixerParams::new(vec![
            Strip::new(r.sources[0], 0.5).with_return_send(0, 1.0),
            Strip::new(r.sources[1], 0.5),
        ])
        .with_ramp(std::time::Duration::from_millis(20)),
    );
    r.run(4);
    let blocks = r.bus[0].lock().unwrap()[from..].to_vec();
    let samples: Vec<f32> = blocks.into_iter().flat_map(|b| b.unwrap()).collect();
    assert!(all(&samples[3 * FRAMES..], 0.2), "{}", samples[3 * FRAMES]);
    assert!(
        samples.windows(2).all(|w| (w[1] - w[0]).abs() < 0.001),
        "a step in the return"
    );
}

#[test]
fn each_return_tap_has_its_own_exclusion_mask() {
    // Strip 0 is guest A, strip 1 guest B, strip 2 the host. Tap 0 serves guest A
    // (hears B and the host), tap 1 serves guest B (hears A and the host).
    let params = |s: &[NodeId]| {
        MixerParams::new(vec![
            Strip::new(s[0], 1.0).with_return_send(1, 1.0),
            Strip::new(s[1], 1.0).with_return_send(0, 1.0),
            Strip::new(s[2], 1.0)
                .with_return_send(0, 1.0)
                .with_return_send(1, 1.0),
        ])
    };
    let mut a = Rig::new(&[0.4, 0.2, 0.1], params);
    a.link(RETURN_PINS[0], true);
    a.run(3);
    assert!(all(&Rig::last(&a.bus[0]).unwrap(), 0.3));
    let mut b = Rig::new(&[0.4, 0.2, 0.1], params);
    b.link(RETURN_PINS[1], true);
    b.run(3);
    assert!(all(&Rig::last(&b.bus[0]).unwrap(), 0.5));
}

// The device send taps (ADR-0246 decision 2): like the return taps, with their own send
// per strip and their own fader, beside the return taps and independent of them.

/// Strip 0 is a captured call app (left out of send 1), strip 1 the microphone, strip
/// 2 music; faders 0.5, master 2. Send 1 plays `main` minus strip 0, send 2 all of it.
fn send_params(s: &[NodeId]) -> MixerParams {
    MixerParams::new(vec![
        Strip::new(s[0], 0.5).with_device_send(1, 1.0),
        Strip::new(s[1], 0.5)
            .with_device_send(0, 1.0)
            .with_device_send(1, 1.0),
        Strip::new(s[2], 0.5)
            .with_device_send(0, 1.0)
            .with_device_send(1, 1.0),
    ])
    .with_master(2.0)
    .with_send_output(0, 2.0, None)
    .with_send_output(1, 2.0, None)
}

#[test]
fn an_unread_device_send_gives_nothing_and_leaves_main_alone() {
    let mut r = Rig::new(&[0.4, 0.2, 0.1], send_params);
    r.run(3);
    assert_eq!(Rig::last(&r.bus[0]), None);
    assert_eq!(Rig::last(&r.bus[1]), None);
    assert!(all(&Rig::last(&r.main).unwrap(), 0.7));
}

#[test]
fn a_device_send_is_its_bus_without_the_left_out_strips() {
    let mut r = Rig::new(&[0.4, 0.2, 0.1], send_params);
    r.link(SEND_PINS[0], true);
    r.run(3);
    // 2 x 0.5 x (0.2 + 0.1): the call app's 0.4 is absent; main still has it all.
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.3));
    assert!(all(&Rig::last(&r.main).unwrap(), 0.7));
}

#[test]
fn each_device_send_has_its_own_mask_and_both_play_at_once() {
    let mut r = Rig::new(&[0.4, 0.2, 0.1], send_params);
    r.link(SEND_PINS[0], true);
    r.link(SEND_PINS[1], true);
    r.run(3);
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.3));
    // Send 2 leaves nothing out: the same as `main`.
    assert!(all(&Rig::last(&r.bus[1]).unwrap(), 0.7));
}

#[test]
fn a_device_send_does_not_feed_a_return_tap_and_the_reverse() {
    // Strip 0 sends only to return tap 0, strip 1 only to device send 0.
    let params = |s: &[NodeId]| {
        MixerParams::new(vec![
            Strip::new(s[0], 1.0).with_return_send(0, 1.0),
            Strip::new(s[1], 1.0).with_device_send(0, 1.0),
        ])
    };
    let mut ret = Rig::new(&[0.4, 0.2], params);
    ret.link(RETURN_PINS[0], true);
    ret.link(SEND_PINS[1], true);
    ret.run(3);
    assert!(all(&Rig::last(&ret.bus[0]).unwrap(), 0.4));
    // Send tap 1 has no send from either strip.
    assert!(all(&Rig::last(&ret.bus[1]).unwrap(), 0.0));
    let mut send = Rig::new(&[0.4, 0.2], params);
    send.link(SEND_PINS[0], true);
    send.run(3);
    assert!(all(&Rig::last(&send.bus[0]).unwrap(), 0.2));
}

#[test]
fn a_device_send_follows_the_master_mute_through_its_fader() {
    let mut r = Rig::new(&[0.4, 0.2, 0.1], |s| {
        send_params(s).with_send_output(0, 0.0, None)
    });
    r.link(SEND_PINS[0], true);
    r.run(3);
    assert!(all(&Rig::last(&r.bus[0]).unwrap(), 0.0));
}
