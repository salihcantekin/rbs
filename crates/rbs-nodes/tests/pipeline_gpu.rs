//! Capture source -> compositor -> video export on the render runtime, with the
//! synthetic capture adapter (spec `io-nodes.md`, "Capture source node" and "Video export
//! node"). Runs on any GPU adapter, software included (lavapipe, WARP on CI).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::{Arc, Mutex};

use rbs_capture::{CaptureRequest, TargetId};
use rbs_capture_test::TestCaptureFactory;
use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::{FramePayload, PixelFormat, Size, VideoFrame};
use rbs_core::pause::{HoldPicture, HoldSwitch, PauseWindow};
use rbs_core::time::{TestClock, Timestamp};
use rbs_core::timing::{Cadence, FrameRate};
use rbs_gpu::node::{CompositorNode, GpuRuntime, NodeLayer, RenderLocal};
use rbs_gpu::{CanvasDesc, GpuContext, YuvFormat};
use rbs_graph::description::{GraphDescription, NodeId};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{
    Controller, Executor, Node, NodeError, PrepareCtx, ProcessCtx, Tick, channel,
};
use rbs_nodes::capture::CaptureNodeStats;
use rbs_nodes::{CaptureSourceNode, ExportEnd, ExportHold, StillSourceNode, VideoExportNode};

const W: u32 = 128;
const H: u32 = 72;

/// Keeps every new frame on its input.
struct Probe {
    desc: NodeDescriptor,
    frames: Arc<Mutex<Vec<VideoFrame>>>,
    /// Set: only the frames' times are kept, so the export's frame buffers come back
    /// (a held frame keeps its buffer, and the ring has a few).
    times: Option<Times>,
    last: Option<(Timestamp, u64)>,
}

impl Node<GpuRuntime> for Probe {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }
    fn prepare(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        Ok(())
    }
    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        if let Some(frame) = ctx.inputs().video(0, 0) {
            let key = (frame.timestamp(), frame.sequence());
            if self.last != Some(key) {
                self.last = Some(key);
                match &self.times {
                    Some(times) => times.lock().unwrap().push(frame.timestamp()),
                    None => self.frames.lock().unwrap().push(frame.share().unwrap()),
                }
            }
        }
        Ok(())
    }
    fn release(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) {}
}

/// The test process's one GPU context (`rbs-test-support`); `None` skips the test.
use rbs_test_support::gpu_or_skip as gpu;

type Frames = Arc<Mutex<Vec<VideoFrame>>>;
type Times = Arc<Mutex<Vec<Timestamp>>>;

/// The test pipeline's export gives way after a previous tick this long (an ISO track's
/// rule, ADR-0086 decision 9); the other tests' ticks take no time, so it never does.
const GIVE_WAY_MS: u64 = 8;

struct Rig {
    graph: GraphDescription,
    ctl: Controller<GpuRuntime>,
    exec: Executor<GpuRuntime>,
    ctx: Arc<GpuContext>,
    clock: TestClock,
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

    /// One render tick at 30 fps without waiting for the GPU: its readback may still
    /// be in flight on later ticks.
    fn tick_without_waiting(&mut self) {
        let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
        let tick = Tick::of(&cadence, self.tick);
        self.clock.set(tick.time);
        self.exec.run_tick(tick);
        self.tick += 1;
        let _ = self.ctl.collect();
    }

    /// One render tick at 30 fps with the capture clock at the tick's time; the GPU is
    /// waited on afterwards so readbacks complete deterministically by the next tick.
    fn tick(&mut self) {
        self.tick_after(std::time::Duration::ZERO);
    }

    /// [`Rig::tick`] for a tick whose previous one took `previous_busy`.
    fn tick_after(&mut self, previous_busy: std::time::Duration) {
        let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
        let tick = Tick::of(&cadence, self.tick).after(previous_busy);
        self.clock.set(tick.time);
        self.exec.run_tick(tick);
        self.ctx.wait_idle().unwrap();
        self.ctx.poll();
        self.tick += 1;
        let _ = self.ctl.collect();
    }
}

