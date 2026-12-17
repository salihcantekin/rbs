//! The video encoder and output nodes on a CPU-only partition (spec `io-nodes.md`,
//! "Video encoder node" and "Output node"), with fake ports. Ticks are driven by hand;
//! nothing depends on timing.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::{Bytes, ContainerId};
use rbs_core::time::{Clock, TestClock, Timestamp};
use rbs_core::timing::{Cadence, FrameRate};
use rbs_graph::runtime::{JoinError, PER_TICK_EVENTS, Tick};
use rbs_nodes::encode::CARRY_PACKETS;
use rbs_nodes::output::{DEFAULT_BACKLOG, DEFAULT_BACKLOG_BYTES, WaitClock};
use rbs_nodes::{KeyframeAt, OutputNode, VideoEncoderNode};
use rbs_transport::TransportEvent;
use std::time::Duration;
use support::{
    EncoderState, FakeEncoderFactory, FakeMuxerFactory, FakeTransportFactory, FrameSource, Got,
    Rig, TransportState, encoder_config, file_config,
};

struct Chain {
    rig: Rig,
    encoder: rbs_graph::description::NodeId,
    output: rbs_graph::description::NodeId,
    enc_state: Arc<EncoderState>,
    tx_state: Arc<TransportState>,
    enc_stats: Arc<rbs_nodes::encode::EncoderNodeStats>,
    out_stats: Arc<rbs_nodes::output::OutputNodeStats>,
}

/// source (new frame every `every` ticks) -> encoder -> output (fake muxer + transport).
fn chain(every: u64, packets_per_frame: u64, backlog: usize, tx: Arc<TransportState>) -> Chain {
    chain_with(every, packets_per_frame, backlog, tx, false).0
}

/// [`chain`], with keyframe requests on the encoder when `keyframes` is set.
fn chain_with(
    every: u64,
    packets_per_frame: u64,
    backlog: usize,
    tx: Arc<TransportState>,
    keyframes: bool,
) -> (Chain, Option<Arc<KeyframeAt>>) {
    chain_config(
        every,
        packets_per_frame,
        backlog,
        tx,
        keyframes,
        encoder_config(),
    )
}

/// [`chain_with`] with the encoder opened for `config`.
fn chain_config(
    every: u64,
    packets_per_frame: u64,
    backlog: usize,
    tx: Arc<TransportState>,
    keyframes: bool,
    config: rbs_codec::VideoEncoderConfig,
) -> (Chain, Option<Arc<KeyframeAt>>) {
    chain_built(every, packets_per_frame, tx, keyframes, config, 0, |o| {
        o.with_backlog(backlog)
    })
}

/// [`chain_config`] with packets of `payload_bytes` (0: the fake's default) and the
/// output's backlog set by `backlog`.
fn chain_built(
    every: u64,
    packets_per_frame: u64,
    tx: Arc<TransportState>,
    keyframes: bool,
    config: rbs_codec::VideoEncoderConfig,
    payload_bytes: u64,
    backlog: impl FnOnce(OutputNode) -> OutputNode,
) -> (Chain, Option<Arc<KeyframeAt>>) {
    let mut rig = Rig::new();
    let enc_state = Arc::new(EncoderState::default());
    enc_state
        .packets_per_frame
        .store(packets_per_frame, Ordering::Relaxed);
    enc_state
        .payload_bytes
        .store(payload_bytes, Ordering::Relaxed);
    let encoder =
        VideoEncoderNode::open(Arc::new(FakeEncoderFactory(Arc::clone(&enc_state))), config)
            .unwrap();
    let (encoder, keyframe_at) = if keyframes {
        let (encoder, handle) = encoder.with_keyframe_requests();
        (encoder, Some(handle))
    } else {
        (encoder, None)
    };
    let stream = encoder.stream().clone();
    let enc_stats = encoder.stats();
    let output = backlog(
        OutputNode::new(
            vec![stream],
            Arc::new(FakeTransportFactory(Arc::clone(&tx))),
            file_config(),
        )
        .with_muxer(Arc::new(FakeMuxerFactory), ContainerId::Matroska, None),
    );
    let out_stats = output.stats();

    let source = rig.add(Box::new(FrameSource::new(every)));
    let encoder = rig.add(Box::new(encoder));
    let output = rig.add(Box::new(output));
    rig.graph
        .connect(source, "video", encoder, "video")
        .unwrap();
    rig.graph.connect(encoder, "packets", output, "s0").unwrap();
    let report = rig.apply();
    assert!(report.failed.is_empty(), "{report:?}");
    (
        Chain {
            rig,
            encoder,
            output,
            enc_state,
            tx_state: tx,
            enc_stats,
            out_stats,
        },
        keyframe_at,
    )
}

