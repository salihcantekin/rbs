//! `automation.types` lists every built-in type with its settings (ADR-0200 decision 11).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_automation::describe::types;
use rbs_automation::registry::AutomationRegistry;
use serde_json::json;

#[test]
fn every_builtin_type_is_described_with_its_settings() {
    let t = types(&AutomationRegistry::with_builtins());
    assert_eq!(t.triggers.len(), 6);
    assert_eq!(t.conditions.len(), 3);
    let state = t
        .triggers
        .iter()
        .find(|t| t.id == "org.rbs.trigger.state")
        .unwrap();
    let event = &state.fields[0];
    assert_eq!(event.kind, "choice");
    assert!(event.required && event.default.is_none());
    assert_eq!(event.options.len(), 6);
    let level = t
        .triggers
        .iter()
        .find(|t| t.id == "org.rbs.trigger.audio-level")
        .unwrap();
    let on = level.fields.iter().find(|f| f.key == "on_db").unwrap();
    assert!(!on.optional);
    assert_eq!(on.default, Some(json!(-30.0)));
    assert_eq!(on.min, Some(-120.0));
    let media = t
        .triggers
        .iter()
        .find(|t| t.id == "org.rbs.trigger.media-ended")
        .unwrap();
    assert_eq!(media.name, "Media ended");
    assert_eq!(media.fields.len(), 1);
    assert_eq!(media.fields[0].key, "source");
    assert_eq!(media.fields[0].kind, "source");
    assert!(media.fields[0].required);
    let window = t
        .conditions
        .iter()
        .find(|c| c.id == "org.rbs.condition.time-window")
        .unwrap();
    let days = window.fields.iter().find(|f| f.key == "days").unwrap();
    assert_eq!(days.kind, "weekdays");
    assert_eq!(
        days.default,
        Some(json!(["mon", "tue", "wed", "thu", "fri", "sat", "sun"]))
    );
    // Every field names a kind the control API knows.
    for f in t
        .triggers
        .iter()
        .chain(&t.conditions)
        .flat_map(|t| &t.fields)
    {
        assert_ne!(f.kind, "unknown", "{}", f.key);
    }
}