/// target -> capture -> compositor (one layer filling the canvas) -> export -> probe.
fn pipeline(
    target: &str,
    size: Option<Size>,
    formats: &[PixelFormat],
) -> Option<(Rig, Frames, NodeId, Arc<ExportEnd>)> {
    pipeline_from(
        Arc::new(TestCaptureFactory::new()),
        target,
        size,
        formats,
        None,
    )
    .map(|(rig, frames, export, end, _)| (rig, frames, export, end))
}

/// A pipeline, its frames, the export node, its end and the capture node's counters.
type Built = (Rig, Frames, NodeId, Arc<ExportEnd>, Arc<CaptureNodeStats>);

/// [`pipeline`] capturing from `factory`; also returns the capture node's counters.
fn pipeline_from(
    factory: Arc<TestCaptureFactory>,
    target: &str,
    size: Option<Size>,
    formats: &[PixelFormat],
    pause: Option<Arc<PauseWindow>>,
) -> Option<Built> {
    let paused_times = pause.is_some();
    let ctx = gpu()?;
    let (ctl, exec) = channel::<GpuRuntime>(Arc::clone(&ctx), RenderLocal::default());
    let clock = TestClock::new();
    let mut rig = Rig {
        graph: GraphDescription::new(),
        ctl,
        exec,
        ctx,
        clock: clock.clone(),
        tick: 0,
    };
    let mut request = CaptureRequest::new(TargetId::new(target), Arc::new(clock))
        .with_frame_rate(FrameRate::FPS_30);
    if let Some(size) = size {
        request = request.with_size(size);
    }
    if !formats.is_empty() {
        request = request.with_pixel_formats(formats);
    }
    let capture = CaptureSourceNode::new(factory, request).open_inline(true);
    let stats = capture.stats();
    let capture = rig.add(Box::new(capture));
    let (comp, _layers) = CompositorNode::new(
        CanvasDesc {
            width: W,
            height: H,
        },
        4,
        vec![NodeLayer::new(capture, 0, 0.0, 0.0, W as f32, H as f32)],
    );
    let comp = rig.add(Box::new(comp));
    let export = VideoExportNode::new(YuvFormat::Nv12, W, H, W, H)
        .give_way_after(std::time::Duration::from_millis(GIVE_WAY_MS));
    let export = match pause {
        Some(pause) => export.with_pause(pause),
        None => export,
    };
    let times = paused_times.then(Times::default);
    let end = export.end();
    let export = rig.add(Box::new(export));
    let frames = Arc::new(Mutex::new(Vec::new()));
    let probe = rig.add(Box::new(Probe {
        desc: NodeDescriptor::new(
            NodeTypeId::new_static("org.rbs.test.probe"),
            NodeKind::Output,
            vec![Pin::one("in", LinkKind::Video)],
            vec![],
        ),
        frames: Arc::clone(&frames),
        times: times.clone(),
        last: None,
    }));
    rig.graph.connect(capture, "video", comp, "layers").unwrap();
    rig.graph.connect(comp, "canvas", export, "canvas").unwrap();
    rig.graph.connect(export, "video", probe, "in").unwrap();
    let report = rig.ctl.apply(&rig.graph).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    rig.exec.swap_pending();
    let _ = rig.ctl.collect();
    if let Some(times) = times {
        TIMES.with(|t| *t.borrow_mut() = Some(times));
    }
    Some((rig, frames, export, end, stats))
}

thread_local! {
    /// The times the probe of this thread's last paused pipeline kept.
    static TIMES: std::cell::RefCell<Option<Times>> = const { std::cell::RefCell::new(None) };
}

