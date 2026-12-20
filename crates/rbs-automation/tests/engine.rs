//! The automation engine as a state machine (ADR-0200, spec `automation.md`): no
//! thread, no sleep; time is passed in with each input.

#![allow(clippy::expect_used)] // Tests fail by panicking.
use std::sync::Arc;
use std::time::Duration;

use rbs_api::types::SourceLevels;
use rbs_api::{Command, Event};
use rbs_automation::engine::{LIMIT_WINDOW, MAX_ACTIONS_IN_WINDOW};
use rbs_automation::{
    Action, Author, AutomationRegistry, Engine, Input, LocalTime, Moment, Output, Rule, RuleSet,
    Settings, Skip, TypeRef,
};
use rbs_automation::{ActionFailed, NotRunnable};
use rbs_core::time::Timestamp;
use serde_json::{Value, json};

/// Drives an engine at a time the test sets.
struct Rig {
    engine: Engine,
    now: Timestamp,
    local: LocalTime,
}

impl Rig {
    fn new(rules: Vec<Rule>) -> Self {
        let mut rig = Self {
            engine: Engine::new(Arc::new(AutomationRegistry::with_builtins())),
            now: Timestamp::ZERO + Duration::from_secs(1000),
            // Monday 12:00.
            local: LocalTime::new(20_000, 0, 12 * 3600),
        };
        rig.set_rules(rules);
        rig.input(Input::Snapshot(vec![
            scenes(1),
            stream(false),
            record(false),
        ]));
        rig
    }

    fn set_rules(&mut self, rules: Vec<Rule>) {
        self.input(Input::Rules(RuleSet {
            collection: "c1".into(),
            rules,
            settings: Settings::default(),
        }));
    }

    fn at(&self) -> Moment {
        Moment {
            now: self.now,
            local: self.local,
        }
    }

    fn input(&mut self, input: Input) -> Vec<Output> {
        let at = self.at();
        self.engine.handle(input, at)
    }

    fn event(&mut self, event: Event) -> Vec<Output> {
        self.input(Input::Event {
            event,
            origin: None,
        })
    }

    /// Moves both clocks forward.
    fn advance(&mut self, by: Duration) {
        self.now = self.now + by;
        let s = u64::from(self.local.second_of_day) + by.as_secs();
        let days = s / 86_400;
        self.local = LocalTime::new(
            self.local.day + days as i64,
            ((u64::from(self.local.weekday) + days) % 7) as u8,
            (s % 86_400) as u32,
        );
    }

    /// Advances to the deadline and ticks.
    fn tick_at_deadline(&mut self) -> Vec<Output> {
        let deadline = self.engine.next_deadline().expect("a deadline");
        self.advance(deadline.saturating_since(self.now));
        self.input(Input::Tick)
    }
}

fn ev(value: Value) -> Event {
    serde_json::from_value(value).expect("event")
}

fn scenes(program: u32) -> Event {
    ev(json!({"topic": "scene.changed", "seq": 1, "data": {
        "scenes": [{"id": 1, "name": "A"}, {"id": 2, "name": "B"}, {"id": 3, "name": "C"}],
        "program": program,
        "sources": [{"id": 10, "name": "Mic", "kind": null}],
    }}))
}

fn stream(live: bool) -> Event {
    let data = if live {
        json!({"state": "live", "protocol": "rtmp", "connected": true, "connects": 1,
               "reconnect_attempts": 0, "video_encoder": "VT", "audio_encoder": null})
    } else {
        json!({"state": "idle", "last": null})
    };
    ev(json!({"topic": "stream.state", "seq": 1, "data": data}))
}

fn record(on: bool) -> Event {
    let data = if on {
        json!({"state": "recording", "profile": null, "video_encoder": "VT",
               "audio_encoder": null})
    } else {
        json!({"state": "idle", "last": null})
    };
    ev(json!({"topic": "record.state", "seq": 1, "data": data}))
}

fn levels(rms_db: f32) -> Input {
    Input::Levels(vec![SourceLevels {
        source: 10,
        peak_db: vec![rms_db],
        rms_db: vec![rms_db, -120.0],
    }])
}

fn trigger(kind: &str, params: Value) -> TypeRef {
    TypeRef {
        type_id: format!("org.rbs.trigger.{kind}"),
        params: params.as_object().cloned().unwrap_or_default(),
    }
}

fn switch_to(scene: u32) -> Action {
    Action {
        method: "scene.switch".into(),
        params: json!({"scene": scene})
            .as_object()
            .cloned()
            .unwrap_or_default(),
        delay_ms: 0,
    }
}

