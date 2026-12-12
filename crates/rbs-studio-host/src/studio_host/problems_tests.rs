//! Tests of the problem watch (ADR-0237), with explicit timestamps and no clock.

use super::*;

fn at(secs: u64) -> Timestamp {
    Timestamp::from_nanos(secs * 1_000_000_000)
}

const REC: OutputKey = OutputKey {
    canvas: OutputCanvas::Main,
    stream: false,
};
const STREAM: OutputKey = OutputKey {
    canvas: OutputCanvas::Main,
    stream: true,
};

fn out(key: OutputKey, encoder: u64, gpu: u64, network: u64) -> WatchedOutput {
    WatchedOutput {
        key,
        run: 1,
        encoder,
        gpu,
        network,
    }
}

fn lag(key: OutputKey) -> WatchAlert {
    WatchAlert {
        kind: AlertKind::Lag,
        level: Level::Warning,
        output: Some(key),
        text: Message::recording_protection_stream_losing_frames(),
    }
}

fn dest(id: u32, state: DestinationState) -> WatchedDestination {
    WatchedDestination {
        canvas: OutputCanvas::Main,
        id,
        name: format!("Dest {id}"),
        state,
    }
}

#[test]
fn nothing_wrong_lists_nothing_and_tells_nothing() {
    let mut w = ProblemWatch::new();
    for t in 0..20 {
        let step = w.step(
            at(t),
            &WatchSample {
                outputs: vec![out(REC, 0, 0, 0)],
                destinations: vec![dest(1, DestinationState::Live)],
                ..WatchSample::default()
            },
        );
        assert_eq!(step, WatchStep::default());
    }
    assert_eq!(w.summary(), None);
}

#[test]
fn a_lag_is_named_by_the_counter_that_grew_most_in_the_window() {
    let mut w = ProblemWatch::new();
    // Early export drops, then the encoder falls behind for the last seconds.
    let counts = [(0, 50), (0, 50), (10, 50), (30, 50), (60, 50)];
    let mut last = WatchStep::default();
    for (t, (enc, gpu)) in counts.into_iter().enumerate() {
        let alerts = if t == 4 { vec![lag(REC)] } else { Vec::new() };
        last = w.step(
            at(t as u64),
            &WatchSample {
                alerts,
                outputs: vec![out(REC, enc, gpu, 0)],
                ..WatchSample::default()
            },
        );
    }
    assert_eq!(last.problems.len(), 1);
    assert_eq!(
        last.problems[0].kind,
        ProblemKind::Lag {
            stream: false,
            cause: LossCause::Encoder
        }
    );
    assert_eq!(last.problems[0].text, Message::problem_recording_encoder());
    assert_eq!(last.new, last.problems);
}

#[test]
fn a_stream_losing_frames_to_the_network_says_the_connection_is_slow() {
    let mut w = ProblemWatch::new();
    let mut last = WatchStep::default();
    for t in 0..4u64 {
        last = w.step(
            at(t),
            &WatchSample {
                alerts: if t == 3 {
                    vec![lag(STREAM)]
                } else {
                    Vec::new()
                },
                outputs: vec![out(STREAM, 1, 2, 40 * t)],
                ..WatchSample::default()
            },
        );
    }
    assert_eq!(last.problems[0].text, Message::problem_stream_network());
    assert_eq!(last.problems[0].level, ProblemLevel::Warning);
}

#[test]
fn a_recording_never_blames_the_network() {
    let mut w = ProblemWatch::new();
    let mut last = WatchStep::default();
    for t in 0..4u64 {
        last = w.step(
            at(t),
            &WatchSample {
                alerts: if t == 3 { vec![lag(REC)] } else { Vec::new() },
                outputs: vec![out(REC, 0, 5 * t, 999 * t)],
                ..WatchSample::default()
            },
        );
    }
    assert_eq!(
        last.problems[0].kind,
        ProblemKind::Lag {
            stream: false,
            cause: LossCause::Gpu
        }
    );
}

#[test]
fn a_reconnecting_destination_is_a_problem_after_the_hold_and_clears_after_the_strip_hold() {
    let mut w = ProblemWatch::new();
    let sample = |state| WatchSample {
        destinations: vec![dest(1, DestinationState::Live), dest(2, state)],
        ..WatchSample::default()
    };
    assert!(
        w.step(at(0), &sample(DestinationState::Live))
            .problems
            .is_empty()
    );
    assert!(
        w.step(at(1), &sample(DestinationState::Reconnecting))
            .problems
            .is_empty()
    );
    assert!(
        w.step(at(3), &sample(DestinationState::Reconnecting))
            .problems
            .is_empty()
    );
    let step = w.step(at(4), &sample(DestinationState::Reconnecting));
    assert_eq!(step.problems.len(), 1);
    assert_eq!(step.problems[0].level, ProblemLevel::Critical);
    assert_eq!(
        step.problems[0].text,
        Message::problem_connection_lost("Dest 2")
    );
    assert_eq!(step.new.len(), 1);
    // Live again at once: the strip still holds it until 10 s after it appeared.
    assert_eq!(
        w.step(at(5), &sample(DestinationState::Live))
            .problems
            .len(),
        1
    );
    assert!(
        w.step(at(5), &sample(DestinationState::Live))
            .new
            .is_empty()
    );
    assert!(
        w.step(at(14), &sample(DestinationState::Live))
            .problems
            .is_empty()
    );
}