/// The luma and chroma bytes at the centre of an NV12 system frame.
fn centre(frame: &VideoFrame) -> (u8, u8, u8) {
    let FramePayload::System(sys) = frame.payload() else {
        panic!("expected a system frame, got {:?}", frame.payload());
    };
    let (luma, ls) = sys.plane(0).unwrap();
    let (chroma, cs) = sys.plane(1).unwrap();
    let (x, y) = (W as usize / 2, H as usize / 2);
    let c = (y / 2) * cs + (x / 2) * 2;
    (luma[y * ls + x], chroma[c], chroma[c + 1])
}

/// Limited-range BT.709 luma of an sRGB grey level: the "Video" conversion encodes with
/// the sRGB curve (ADR-0174), so the grey's own code maps straight to limited range.
fn expected_luma(grey: u8) -> u8 {
    let v = f64::from(grey) / 255.0;
    (16.0 + 219.0 * v).round() as u8
}

#[test]
fn a_window_is_captured_composited_and_exported_as_nv12() {
    let Some((mut rig, frames, export, _)) = pipeline("test-window-0", None, &[PixelFormat::Bgra8])
    else {
        return;
    };
    for _ in 0..6 {
        rig.tick();
    }
    let frames = frames.lock().unwrap();
    // The readback of tick i is delivered on tick i + 1.
    assert!(frames.len() >= 4, "only {} frames", frames.len());
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    for (i, frame) in frames.iter().enumerate() {
        let format = frame.format();
        assert_eq!(format.pixel_format, PixelFormat::Nv12);
        assert_eq!(format.size, Size::new(W, H));
        assert_eq!(frame.timestamp(), Tick::of(&cadence, i as u64).time);
        // Each draw is a new generation (render on change, R-03).
        if i > 0 {
            assert!(frame.sequence() > frames[i - 1].sequence());
        }
        // A grey sRGB window: limited-range luma near the grey level, neutral chroma.
        let (y, cb, cr) = centre(frame);
        let near = [32u8, 96, 160]
            .map(expected_luma)
            .iter()
            .any(|e| e.abs_diff(y) <= 2);
        assert!(near, "luma {y}");
        assert!(
            cb.abs_diff(128) <= 2 && cr.abs_diff(128) <= 2,
            "chroma {cb} {cr}"
        );
    }
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
}

#[test]
fn a_camera_in_system_nv12_is_uploaded_decoded_and_exported() {
    let Some((mut rig, frames, _, _)) = pipeline("test-camera-0", Some(Size::new(640, 480)), &[])
    else {
        return;
    };
    for _ in 0..4 {
        rig.tick();
    }
    let frames = frames.lock().unwrap();
    assert!(frames.len() >= 2, "only {} frames", frames.len());
    for frame in frames.iter() {
        assert_eq!(frame.format().pixel_format, PixelFormat::Nv12);
        let (y, _, _) = centre(frame);
        // The test camera's pattern is a grey level of 32, 96 or 160 in every byte.
        assert!((16..=235).contains(&y), "luma {y}");
    }
}

#[test]
fn an_ended_export_passes_on_every_canvas_up_to_the_end_and_none_after() {
    let Some((mut rig, frames, export, end)) =
        pipeline("test-window-0", None, &[PixelFormat::Bgra8])
    else {
        return;
    };
    for _ in 0..3 {
        rig.tick();
    }
    // End at the time of tick 5 before ticks 3 to 5 run, so the export is ending (and
    // passes frames oldest first) while they do. They run without waiting for the GPU,
    // so readbacks may still be in flight at the end and several may complete in the
    // same poll (on the run path the older ones would be dropped as stale; `take_oldest`
    // is checked on its own in rbs-gpu). Three stay within the ring: none is busy.
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    let last = cadence.time_of(5);
    end.end_at(last);
    assert_eq!(end.requested(), Some(last));
    for _ in 0..3 {
        rig.tick_without_waiting();
    }
    assert!(!end.ended(), "no tick past the end ran yet");
    let mut ticks = 0;
    while !end.ended() {
        assert!(ticks < 8, "the export never ended");
        rig.tick();
        ticks += 1;
    }
    let delivered: Vec<Timestamp> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|f| f.timestamp())
        .collect();
    let expected: Vec<Timestamp> = (0..6).map(|i| cadence.time_of(i)).collect();
    assert_eq!(delivered, expected, "every canvas up to the end, in order");
    // Later canvases are not taken.
    for _ in 0..3 {
        rig.tick();
    }
    assert_eq!(frames.lock().unwrap().len(), 6);
    assert!(end.ended());
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
}