fn rule(id: u32, trigger: TypeRef, actions: Vec<Action>) -> Rule {
    Rule {
        id,
        name: format!("rule {id}"),
        enabled: true,
        trigger,
        conditions: Vec::new(),
        actions,
        cooldown_ms: 2_000,
        priority: 0,
        not_while_live: false,
        author: Author::ThisComputer,
    }
}

fn on_stream_start(id: u32, scene: u32) -> Rule {
    rule(
        id,
        trigger("state", json!({"event": "stream_started"})),
        vec![switch_to(scene)],
    )
}

fn requests(out: &[Output]) -> Vec<(u32, Command)> {
    out.iter()
        .filter_map(|o| match o {
            Output::Request(r) => Some((r.rule, r.command.clone())),
            _ => None,
        })
        .collect()
}

fn switch_command(scene: u32) -> Command {
    switch_to(scene).command().expect("valid")
}

fn run_of(out: &[Output]) -> u64 {
    out.iter()
        .find_map(|o| match o {
            Output::Request(r) => Some(r.run),
            _ => None,
        })
        .expect("a request")
}

#[test]
fn a_state_event_runs_the_rule_once_and_the_start_snapshot_runs_nothing() {
    let mut rig = Rig::new(vec![on_stream_start(1, 2)]);
    assert_eq!(
        rig.engine.next_deadline(),
        None,
        "no wake-up without a timed rule"
    );
    let out = rig.event(stream(true));
    assert_eq!(requests(&out), vec![(1, switch_command(2))]);
    assert!(out.contains(&Output::Ran(1)));
    // The same state again is no change.
    assert!(rig.event(stream(true)).is_empty());

    // A stream already live in the snapshot is not a start.
    let mut rig = Rig::new(vec![on_stream_start(1, 2)]);
    let out = rig.input(Input::Snapshot(vec![scenes(1), stream(true)]));
    assert!(out.is_empty());
}

#[test]
fn cooldown_running_and_priority_guards() {
    let mut low = on_stream_start(1, 2);
    low.cooldown_ms = 5_000;
    let mut high = on_stream_start(2, 3);
    high.priority = 5;
    let mut rig = Rig::new(vec![low, high]);
    let out = rig.event(stream(true));
    assert_eq!(requests(&out), vec![(2, switch_command(3))]);
    assert!(out.contains(&Output::Skipped(1, Skip::Priority)));
    let run = run_of(&out);
    assert_eq!(
        rig.input(Input::Done {
            run,
            result: Ok(()),
            settling: false,
        }),
        vec![Output::Finished(2)]
    );

    // Rule 2 is in its cooldown; rule 1 never ran, so it runs now.
    rig.advance(Duration::from_millis(500));
    rig.event(stream(false));
    let out = rig.event(stream(true));
    assert!(out.contains(&Output::Skipped(2, Skip::Cooldown)));
    assert_eq!(requests(&out), vec![(1, switch_command(2))]);

    // Before its answer the run is still going.
    rig.advance(Duration::from_secs(10));
    rig.event(stream(false));
    let out = rig.event(stream(true));
    assert!(out.contains(&Output::Skipped(1, Skip::Running)));
}

#[test]
fn equal_priority_goes_to_the_earlier_rule() {
    let mut rig = Rig::new(vec![on_stream_start(7, 2), on_stream_start(3, 3)]);
    let out = rig.event(stream(true));
    assert_eq!(requests(&out), vec![(7, switch_command(2))]);
    assert!(out.contains(&Output::Skipped(3, Skip::Priority)));
}

#[test]
fn actions_run_in_order_with_delays_and_a_failure_stops_the_run() {
    let mut second = switch_to(3);
    second.delay_ms = 1_500;
    let mut rig = Rig::new(vec![rule(
        1,
        trigger("state", json!({"event": "stream_started"})),
        vec![switch_to(2), second, switch_to(1)],
    )]);
    let out = rig.event(stream(true));
    let run = run_of(&out);
    assert_eq!(requests(&out).len(), 1, "the next waits for the answer");
    assert!(
        rig.input(Input::Done {
            run,
            result: Ok(()),
            settling: false,
        })
        .is_empty()
    );
    assert_eq!(
        rig.engine.next_deadline(),
        Some(rig.now + Duration::from_millis(1_500))
    );
    let out = rig.tick_at_deadline();
    assert_eq!(requests(&out), vec![(1, switch_command(3))]);
    let out = rig.input(Input::Done {
        run,
        result: Err(not_found()),
        settling: false,
    });
    assert_eq!(out, vec![Output::Failed(1, not_found())]);
    assert_eq!(rig.engine.next_deadline(), None);
}