fn media_times(got: &[Got]) -> Vec<u64> {
    got.iter()
        .filter_map(|g| match g {
            Got::Media { timestamp, .. } => Some(timestamp.as_nanos()),
            _ => None,
        })
        .collect()
}

fn frame_time(index: u64) -> u64 {
    Tick::of(&Cadence::frames(Timestamp::ZERO, FrameRate::FPS_60), index)
        .time
        .as_nanos()
}

#[test]
fn each_new_frame_is_encoded_once_and_the_file_gets_header_media_trailer() {
    let mut c = chain(2, 1, 64, TransportState::logging());
    // The header is written when the output joins, before any tick.
    assert_eq!(c.tx_state.got(), vec![Got::Header]);
    c.rig.ticks(10);
    // Draining runs one final tick (10) on the old schedule, then releases.
    c.rig.drain();

    // Frames 0, 2, ..., 10: each submitted once although it stays on its slot.
    assert_eq!(c.enc_state.submitted.load(Ordering::Relaxed), 6);
    let got = c.tx_state.got();
    assert_eq!(got.first(), Some(&Got::Header));
    assert_eq!(got.last(), Some(&Got::Trailer));
    assert_eq!(
        media_times(&got),
        [0, 2, 4, 6, 8, 10].map(frame_time).to_vec(),
        "{got:?}"
    );
    assert_eq!(c.tx_state.finished.load(Ordering::Relaxed), 1);
    assert_eq!(c.enc_stats.refused.load(Ordering::Relaxed), 0);
}

#[test]
fn connection_events_are_counted_and_the_state_follows_them() {
    let mut c = chain(1, 1, 64, TransportState::logging());
    let push = |c: &Chain, events: Vec<TransportEvent>| {
        c.tx_state.events.lock().unwrap().extend(events);
    };
    let state = |c: &Chain| {
        (
            c.out_stats.connects.load(Ordering::Relaxed),
            c.out_stats.reconnect_attempts.load(Ordering::Relaxed),
            c.out_stats.connected.load(Ordering::Relaxed),
        )
    };
    c.rig.ticks(1);
    assert_eq!(
        state(&c),
        (0, 0, false),
        "not connected before the transport says so"
    );
    push(&c, vec![TransportEvent::Connected]);
    c.rig.ticks(1);
    assert_eq!(state(&c), (1, 0, true));
    push(
        &c,
        vec![
            TransportEvent::Reconnecting { attempt: 1 },
            TransportEvent::Reconnecting { attempt: 2 },
        ],
    );
    c.rig.ticks(1);
    assert_eq!(state(&c), (1, 2, false));
    push(&c, vec![TransportEvent::Connected]);
    c.rig.ticks(1);
    assert_eq!(state(&c), (2, 2, true));
    c.rig.drain();
    assert_eq!(state(&c), (2, 2, false), "released: no longer connected");
}

#[test]
fn a_disconnect_fails_the_output_with_the_transports_error() {
    let mut c = chain(1, 1, 64, TransportState::logging());
    c.rig.ticks(1);
    c.tx_state
        .events
        .lock()
        .unwrap()
        .push(TransportEvent::Disconnected {
            error: rbs_transport::TransportError::Connection("refused (test)".into()),
        });
    c.rig.ticks(2);
    let cause = c.out_stats.failure.get().cloned().unwrap_or_default();
    assert!(
        cause.starts_with("transport disconnected: ") && cause.contains("refused (test)"),
        "{cause}"
    );
    assert!(!c.out_stats.connected.load(Ordering::Relaxed));
}

