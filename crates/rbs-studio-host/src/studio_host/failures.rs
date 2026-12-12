//! How the control thread answers and logs what went wrong: refused commands, caught
//! panics and a studio that stopped (ADR-0055, the diagnostics log spec's `studio`
//! row, ADR-0158). Lines name a command by its kind only, never its payload.

use std::fmt::{self, Write};

use rbs_api::{ApiError, ErrorKind};
use rbs_core::log::Area;
use rbs_ui::text::Message;

use super::{Command, Host, Msg, OutputCanvas, RecordingUpdate, Refusal, StreamUpdate, Update};

/// A command's kind: its variant name, read from its `Debug` text up to the first
/// bracket or space, so the payload is never formatted.
#[derive(Clone, Copy)]
pub(super) struct Kind {
    name: [u8; 48],
    len: usize,
}

impl Kind {
    /// The kind of a window command; `None` for other messages.
    pub(super) fn of(msg: Option<&Msg>) -> Option<Self> {
        let Some(Msg::Ui(c)) = msg else {
            return None;
        };
        let mut kind = Self {
            name: [0; 48],
            len: 0,
        };
        // The writer stops the formatting at the first bracket or space (an error). A
        // control API call the window sends is named by its call: `Api:RecordStart`.
        let _ = match c {
            Command::Api { call, .. } => write!(kind, "Api:{call:?}"),
            _ => write!(kind, "{c:?}"),
        };
        rbs_core::trace!(Area::Studio, "command {kind}");
        Some(kind)
    }
}

impl Write for Kind {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if matches!(b, b'(' | b' ' | b'{') || self.len == self.name.len() {
                return Err(fmt::Error);
            }
            self.name[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(std::str::from_utf8(&self.name[..self.len]).unwrap_or("?"))
    }
}

/// The line, if any, for an update the control thread sends while it handles `kind`.
pub(super) fn log_update(kind: Option<Kind>, u: &Update) {
    match (kind, u) {
        (Some(kind), Update::Error(_)) => {
            rbs_core::warn!(Area::Studio, "command {kind} refused");
        }
        (_, Update::Failed(why)) => {
            rbs_core::error!(Area::Studio, "the studio stopped: {}", why.english());
        }
        // Sent only by fault-injection builds (tests, ADR-0055).
        #[cfg(feature = "fault-injection")]
        (_, Update::Recovered { stopped }) => {
            rbs_core::info!(
                Area::Studio,
                "the studio recovered after a caught panic ({stopped} untracked outputs stopped)"
            );
        }
        _ => {}
    }
}

impl Host {
    /// The studio failed for good (ADR-0099 decisions 2 and 3): records `why`, ends
    /// every output it runs, each step under its own boundary so one that panics does
    /// not skip the others, and only then tells the window. Does nothing when the
    /// studio already failed. Every failure path with a host comes through here.
    pub(super) fn fail(
        &mut self,
        failed: &mut Option<Message>,
        why: Message,
        notify: &dyn Fn(Update),
    ) {
        if failed.is_some() {
            return;
        }
        // Failed first: a panic while the outputs end must not undo it.
        *failed = Some(why.clone());
        for c in OutputCanvas::ALL {
            let _ = rbs_crash::contain(|| self.stop_recording(c, Some(why.clone()), notify));
            let _ = rbs_crash::contain(|| self.end_stream(c, Some(why.clone()), notify));
        }
        let _ = rbs_crash::contain(|| self.end_guest_shares());
        if self.vcam.camera.take().is_some() || self.studio.virtual_camera().is_some() {
            let _ = rbs_crash::contain(|| self.studio.stop_virtual_camera());
            notify(Update::VirtualCamera(None));
            let _ = rbs_crash::contain(|| self.camera_changed());
        }
        // The replay buffer and anything untracked: every output the studio still runs.
        let _ = rbs_crash::contain(|| {
            for id in self.studio.outputs() {
                self.studio.stop_output(id);
            }
        });
        for o in &mut self.outs {
            o.recording = None;
            o.streaming = None;
            o.destinations.clear();
        }
        notify(Update::Failed(why));
    }
}

/// A refused control API request, by method and error kind.
pub(super) fn log_api_refusal(method: &str, e: &ApiError) {
    rbs_core::warn!(Area::Studio, "{method} refused ({:?})", e.kind);
}

/// What the UI waits for after `c`, if `c` panics before answering.
pub(super) fn answer_on_panic(c: &Command) -> Option<Update> {
    match c {
        Command::Api { call, .. } => api_answer_on_panic(call),
        _ => None,
    }
}

