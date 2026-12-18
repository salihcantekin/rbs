//! Automation rules through the control API on the studio's control thread (ADR-0200
//! decisions 3, 5, 6 and 11): types, saving with checks, the author, a manual rule
//! run on the control thread, a state rule run by the automation thread, pause,
//! resume and removal. Uses the client of `filters.rs`; waits end when the answer or
//! event arrives, bounded only as a hang guard (ADR-0032). Needs a GPU adapter
//! (software is fine); skipped without one unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use serde_json::{Value, json};

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rbs_input::{ForegroundSink, ForegroundWatch, InputError, RunningApp, Watch};

use rbs_studio_host::api_tokens::{ApiTokens, SlotFlags};

use crate::filters::{Client, connect, kind, ok, start, start_full};

fn scene_ids(c: &mut Client) -> Vec<u64> {
    ok(&c.call("scene.list", json!({})))["data"]["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_u64().unwrap())
        .collect()
}

fn rules(c: &mut Client) -> Value {
    ok(&c.call("automation.list", json!({})))["data"].clone()
}

#[test]
fn the_manual_hold_is_set_in_milliseconds_and_limited() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    assert_eq!(rules(&mut c)["manual_hold_ms"], 10_000);
    ok(&c.call("automation.set_manual_hold", json!({"ms": 0})));
    assert_eq!(rules(&mut c)["manual_hold_ms"], 0);
    ok(&c.call("automation.set_manual_hold", json!({"ms": 600_000})));
    assert_eq!(rules(&mut c)["manual_hold_ms"], 600_000);
    let r = c.call("automation.set_manual_hold", json!({"ms": 600_001}));
    assert_eq!(kind(&r), "invalid_params", "{r}");
    assert_eq!(rules(&mut c)["manual_hold_ms"], 600_000);
}

#[test]
fn rules_are_checked_saved_run_paused_and_removed() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let types = c.call("automation.types", json!({}));
    let triggers = ok(&types)["triggers"].as_array().unwrap();
    assert_eq!(triggers.len(), 6, "{types}");
    assert!(rules(&mut c)["rules"].as_array().unwrap().is_empty());
    ok(&c.call(
        "events.subscribe",
        json!({"topics": ["automation.changed"]}),
    ));

    // Refused at save: an action a rule may not send, an unknown type, a missing
    // scene, a missing required setting.
    for (rule, why) in [
        (
            json!({"name": "x", "trigger": {"type": "org.rbs.trigger.manual"},
                   "actions": [{"method": "automation.pause"}]}),
            "automation.pause",
        ),
        (
            json!({"name": "x", "trigger": {"type": "org.example.nothing"},
                   "actions": [{"method": "scene.add"}]}),
            "org.example.nothing",
        ),
        (
            json!({"name": "x", "trigger": {"type": "org.rbs.trigger.manual"},
                   "actions": [{"method": "scene.switch", "params": {"scene": 9999}}],
                   "conditions": [{"type": "org.rbs.condition.program-scene", "params": {"scenes": [9999]}}]}),
            "9999",
        ),
        (
            json!({"name": "x", "trigger": {"type": "org.rbs.trigger.state"},
                   "actions": [{"method": "scene.add"}]}),
            "event",
        ),
    ] {
        let bad = c.call("automation.set", json!({"rule": rule}));
        assert_eq!(kind(&bad), "invalid_params", "{bad}");
        assert!(
            bad["error"]["message"].as_str().unwrap().contains(why),
            "{bad}"
        );
    }

    // A manual rule runs on the control thread when asked; its author is this
    // computer (a same-user IPC peer without a token).
    let before = scene_ids(&mut c).len();
    let saved = c.call(
        "automation.set",
        json!({"rule": {"name": "Add a scene", "trigger": {"type": "org.rbs.trigger.manual"},
                        "actions": [{"method": "scene.add", "params": {"name": "By rule"}}],
                        "author": {"token": "someone else"}}}),
    );
    let manual = ok(&saved)["id"].as_u64().unwrap();
    let listed = rules(&mut c);
    let row = &listed["rules"][0];
    assert_eq!(row["rule"]["author"], "this_computer", "{listed}");
    assert_eq!(row["runnable"], true, "{listed}");
    c.event("automation.changed", |d| {
        d["rules"].as_array().is_some_and(|r| r.len() == 1)
    });
    ok(&c.call("automation.run", json!({"id": manual})));
    assert_eq!(scene_ids(&mut c).len(), before + 1);
    let ran = rules(&mut c);
    assert!(ran["rules"][0]["last_run_ms"].is_u64(), "{ran}");

    // A state rule runs on the automation thread: a scene change adds a scene.
    let scenes = scene_ids(&mut c);
    let saved = c.call(
        "automation.set",
        json!({"rule": {"name": "On a scene change", "trigger": {"type": "org.rbs.trigger.state",
                        "params": {"event": "program_changed", "scene": scenes[0]}},
                        "actions": [{"method": "scene.add", "params": {"name": "After the change"}}]}}),
    );
    let state = ok(&saved)["id"].as_u64().unwrap();
    assert_ne!(state, manual);
    let other = *scenes.last().unwrap();
    ok(&c.call("scene.switch", json!({"scene": other})));
    ok(&c.call("scene.switch", json!({"scene": scenes[0]})));
    c.event("automation.changed", |d| {
        d["rules"].as_array().is_some_and(|r| {
            r.iter()
                .any(|r| r["rule"]["id"] == state && r["last_run_ms"].is_u64())
        })
    });
    let names = ok(&c.call("scene.list", json!({})))["data"]["scenes"].clone();
    assert!(
        names
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "After the change"),
        "{names}"
    );

    // Paused: nothing runs; a run is refused until resumed.
    ok(&c.call("automation.pause", json!({})));
    assert_eq!(rules(&mut c)["paused"], true);
    let refused = c.call("automation.run", json!({"id": manual}));
    assert_eq!(kind(&refused), "conflict", "{refused}");
    ok(&c.call("automation.resume", json!({})));
    assert_eq!(rules(&mut c)["paused"], false);

    // Off, then removed.
    ok(&c.call(
        "automation.set_enabled",
        json!({"id": manual, "enabled": false}),
    ));
    let off = c.call("automation.run", json!({"id": manual}));
    assert_eq!(kind(&off), "conflict", "{off}");
    ok(&c.call("automation.remove", json!({"id": manual})));
    ok(&c.call("automation.remove", json!({"id": state})));
    assert!(rules(&mut c)["rules"].as_array().unwrap().is_empty());
    let gone = c.call("automation.remove", json!({"id": manual}));
    assert_eq!(kind(&gone), "not_found", "{gone}");
}