#[test]
fn a_full_transport_queue_is_backlogged_and_delivered_in_order() {
    let mut c = chain(1, 1, 64, TransportState::logging());
    c.rig.ticks(3);
    c.tx_state.full.store(true, Ordering::Relaxed);
    c.rig.ticks(5);
    c.tx_state.full.store(false, Ordering::Relaxed);
    c.rig.ticks(2);
    c.rig.drain();

    assert_eq!(c.out_stats.backlog_peak.load(Ordering::Relaxed), 5);
    let got = c.tx_state.got();
    assert_eq!(
        media_times(&got),
        (0..=10).map(frame_time).collect::<Vec<_>>()
    );
    assert_eq!(got.last(), Some(&Got::Trailer));
    let health = c.rig.exec.health(c.output);
    assert!(health.is_none_or(|h| h.errors == 0), "{health:?}");
}

#[test]
fn a_backlog_overflow_stops_the_output_instead_of_writing_holes() {
    let mut c = chain(1, 1, 2, TransportState::logging());
    c.tx_state.full.store(true, Ordering::Relaxed);
    c.rig.ticks(4);
    let health = c.rig.exec.health(c.output).unwrap();
    assert!(health.permanent && health.bypassed, "{health:?}");
    assert_eq!(c.out_stats.backlog_peak.load(Ordering::Relaxed), 2);
}

/// A one-packet-per-frame chain with packets of `payload_bytes` (0: the fake's 5 bytes)
/// and the output's backlog set by `backlog`.
fn backlog_chain(payload_bytes: u64, backlog: impl FnOnce(OutputNode) -> OutputNode) -> Chain {
    let tx = TransportState::logging();
    chain_built(1, 1, tx, false, encoder_config(), payload_bytes, backlog).0
}

/// Ticks with a full transport queue until the output fails (at most `limit` ticks);
/// returns the ticks it took.
fn tick_until_failed(c: &mut Chain, limit: u64) -> u64 {
    for n in 1..=limit {
        c.rig.tick();
        if c.out_stats.failure.get().is_some() {
            return n;
        }
    }
    panic!("the output did not fail within {limit} ticks");
}

#[test]
fn large_chunks_hit_the_backlog_byte_bound_long_before_the_item_bound() {
    // One 64 KiB chunk per frame: a muxed fragment stands in for many such packets. The byte
    // bound is set small here so the test holds 4 MiB, not the default's 256 MiB.
    const CHUNK: u64 = 64 * 1024;
    const BOUND: u64 = 4 * 1024 * 1024;
    let mut c = backlog_chain(CHUNK, |o| o.with_backlog_bytes(BOUND as usize));
    c.tx_state.full.store(true, Ordering::Relaxed);
    let ticks = tick_until_failed(&mut c, DEFAULT_BACKLOG as u64);

    let kept = BOUND / CHUNK;
    assert_eq!(ticks, kept + 1);
    assert!(kept < DEFAULT_BACKLOG as u64 / 2);
    // The default bound stops one-megabyte fragments long before the item bound too.
    assert!((DEFAULT_BACKLOG_BYTES as u64 >> 20) < DEFAULT_BACKLOG as u64 / 2);
    assert_eq!(c.out_stats.backlog_peak.load(Ordering::Relaxed), kept);
    assert_eq!(
        c.out_stats.backlog_bytes.load(Ordering::Relaxed),
        kept * CHUNK
    );
    let health = c.rig.exec.health(c.output).unwrap();
    assert!(health.permanent && health.bypassed, "{health:?}");
    let failure = c.out_stats.failure.get().unwrap();
    assert!(failure.contains("destination is too slow"), "{failure}");
}

#[test]
fn small_packets_still_stop_at_the_backlog_item_bound() {
    let mut c = backlog_chain(0, |o| o.with_backlog(300));
    c.tx_state.full.store(true, Ordering::Relaxed);
    let ticks = tick_until_failed(&mut c, 1000);

    // 300 five-byte chunks are far below the default byte bound.
    assert_eq!(ticks, 301);
    assert_eq!(c.out_stats.backlog_peak.load(Ordering::Relaxed), 300);
    assert_eq!(c.out_stats.backlog_bytes.load(Ordering::Relaxed), 300 * 5);
    let failure = c.out_stats.failure.get().unwrap();
    assert!(failure.contains("destination is too slow"), "{failure}");
}