#[test]
fn changing_a_rule_drops_its_pending_actions() {
    let mut delayed = switch_to(2);
    delayed.delay_ms = 5_000;
    let r = rule(
        1,
        trigger("state", json!({"event": "stream_started"})),
        vec![delayed],
    );
    let mut rig = Rig::new(vec![r.clone()]);
    rig.event(stream(true));
    assert!(rig.engine.next_deadline().is_some());
    // The same rules keep the run.
    rig.set_rules(vec![r.clone()]);
    assert!(rig.engine.next_deadline().is_some());
    let mut off = r;
    off.enabled = false;
    rig.set_rules(vec![off]);
    assert_eq!(rig.engine.next_deadline(), None);
}

#[test]
fn a_scene_change_by_hand_holds_scene_switching_rules() {
    let mut rig = Rig::new(vec![on_stream_start(1, 2)]);
    rig.event(scenes(3));
    let out = rig.event(stream(true));
    assert_eq!(out, vec![Output::Skipped(1, Skip::ManualHold)]);
    rig.advance(Duration::from_secs(10));
    rig.event(stream(false));
    assert_eq!(requests(&rig.event(stream(true))).len(), 1);
}

#[test]
fn the_scene_change_automation_asked_for_starts_no_hold() {
    let r = rule(
        1,
        trigger("state", json!({"event": "recording_started"})),
        vec![switch_to(2)],
    );
    let mut on_stream = on_stream_start(2, 3);
    on_stream.cooldown_ms = 0;
    let mut rig = Rig::new(vec![r, on_stream]);
    assert_eq!(requests(&rig.event(record(true))).len(), 1);
    // The transition ends later, with no origin: it is still automation's change.
    rig.advance(Duration::from_secs(1));
    rig.event(scenes(2));
    assert_eq!(requests(&rig.event(stream(true))).len(), 1);
}