/// A token's rules: saved with its name, checked while the control API serves the
/// request, refused when an action needs what the token lacks; a token runs and turns
/// on only its own rules, never this computer's (ADR-0200 decision 5).
#[test]
fn a_token_saves_and_runs_only_its_own_rules_with_its_own_rights() {
    let dir = std::env::temp_dir().join(format!("rbs-automation-tokens-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut profile = rbs_remote_settings::RemoteProfile::default();
    let token = profile
        .create_token_with("Deck", rbs_remote_settings::Access::Control, false)
        .unwrap();
    rbs_remote_settings::save(&dir, &profile).unwrap();
    let config = dir.clone();
    let Some((_host, _updates, api, mut local)) = start_full(
        None,
        profile.store(),
        move |api| {
            Some(ApiTokens::new(
                config,
                api.token_handle(),
                Arc::new(SlotFlags::default()),
            ))
        },
        None,
    ) else {
        return;
    };
    let mut deck = connect(&api);
    ok(&deck.call("session.authenticate", json!({"token": token.expose()})));

    let add = |name: &str| {
        json!({"rule": {"name": name, "trigger": {"type": "org.rbs.trigger.manual"},
                        "actions": [{"method": "scene.add"}]}})
    };
    let mine = ok(&local.call("automation.set", add("Local")))["id"]
        .as_u64()
        .unwrap();
    let theirs = ok(&deck.call("automation.set", add("Deck rule")))["id"]
        .as_u64()
        .unwrap();
    let listed = rules(&mut deck);
    let row = listed["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["rule"]["id"] == theirs)
        .unwrap();
    assert_eq!(row["rule"]["author"], json!({"token": "Deck"}), "{listed}");
    assert_eq!(row["runnable"], true, "{listed}");

    // Not allowed actions that cannot be undone: a rule that starts the stream is
    // refused at save.
    let live = deck.call(
        "automation.set",
        json!({"rule": {"name": "Go live", "trigger": {"type": "org.rbs.trigger.manual"},
                        "actions": [{"method": "stream.start"}]}}),
    );
    assert_eq!(kind(&live), "not_permitted", "{live}");

    let before = scene_ids(&mut local).len();
    let borrowed = deck.call("automation.run", json!({"id": mine}));
    assert_eq!(kind(&borrowed), "not_permitted", "{borrowed}");
    ok(&local.call(
        "automation.set_enabled",
        json!({"id": mine, "enabled": false}),
    ));
    let enable = deck.call(
        "automation.set_enabled",
        json!({"id": mine, "enabled": true}),
    );
    assert_eq!(kind(&enable), "not_permitted", "{enable}");
    ok(&deck.call("automation.run", json!({"id": theirs})));
    // This computer may run any rule.
    ok(&local.call("automation.run", json!({"id": theirs})));
    let after = rules(&mut local);
    assert_eq!(scene_ids(&mut local).len(), before + 2, "{after}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A foreground watch the test drives: it keeps the sink while it runs.
#[derive(Default)]
struct Scripted {
    starts: AtomicUsize,
    stops: Arc<AtomicUsize>,
    sink: Arc<Mutex<Option<ForegroundSink>>>,
}

impl Scripted {
    fn focus(&self, app: &str) {
        let sink = self.sink.lock().unwrap();
        (sink.as_ref().expect("the watch runs"))(Some(app));
    }
}

impl std::fmt::Debug for Scripted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scripted")
    }
}

/// The adapter the host gets; the test keeps the `Scripted` behind it.
#[derive(Debug)]
struct Handle(Arc<Scripted>);

impl ForegroundWatch for Handle {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn start(&self, sink: ForegroundSink) -> Result<Watch, InputError> {
        self.0.starts.fetch_add(1, Ordering::SeqCst);
        *self.0.sink.lock().unwrap() = Some(sink);
        let (stops, held) = (Arc::clone(&self.0.stops), Arc::clone(&self.0.sink));
        Ok(Watch::new(move || {
            held.lock().unwrap().take();
            stops.fetch_add(1, Ordering::SeqCst);
        }))
    }

    fn running_apps(&self) -> Result<Vec<RunningApp>, InputError> {
        Ok(vec![RunningApp {
            id: "game.exe".into(),
            name: "Game".into(),
        }])
    }
}

/// The foreground watch runs only while an enabled `app-focus` rule does, and a
/// change of foreground app runs the rule (ADR-0200 decision 7).
#[test]
fn an_app_focus_rule_runs_the_watch_and_fires_on_a_change() {
    let scripted = Arc::new(Scripted::default());
    let watch: Arc<dyn ForegroundWatch> = Arc::new(Handle(Arc::clone(&scripted)));
    let Some((_host, _updates, _api, mut c)) =
        start_full(None, rbs_api::TokenStore::new(), |_| None, Some(watch))
    else {
        return;
    };
    ok(&c.call(
        "events.subscribe",
        json!({"topics": ["automation.changed"]}),
    ));
    // A manual rule needs no watch.
    ok(&c.call(
        "automation.set",
        json!({"rule": {"name": "By hand", "trigger": {"type": "org.rbs.trigger.manual"},
                        "actions": [{"method": "scene.add"}]}}),
    ));
    assert_eq!(scripted.starts.load(Ordering::SeqCst), 0);

    // The app picker's list is read when asked, with no watch running (protocol 1.132).
    let list = c.call(
        "automation.field_options",
        json!({"type": "org.rbs.trigger.app-focus", "key": "app"}),
    );
    assert_eq!(
        ok(&list)["options"],
        json!([{"key": "game.exe", "label": "Game"}])
    );
    assert_eq!(scripted.starts.load(Ordering::SeqCst), 0);
    let bad = c.call(
        "automation.field_options",
        json!({"type": "org.rbs.trigger.app-focus", "key": "when"}),
    );
    assert_eq!(kind(&bad), "invalid_params", "{bad}");
    let bad = c.call(
        "automation.field_options",
        json!({"type": "org.example.trigger.none", "key": "app"}),
    );
    assert_eq!(kind(&bad), "invalid_params", "{bad}");

    let saved = c.call(
        "automation.set",
        json!({"rule": {"name": "Game", "trigger": {"type": "org.rbs.trigger.app-focus",
                        "params": {"app": "game.exe"}},
                        "actions": [{"method": "scene.add", "params": {"name": "Game on"}}]}}),
    );
    let game = ok(&saved)["id"].as_u64().unwrap();
    assert_eq!(scripted.starts.load(Ordering::SeqCst), 1);

    // Compared without case.
    scripted.focus("GAME.EXE");
    c.event("automation.changed", |d| {
        d["rules"].as_array().is_some_and(|r| {
            r.iter()
                .any(|r| r["rule"]["id"] == game && r["last_run_ms"].is_u64())
        })
    });
    let names = ok(&c.call("scene.list", json!({})))["data"]["scenes"].clone();
    assert!(
        names
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "Game on"),
        "{names}"
    );

    // Off: the watch stops; on again: it starts again.
    ok(&c.call(
        "automation.set_enabled",
        json!({"id": game, "enabled": false}),
    ));
    assert_eq!(scripted.stops.load(Ordering::SeqCst), 1);
    assert!(scripted.sink.lock().unwrap().is_none());
    ok(&c.call(
        "automation.set_enabled",
        json!({"id": game, "enabled": true}),
    ));
    assert_eq!(scripted.starts.load(Ordering::SeqCst), 2);
    ok(&c.call("automation.remove", json!({"id": game})));
    assert_eq!(scripted.stops.load(Ordering::SeqCst), 2);
}