#[test]
fn the_capture_node_reports_its_picture_size_and_follows_a_resize() {
    let factory = Arc::new(TestCaptureFactory::new());
    let Some((mut rig, _, _, _, stats)) = pipeline_from(
        Arc::clone(&factory),
        "test-window-0",
        None,
        &[PixelFormat::Bgra8],
        None,
    ) else {
        return;
    };
    let first = stats.picture_size().expect("known once the session opened");
    rig.tick();
    assert_eq!(stats.picture_size(), Some(first));
    let (w, h) = (first.0 / 2, first.1 / 2);
    assert!(factory.resize_target(&TargetId::new("test-window-0"), w, h));
    // The new size arrives with the first frame captured after the resize.
    for _ in 0..4 {
        rig.tick();
        if stats.picture_size() == Some((w, h)) {
            return;
        }
    }
    panic!("still {:?} after the resize", stats.picture_size());
}

#[test]
fn an_export_that_gives_way_skips_the_canvas_after_a_long_tick() {
    let Some((mut rig, frames, export, _end)) =
        pipeline("test-window-0", None, &[PixelFormat::Bgra8])
    else {
        return;
    };
    let long = std::time::Duration::from_millis(GIVE_WAY_MS + 1);
    let budget = std::time::Duration::from_millis(GIVE_WAY_MS);
    // Tick 0 converts; tick 1 follows a long tick, so it passes tick 0's frame on and
    // converts nothing; a tick exactly at the budget still converts.
    rig.tick();
    rig.tick_after(long);
    rig.tick_after(budget);
    rig.tick();
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    let delivered: Vec<Timestamp> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|f| f.timestamp())
        .collect();
    assert_eq!(delivered, vec![cadence.time_of(0), cadence.time_of(2)]);
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
}

// ---- Pause windows (ADR-0124 decision 4) ---------------------------------------------

type Paused = (Rig, Frames, NodeId, Arc<ExportEnd>, Arc<PauseWindow>);

fn paused_pipeline() -> Option<Paused> {
    let pause = Arc::new(PauseWindow::default());
    pipeline_from(
        Arc::new(TestCaptureFactory::new()),
        "test-window-0",
        None,
        &[PixelFormat::Bgra8],
        Some(Arc::clone(&pause)),
    )
    .map(|(rig, frames, export, end, _)| (rig, frames, export, end, pause))
}

/// The times delivered by this thread's last paused pipeline.
fn delivered(_frames: &Frames) -> Vec<Timestamp> {
    TIMES.with(|t| t.borrow().as_ref().unwrap().lock().unwrap().clone())
}

/// `a` and `b` agree within 1 ns per frame: a shift by a pause's length lands within
/// one nanosecond of the frame grid (`Cadence` rounds each position down).
fn assert_times(a: &[Timestamp], b: &[Timestamp]) {
    assert_eq!(a.len(), b.len(), "{a:?} != {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!(x.as_nanos().abs_diff(y.as_nanos()) <= 1, "{a:?} != {b:?}");
    }
}

fn times(range: std::ops::Range<u64>) -> Vec<Timestamp> {
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    range.map(|i| cadence.time_of(i)).collect()
}

