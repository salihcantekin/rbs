//! `org.rbs.trigger.state`: a control API state event matches (ADR-0200 decision 4):
//! the stream or the recording on the main canvas started or stopped, another scene
//! went on air, or a transition finished.

use rbs_core::time::Timestamp;
use rbs_params::doc::{DocField, DocKind, DocValues};

use crate::error::SettingsError;
use crate::registry::{Context, Needs, Refs, Signal, Trigger, TriggerType};
use crate::state::Change;

/// The state trigger type.
#[derive(Debug, Clone, Copy)]
pub struct StateTrigger;

const EVENTS: &[(&str, &str)] = &[
    ("stream_started", "Stream started"),
    ("stream_stopped", "Stream stopped"),
    ("recording_started", "Recording started"),
    ("recording_stopped", "Recording stopped"),
    ("program_changed", "Scene on air changed"),
    ("transition_finished", "Transition finished"),
];

const FIELDS: &[DocField] = &[
    DocField::new("event", "Event", DocKind::choice(EVENTS, "stream_started")).required(),
    DocField::new("scene", "Scene", DocKind::scene())
        .optional()
        .shown_when_any("event", &["program_changed", "transition_finished"])
        .with_help(
            "Only when this scene goes on air. For a scene change or a finished transition.",
        ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    StreamStarted,
    StreamStopped,
    RecordingStarted,
    RecordingStopped,
    ProgramChanged,
    TransitionFinished,
}

struct Compiled {
    kind: Kind,
    scene: Option<u32>,
}

impl TriggerType for StateTrigger {
    fn id(&self) -> &'static str {
        super::STATE
    }

    fn name(&self) -> &'static str {
        "Studio event"
    }

    fn fields(&self) -> &'static [DocField] {
        FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Trigger>, SettingsError> {
        let kind = match values.text("event") {
            Some("stream_stopped") => Kind::StreamStopped,
            Some("recording_started") => Kind::RecordingStarted,
            Some("recording_stopped") => Kind::RecordingStopped,
            Some("program_changed") => Kind::ProgramChanged,
            Some("transition_finished") => Kind::TransitionFinished,
            _ => Kind::StreamStarted,
        };
        // The Scene filter is shown only for a scene change or a finished transition;
        // a scene kept from another event (a hidden field keeps its value) is ignored
        // rather than refused (owner, 2026-12-20).
        let scene_kind = matches!(kind, Kind::ProgramChanged | Kind::TransitionFinished);
        let scene = values.id("scene").filter(|_| scene_kind);
        Ok(Box::new(Compiled { kind, scene }))
    }
}

impl Compiled {
    fn matches(&self, change: Change) -> bool {
        let scene_ok = |to: u32| self.scene.is_none_or(|s| s == to);
        match (self.kind, change) {
            (Kind::StreamStarted, Change::StreamStarted)
            | (Kind::StreamStopped, Change::StreamStopped)
            | (Kind::RecordingStarted, Change::RecordingStarted)
            | (Kind::RecordingStopped, Change::RecordingStopped) => true,
            (Kind::ProgramChanged, Change::ProgramChanged { to, .. })
            | (Kind::TransitionFinished, Change::TransitionFinished { to }) => scene_ok(to),
            _ => false,
        }
    }
}

impl Trigger for Compiled {
    fn needs(&self) -> Needs {
        Needs {
            events: true,
            ..Needs::default()
        }
    }

    fn fire(&mut self, _cx: &Context<'_>, signal: Signal<'_>) -> bool {
        match signal {
            Signal::Changes(changes) => changes.iter().any(|c| self.matches(*c)),
            _ => false,
        }
    }

    fn deadline(&self, _cx: &Context<'_>) -> Option<Timestamp> {
        None
    }

    fn refs(&self) -> Refs {
        Refs {
            scenes: self.scene.into_iter().collect(),
            ..Refs::default()
        }
    }
}
