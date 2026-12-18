//! Simulations of a camera feeding the render tick through the hand-off ring (ADR-0265).
//!
//! Virtual time only: frames are captured on the camera's clock, arrive after a
//! seeded random delay, and render ticks run on their own clock. Each run counts the
//! ticks whose picture advanced by a number of frames the two rates cannot explain
//! (a repeat where a new frame was due, or a skipped frame): once for the newest frame
//! at each tick (`Ring::take`, before ADR-0265) and once for the paced read
//! (`Ring::take_due`). Deterministic: no sleeps, no wall clock, fixed seeds.
//!
//! `cargo test -p rbs-capture --test pacing_simulation -- --nocapture` prints the table
//! used in the ADR's measurement note.

use rbs_capture::handoff::{FrameMeta, FramePacing, Ring, paced_ring_slots};
use rbs_core::time::Timestamp;

const MS: f64 = 1_000_000.0;

/// Seeded xorshift, uniform in `0..1`.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Clone, Copy)]
struct Scenario {
    /// Camera frame interval in ns.
    source: f64,
    /// Render tick interval in ns.
    render: f64,
    /// Fixed capture-to-arrival latency in ns.
    latency: f64,
    /// Arrival jitter, uniform `0..jitter` ns, on top of `latency`.
    jitter: f64,
    /// Timestamps are the arrival time (delivery-stamped) instead of capture time.
    stamped_at_arrival: bool,
    /// Simulated seconds.
    seconds: f64,
    /// Frames the consumer holds at once (the capture node holds 1; invariant 9
    /// allows `capture.frames.in_flight`, 3 for the camera adapters). A slot the
    /// producer is filling at a tick counts here too.
    held: usize,
    /// Slots of the ring (the camera adapters: `paced_ring_slots(3)`).
    slots: usize,
    /// Every this many frames, one delivery stalls by `stall` ns (0: never).
    stall_every: u64,
    stall: f64,
    /// Every this many ticks, the render worker misses one (0: never).
    skip_tick_every: u64,
    /// From this second on the camera runs at `late_source` ns per frame (0: never).
    switch_at: f64,
    late_source: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Read {
    Newest,
    Paced,
}

struct Outcome {
    /// Ticks whose advance the rates cannot explain.
    bad: u64,
    /// Ticks counted.
    ticks: u64,
    /// Counted ticks that showed no new frame.
    repeats: u64,
    /// Largest delay the pacing learned, ns.
    delay: u64,
    /// The delay at the end of the run, ns.
    end_delay: u64,
}

fn run(s: Scenario, phase: f64, read: Read, seed: u64) -> Outcome {
    let ids: Vec<u64> = (1..=s.slots as u64).collect();
    let ring = Ring::new(&ids).with_pending_limit(3);
    let mut pacing = FramePacing::new();
    let mut rng = Rng(seed | 1);
    let start = 1_000.0 * MS;
    let end = start + s.seconds * 1_000.0 * MS;
    let warm_up = start + 1_000.0 * MS;

    let mut next_frame = 0u64;
    let mut arrival = start + s.latency + rng.next() * s.jitter;
    let mut capture = start;
    let mut tick_index = 0u64;
    let mut shown: Option<u64> = None;
    let mut out = Outcome {
        bad: 0,
        ticks: 0,
        repeats: 0,
        delay: 0,
        end_delay: 0,
    };
    let mut held_slots = std::collections::VecDeque::new();
    let mut max_delay = 0;
    let switch = start + s.switch_at * 1_000.0 * MS;
    loop {
        let tick = start + phase + tick_index as f64 * s.render;
        if tick > end {
            break;
        }
        // Frames that arrived by this tick are published first; arrival order follows
        // capture order (a camera never reorders frames).
        while arrival <= tick {
            let stamp = if s.stamped_at_arrival {
                arrival
            } else {
                capture
            };
            if let Some(slot) = ring.claim() {
                ring.publish(
                    slot,
                    FrameMeta::new(stamp as u64, next_frame, capture as u64, 64, 32),
                );
            } else {
                ring.count_drop();
            }
            next_frame += 1;
            let interval = if s.switch_at > 0.0 && capture >= switch {
                s.late_source
            } else {
                s.source
            };
            capture += interval;
            let mut next = capture + s.latency + rng.next() * s.jitter;
            if s.stall_every > 0 && next_frame.is_multiple_of(s.stall_every) {
                next += s.stall;
            }
            arrival = next.max(arrival + 1.0);
        }
        if s.skip_tick_every > 0 && tick_index % s.skip_tick_every == s.skip_tick_every - 1 {
            // The worker missed this tick: nothing reads, the picture stays.
            tick_index += 1;
            continue;
        }
        let taken = match read {
            Read::Newest => ring.take(),
            Read::Paced => ring.take_due(&mut pacing, Timestamp::from_nanos(tick as u64)),
        };
        let advance = match taken {
            Some((slot, meta)) => {
                held_slots.push_back(slot);
                if held_slots.len() > s.held.max(1)
                    && let Some(old) = held_slots.pop_front()
                {
                    ring.release(old as u64);
                }
                let advance = shown.map_or(1, |s| meta.sequence as i64 - s as i64);
                shown = Some(meta.sequence);
                advance
            }
            None => 0,
        };
        if tick >= warm_up && shown.is_some() {
            out.ticks += 1;
            if advance == 0 {
                out.repeats += 1;
            }
            // The rates in effect at this tick (a camera may switch rate).
            let source = if s.switch_at > 0.0 && tick >= switch {
                s.late_source
            } else {
                s.source
            };
            let ratio = s.render / source;
            let (low, high) = (ratio.floor() as i64, ratio.ceil() as i64);
            if advance < low || advance > high {
                out.bad += 1;
            }
        }
        max_delay = max_delay.max(pacing.delay());
        tick_index += 1;
    }
    for old in held_slots {
        ring.release(old as u64);
    }
    ring.clear();
    assert!(ring.is_idle());
    assert_eq!(ring.misuses(), 0);
    out.delay = max_delay;
    out.end_delay = pacing.delay();
    out
}

/// Runs `s` at phases across one source interval, in 1 ms steps.
fn sweep(s: Scenario, read: Read) -> (u64, u64, u64) {
    let mut bad = 0;
    let mut ticks = 0;
    let mut delay = 0;
    let steps = (s.source / MS).ceil() as u64;
    for step in 0..steps {
        let o = run(s, step as f64 * MS, read, 0x9e37_79b9 ^ step);
        bad += o.bad;
        ticks += o.ticks;
        delay = delay.max(o.delay);
    }
    (bad, ticks, delay)
}

fn report(name: &str, s: Scenario) -> ((u64, u64, u64), (u64, u64, u64)) {
    let newest = sweep(s, Read::Newest);
    let paced = sweep(s, Read::Paced);
    let pct = |(bad, ticks, _): (u64, u64, u64)| 100.0 * bad as f64 / ticks.max(1) as f64;
    // Test output for the measurement note, not library logging (CLAUDE.md rule 20).
    println!(
        "{name:<34} newest {:>5} of {} bad ({:.2}%) | paced {:>3} bad ({:.2}%), delay up to {:.1} ms",
        newest.0,
        newest.1,
        pct(newest),
        paced.0,
        pct(paced),
        paced.2 as f64 / MS
    );
    (newest, paced)
}

const CAM_LINK: Scenario = Scenario {
    source: 1_000.0 * MS / 30.0,
    render: 1_000.0 * MS / 30.0,
    latency: 2.0 * MS,
    jitter: 6.0 * MS,
    stamped_at_arrival: false,
    seconds: 10.0,
    held: 1,
    slots: paced_ring_slots(3),
    stall_every: 0,
    stall: 0.0,
    skip_tick_every: 0,
    switch_at: 0.0,
    late_source: 0.0,
};

#[test]
fn thirty_on_thirty_with_device_timestamps() {
    let (newest, paced) = report("30 on 30, device stamps", CAM_LINK);
    assert!(
        newest.0 > 100,
        "the simulation shows the beat: {}",
        newest.0
    );
    assert!(paced.0 <= 2, "paced read: {} bad ticks", paced.0);
    assert!(paced.2 < 10 * MS as u64, "delay {} ns", paced.2);
}

#[test]
fn thirty_on_thirty_with_delivery_timestamps() {
    let s = Scenario {
        stamped_at_arrival: true,
        ..CAM_LINK
    };
    let (newest, paced) = report("30 on 30, delivery stamps", s);
    assert!(newest.0 > 100);
    assert!(paced.0 <= 2, "paced read: {} bad ticks", paced.0);
}

#[test]
fn sixty_on_thirty() {
    let s = Scenario {
        source: 1_000.0 * MS / 60.0,
        ..CAM_LINK
    };
    let (_, paced) = report("60 on 30, device stamps", s);
    assert!(paced.0 <= 2, "paced read: {} bad ticks", paced.0);
}

#[test]
fn thirty_on_sixty() {
    let s = Scenario {
        render: 1_000.0 * MS / 60.0,
        ..CAM_LINK
    };
    let (_, paced) = report("30 on 60, device stamps", s);
    assert!(paced.0 <= 2, "paced read: {} bad ticks", paced.0);
}

#[test]
fn twenty_five_on_thirty() {
    let s = Scenario {
        source: 1_000.0 * MS / 25.0,
        ..CAM_LINK
    };
    let (_, paced) = report("25 on 30, device stamps", s);
    assert!(paced.0 <= 2, "paced read: {} bad ticks", paced.0);
}

#[test]
fn drifting_camera_clock_gives_at_most_the_beat() {
    // 29.97 on 30 for 60 s: the phase moves 60 ms, almost two source intervals, so
    // the true beat repeats a frame about twice.
    let s = Scenario {
        source: 1_001.0 * MS / 30.0,
        seconds: 60.0,
        ..CAM_LINK
    };
    let newest = run(s, 0.0, Read::Newest, 11);
    let paced = run(s, 0.0, Read::Paced, 11);
    println!(
        "{:<34} newest {} bad, {} repeats | paced {} bad, {} repeats of {} ticks",
        "29.97 on 30, 60 s", newest.bad, newest.repeats, paced.bad, paced.repeats, paced.ticks
    );
    assert!(paced.bad <= 3, "paced read: {} bad ticks", paced.bad);
    // 59 s at 30 fps against 29.97 fps: about two frames fewer than ticks.
    assert!(paced.repeats <= 4, "paced read: {} repeats", paced.repeats);
    assert!(newest.bad > paced.bad);
}

#[test]
fn late_frames_raise_the_delay_once_then_stay_smooth() {
    // A device that delivers 20-28 ms after capture with device stamps.
    let s = Scenario {
        latency: 20.0 * MS,
        jitter: 8.0 * MS,
        ..CAM_LINK
    };
    let (_, paced) = report("30 on 30, 20-28 ms latency", s);
    assert!(paced.0 <= 2, "paced read: {} bad ticks", paced.0);
    assert!(paced.2 >= 20 * MS as u64 && paced.2 <= 40 * MS as u64);
}

#[test]
fn three_frames_held_and_one_stall_never_halve_the_rate() {
    // The consumer holds `in_flight` frames, and one delivery in 300 stalls 60 ms
    // (review of ADR-0265, finding 1): the picture keeps one frame per tick.
    let s = Scenario {
        held: 3,
        stall_every: 300,
        stall: 60.0 * MS,
        seconds: 40.0,
        ..CAM_LINK
    };
    let newest = run(s, 5.0 * MS, Read::Newest, 3);
    let paced = run(s, 5.0 * MS, Read::Paced, 3);
    println!(
        "{:<34} newest {} bad, {} repeats | paced {} bad, {} repeats of {} ticks, end delay {:.1} ms",
        "30 on 30, 3 held, 60 ms stalls",
        newest.bad,
        newest.repeats,
        paced.bad,
        paced.repeats,
        paced.ticks,
        paced.end_delay as f64 / MS
    );
    // Each stall costs at most a repeat and a skip around it (three stalls).
    assert!(paced.bad <= 3 * 4, "paced read: {} bad ticks", paced.bad);
    assert!(
        paced.repeats <= 3 * 3,
        "paced read: {} repeats",
        paced.repeats
    );
    // A stall does not set the delay for the rest of the session.
    assert!(
        paced.end_delay < 15 * MS as u64,
        "end delay {} ns",
        paced.end_delay
    );
}

#[test]
fn a_late_render_worker_does_not_disturb_the_pacing() {
    // Every 50th tick is missed by the worker (its frames go to the next tick).
    let s = Scenario {
        skip_tick_every: 50,
        ..CAM_LINK
    };
    let paced = run(s, 5.0 * MS, Read::Paced, 5);
    println!(
        "{:<34} paced {} bad of {} ticks",
        "30 on 30, every 50th tick missed", paced.bad, paced.ticks
    );
    // Only the tick after each missed one advances by two (the missed frame), about
    // 9 in 10 s; nothing else.
    assert!(paced.bad <= 10, "paced read: {} bad ticks", paced.bad);
}

#[test]
fn a_camera_that_changes_rate_keeps_up() {
    // Low light: the camera drops from 30 to 25 fps after 4 s.
    let s = Scenario {
        switch_at: 4.0,
        late_source: 1_000.0 * MS / 25.0,
        ..CAM_LINK
    };
    let paced = run(s, 5.0 * MS, Read::Paced, 9);
    println!(
        "{:<34} paced {} bad of {} ticks",
        "30 then 25 on 30", paced.bad, paced.ticks
    );
    assert!(paced.bad <= 3, "paced read: {} bad ticks", paced.bad);
}

#[test]
fn latency_above_the_cap_is_no_worse_than_newest() {
    // Timestamps 80-88 ms before arrival: more than the two periods three waiting
    // frames can cover. Pacing cannot help such a device (the ADR says so; adapters
    // report frames over the cap at stop), but it must not make it worse.
    let s = Scenario {
        latency: 80.0 * MS,
        jitter: 8.0 * MS,
        ..CAM_LINK
    };
    let (newest, paced) = report("30 on 30, 80-88 ms latency (cap)", s);
    assert!(
        paced.0 <= newest.0,
        "paced {} vs newest {}",
        paced.0,
        newest.0
    );
}

#[test]
fn a_consumer_holding_its_in_flight_frames_still_gets_paced_frames() {
    // SC-PC, Logitech BRIO at 30 fps on the D3D11 path (2026-12-18): the capture node
    // and the GPU importer's hand-back hold the three in-flight frames, and the reader
    // fills a fourth slot. In a ring of five, no slot was left for a frame to wait in:
    // frames were shown before they were due or taken back, repeating and skipping
    // about one frame in twelve, as the newest-frame read did.
    let s = Scenario {
        held: 4,
        slots: 5,
        ..CAM_LINK
    };
    let (newest, too_small) = report("30 on 30, 4 held, 5 slots", s);
    assert!(
        too_small.0 * 2 > newest.0,
        "five slots leave no room to wait: {} vs newest {}",
        too_small.0,
        newest.0
    );
    let s = Scenario {
        held: 4,
        ..CAM_LINK
    };
    let (_, paced) = report("30 on 30, 4 held, paced slots", s);
    assert!(paced.0 <= 2, "paced read: {} bad ticks", paced.0);
}
