//! The voice check methods and topic (protocol 1.142, ADR-0236 decision 10), listed with
//! the automation requests to keep `json.rs` short.

use super::*;

pub(super) fn voice_check_requests() -> Vec<Request> {
    let goals = VoiceCheckGoals {
        target: Some(-16.0),
        noise: Some(VoiceNoise::Strong),
        speech: Some(VoiceSpeech::Even),
        peak_limit: Some(-1.0),
    };
    [
        VoiceCheckCommand::Start(VoiceCheckStart {
            source: 3,
            goals: None,
        }),
        VoiceCheckCommand::Start(VoiceCheckStart {
            source: 3,
            goals: Some(goals),
        }),
        VoiceCheckCommand::SetGoals(VoiceCheckSetGoals {
            check: "1".into(),
            goals,
        }),
        VoiceCheckCommand::Apply(VoiceCheckRef { check: "1".into() }),
        VoiceCheckCommand::Cancel(VoiceCheckRef { check: "1".into() }),
        VoiceCheckCommand::Status,
    ]
    .into_iter()
    .map(|c| Request::Command(Command::VoiceCheck(c)))
    .collect()
}

#[test]
fn voice_check_methods_have_their_wire_form_and_scope() {
    let decoded = JsonCodec
        .decode(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "voice_check.start",
            "params": {"source": 4, "goals": {"noise": "light"}}})
            .to_string(),
        )
        .unwrap()
        .request;
    assert_eq!(
        decoded,
        Request::Command(Command::VoiceCheck(VoiceCheckCommand::Start(
            VoiceCheckStart {
                source: 4,
                goals: Some(VoiceCheckGoals {
                    noise: Some(VoiceNoise::Light),
                    ..VoiceCheckGoals::default()
                }),
            }
        )))
    );
    let unknown = JsonCodec.decode(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "voice_check.start",
            "params": {"source": 4, "goals": {"loud": true}}})
        .to_string(),
    );
    assert!(unknown.is_err());
    for r in voice_check_requests() {
        let want = if r.method() == "voice_check.status" {
            Scope::Read
        } else {
            Scope::Control
        };
        assert_eq!(r.scope(), Some(want), "{}", r.method());
    }
}

#[test]
fn a_finished_check_round_trips_and_unknown_values_read_as_other() {
    let done = VoiceCheckChanged {
        check: "2".into(),
        source: 3,
        state: VoiceCheckState::Done {
            measured: VoiceMeasured {
                noise_dbfs: -62.5,
                noise_lufs: None,
                speech_lufs: -31.0,
                true_peak: -12.0,
                dynamics_lu: 7.5,
                clipped: 0,
            },
            suggestion: VoiceSuggestion {
                goals: VoiceGoalsUsed {
                    target: -16.0,
                    noise: VoiceNoise::Auto,
                    speech: VoiceSpeech::Natural,
                    peak_limit: -1.0,
                },
                filters: vec![VoiceSuggestedFilter {
                    type_id: "org.rbs.audio-filter.gain".into(),
                    settings: [("gain".to_owned(), json!(15.0))].into_iter().collect(),
                    reasons: vec![VoiceReason::ToTarget],
                    exists: false,
                }],
                off: vec![VoiceFilterOff {
                    type_id: "org.rbs.audio-filter.noise-suppression".into(),
                    reason: VoiceReason::QuietRoom,
                    exists: true,
                }],
                predicted: VoicePrediction {
                    speech_lufs: -16.1,
                    true_peak: -1.2,
                    noise_dbfs: -48.0,
                },
                advice: vec![VoiceAdvice::FaderNotZero],
            },
        },
    };
    round_trip(&done);
    let event = Event {
        object: None,
        seq: 5,
        payload: EventPayload::VoiceCheckChanged(done),
    };
    round_trip(&event);
    let v = serde_json::to_value(&event).unwrap();
    assert_eq!(v["topic"], "voice_check.changed");
    assert_eq!(v["data"]["state"], "done");
    let quiet: VoiceCheckChanged = serde_json::from_value(
        json!({"check": "1", "source": 2, "state": "quiet", "progress": 0.5}),
    )
    .unwrap();
    assert_eq!(quiet.state, VoiceCheckState::Quiet { progress: 0.5 });
    let later: VoiceCheckChanged =
        serde_json::from_value(json!({"check": "1", "source": 2, "state": "listening"})).unwrap();
    assert_eq!(later.state, VoiceCheckState::Other);
    let reason: VoiceReason = serde_json::from_value(json!("de_esser")).unwrap();
    assert_eq!(reason, VoiceReason::Other);
}