#[test]
fn the_backlog_byte_count_returns_to_zero_once_delivered() {
    let mut c = backlog_chain(0, |o| o.with_backlog(64).with_backlog_bytes(1000));
    c.rig.ticks(2);
    assert_eq!(c.out_stats.backlog_bytes.load(Ordering::Relaxed), 0);
    c.tx_state.full.store(true, Ordering::Relaxed);
    c.rig.ticks(5);
    assert_eq!(c.out_stats.backlog_bytes.load(Ordering::Relaxed), 5 * 5);
    c.tx_state.full.store(false, Ordering::Relaxed);
    c.rig.ticks(1);
    assert_eq!(c.out_stats.backlog_bytes.load(Ordering::Relaxed), 0);
    assert!(c.out_stats.failure.get().is_none());
    c.rig.drain();
    assert_eq!(c.out_stats.backlog_bytes.load(Ordering::Relaxed), 0);
}

#[test]
fn packets_past_the_per_tick_limit_are_carried_over_in_order() {
    // 40 packets per frame against 16 per tick: the carry-over fills and empties.
    let per_frame = 40;
    assert!(per_frame as usize > PER_TICK_EVENTS && (per_frame as usize) < CARRY_PACKETS);
    let mut c = chain(8, per_frame, 4096, TransportState::logging());
    // The final drain tick (23) brings no new frame.
    c.rig.ticks(23);
    c.rig.drain();

    let times = media_times(&c.tx_state.got());
    assert_eq!(times.len(), 3 * per_frame as usize, "frames 0, 8 and 16");
    assert!(
        times.windows(2).all(|w| w[0] < w[1]),
        "out of order: {times:?}"
    );
    assert_eq!(c.enc_stats.overflow_drops.load(Ordering::Relaxed), 0);
    assert_eq!(c.enc_stats.flush_lost.load(Ordering::Relaxed), 0);
}

#[test]
fn a_carry_overflow_drops_to_the_next_keyframe_and_asks_for_one() {
    // 200 packets per frame on every tick overflow the carry-over.
    let mut c = chain(1, 200, 1 << 16, TransportState::logging());
    c.rig.ticks(6);
    assert!(c.enc_stats.overflow_drops.load(Ordering::Relaxed) > 0);
    assert!(c.enc_state.keyframe_requests.load(Ordering::Relaxed) > 0);
    // Every media chunk after the first gap starts a run that begins with a keyframe.
    let got = c.tx_state.got();
    let media: Vec<(u64, bool)> = got
        .iter()
        .filter_map(|g| match g {
            Got::Media { timestamp, key } => Some((timestamp.as_nanos(), *key)),
            _ => None,
        })
        .collect();
    assert!(media[0].1, "the stream starts at a keyframe");
    // (frame index, packet index within the frame) of a media time.
    let place = |t: u64| {
        let f = (0..64).find(|&f| (frame_time(f)..frame_time(f) + 200).contains(&t));
        let f = f.expect("a packet of a known frame");
        (f, t - frame_time(f))
    };
    let mut gaps = 0;
    for pair in media.windows(2) {
        let ((f0, i0), ((f1, i1), key)) = (place(pair[0].0), (place(pair[1].0), pair[1].1));
        let contiguous = (f1 == f0 && i1 == i0 + 1) || (f1 == f0 + 1 && i0 == 199 && i1 == 0);
        if !contiguous {
            gaps += 1;
            assert!(key, "resumed without a keyframe at frame {f1} packet {i1}");
        }
    }
    assert!(gaps > 0, "the test expects at least one gap");
}

#[test]
fn a_restarted_encoder_with_another_stream_fails_permanently() {
    let mut c = chain(1, 1, 64, TransportState::logging());
    c.rig.ticks(2);
    // Standby releases the session; Active again prepares a new one.
    *c.enc_state.extradata.lock().unwrap() = Bytes::from_static(b"other sps");
    c.rig
        .graph
        .set_state(c.encoder, Lifecycle::Standby)
        .unwrap();
    c.rig.apply();
    c.rig.graph.set_state(c.encoder, Lifecycle::Active).unwrap();
    let report = c.rig.apply();
    let failed = report.failed.iter().find(|f| f.0 == c.encoder);
    assert!(failed.is_some(), "{report:?}");
    // `open` (probe), the first `prepare`, the second `prepare`.
    assert_eq!(c.enc_state.sessions.load(Ordering::Relaxed), 3);
}