#[test]
fn a_paused_export_takes_nothing_in_the_window_and_continues_without_a_gap() {
    let Some((mut rig, frames, export, end, pause)) = paused_pipeline() else {
        return;
    };
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    // Pause from tick 3, written while tick 0 is still ahead.
    pause.pause(cadence.time_of(3).as_nanos()).unwrap();
    end.wake_at(cadence.time_of(3));
    for _ in 0..5 {
        rig.tick();
    }
    // Resume at tick 6, written while paused: ticks 3, 4 and 5 are left out.
    pause.resume(cadence.time_of(6).as_nanos()).unwrap();
    for _ in 0..7 {
        rig.tick();
    }
    // Twelve ticks deliver the canvases of ticks 0..=10 (a readback is out one tick
    // later): 0, 1, 2, then 6..=10 stamped three frames earlier (3..=7).
    assert_times(&delivered(&frames), &times(0..8));
    assert!(!end.ended(), "a paused export is never ended");
    assert_eq!(end.requested(), None);
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
}

#[test]
fn two_pauses_add_up() {
    let Some((mut rig, frames, _, end, pause)) = paused_pipeline() else {
        return;
    };
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    pause.pause(cadence.time_of(2).as_nanos()).unwrap();
    pause.resume(cadence.time_of(4).as_nanos()).unwrap();
    end.wake_at(cadence.time_of(2));
    for _ in 0..6 {
        rig.tick();
    }
    pause.pause(cadence.time_of(8).as_nanos()).unwrap();
    end.wake_at(cadence.time_of(8));
    pause.resume(cadence.time_of(9).as_nanos()).unwrap();
    for _ in 0..6 {
        rig.tick();
    }
    // Canvases of ticks 0..=10: 0, 1, then 4..=7 (as 2..=5), then 9 and 10 (as 6, 7).
    assert_times(&delivered(&frames), &times(0..8));
}

#[test]
fn a_pause_cancelled_before_it_began_leaves_the_export_as_it_was() {
    let Some((mut rig, frames, _, end, pause)) = paused_pipeline() else {
        return;
    };
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    pause.pause(cadence.time_of(5).as_nanos()).unwrap();
    end.wake_at(cadence.time_of(5));
    rig.tick();
    pause.resume(cadence.time_of(5).as_nanos()).unwrap();
    for _ in 0..7 {
        rig.tick();
    }
    // Eight ticks deliver the canvases of ticks 0..=6, unshifted.
    assert_times(&delivered(&frames), &times(0..7));
}

#[test]
fn an_end_while_paused_ends_at_once_and_an_end_after_a_pause_still_ends() {
    let Some((mut rig, frames, _, end, pause)) = paused_pipeline() else {
        return;
    };
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    pause.pause(cadence.time_of(3).as_nanos()).unwrap();
    end.wake_at(cadence.time_of(3));
    for _ in 0..5 {
        rig.tick();
    }
    end.end_at(cadence.time_of(5));
    let mut ticks = 0;
    while !end.ended() {
        assert!(ticks < 4, "the export never ended");
        rig.tick();
        ticks += 1;
    }
    assert_times(&delivered(&frames), &times(0..3));

    // A recording paused and resumed before its end: the end applies in master time.
    let Some((mut rig, frames, _, end, pause)) = paused_pipeline() else {
        return;
    };
    pause.pause(cadence.time_of(2).as_nanos()).unwrap();
    pause.resume(cadence.time_of(4).as_nanos()).unwrap();
    end.wake_at(cadence.time_of(2));
    for _ in 0..6 {
        rig.tick();
    }
    end.end_at(cadence.time_of(7));
    let mut ticks = 0;
    while !end.ended() {
        assert!(ticks < 4, "the export never ended");
        rig.tick();
        ticks += 1;
    }
    // Canvases 0, 1, 4..=7 (stamped 0..6).
    assert_times(&delivered(&frames), &times(0..6));
}

// ---- Hold scene (ADR-0124 phase 2b) --------------------------------------------------

