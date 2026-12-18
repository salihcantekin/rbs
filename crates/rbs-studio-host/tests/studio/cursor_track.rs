//! Cursor as a separate track through `settings.set` (protocol 1.150, ADR-0247
//! decision 2, ADR-0249): turning it on is answered and told to the window, never
//! writes the sources' saved *Show the cursor*, refuses a changed one, and is refused
//! while the input monitor cannot start.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;

use rbs_api::TokenStore;
use rbs_capture_test::TestCaptureFactory;
use rbs_studio_host::studio_host::Update;
use serde_json::json;

use crate::filters::{Client, add, kind, next, ok, start_capturing};

/// An input backend whose Input monitoring answer is fixed.
struct Fixed(rbs_input::Permission);

impl rbs_input::InputBackend for Fixed {
    fn name(&self) -> &'static str {
        "fixed"
    }
    fn capabilities(&self) -> rbs_core::capability::CapabilitySet {
        use rbs_core::capability::{CapabilitySet, CapabilityValue::Flag};
        use rbs_input::caps;
        CapabilitySet::new()
            .with(caps::POINTER, Flag(true))
            .with(caps::BUTTONS, Flag(true))
            .with(caps::PERMISSION, Flag(true))
    }
    fn start(
        &self,
        _: rbs_input::EventMask,
        _: rbs_input::InputSink,
    ) -> Result<Box<dyn rbs_input::RunningInput>, rbs_input::InputError> {
        Err(rbs_input::InputError::PermissionDenied)
    }
    fn permission(&self) -> rbs_input::Permission {
        self.0
    }
    fn request_permission(&self) -> rbs_input::Permission {
        self.0
    }
}

pub(crate) fn monitor(p: rbs_input::Permission) -> rbs_input::InputMonitor {
    rbs_input::InputMonitor::new(Box::new(Fixed(p)))
}

fn set(c: &mut Client, enabled: bool) -> serde_json::Value {
    c.call(
        "settings.set",
        json!({"cursor_track": {"enabled": enabled, "render_at_stop": true}}),
    )
}

#[test]
fn turning_the_cursor_track_on_tells_the_window_and_keeps_the_sources_setting() {
    let capture = Arc::new(TestCaptureFactory::new());
    let Some((_host, updates, _api, mut c)) = start_capturing(
        Some(monitor(rbs_input::Permission::Granted)),
        TokenStore::new(),
        |_| None,
        None,
        Arc::clone(&capture),
    ) else {
        return;
    };
    // Sources open only while an output runs (P13), and the switch is locked during a
    // main take: the reopen without the cursor is proven on the studio itself
    // (rbs-record `the_cursor_override_reopens_cursor_sources_without_the_cursor`);
    // here the API side: answers, the window's update, the saved setting kept.
    let screen = add(&mut c, "screen", "Screen");
    let got = ok(&c.call("settings.get", json!({}))).clone();
    assert_eq!(
        got["data"]["cursor_track"],
        json!({"enabled": false, "render_at_stop": true, "layer_size": 100}),
        "{got}"
    );

    ok(&set(&mut c, true));
    // The window is told, so it saves the section and locks the row.
    let told = next(&updates, |u| match u {
        Update::CursorTrack(t) => Some(t.enabled),
        _ => None,
    });
    assert!(told);
    let saved = c.call("source.get_settings", json!({"source": screen}));
    assert_ne!(saved["result"]["settings"]["cursor"], false, "{saved}");
    let got = ok(&c.call("settings.get", json!({}))).clone();
    assert_eq!(got["data"]["cursor_track"]["enabled"], true, "{got}");

    // An explicit change of Show the cursor is refused while it is on; the saved
    // value and other keys pass (ADR-0249 decision 5).
    let changed = c.call(
        "source.set_settings",
        json!({"source": screen, "settings": {"cursor": false}}),
    );
    assert_eq!(kind(&changed), "conflict", "{changed}");
    ok(&c.call(
        "source.set_settings",
        json!({"source": screen, "settings": {"cursor": true, "fps": 30}}),
    ));

    // A source added while it is on is refused nothing.
    add(&mut c, "screen", "Second screen");

    ok(&set(&mut c, false));
    ok(&c.call(
        "source.set_settings",
        json!({"source": screen, "settings": {"cursor": false}}),
    ));
}

#[test]
fn the_cursor_track_is_not_turned_on_while_input_monitoring_cannot_start() {
    for input in [
        None,
        Some(monitor(rbs_input::Permission::Denied)),
        Some(monitor(rbs_input::Permission::NotDetermined)),
    ] {
        let Some((_host, _updates, _api, mut c)) = start_capturing(
            input,
            TokenStore::new(),
            |_| None,
            None,
            Arc::new(TestCaptureFactory::new()),
        ) else {
            return;
        };
        let refused = set(&mut c, true);
        assert_eq!(kind(&refused), "conflict", "{refused}");
        // Turning it off, or a patch that leaves it off, is always fine.
        ok(&set(&mut c, false));
        let got = ok(&c.call("settings.get", json!({}))).clone();
        assert_eq!(got["data"]["cursor_track"]["enabled"], false, "{got}");
    }
}

/// Protocol 1.168: the cursor's size in the layer is kept apart from the switch, and
/// `recording.render_cursor` refuses what it cannot make (ADR-0247 decisions 9 and
/// 11).
#[test]
fn the_layer_size_is_kept_and_render_cursor_refuses_what_it_cannot_make() {
    let Some((_host, _updates, _api, mut c)) = start_capturing(
        Some(monitor(rbs_input::Permission::Granted)),
        TokenStore::new(),
        |_| None,
        None,
        Arc::new(TestCaptureFactory::new()),
    ) else {
        return;
    };
    ok(&c.call(
        "settings.set",
        json!({"cursor_track": {"enabled": false, "render_at_stop": true, "layer_size": 150}}),
    ));
    // A patch without the size keeps it.
    ok(&set(&mut c, false));
    let got = ok(&c.call("settings.get", json!({}))).clone();
    assert_eq!(got["data"]["cursor_track"]["layer_size"], 150, "{got}");
    let refused = c.call(
        "settings.set",
        json!({"cursor_track": {"enabled": false, "render_at_stop": true, "layer_size": 9000}}),
    );
    assert_eq!(kind(&refused), "invalid_params", "{refused}");

    let bad_size = c.call(
        "recording.render_cursor",
        json!({"recording": "take", "size": 10}),
    );
    assert_eq!(kind(&bad_size), "invalid_params", "{bad_size}");
    let outside = c.call("recording.render_cursor", json!({"recording": "../take"}));
    assert_eq!(kind(&outside), "invalid_params", "{outside}");
    let missing = c.call(
        "recording.render_cursor",
        json!({"recording": "no such take 2026-12-18.rbs.toml"}),
    );
    assert_eq!(kind(&missing), "not_found", "{missing}");
}