#[test]
fn an_opened_encoder_holds_no_session_until_prepare() {
    let state = Arc::new(EncoderState::default());
    let node = VideoEncoderNode::open(
        Arc::new(FakeEncoderFactory(Arc::clone(&state))),
        encoder_config(),
    )
    .unwrap();
    assert_eq!(state.sessions.load(Ordering::Relaxed), 1, "probed once");
    assert_eq!(
        state.live.load(Ordering::Relaxed),
        0,
        "installed holds nothing"
    );

    drop(node);

    let c = chain(1, 1, 64, TransportState::logging());
    let mut c = c;
    assert_eq!(
        c.enc_state.live.load(Ordering::Relaxed),
        1,
        "active holds one"
    );
    c.rig
        .graph
        .set_state(c.encoder, Lifecycle::Standby)
        .unwrap();
    c.rig.apply();
    c.rig.tick();
    assert_eq!(
        c.enc_state.live.load(Ordering::Relaxed),
        0,
        "standby holds none"
    );
}

#[test]
fn a_refused_frame_loses_no_packet_of_the_same_tick() {
    // 40 packets per frame every other tick: tick 2 starts by passing 8 carried packets,
    // then its frame is refused. Those 8 must still reach the output.
    let mut c = chain(2, 40, 4096, TransportState::logging());
    c.rig.ticks(2);
    c.enc_state.refuse_next.store(true, Ordering::Relaxed);
    c.rig.ticks(10);
    c.rig.drain();

    assert_eq!(c.enc_stats.refused.load(Ordering::Relaxed), 1);
    let submitted = c.enc_state.submitted.load(Ordering::Relaxed);
    let times = media_times(&c.tx_state.got());
    let lost = c.enc_stats.flush_lost.load(Ordering::Relaxed);
    assert_eq!(
        times.len() as u64 + lost,
        40 * submitted,
        "every packet arrived"
    );
    assert_eq!(
        c.enc_stats.packets.load(Ordering::Relaxed),
        times.len() as u64
    );
    let health = c.rig.exec.health(c.encoder);
    assert!(health.is_none_or(|h| h.errors == 0), "{health:?}");
}

#[test]
fn a_refused_native_frame_keeps_its_tick_and_fails_the_next_for_good() {
    // ADR-0147 decision 9: in a native memory kind the refused frame is a counted drop
    // (the packets of that tick still pass), and the next tick fails permanently so the
    // studio rebuilds the chain with system memory. The fake encoder takes the system
    // frames of the test source; only the configured kind makes the node native.
    let mut config = encoder_config();
    config.memory = rbs_core::media::MemoryKind::Metal;
    let (mut c, _) = chain_config(2, 40, 4096, TransportState::logging(), false, config);
    c.rig.ticks(2);
    c.enc_state.refuse_next.store(true, Ordering::Relaxed);
    c.rig.ticks(4);

    assert_eq!(c.enc_stats.refused.load(Ordering::Relaxed), 1);
    let health = c.rig.exec.health(c.encoder).unwrap();
    assert!(health.permanent, "{health:?}");
    // Every packet produced before the failure reached the output or was counted.
    c.rig.drain();
    let submitted = c.enc_state.submitted.load(Ordering::Relaxed);
    let times = media_times(&c.tx_state.got());
    let lost = c.enc_stats.flush_lost.load(Ordering::Relaxed);
    assert_eq!(times.len() as u64 + lost, 40 * submitted);
}