/// Keeps the time and the centre luma of every new frame, not the frame, so the
/// export's buffers come back.
struct LumaProbe {
    desc: NodeDescriptor,
    seen: Arc<Mutex<Vec<(Timestamp, u8)>>>,
    last: Option<(Timestamp, u64)>,
}

impl Node<GpuRuntime> for LumaProbe {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }
    fn prepare(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        Ok(())
    }
    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        if let Some(frame) = ctx.inputs().video(0, 0) {
            let key = (frame.timestamp(), frame.sequence());
            if self.last != Some(key) {
                self.last = Some(key);
                let (y, _, _) = centre(frame);
                self.seen.lock().unwrap().push((frame.timestamp(), y));
            }
        }
        Ok(())
    }
    fn release(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) {}
}

/// A holdable pipeline, the times and lumas it sent, the export, its end and switch.
type Holdable = (
    Rig,
    Arc<Mutex<Vec<(Timestamp, u8)>>>,
    NodeId,
    Arc<ExportEnd>,
    Arc<HoldSwitch>,
);

/// Program: a grey window. Hold scene: an empty compositor (black). Both into one
/// export that can be held.
fn held_pipeline() -> Option<Holdable> {
    held_pipeline_of(false)
}

/// As [`held_pipeline`]; `still` makes the program a white still, a canvas that render
/// on change draws once (R-03).
fn held_pipeline_of(still: bool) -> Option<Holdable> {
    let ctx = gpu()?;
    let (ctl, exec) = channel::<GpuRuntime>(Arc::clone(&ctx), RenderLocal::default());
    let clock = TestClock::new();
    let mut rig = Rig {
        graph: GraphDescription::new(),
        ctl,
        exec,
        ctx,
        clock: clock.clone(),
        tick: 0,
    };
    let request = CaptureRequest::new(TargetId::new("test-window-0"), Arc::new(clock))
        .with_frame_rate(FrameRate::FPS_30)
        .with_pixel_formats(&[PixelFormat::Bgra8]);
    let capture = if still {
        rig.add(Box::new(
            StillSourceNode::new(4, 4, vec![255; 4 * 4 * 4]).unwrap(),
        ))
    } else {
        rig.add(Box::new(
            CaptureSourceNode::new(Arc::new(TestCaptureFactory::new()), request).open_inline(true),
        ))
    };
    let canvas = CanvasDesc {
        width: W,
        height: H,
    };
    let (program, _) = CompositorNode::new(
        canvas,
        4,
        vec![NodeLayer::new(capture, 0, 0.0, 0.0, W as f32, H as f32)],
    );
    let program = rig.add(Box::new(program));
    let (scene, _) = CompositorNode::new(canvas, 4, vec![]);
    let scene = rig.add(Box::new(scene));
    let switch = Arc::new(HoldSwitch::default());
    let export = VideoExportNode::new(YuvFormat::Nv12, W, H, W, H)
        .with_hold(Arc::new(ExportHold::new(Arc::clone(&switch))));
    let end = export.end();
    let export = rig.add(Box::new(export));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let probe = rig.add(Box::new(LumaProbe {
        desc: NodeDescriptor::new(
            NodeTypeId::new_static("org.rbs.test.luma-probe"),
            NodeKind::Output,
            vec![Pin::one("in", LinkKind::Video)],
            vec![],
        ),
        seen: Arc::clone(&seen),
        last: None,
    }));
    rig.graph
        .connect(capture, "video", program, "layers")
        .unwrap();
    rig.graph
        .connect(program, "canvas", export, "canvas")
        .unwrap();
    rig.graph.connect(scene, "canvas", export, "hold").unwrap();
    rig.graph.connect(export, "video", probe, "in").unwrap();
    let report = rig.ctl.apply(&rig.graph).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    rig.exec.swap_pending();
    let _ = rig.ctl.collect();
    Some((rig, seen, export, end, switch))
}

/// Black in limited range is luma 16; the test window's darkest grey is about 30.
const DARK: u8 = 20;