#[test]
fn a_recording_rule_with_a_scene_left_from_another_event_still_runs() {
    // The Rule window hides Scene for "Recording started" but keeps a value chosen
    // under another event (owner, 2026-12-20): the trigger ignores it.
    let r = rule(
        1,
        trigger("state", json!({"event": "recording_started", "scene": 3})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    assert_eq!(requests(&rig.event(record(true))).len(), 1);
}

#[test]
fn a_chain_of_automation_events_stops_at_three() {
    let mut rig = Rig::new(vec![rule(
        1,
        trigger("state", json!({"event": "program_changed"})),
        vec![switch_to(1)],
    )]);
    let mut r = rig.engine.handle(
        Input::Event {
            event: scenes(2),
            origin: Some(1),
        },
        rig.at(),
    );
    assert_eq!(requests(&r).len(), 1, "depth 2 still runs");
    rig.advance(Duration::from_secs(5));
    r = rig.input(Input::Event {
        event: scenes(3),
        origin: Some(2),
    });
    assert_eq!(r, vec![Output::Skipped(1, Skip::Chain)]);
}

#[test]
fn too_many_actions_pause_automation() {
    let mut r = rule(1, trigger("manual", json!({})), vec![switch_to(2)]);
    r.cooldown_ms = 0;
    let mut rig = Rig::new(vec![r]);
    for _ in 0..MAX_ACTIONS_IN_WINDOW {
        let out = rig.input(Input::Run(1));
        let run = run_of(&out);
        rig.input(Input::Done {
            run,
            result: Ok(()),
            settling: false,
        });
        rig.advance(Duration::from_millis(100));
    }
    let out = rig.input(Input::Run(1));
    assert_eq!(out.last(), Some(&Output::LimitPaused(vec![1])));
    assert!(rig.engine.paused());
    assert_eq!(
        rig.input(Input::Run(1)),
        vec![Output::Skipped(1, Skip::Paused)]
    );
    rig.input(Input::Resume);
    rig.advance(LIMIT_WINDOW);
    assert_eq!(requests(&rig.input(Input::Run(1))).len(), 1);
}

#[test]
fn guards_live_conditions_and_missing_scenes() {
    let mut live = on_stream_start(1, 2);
    live.trigger = trigger("state", json!({"event": "recording_started"}));
    live.not_while_live = true;
    let mut rig = Rig::new(vec![live]);
    rig.event(stream(true));
    assert_eq!(
        rig.event(record(true)),
        vec![Output::Skipped(1, Skip::Live)]
    );

    let mut cond = on_stream_start(1, 2);
    cond.conditions.push(TypeRef {
        type_id: "org.rbs.condition.program-scene".into(),
        params: json!({"scenes": [3]})
            .as_object()
            .cloned()
            .unwrap_or_default(),
    });
    let mut rig = Rig::new(vec![cond]);
    assert_eq!(
        rig.event(stream(true)),
        vec![Output::Skipped(1, Skip::Conditions)]
    );

    let mut gone = on_stream_start(1, 2);
    gone.trigger = trigger("state", json!({"event": "program_changed", "scene": 9}));
    let mut rig = Rig::new(vec![gone]);
    let out = rig.input(Input::Run(1));
    assert_eq!(
        out,
        vec![Output::Skipped(
            1,
            Skip::NotRunnable(NotRunnable::SceneGone(9))
        )]
    );

    // A scene an action names counts too: nothing of the run happens.
    let mut rig = Rig::new(vec![on_stream_start(1, 9)]);
    assert_eq!(
        rig.input(Input::Run(1)),
        vec![Output::Skipped(
            1,
            Skip::NotRunnable(NotRunnable::SceneGone(9))
        )]
    );
}

#[test]
fn unknown_types_and_refused_actions_make_a_rule_not_runnable() {
    let unknown = rule(1, trigger("teleport", json!({})), vec![switch_to(2)]);
    let mut rig = Rig::new(vec![unknown]);
    let out = rig.input(Input::Run(1));
    assert!(matches!(
        &out[..],
        [Output::Skipped(1, Skip::NotRunnable(_))]
    ));
    for method in [
        "tokens.create",
        "automation.run",
        "ui.command.run",
        "settings.set",
        "session.hello",
        "events.subscribe",
        "nope.nope",
    ] {
        let action = Action {
            method: method.into(),
            params: Default::default(),
            delay_ms: 0,
        };
        assert!(action.command().is_err(), "{method}");
    }
}

#[test]
fn a_time_of_day_runs_once_on_its_weekdays_and_skips_a_missed_one() {
    let r = rule(
        1,
        trigger(
            "time",
            json!({"mode": "time_of_day", "at": "12:30", "days": ["mon"]}),
        ),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    // Monday 12:00: wake at 12:15 to re-plan, then at 12:30.
    assert_eq!(
        rig.engine.next_deadline(),
        Some(rig.now + Duration::from_secs(900))
    );
    assert!(rig.tick_at_deadline().is_empty());
    let out = rig.tick_at_deadline();
    assert_eq!(requests(&out).len(), 1);
    assert_eq!(rig.local.second_of_day, 12 * 3600 + 1800);
    // Then not again today, and Tuesday is not chosen.
    rig.advance(Duration::from_secs(60));
    assert!(rig.input(Input::Tick).is_empty());
    rig.advance(Duration::from_secs(86_400));
    assert!(rig.input(Input::Tick).is_empty());

    // Woken 2 minutes late (the computer slept): skipped.
    let r = rule(
        1,
        trigger("time", json!({"mode": "time_of_day", "at": "11:58"})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    assert!(rig.input(Input::Tick).is_empty());
}

#[test]
fn on_air_for_runs_once_per_stint() {
    let r = rule(
        1,
        trigger(
            "time",
            json!({"mode": "on_air_for", "duration_s": 30, "scene": 1}),
        ),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    assert_eq!(
        rig.engine.next_deadline(),
        Some(rig.now + Duration::from_secs(30))
    );
    assert_eq!(requests(&rig.tick_at_deadline()).len(), 1);
    assert_eq!(rig.engine.next_deadline(), None, "not again in this stint");
}

#[test]
fn audio_level_needs_the_hold_time_and_re_arms_past_the_off_level() {
    let r = rule(
        1,
        trigger("audio-level", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    assert!(rig.engine.needs().levels);
    assert!(rig.input(levels(-20.0)).is_empty());
    rig.advance(Duration::from_millis(200));
    assert!(rig.input(levels(-20.0)).is_empty());
    rig.advance(Duration::from_millis(300));
    let out = rig.input(levels(-25.0));
    assert_eq!(requests(&out).len(), 1);
    rig.input(Input::Done {
        run: run_of(&out),
        result: Ok(()),
        settling: false,
    });
    // Between the off and on levels: still active, no new run.
    rig.advance(Duration::from_secs(5));
    assert!(rig.input(levels(-35.0)).is_empty());
    rig.advance(Duration::from_secs(1));
    assert!(rig.input(levels(-20.0)).is_empty());
    // One reading below the off level does not re-arm (a silent sample while a
    // source changes hands); 300 ms below it does.
    rig.input(levels(-50.0));
    rig.input(levels(-20.0));
    rig.advance(Duration::from_secs(1));
    assert!(rig.input(levels(-20.0)).is_empty());
    rig.input(levels(-50.0));
    rig.advance(Duration::from_millis(300));
    rig.input(levels(-50.0));
    rig.input(levels(-20.0));
    rig.advance(Duration::from_secs(1));
    assert_eq!(requests(&rig.input(levels(-20.0))).len(), 1);
}

#[test]
fn a_short_dip_does_not_restart_the_hold() {
    let r = rule(
        1,
        trigger("audio-level", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    rig.input(levels(-20.0));
    rig.advance(Duration::from_millis(200));
    assert!(rig.input(levels(-50.0)).is_empty(), "a dip");
    rig.advance(Duration::from_millis(200));
    assert_eq!(requests(&rig.input(levels(-20.0))).len(), 1);
}

#[test]
fn a_firing_skipped_by_the_manual_hold_is_tried_again_while_the_sound_stays_up() {
    let r = rule(
        1,
        trigger("audio-level", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    rig.event(scenes(3));
    rig.input(levels(-20.0));
    rig.advance(Duration::from_millis(500));
    assert_eq!(
        rig.input(levels(-20.0)),
        vec![Output::Skipped(1, Skip::ManualHold)]
    );
    // The hold ends with the sound still up: the rule runs without a new start.
    rig.advance(Duration::from_secs(10));
    rig.input(levels(-20.0));
    rig.advance(Duration::from_millis(500));
    assert_eq!(requests(&rig.input(levels(-20.0))).len(), 1);
}

#[test]
fn a_rule_whose_scene_is_on_air_already_does_not_run_or_retry() {
    let r = rule(
        1,
        trigger("audio-level", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    rig.event(scenes(2));
    rig.input(levels(-20.0));
    rig.advance(Duration::from_millis(500));
    assert!(
        rig.input(levels(-20.0)).is_empty(),
        "its scene is on air: no run, no skip"
    );
    // The sound stays up past the hold and the cooldown: no retry either.
    rig.advance(Duration::from_secs(12));
    assert!(rig.input(levels(-20.0)).is_empty());
    // Elsewhere by hand while the sound stays up: still nothing until it resets.
    rig.event(scenes(1));
    rig.advance(Duration::from_secs(11));
    assert!(rig.input(levels(-20.0)).is_empty());
    // Silence past the reset level and the sound again: the rule runs.
    rig.input(levels(-60.0));
    rig.advance(Duration::from_millis(300));
    rig.input(levels(-60.0));
    rig.input(levels(-20.0));
    rig.advance(Duration::from_millis(500));
    assert_eq!(
        requests(&rig.input(levels(-20.0))),
        vec![(1, switch_command(2))]
    );
}

#[test]
fn leaving_the_level_list_is_not_silence() {
    let r = rule(
        1,
        trigger("audio-level", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    rig.input(levels(-20.0));
    rig.advance(Duration::from_millis(500));
    let out = rig.input(levels(-20.0));
    assert_eq!(requests(&out), vec![(1, switch_command(2))]);
    rig.input(Input::Done {
        run: run_of(&out),
        result: Ok(()),
        settling: false,
    });
    rig.event(scenes(2));
    // Away by hand while the sound plays on: the source is missing from the list for
    // a moment (strip gone, tap not back yet), then listed again, still loud.
    rig.event(scenes(1));
    rig.input(Input::Levels(Vec::new()));
    rig.advance(Duration::from_millis(400));
    rig.input(Input::Levels(Vec::new()));
    for _ in 0..30 {
        rig.advance(Duration::from_millis(500));
        assert!(
            requests(&rig.input(levels(-20.0))).is_empty(),
            "the sound never stopped: no switch back"
        );
    }
    // It stops and starts again: the rule runs.
    rig.input(levels(-60.0));
    rig.advance(Duration::from_millis(300));
    rig.input(levels(-60.0));
    rig.input(levels(-20.0));
    rig.advance(Duration::from_millis(500));
    assert_eq!(
        requests(&rig.input(levels(-20.0))),
        vec![(1, switch_command(2))]
    );
}

#[test]
fn silence_waits_for_its_hold_time() {
    let r = rule(
        1,
        trigger(
            "audio-level",
            json!({"source": 10, "when": "below", "on_db": -40.0, "off_db": -30.0, "hold_ms": 10000}),
        ),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    rig.input(levels(-60.0));
    rig.advance(Duration::from_millis(9_900));
    assert!(rig.input(levels(-60.0)).is_empty());
    rig.advance(Duration::from_millis(100));
    assert_eq!(requests(&rig.input(levels(-60.0))).len(), 1);
}

#[test]
fn app_focus_fires_on_the_edge() {
    let r = rule(
        1,
        trigger("app-focus", json!({"app": "Game.exe"})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    assert!(rig.engine.needs().foreground);
    let out = rig.input(Input::Foreground(Some("game.exe".into())));
    assert_eq!(requests(&out).len(), 1);
    rig.input(Input::Done {
        run: run_of(&out),
        result: Ok(()),
        settling: false,
    });
    rig.advance(Duration::from_secs(5));
    assert!(
        rig.input(Input::Foreground(Some("game.exe".into())))
            .is_empty()
    );
    rig.input(Input::Foreground(Some("chat.exe".into())));
    assert_eq!(
        requests(&rig.input(Input::Foreground(Some("GAME.EXE".into())))).len(),
        1
    );
}

fn transition_ended(to: u32) -> Event {
    ev(json!({"topic": "transition.state", "seq": 1, "data": {
        "canvas": "main", "state": "ended", "kind": "fade", "duration_ms": 300,
        "from": 1, "to": to, "at": 0,
    }}))
}

fn start_recording() -> Action {
    Action {
        method: "record.start".into(),
        params: json!({"profile": "default"})
            .as_object()
            .cloned()
            .unwrap_or_default(),
        delay_ms: 0,
    }
}

/// "Switch to Intro, then start recording" (owner, 2026-12-20): the recording must
/// not begin while the transition still shows the old scene.
#[test]
fn the_action_after_a_scene_switch_waits_for_its_transition_to_end() {
    let manual = rule(
        1,
        trigger("manual", json!({})),
        vec![switch_to(2), start_recording()],
    );
    let mut rig = Rig::new(vec![manual]);
    let out = rig.input(Input::Run(1));
    assert_eq!(requests(&out), vec![(1, switch_command(2))]);
    let run = run_of(&out);
    // The switch started a transition: nothing is sent yet.
    let out = rig.input(Input::Done {
        run,
        result: Ok(()),
        settling: true,
    });
    assert!(requests(&out).is_empty(), "{out:?}");
    // A wake-up is armed only as a hang guard.
    assert_eq!(
        rig.engine.next_deadline(),
        Some(rig.now + rbs_automation::engine::SETTLE_CAP)
    );
    // The new scene is fully on air: the recording starts.
    rig.advance(Duration::from_millis(300));
    let out = rig.event(transition_ended(2));
    let start = start_recording().command().expect("valid");
    assert_eq!(requests(&out), vec![(1, start)]);
    let out = rig.input(Input::Done {
        run: run_of(&out),
        result: Ok(()),
        settling: false,
    });
    assert_eq!(out, vec![Output::Finished(1)]);
}

#[test]
fn a_cut_does_not_wait_and_a_lost_transition_end_waits_at_most_the_cap() {
    let actions = vec![switch_to(2), start_recording()];
    let start = start_recording().command().expect("valid");
    // A cut has ended when the switch answers.
    let mut rig = Rig::new(vec![rule(1, trigger("manual", json!({})), actions.clone())]);
    let run = run_of(&rig.input(Input::Run(1)));
    let out = rig.input(Input::Done {
        run,
        result: Ok(()),
        settling: false,
    });
    assert_eq!(requests(&out), vec![(1, start.clone())]);

    // The end never arrives: the cap lets the run go on.
    let mut rig = Rig::new(vec![rule(1, trigger("manual", json!({})), actions)]);
    let run = run_of(&rig.input(Input::Run(1)));
    rig.input(Input::Done {
        run,
        result: Ok(()),
        settling: true,
    });
    let out = rig.tick_at_deadline();
    assert_eq!(requests(&out), vec![(1, start)]);
}

#[test]
fn only_timed_and_delayed_rules_need_the_thread() {
    let manual = rule(1, trigger("manual", json!({})), vec![switch_to(2)]);
    let mut set = RuleSet {
        collection: "c".into(),
        rules: vec![manual.clone()],
        settings: Settings::default(),
    };
    assert!(!set.needs_thread());
    set.rules[0].actions[0].delay_ms = 10;
    assert!(set.needs_thread());
    set.rules[0].actions[0].delay_ms = 0;
    // An action after a scene switch waits for its transition.
    set.rules[0].actions.push(start_recording());
    assert!(set.needs_thread());
    set.rules[0].actions.reverse();
    assert!(!set.needs_thread());
    set.rules = vec![on_stream_start(2, 1)];
    assert!(set.needs_thread());
    set.rules[0].enabled = false;
    assert!(!set.needs_thread());
}

#[test]
fn rules_round_trip_as_json() {
    let mut r = on_stream_start(4, 2);
    r.author = Author::Token("deck".into());
    let text = serde_json::to_value(&r).expect("json");
    assert_eq!(text["author"], json!({"token": "deck"}));
    assert_eq!(text["trigger"]["type"], json!("org.rbs.trigger.state"));
    let back: Rule = serde_json::from_value(text).expect("rule");
    assert_eq!(back, r);
    let local: Rule = serde_json::from_value(json!({
        "id": 1, "name": "x", "trigger": {"type": "org.rbs.trigger.manual"},
        "actions": [{"method": "scene.switch", "params": {"scene": 1}}],
        "author": "this_computer",
    }))
    .expect("defaults");
    assert!(local.enabled);
    assert_eq!(local.cooldown_ms, 2_000);
}

#[test]
fn settings_are_checked_by_the_type_schema() {
    for params in [
        json!({}),
        json!({"event": "nope"}),
        json!({"event": "stream_started", "bogus": 1}),
        json!({"event": null}),
        // A scene kept with a non-scene event is ignored since protocol 1.173
        // (a_recording_rule_with_a_scene_left_from_another_event_still_runs).
    ] {
        let mut rig = Rig::new(vec![rule(
            1,
            trigger("state", params.clone()),
            vec![switch_to(2)],
        )]);
        let out = rig.input(Input::Run(1));
        assert!(
            matches!(&out[..], [Output::Skipped(1, Skip::NotRunnable(_))]),
            "{params}"
        );
    }
}

/// A control API answer that refuses an action.
fn not_found() -> ActionFailed {
    ActionFailed::Api(rbs_api::ApiError::new(
        rbs_api::ErrorKind::NotFound,
        "no such scene",
    ))
}

#[test]
fn a_sound_level_rule_listens_to_its_trigger_source_only() {
    // ADR-0231: the sources whose level a rule reads, not the ones it acts on.
    let registry = AutomationRegistry::with_builtins();
    let r = rule(
        1,
        trigger("audio-level", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let c = rbs_automation::CompiledRule::compile(&registry, &r).expect("compiles");
    assert_eq!(c.listened(), vec![10]);
    let r = rule(2, trigger("manual", json!({})), vec![switch_to(2)]);
    let c = rbs_automation::CompiledRule::compile(&registry, &r).expect("compiles");
    assert!(
        c.listened().is_empty(),
        "a rule that reads no level listens to nothing"
    );
}

#[test]
fn a_rule_refuses_a_cooldown_or_priority_out_of_range() {
    use rbs_automation::error::RuleError;
    use rbs_automation::rule::{MAX_COOLDOWN_MS, MAX_PRIORITY, MIN_PRIORITY};
    let mut r = rule(1, trigger("scene_changed", json!({})), vec![switch_to(1)]);
    assert_eq!(r.check_shape(), Ok(()));
    r.cooldown_ms = MAX_COOLDOWN_MS;
    r.priority = MAX_PRIORITY;
    assert_eq!(r.check_shape(), Ok(()), "the ends are allowed");
    r.priority = MIN_PRIORITY;
    assert_eq!(r.check_shape(), Ok(()));
    r.cooldown_ms = MAX_COOLDOWN_MS + 1;
    assert_eq!(r.check_shape(), Err(RuleError::CooldownTooLong));
    r.cooldown_ms = 0;
    r.priority = MAX_PRIORITY + 1;
    assert_eq!(r.check_shape(), Err(RuleError::PriorityOutOfRange));
    r.priority = MIN_PRIORITY - 1;
    assert_eq!(r.check_shape(), Err(RuleError::PriorityOutOfRange));
}

/// The main stream's state with a delay in `delay_state` (protocol 1.152).
fn delayed_stream(delay_state: &str) -> Event {
    ev(json!({"topic": "stream.state", "seq": 1, "data": {
        "state": "live", "protocol": "rtmp", "connected": true, "connects": 1,
        "reconnect_attempts": 0, "video_encoder": "VT", "audio_encoder": null,
        "delay_ms": 10_000, "delay_state": delay_state,
    }}))
}

#[test]
fn a_cut_to_the_live_safe_scene_holds_scene_switching_rules() {
    let mut on_record = on_stream_start(1, 2);
    on_record.trigger = trigger("state", json!({"event": "recording_started"}));
    let mut rig = Rig::new(vec![on_record]);
    rig.event(delayed_stream("full"));
    // Undelayed after a scene cut (ADR-0250 decision 8): the rule waits.
    rig.event(delayed_stream("undelayed"));
    assert_eq!(
        rig.event(record(true)),
        vec![Output::Skipped(1, Skip::SafeScene)]
    );
    rig.event(record(false));
    // Restore delay ends the hold.
    rig.event(delayed_stream("rebuilding"));
    let out = rig.event(record(true));
    assert_eq!(requests(&out).len(), 1);
    rig.input(Input::Done {
        run: run_of(&out),
        result: Ok(()),
        settling: false,
    });
    rig.event(record(false));

    // A scene switch by the user ends it too (then the manual hold runs its time).
    rig.event(delayed_stream("undelayed"));
    rig.event(scenes(3));
    rig.advance(Duration::from_secs(10));
    assert_eq!(requests(&rig.event(record(true))).len(), 1);
}

fn media(source: u32, state: &str) -> Event {
    ev(
        json!({"topic": "media.state", "object": source, "seq": 1, "data": {
            "source": source, "state": state, "cursor_ms": 5_000, "duration_ms": 5_000,
        }}),
    )
}

#[test]
fn a_media_ended_rule_fires_once_per_end_of_its_source() {
    let r = rule(
        1,
        trigger("media-ended", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    assert_eq!(
        rig.engine.next_deadline(),
        None,
        "no timer: it waits for events"
    );
    // Another source's end, and its own play state, change nothing.
    assert!(rig.event(media(11, "ended")).is_empty());
    assert!(rig.event(media(10, "playing")).is_empty());
    let out = rig.event(media(10, "ended"));
    assert_eq!(requests(&out), vec![(1, switch_command(2))]);
    let run = run_of(&out);
    rig.input(Input::Done {
        run,
        result: Ok(()),
        settling: false,
    });
    // The same end published again (a state key's repeat) is not a second end.
    rig.advance(Duration::from_secs(10));
    assert!(rig.event(media(10, "ended")).is_empty());
    // Played again (restart) and ended again: it fires again.
    rig.event(media(10, "playing"));
    let out = rig.event(media(10, "ended"));
    assert_eq!(requests(&out), vec![(1, switch_command(2))]);
}

#[test]
fn a_media_ended_rule_needs_a_source_that_exists() {
    let registry = AutomationRegistry::with_builtins();
    let r = rule(1, trigger("media-ended", json!({})), vec![switch_to(2)]);
    assert!(
        rbs_automation::CompiledRule::compile(&registry, &r).is_err(),
        "a media-ended rule without a source does not compile"
    );
    let r = rule(
        1,
        trigger("media-ended", json!({"source": 99})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    assert_eq!(
        rig.input(Input::Run(1)),
        vec![Output::Skipped(
            1,
            Skip::NotRunnable(NotRunnable::SourceGone(99))
        )]
    );
}

/// Salih's Mac test (2026-12-18): a film put on air by hand that ends inside the
/// manual hold. The end holds, so the rule runs once the hold is over.
#[test]
fn a_media_end_skipped_by_the_manual_hold_runs_when_the_hold_is_over() {
    let r = rule(
        1,
        trigger("media-ended", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    rig.event(scenes(3));
    rig.event(media(10, "playing"));
    rig.advance(Duration::from_secs(3));
    assert_eq!(
        rig.event(media(10, "ended")),
        vec![Output::Skipped(1, Skip::ManualHold)]
    );
    // Tried each second while the hold lasts; the first try after it runs.
    let mut runs = Vec::new();
    for _ in 0..20 {
        let out = rig.tick_at_deadline();
        runs = requests(&out);
        if !runs.is_empty() {
            break;
        }
    }
    assert_eq!(runs, vec![(1, switch_command(2))]);
    assert_eq!(rig.engine.next_deadline(), None, "no timer once it ran");
}

#[test]
fn a_media_end_skipped_by_the_hold_is_dropped_when_the_film_plays_again() {
    let r = rule(
        1,
        trigger("media-ended", json!({"source": 10})),
        vec![switch_to(2)],
    );
    let mut rig = Rig::new(vec![r]);
    rig.event(scenes(3));
    rig.event(media(10, "ended"));
    assert!(rig.engine.next_deadline().is_some());
    rig.event(media(10, "playing"));
    rig.advance(Duration::from_secs(20));
    assert!(requests(&rig.input(Input::Tick)).is_empty());
}