#[test]
fn an_output_that_wrote_media_refuses_to_restart() {
    let mut c = chain(1, 1, 64, TransportState::logging());
    let clock = TestClock::new();
    c.rig.ctl.set_clock(Arc::new(clock.clone()));
    c.rig.ticks(2);
    // An adapter bug: the executor bypasses the node as recoverable (ADR-0024).
    c.tx_state.panic.store(true, Ordering::Relaxed);
    c.rig.ticks(2);
    c.tx_state.panic.store(false, Ordering::Relaxed);
    let health = c.rig.exec.health(c.output).unwrap();
    assert!(health.bypassed && !health.permanent, "{health:?}");

    // The controller takes the node out, the back-off passes and it prepares the node
    // again: the node must refuse instead of opening (and truncating) the destination
    // a second time.
    let mut refused = false;
    for _ in 0..6 {
        clock.advance(Duration::from_secs(60));
        let report = c.rig.apply();
        let prepared = report
            .failed
            .iter()
            .any(|f| f.0 == c.output && matches!(f.1, JoinError::Prepare(_)));
        if prepared {
            refused = true;
            break;
        }
        c.rig.tick();
    }
    assert!(refused, "the output was not prepared again");
    assert_eq!(c.tx_state.started.load(Ordering::Relaxed), 1);
    assert_eq!(
        c.out_stats.failure.get().map(String::as_str),
        Some("an output that wrote media cannot restart")
    );
}

#[test]
fn a_muxer_failure_keeps_its_cause() {
    let mut c = chain(1, 1, 64, TransportState::logging());
    c.rig.ticks(1);
    // Media goes nowhere: the output fails for good and says why.
    c.tx_state.closed.store(true, Ordering::Relaxed);
    c.rig.ticks(1);
    let health = c.rig.exec.health(c.output).unwrap();
    assert!(health.permanent, "{health:?}");
    let failure = c.out_stats.failure.get().cloned().unwrap_or_default();
    assert!(failure.starts_with("transport: "), "{failure}");
}

#[test]
fn release_gives_up_on_a_full_queue_without_sleeping() {
    let clock = Arc::new(StepClock::default());
    let tx = TransportState::logging();
    let mut rig = Rig::new();
    let state = Arc::new(EncoderState::default());
    let encoder = VideoEncoderNode::open(
        Arc::new(FakeEncoderFactory(Arc::clone(&state))),
        encoder_config(),
    )
    .unwrap();
    let output = OutputNode::new(
        vec![encoder.stream().clone()],
        Arc::new(FakeTransportFactory(Arc::clone(&tx))),
        file_config(),
    )
    .with_muxer(Arc::new(FakeMuxerFactory), ContainerId::Matroska, None)
    .with_finish_timeout(Duration::from_secs(5))
    .with_wait_clock(Arc::clone(&clock) as Arc<dyn WaitClock>);
    let stats = output.stats();
    let source = rig.add(Box::new(FrameSource::new(1)));
    let encoder = rig.add(Box::new(encoder));
    let output = rig.add(Box::new(output));
    rig.graph
        .connect(source, "video", encoder, "video")
        .unwrap();
    rig.graph.connect(encoder, "packets", output, "s0").unwrap();
    rig.apply();
    rig.ticks(2);
    tx.full.store(true, Ordering::Relaxed);
    rig.ticks(3);
    rig.drain();

    // 5 s in 5 ms steps, all on the test clock.
    assert_eq!(clock.pauses.load(Ordering::Relaxed), 1000);
    assert!(stats.finish_lost.load(Ordering::Relaxed) >= 3);
    assert_eq!(tx.finished.load(Ordering::Relaxed), 1);
    assert!(!tx.got().contains(&Got::Trailer));
}

#[test]
fn an_abandoned_output_releases_without_waiting_delivering_or_finishing() {
    let clock = Arc::new(StepClock::default());
    let tx = TransportState::logging();
    let mut rig = Rig::new();
    let state = Arc::new(EncoderState::default());
    let encoder = VideoEncoderNode::open(
        Arc::new(FakeEncoderFactory(Arc::clone(&state))),
        encoder_config(),
    )
    .unwrap();
    let output = OutputNode::new(
        vec![encoder.stream().clone()],
        Arc::new(FakeTransportFactory(Arc::clone(&tx))),
        file_config(),
    )
    .with_muxer(Arc::new(FakeMuxerFactory), ContainerId::Matroska, None)
    .with_finish_timeout(Duration::from_secs(5))
    .with_wait_clock(Arc::clone(&clock) as Arc<dyn WaitClock>);
    let stats = output.stats();
    let abandon = output.abandon_switch();
    let source = rig.add(Box::new(FrameSource::new(1)));
    let encoder = rig.add(Box::new(encoder));
    let output = rig.add(Box::new(output));
    rig.graph
        .connect(source, "video", encoder, "video")
        .unwrap();
    rig.graph.connect(encoder, "packets", output, "s0").unwrap();
    rig.apply();
    rig.ticks(2);
    // A stalled destination: the transport takes nothing more.
    tx.full.store(true, Ordering::Relaxed);
    rig.ticks(3);
    abandon.store(true, Ordering::Release);
    rig.drain();

    // No wait, no tail, no `finish`: what was backlogged is counted as lost.
    assert_eq!(clock.pauses.load(Ordering::Relaxed), 0);
    assert!(stats.finish_lost.load(Ordering::Relaxed) >= 3);
    assert_eq!(tx.finished.load(Ordering::Relaxed), 0);
    assert!(!tx.got().contains(&Got::Trailer));
    assert!(!stats.connected.load(Ordering::Relaxed));
}