#[test]
fn a_scene_hold_sends_the_scene_with_running_times_across_both_edges() {
    let Some((mut rig, seen, export, end, switch)) = held_pipeline() else {
        return;
    };
    for _ in 0..2 {
        rig.tick();
    }
    // Program readbacks may still be in flight when the hold begins, and scene ones
    // when it ends: ticks around both edges do not wait for the GPU. Whichever
    // readback is late, the properties below hold. Which one is late depends on the
    // GPU's speed, so they do not count frames at the edges: a program readback still
    // in flight when the hold begins is dropped (`hold_tick`), and two that complete on
    // one run-path tick go out as the newer one.
    rig.tick_without_waiting();
    rig.tick_without_waiting();
    switch.hold(HoldPicture::Scene);
    end.wake_at(Timestamp::ZERO);
    rig.tick_without_waiting();
    rig.tick_without_waiting();
    for _ in 0..6 {
        rig.tick();
    }
    switch.release();
    rig.tick_without_waiting();
    rig.tick_without_waiting();
    for _ in 0..6 {
        rig.tick();
    }
    let seen = seen.lock().unwrap().clone();
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    let frame = cadence.time_of(1).as_nanos() + 1;
    // Strictly increasing across both edges. No gap among frames converted on ticks
    // that waited for the GPU and taken on the next tick (the last one is still on its
    // way): ticks 0 and 1, and the last five.
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "{seen:?}");
    let gap = |w: &[(Timestamp, u8)]| w[1].0.as_nanos() - w[0].0.as_nanos() <= frame;
    let waited = |r: std::ops::Range<u64>| r.map(|i| cadence.time_of(i)).collect::<Vec<_>>();
    for run in [waited(0..2), waited(rig.tick - 6..rig.tick - 1)] {
        let got: Vec<_> = seen
            .iter()
            .filter(|(t, _)| run.contains(t))
            .copied()
            .collect();
        assert!(
            got.len() == run.len() && got.windows(2).all(gap),
            "{seen:?}"
        );
    }
    // Program, then the scene (black), then the program again: no program frame
    // inside the scene run, no scene frame after the program is back.
    let dark: Vec<bool> = seen.iter().map(|(_, y)| *y <= DARK).collect();
    let first_dark = dark.iter().position(|d| *d).expect("the scene went out");
    let last_dark = dark.iter().rposition(|d| *d).unwrap();
    assert!(first_dark >= 2, "{seen:?}");
    assert!(dark[first_dark..=last_dark].iter().all(|d| *d), "{seen:?}");
    assert!(!dark[..first_dark].iter().any(|d| *d), "{seen:?}");
    assert!(
        last_dark + 3 < seen.len(),
        "the program came back: {seen:?}"
    );
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
    // Back on the run path: nothing left from the hold path.
    assert!(end.requested().is_none());
}

#[test]
fn a_hold_over_a_still_program_keeps_times_rising_when_the_program_comes_back() {
    let Some((mut rig, seen, export, end, switch)) = held_pipeline_of(true) else {
        return;
    };
    for _ in 0..4 {
        rig.tick();
    }
    switch.hold(HoldPicture::Scene);
    end.wake_at(Timestamp::ZERO);
    for _ in 0..4 {
        rig.tick();
    }
    switch.release();
    for _ in 0..6 {
        rig.tick();
    }
    let got = seen_after(&seen);
    // The program canvas was drawn once, before the hold. Converted again after it,
    // it takes the tick's time: never a time before the hold's frames (R-03).
    assert!(got.windows(2).all(|w| w[0].0 < w[1].0), "{got:?}");
    let dark: Vec<bool> = got.iter().map(|(_, y)| *y <= DARK).collect();
    let last_dark = dark.iter().rposition(|d| *d).expect("the scene went out");
    assert!(
        last_dark + 3 < got.len() && !dark[last_dark + 1..].iter().any(|d| *d),
        "the program came back: {got:?}"
    );

    // Ending on repeats of the still: every tick up to the end goes out, then the
    // export reports the end.
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    let at = cadence.time_of(rig.tick + 2);
    end.end_at(at);
    let mut ticks = 0;
    while !end.ended() {
        assert!(ticks < 6, "the export never ended");
        rig.tick();
        ticks += 1;
    }
    let seen = seen_after(&seen);
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "{seen:?}");
    assert_eq!(seen.last().map(|s| s.0), Some(at), "{seen:?}");
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
}

