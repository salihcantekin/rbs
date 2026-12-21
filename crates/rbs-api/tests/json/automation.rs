//! The automation methods and topic (protocol 1.129, ADR-0200 decision 11), and
//! `automation.field_options` (protocol 1.132).

use super::*;

// `source.types` and `source.field_options` (protocol 1.130) share this list.
mod source_schema;
// The voice check (protocol 1.142) too.
mod voice_check;
// The device sends (protocol 1.149) too.
mod device_send;
// The browser panels (protocol 1.174) too.
mod browser_panel;

pub(super) fn automation_requests() -> Vec<Request> {
    let rule = json!({"name": "BRB", "trigger": {"type": "org.rbs.trigger.manual"},
        "actions": [{"method": "scene.switch", "params": {"scene": 2}}]});
    [
        AutomationCommand::List,
        AutomationCommand::Set(SetRule {
            rule: rule.as_object().cloned().unwrap(),
        }),
        AutomationCommand::Remove(RuleRef { id: 3 }),
        AutomationCommand::SetEnabled(SetRuleEnabled {
            id: 3,
            enabled: false,
        }),
        AutomationCommand::Pause,
        AutomationCommand::Resume,
        AutomationCommand::Run(RuleRef { id: 3 }),
        AutomationCommand::SetManualHold(SetManualHold { ms: 15_000 }),
        AutomationCommand::Types,
        AutomationCommand::FieldOptions(AutomationFieldOptions {
            type_id: "org.rbs.trigger.app-focus".into(),
            key: "app".into(),
        }),
    ]
    .into_iter()
    .map(|c| Request::Command(Command::Automation(c)))
    .chain(source_schema::source_schema_requests())
    .chain(voice_check::voice_check_requests())
    .chain(device_send::device_send_requests())
    .chain(browser_panel::browser_panel_requests())
    .collect()
}

#[test]
fn automation_methods_have_their_wire_form_and_scope() {
    let decoded = JsonCodec
        .decode(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "automation.run",
            "params": {"id": 4}})
            .to_string(),
        )
        .unwrap()
        .request;
    assert_eq!(
        decoded,
        Request::Command(Command::Automation(AutomationCommand::Run(RuleRef {
            id: 4
        })))
    );
    let unknown = JsonCodec.decode(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "automation.run",
            "params": {"id": 4, "extra": 1}})
        .to_string(),
    );
    assert!(unknown.is_err());
    for r in automation_requests()
        .into_iter()
        .filter(|r| r.method().starts_with("automation."))
    {
        assert_eq!(r.scope(), Some(Scope::Control), "{}", r.method());
    }
}

#[test]
fn automation_state_round_trips() {
    let state = AutomationState {
        paused: true,
        paused_by_limit: true,
        manual_hold_ms: 10_000,
        rules: vec![RuleState {
            rule: json!({"id": 1, "name": "x"}).as_object().cloned().unwrap(),
            runnable: false,
            not_runnable: Some("Scene 9 no longer exists.".into()),
            last_run_ms: Some(1_700_000_000_000),
            last_error: None,
            last_skip: Some("cooldown".into()),
        }],
    };
    round_trip(&state);
    let event = Event {
        object: None,
        seq: 2,
        payload: EventPayload::AutomationChanged(state),
    };
    round_trip(&event);
    assert_eq!(
        serde_json::to_value(&event).unwrap()["topic"],
        "automation.changed"
    );
}
