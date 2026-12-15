#![allow(clippy::unwrap_used)] // Tests fail by panicking.

//! Echo cancellation rests between guest calls (ADR-0207 decision 2): the filter stays
//! saved on the microphone, but the studio binds no node for it while no return plays
//! here, so a finished call leaves no canceller scheduled. The control thread decides
//! once per change; the audio path checks nothing. No test sleeps (ADR-0032).

use std::time::Duration;

use rbs_audio_filters::echo::ECHO_CANCEL;
use rbs_core::time::TestClock;
use rbs_engine::EngineConfig;
use rbs_scene::model::{FilterId, Settings};

use super::*;

/// The two-source host of [`publish_cost::host_with_document`] with the echo
/// cancellation filter saved on its microphone, as "not on headphones" leaves it.
fn host_with_echo_filter() -> Option<(Host, FilterId)> {
    let echo = std::cell::Cell::new(None);
    let clock = Arc::new(TestClock::new());
    let host = publish_cost::host_with_document(
        2,
        |col| {
            let mic = col
                .sources()
                .find(|s| s.type_id.as_str() == types::AUDIO_INPUT_SOURCE)
                .map(|s| s.id)
                .unwrap();
            let (id, _) = col
                .add_filter(mic, NodeTypeId::new(ECHO_CANCEL), Settings::new())
                .unwrap();
            echo.set(Some(id));
        },
        move || {
            Engine::with_clock(
                Arc::clone(&clock) as Arc<dyn Clock>,
                // Hang guard for a loaded test runner.
                EngineConfig::default().swap_timeout(Duration::from_secs(20)),
            )
        },
    )?;
    Some((host, echo.get().unwrap()))
}

#[test]
fn a_finished_call_leaves_no_echo_canceller_scheduled() {
    let Some((mut host, echo)) = host_with_echo_filter() else {
        return;
    };
    let quiet = |_: Update| {};

    // Before any call: saved, but no node.
    assert_eq!(host.studio.filter_scheduled(echo), None, "rests at start");
    host.apply(&quiet);
    assert_eq!(
        host.studio.filter_scheduled(echo),
        None,
        "an edit keeps it resting"
    );

    // A return plays here on speakers: the control thread wakes the filter.
    host.guests.feed.set_playing_for_test(1, true);
    host.sync_echo_rest(&quiet);
    assert!(
        host.studio.filter_scheduled(echo).is_some(),
        "bound while the return plays"
    );

    // The guest says headphones: nothing can echo, so it rests again.
    host.guests.feed.headphones = Some(true);
    host.sync_echo_rest(&quiet);
    assert_eq!(
        host.studio.filter_scheduled(echo),
        None,
        "rests on headphones"
    );
    host.guests.feed.headphones = Some(false);
    host.sync_echo_rest(&quiet);
    assert!(host.studio.filter_scheduled(echo).is_some());

    // The call ends: no node is left, so nothing of the canceller is scheduled, and
    // the filter is still saved on the microphone (enabled, for the next call).
    host.guests.feed.set_playing_for_test(1, false);
    host.sync_echo_rest(&quiet);
    assert_eq!(
        host.studio.filter_scheduled(echo),
        None,
        "rests after the call"
    );
    let saved = host
        .collection
        .sources()
        .flat_map(|s| s.filters.iter())
        .find(|f| f.id == echo)
        .unwrap();
    assert!(saved.enabled, "resting is not turning it off");

    // A studio restart starts it resting too.
    host.restart().unwrap();
    assert_eq!(
        host.studio.filter_scheduled(echo),
        None,
        "rests after a restart"
    );
}