/// A copy of what a [`LumaProbe`] saw.
fn seen_after(seen: &Mutex<Vec<(Timestamp, u8)>>) -> Vec<(Timestamp, u8)> {
    seen.lock().unwrap().clone()
}

#[test]
fn a_freeze_hold_changed_to_a_scene_keeps_its_times_and_drops_the_program() {
    let Some((mut rig, seen, export, end, switch)) = held_pipeline() else {
        return;
    };
    // The program's readbacks are waited for up to the hold, so the frame frozen is the
    // newest one and none is still in flight when the freeze begins: a program
    // readback in flight then is dropped (`hold_tick`), and whether one is depends on
    // the GPU's speed. From the freeze on, ticks do not wait: the freeze sends the
    // pinned frame whichever readback is late, and so does the scene until its first
    // frame is read back.
    for _ in 0..3 {
        rig.tick();
    }
    switch.hold(HoldPicture::Freeze);
    end.wake_at(Timestamp::ZERO);
    rig.tick_without_waiting();
    rig.tick_without_waiting();
    switch.hold(HoldPicture::Scene);
    rig.tick_without_waiting();
    for _ in 0..5 {
        rig.tick();
    }
    switch.release();
    for _ in 0..5 {
        rig.tick();
    }
    let seen = seen.lock().unwrap().clone();
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_30);
    let frame = cadence.time_of(1).as_nanos() + 1;
    assert!(
        seen.windows(2)
            .all(|w| w[0].0 < w[1].0 && w[1].0.as_nanos() - w[0].0.as_nanos() <= frame),
        "{seen:?}"
    );
    let dark: Vec<bool> = seen.iter().map(|(_, y)| *y <= DARK).collect();
    let first_dark = dark.iter().position(|d| *d).expect("the scene went out");
    let last_dark = dark.iter().rposition(|d| *d).unwrap();
    assert!(dark[first_dark..=last_dark].iter().all(|d| *d), "{seen:?}");
    assert!(
        last_dark + 2 < seen.len(),
        "the program came back: {seen:?}"
    );
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
}

#[test]
fn a_safe_scene_hold_sends_no_program_frame_not_even_on_its_first_tick() {
    // ADR-0250 decision 8: a freeze hold's first tick sends the newest program
    // readback; a safe cut's must not, because that frame may show the accident.
    let Some((mut rig, seen, export, end, switch)) = held_pipeline() else {
        return;
    };
    for _ in 0..3 {
        rig.tick();
    }
    let before = seen.lock().unwrap().len();
    assert!(before > 0, "the program went out before the cut");
    // A program readback may still be in flight: ticks do not wait at the edge.
    rig.tick_without_waiting();
    switch.hold(HoldPicture::SafeScene);
    end.wake_at(Timestamp::ZERO);
    rig.tick_without_waiting();
    rig.tick_without_waiting();
    for _ in 0..6 {
        rig.tick();
    }
    let seen = seen.lock().unwrap().clone();
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "{seen:?}");
    // The frame converted on the tick without waiting just before the switch may go
    // out on the run path; every frame after the switch's first tick is the scene.
    let after = &seen[(before + 1).min(seen.len())..];
    assert!(!after.is_empty(), "the safe scene went out: {seen:?}");
    assert!(after.iter().all(|(_, y)| *y <= DARK), "{seen:?}");
    let health = rig.exec.health(export).unwrap();
    assert_eq!(health.errors, 0, "{health:?}");
}