/// A wait clock that moves forward by each pause instead of sleeping.
#[derive(Default)]
struct StepClock {
    clock: TestClock,
    pauses: std::sync::atomic::AtomicU64,
}

impl WaitClock for StepClock {
    fn now(&self) -> Timestamp {
        self.clock.now()
    }
    fn pause(&self, duration: Duration) {
        self.pauses.fetch_add(1, Ordering::Relaxed);
        self.clock.advance(duration);
    }
}

#[test]
fn steady_state_ticks_do_not_allocate() {
    let tx = Arc::new(TransportState::default()); // no logging
    let mut c = chain(1, 1, 64, tx);
    c.rig.ticks(4);
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_60);
    let start = c.rig.tick;
    let steady = allocation_counter::measure(|| {
        for i in start..start + 200 {
            c.rig.exec.run_tick(Tick::of(&cadence, i));
        }
    });
    assert_eq!(steady.count_total, 0, "steady-state ticks allocated");
    assert_eq!(c.enc_state.submitted.load(Ordering::Relaxed), 204);
    // Header + one chunk per frame.
    assert_eq!(c.tx_state.sent.load(Ordering::Relaxed), 1 + 204);
}

#[test]
fn the_final_tick_flushes_frames_the_encoder_held_back() {
    let mut c = chain(1, 3, 64, TransportState::logging());
    c.enc_state.hold_frames.store(2, Ordering::Relaxed);
    c.rig.ticks(10);
    c.rig.drain_with_final_tick();

    // Frames 0..=10: the final tick submits frame 10 and flushes 9 and 10 with it.
    let times = media_times(&c.tx_state.got());
    assert_eq!(times.len(), 11 * 3, "{times:?}");
    assert_eq!(times.last(), Some(&(frame_time(10) + 2)));
    assert_eq!(c.enc_stats.flushes.load(Ordering::Relaxed), 1);
    assert_eq!(c.enc_stats.flush_lost.load(Ordering::Relaxed), 0);
    assert_eq!(c.tx_state.got().last(), Some(&Got::Trailer));
}

#[test]
fn without_a_final_tick_held_frames_are_counted_as_lost() {
    // A live edit removes the encoder without a final tick: nothing marks the end of
    // the stream, so what the session holds is lost and counted.
    let mut c = chain(1, 3, 64, TransportState::logging());
    c.enc_state.hold_frames.store(2, Ordering::Relaxed);
    c.rig.ticks(10);
    c.rig.drain();

    assert_eq!(c.enc_stats.flushes.load(Ordering::Relaxed), 0);
    assert_eq!(c.enc_stats.flush_lost.load(Ordering::Relaxed), 2 * 3);
    assert_eq!(media_times(&c.tx_state.got()).len(), 9 * 3);
}

#[test]
fn a_flush_past_the_per_tick_limit_counts_what_one_final_tick_cannot_pass() {
    // 10 packets per frame, two frames held: the final tick's flush yields 30 packets
    // against 16 per tick. The rest is carried and counted, never silently dropped.
    let mut c = chain(1, 10, 64, TransportState::logging());
    c.enc_state.hold_frames.store(2, Ordering::Relaxed);
    c.rig.ticks(10);
    c.rig.drain_with_final_tick();

    let delivered = media_times(&c.tx_state.got()).len() as u64;
    let lost = c.enc_stats.flush_lost.load(Ordering::Relaxed);
    assert_eq!(delivered + lost, 11 * 10);
    assert_eq!(lost, 30 - PER_TICK_EVENTS as u64);
}