/// What the window waits for after its control API `call`, if the call panics: its
/// Record and Go live (ADR-0164 decision 3), one canvas each, and a recording into
/// a named file wait for their start.
pub(super) fn api_answer_on_panic(call: &rbs_api::Command) -> Option<Update> {
    match call {
        // The replay notice waits for its save (ADR-0168 decision 2).
        rbs_api::Command::ReplaySave(_) => {
            Some(Update::ReplaySaved(Err(rbs_crash::CAUGHT_TEXT.to_owned())))
        }
        rbs_api::Command::ScreenshotTake => Some(Update::ScreenshotSaved(Err(
            rbs_crash::CAUGHT_TEXT.to_owned(),
        ))),
        call => start_refused(call, &Message::studio_caught_panic()),
    }
}

/// A window wait that needs the host's state to answer after a caught panic
/// (ADR-0168 decision 2).
#[derive(Debug, Clone, Copy)]
pub(super) enum HostWait {
    /// Settings, Video waits for the canvas.
    Canvas,
    /// The camera's card waits for its state.
    Camera,
    /// The Measure view of this source waits for its phase.
    Measure(rbs_scene::model::SourceId),
}

/// What the window's `call` waits for from the host's state, if it panics.
pub(super) fn host_wait(call: &rbs_api::Command) -> Option<HostWait> {
    match call {
        rbs_api::Command::SettingsSet(p) if p.canvas.is_some() => Some(HostWait::Canvas),
        rbs_api::Command::VcamStop => Some(HostWait::Camera),
        rbs_api::Command::SyncMeasureStart(p) => Some(HostWait::Measure(
            rbs_scene::model::SourceId::from_raw(p.source),
        )),
        _ => None,
    }
}

/// The update the window's start `call` waits for when it ends unstarted, `why`.
pub(super) fn start_refused(call: &rbs_api::Command, why: &Message) -> Option<Update> {
    let why = || why.clone();
    let canvas = |t: Option<rbs_api::types::OutputTarget>| t.unwrap_or_default().single();
    let (record, canvas) = match call {
        rbs_api::Command::RecordStart(p) => (true, canvas(p.canvas)?),
        rbs_api::Command::RecordStartToFile(p) => (true, p.canvas.unwrap_or_default()),
        rbs_api::Command::StreamStart(p) => (false, canvas(p.canvas)?),
        _ => return None,
    };
    let vertical = match canvas {
        rbs_api::types::OutputCanvas::Main => false,
        rbs_api::types::OutputCanvas::Vertical => true,
    };
    Some(match (record, vertical) {
        (true, false) => Update::Recording(RecordingUpdate::NotStarted(why())),
        (false, false) => Update::Stream(StreamUpdate::NotStarted(why())),
        (true, true) => Update::VerticalRecording(RecordingUpdate::NotStarted(why())),
        (false, true) => Update::VerticalStream(StreamUpdate::NotStarted(why())),
    })
}

/// A refusal as a control API error.
pub(super) fn refused(e: &Refusal) -> ApiError {
    ApiError::new(
        match e {
            Refusal::NotFound(_) => ErrorKind::NotFound,
            Refusal::Invalid(_) => ErrorKind::InvalidParams,
            Refusal::Conflict(_) => ErrorKind::Conflict,
            Refusal::Failed(_) => ErrorKind::Failed,
        },
        e.text(),
    )
    .with_text(message_json(e.message()))
}

/// A control API error in the user's words: `error.message` in English and the
/// message itself in `error.data.text` (protocol 1.135, ADR-0215).
pub(super) fn api_error_of(kind: ErrorKind, m: &rbs_ui::text::Message) -> ApiError {
    ApiError::new(kind, m.english()).with_text(message_json(m))
}

/// The message an API error carries in `error.data.text`; its English
/// `error.message` when it has none (a refusal not yet given a message id).
pub(super) fn api_message(e: &ApiError) -> rbs_ui::text::Message {
    e.text()
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_else(|| rbs_ui::text::Message::error_detail(&e.message))
}

/// A message's wire form for `error.data.text` (protocol 1.135, ADR-0215).
pub(super) fn message_json(m: &rbs_ui::text::Message) -> serde_json::Value {
    // A message serialises to strings, numbers and objects only, which cannot fail.
    serde_json::to_value(m).unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_the_variant_name_without_its_payload() {
        let msg = Msg::Ui(Command::SetStudioMode(true));
        let kind = Kind::of(Some(&msg)).map(|k| k.to_string());
        assert_eq!(kind.as_deref(), Some("SetStudioMode"));
        let unit = Msg::Ui(Command::Break);
        assert_eq!(
            Kind::of(Some(&unit)).map(|k| k.to_string()).as_deref(),
            Some("Break")
        );
        assert!(Kind::of(None).is_none());
    }
}
