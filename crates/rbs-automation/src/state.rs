//! The engine's copy of the studio's state, rebuilt from control API state events
//! (ADR-0200 decision 4): conditions read it, never a query.

use std::collections::BTreeSet;

use rbs_api::request::MediaPlayState;
use rbs_api::types::{DelayState, OutputCanvas, RecordState, StreamState, TransitionPhase};
use rbs_api::{Event, EventPayload};
use rbs_core::time::Timestamp;

/// What the engine knows about the studio.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StudioCopy {
    /// The main canvas's scene on air, once known.
    pub program: Option<u32>,
    /// When that scene went on air (the event's arrival on the engine).
    pub program_since: Option<Timestamp>,
    /// The collection's scenes.
    pub scenes: Vec<u32>,
    /// The collection's sources.
    pub sources: Vec<u32>,
    /// A stream runs on the main canvas.
    pub streaming: bool,
    /// A recording runs on the main canvas.
    pub recording: bool,
    /// The main canvas's stream was cut to its live safe scene and runs with no delay
    /// (ADR-0250 decision 8, `delay_state: "undelayed"`).
    pub undelayed: bool,
    /// Whether the scene list has been seen, so missing scenes can be told apart from
    /// an unknown list.
    pub known: bool,
    /// The media files and slide shows whose last `media.state` said `ended`.
    pub media_ended: BTreeSet<u32>,
}

/// A change one event made, as the `state` trigger matches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A stream started on the main canvas.
    StreamStarted,
    /// The stream on the main canvas ended.
    StreamStopped,
    /// A recording started on the main canvas.
    RecordingStarted,
    /// The recording on the main canvas ended.
    RecordingStopped,
    /// Another scene is on air on the main canvas.
    ProgramChanged {
        /// The scene that was on air, when known.
        from: Option<u32>,
        /// The scene now on air.
        to: u32,
    },
    /// A transition on the main canvas finished.
    TransitionFinished {
        /// The scene it put on air.
        to: u32,
    },
    /// A media file or a slide show reached its end (a `media.state` event that says
    /// `ended` after one that did not, or the first one seen).
    MediaEnded {
        /// The source.
        source: u32,
    },
}

impl StudioCopy {
    /// Applies one event and lists what it changed. The engine applies its starting
    /// snapshot without firing triggers, so a stream already running at start does
    /// not count as started.
    pub fn apply(&mut self, event: &Event, now: Timestamp, changes: &mut Vec<Change>) {
        match &event.payload {
            EventPayload::SceneChanged(list) => {
                self.scenes = list.scenes.iter().map(|s| s.id).collect();
                self.sources = list.sources.iter().map(|s| s.id).collect();
                self.known = true;
                if self.program != Some(list.program) {
                    let from = self.program;
                    self.program = Some(list.program);
                    self.program_since = Some(now);
                    changes.push(Change::ProgramChanged {
                        from,
                        to: list.program,
                    });
                }
            }
            EventPayload::StreamState(state) => {
                let live = matches!(state, StreamState::Live { .. });
                self.undelayed = matches!(
                    state,
                    StreamState::Live {
                        delay_state: Some(DelayState::Undelayed),
                        ..
                    }
                );
                flip(
                    &mut self.streaming,
                    live,
                    changes,
                    Change::StreamStarted,
                    Change::StreamStopped,
                );
            }
            EventPayload::RecordState(state) => {
                let on = matches!(state, RecordState::Recording { .. });
                flip(
                    &mut self.recording,
                    on,
                    changes,
                    Change::RecordingStarted,
                    Change::RecordingStopped,
                );
            }
            EventPayload::TransitionState(t)
                if t.canvas == OutputCanvas::Main && t.state == TransitionPhase::Ended =>
            {
                changes.push(Change::TransitionFinished { to: t.to });
            }
            EventPayload::MediaState(m) => {
                if m.state == MediaPlayState::Ended {
                    if self.media_ended.insert(m.source) {
                        changes.push(Change::MediaEnded { source: m.source });
                    }
                } else {
                    self.media_ended.remove(&m.source);
                }
            }
            _ => {}
        }
    }

    /// Whether a stream or a recording runs on the main canvas.
    pub fn live(&self) -> bool {
        self.streaming || self.recording
    }

    /// Whether the scene exists, or the scene list is not known yet.
    pub fn has_scene(&self, id: u32) -> bool {
        !self.known || self.scenes.contains(&id)
    }

    /// Whether the source exists, or the scene list is not known yet.
    pub fn has_source(&self, id: u32) -> bool {
        !self.known || self.sources.contains(&id)
    }
}

fn flip(value: &mut bool, next: bool, changes: &mut Vec<Change>, on: Change, off: Change) {
    if *value != next {
        *value = next;
        changes.push(if next { on } else { off });
    }
}