// ---- Keyframe at a time (ADR-0124 decision 7) ----------------------------------------

fn forced(c: &Chain) -> Vec<u64> {
    c.enc_state.forced.lock().unwrap().clone()
}

#[test]
fn a_keyframe_request_lands_on_the_first_frame_at_or_after_its_time() {
    let (mut c, k) = chain_with(1, 1, 64, TransportState::logging(), true);
    let k = k.unwrap();
    k.request(Timestamp::from_nanos(frame_time(5)));
    c.rig.ticks(10);
    assert_eq!(forced(&c), vec![frame_time(5)]);
    assert_eq!(c.enc_stats.keyframes_requested.load(Ordering::Relaxed), 1);
    assert_eq!(k.pending(), None, "a served request is gone");
    assert_eq!(c.enc_state.submitted.load(Ordering::Relaxed), 10);
}

#[test]
fn a_time_between_frames_is_served_by_the_next_frame() {
    // A new frame every second tick: frames at 0, 2, 4, 6, ...
    let (mut c, k) = chain_with(2, 1, 64, TransportState::logging(), true);
    k.unwrap().request(Timestamp::from_nanos(frame_time(3)));
    c.rig.ticks(10);
    assert_eq!(forced(&c), vec![frame_time(4)]);
}

#[test]
fn a_time_already_passed_is_served_by_the_next_frame() {
    let (mut c, k) = chain_with(1, 1, 64, TransportState::logging(), true);
    let k = k.unwrap();
    c.rig.ticks(6);
    k.request(Timestamp::ZERO);
    c.rig.ticks(2);
    assert_eq!(forced(&c), vec![frame_time(6)]);
}

#[test]
fn of_two_waiting_requests_the_earlier_wins_and_a_later_one_after_it_is_kept() {
    let (mut c, k) = chain_with(1, 1, 64, TransportState::logging(), true);
    let k = k.unwrap();
    k.request(Timestamp::from_nanos(frame_time(7)));
    k.request(Timestamp::from_nanos(frame_time(3)));
    assert_eq!(k.pending(), Some(Timestamp::from_nanos(frame_time(3))));
    c.rig.ticks(5);
    assert_eq!(forced(&c), vec![frame_time(3)]);
    k.request(Timestamp::from_nanos(frame_time(8)));
    c.rig.ticks(5);
    assert_eq!(forced(&c), vec![frame_time(3), frame_time(8)]);
    assert_eq!(c.enc_stats.keyframes_requested.load(Ordering::Relaxed), 2);
}

#[test]
fn a_refused_keyframe_request_is_counted_and_the_stream_goes_on() {
    let (mut c, k) = chain_with(1, 1, 64, TransportState::logging(), true);
    c.enc_state
        .refuse_reconfigure
        .store(true, Ordering::Relaxed);
    k.unwrap().request(Timestamp::from_nanos(frame_time(2)));
    c.rig.ticks(5);
    assert_eq!(c.enc_stats.keyframes_refused.load(Ordering::Relaxed), 1);
    assert_eq!(c.enc_stats.keyframes_requested.load(Ordering::Relaxed), 0);
    assert_eq!(c.enc_state.submitted.load(Ordering::Relaxed), 5);
    assert_eq!(media_times(&c.tx_state.got()).len(), 5);
}

#[test]
fn keyframe_requests_add_no_allocation_per_tick() {
    let tx = Arc::new(TransportState::default()); // no logging
    let (mut c, k) = chain_with(1, 1, 64, tx, true);
    let k = k.unwrap();
    c.rig.ticks(4);
    let cadence = Cadence::frames(Timestamp::ZERO, FrameRate::FPS_60);
    let start = c.rig.tick;
    k.request(Timestamp::from_nanos(frame_time(start + 50)));
    // The fake encoder's record of forced frames is the test's, not the node's.
    c.enc_state.forced.lock().unwrap().reserve(8);
    let steady = allocation_counter::measure(|| {
        for i in start..start + 200 {
            c.rig.exec.run_tick(Tick::of(&cadence, i));
        }
    });
    assert_eq!(
        steady.count_total, 0,
        "ticks with a keyframe request allocated"
    );
    assert_eq!(c.enc_stats.keyframes_requested.load(Ordering::Relaxed), 1);
}