#[test]
fn a_destination_that_never_connects_is_named_after_ten_seconds() {
    let mut w = ProblemWatch::new();
    let sample = WatchSample {
        destinations: vec![dest(3, DestinationState::Connecting)],
        ..WatchSample::default()
    };
    assert!(w.step(at(0), &sample).problems.is_empty());
    assert!(w.step(at(9), &sample).problems.is_empty());
    let step = w.step(at(10), &sample);
    assert_eq!(
        step.problems[0].text,
        Message::problem_never_connected("Dest 3")
    );
}

#[test]
fn a_lost_connection_hides_the_network_lag_of_the_same_stream() {
    let mut w = ProblemWatch::new();
    let mut last = WatchStep::default();
    for t in 0..5u64 {
        last = w.step(
            at(t),
            &WatchSample {
                alerts: if t >= 3 {
                    vec![lag(STREAM)]
                } else {
                    Vec::new()
                },
                outputs: vec![out(STREAM, 0, 0, 100 * t)],
                destinations: vec![dest(1, DestinationState::Reconnecting)],
                ..WatchSample::default()
            },
        );
    }
    assert_eq!(last.problems.len(), 1);
    assert_eq!(last.problems[0].kind, ProblemKind::Connection);
}

#[test]
fn a_failed_source_is_a_problem_after_the_hold_and_the_take_summary_counts_it() {
    let mut w = ProblemWatch::new();
    let id = SourceId::from_raw(7);
    let sample = WatchSample {
        failed_sources: vec![FailedSource {
            id,
            name: "Camera".to_owned(),
        }],
        ..WatchSample::default()
    };
    assert!(w.step(at(0), &sample).problems.is_empty());
    let step = w.step(at(3), &sample);
    assert_eq!(step.problems[0].kind, ProblemKind::Source(id));
    assert_eq!(step.problems[0].level, ProblemLevel::Warning);
    // Told once, however long it lasts.
    assert!(w.step(at(4), &sample).new.is_empty());
    assert_eq!(
        w.summary(),
        Some(Message::problem_take_summary(
            1u64,
            Message::problem_source_failed("Camera")
        ))
    );
}

#[test]
fn critical_problems_come_first() {
    let mut w = ProblemWatch::new();
    let alerts = vec![WatchAlert {
        kind: AlertKind::Render,
        level: Level::Warning,
        output: None,
        text: Message::recording_protection_render_late(),
    }];
    w.step(
        at(0),
        &WatchSample {
            alerts: alerts.clone(),
            destinations: vec![dest(1, DestinationState::Reconnecting)],
            ..WatchSample::default()
        },
    );
    let step = w.step(
        at(3),
        &WatchSample {
            alerts,
            destinations: vec![dest(1, DestinationState::Reconnecting)],
            ..WatchSample::default()
        },
    );
    let kinds: Vec<_> = step.problems.iter().map(|p| p.kind.clone()).collect();
    assert_eq!(kinds, vec![ProblemKind::Connection, ProblemKind::Render]);
}

#[test]
fn notices_below_warning_are_not_problems() {
    let mut w = ProblemWatch::new();
    let step = w.step(
        at(0),
        &WatchSample {
            alerts: vec![WatchAlert {
                kind: AlertKind::Disk,
                level: Level::Notice,
                output: None,
                text: Message::recording_protection_disk_full_in(25u64),
            }],
            ..WatchSample::default()
        },
    );
    assert!(step.problems.is_empty());
}

#[test]
fn a_new_output_in_the_same_place_starts_a_fresh_window() {
    let mut w = ProblemWatch::new();
    // The first anchor lost frames to the network; the next one starts with higher
    // counters of its own, which are not growth.
    for t in 0..3u64 {
        w.step(
            at(t),
            &WatchSample {
                outputs: vec![out(STREAM, 0, 0, 50 * t)],
                ..WatchSample::default()
            },
        );
    }
    let mut last = WatchStep::default();
    for t in 3..7u64 {
        let mut o = out(STREAM, 900 + 10 * t, 0, 0);
        o.run = 2;
        last = w.step(
            at(t),
            &WatchSample {
                alerts: if t == 6 {
                    vec![lag(STREAM)]
                } else {
                    Vec::new()
                },
                outputs: vec![o],
                ..WatchSample::default()
            },
        );
    }
    assert_eq!(
        last.problems[0].kind,
        ProblemKind::Lag {
            stream: true,
            cause: LossCause::Encoder
        }
    );
}

#[test]
fn a_lag_is_not_held_after_its_output_ended() {
    let mut w = ProblemWatch::new();
    for t in 0..4u64 {
        w.step(
            at(t),
            &WatchSample {
                alerts: if t == 3 { vec![lag(REC)] } else { Vec::new() },
                outputs: vec![out(REC, 5 * t, 0, 0), out(STREAM, 0, 0, 0)],
                ..WatchSample::default()
            },
        );
    }
    let step = w.step(
        at(4),
        &WatchSample {
            outputs: vec![out(STREAM, 0, 0, 0)],
            ..WatchSample::default()
        },
    );
    assert!(step.problems.is_empty(), "{:?}", step.problems);
}

#[test]
fn low_memory_is_a_warning_whatever_the_guard_says() {
    let mut w = ProblemWatch::new();
    let step = w.step(
        at(0),
        &WatchSample {
            alerts: vec![WatchAlert {
                kind: AlertKind::Memory,
                level: Level::Critical,
                output: None,
                text: Message::recording_protection_memory_low(1u64 << 29),
            }],
            ..WatchSample::default()
        },
    );
    assert_eq!(step.problems[0].level, ProblemLevel::Warning);
}
