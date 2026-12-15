//! Stream delay (ADR-0250): Cut to safe, Back to program, Restore delay, End now and
//! the countdown of a delayed stream's end, and the delay fields of its stream state.

use super::*;
use crate::stream_profile::SafeCutTarget;
use rbs_record::{DelayMode, DelayRefused, HoldRefused};

/// How long a cut to the safe scene waits for its compositor to draw it with every
/// layer linked before it uses the still picture (ADR-0250 decision 8).
const SCENE_CUT_WAIT: Duration = Duration::from_millis(500);

/// How often the control loop looks at a scene cut or Restore delay that waits.
const SCENE_CUT_POLL: Duration = Duration::from_millis(4);

/// What a safe step waiting for the recording's pause is (ADR-0250 decision 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SafeKind {
    /// Cut to safe, the still target.
    Cut,
    /// Restore delay's pinned still.
    Restore,
}

/// A cut to the safe scene waiting for a canvas's compositor to draw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SceneCutWait {
    /// The first layer list generation that shows the safe scene.
    pub(super) generation: u64,
    /// When the cut was asked for (host clock).
    pub(super) asked: Timestamp,
}

/// A canvas's stream delay safe cut as the host keeps it (ADR-0250).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SafeState {
    /// A cut to the safe scene waits for its join.
    pub(super) scene_cut: Option<SceneCutWait>,
    /// Joined on the live safe scene: no delay until Restore delay.
    pub(super) undelayed: bool,
    /// Restore delay's still is on; Back to program follows once its run is ready.
    pub(super) restoring: bool,
    /// Why the last cut used the still picture.
    pub(super) reason: Option<String>,
}

impl Host {
    /// Every output of `c`'s running stream: the anchor first, then each other
    /// destination's.
    fn stream_outputs(&self, c: OutputCanvas) -> Vec<OutputId> {
        let o = &self.outs[slot(c)];
        let Some(anchor) = o.streaming.as_ref().map(|s| s.2) else {
            return Vec::new();
        };
        std::iter::once(anchor)
            .chain(
                o.destinations
                    .iter()
                    .filter_map(|d| d.output)
                    .filter(|id| *id != anchor),
            )
            .collect()
    }

    /// The anchor of `c`'s running stream when it is delayed.
    fn delayed_anchor(&self, c: OutputCanvas) -> Result<OutputId, ApiError> {
        let Some(id) = self.outs[slot(c)].streaming.as_ref().map(|s| s.2) else {
            return Err(ApiError::new(ErrorKind::Conflict, "nothing streams"));
        };
        if self.studio.output_delay(id).is_none() {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                DelayRefused::NotDelayed.to_string(),
            ));
        }
        Ok(id)
    }

    /// Cut to safe on `c`'s stream (`stream.safe_cut`, ADR-0250 decision 8), to the
    /// target the stream settings choose. The scene target switches the program to
    /// the safe scene and cuts every delayed stream; with no safe scene set, or while
    /// its texts are not ready, the still is used and the state says why. A cut while
    /// undelayed is a conflict; during the end's countdown it is End now (decision 6).
    pub(super) fn safe_cut_stream(
        &mut self,
        c: OutputCanvas,
        notify: &dyn Fn(Update),
    ) -> Result<(), ApiError> {
        self.delayed_anchor(c)?;
        if self.outs[slot(c)].stream_ending {
            return self.end_stream_now(c, notify);
        }
        if self.outs[slot(c)].safe.undelayed {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "the stream runs undelayed on its safe scene: nothing is queued to drop",
            ));
        }
        if self.outs[slot(c)].hold.safe_pending.is_some() {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "a safe cut already waits for the recording to pause",
            ));
        }
        let profile = self.stream_profile_of(c);
        let target = profile.map(|p| p.safe_cut_target).unwrap_or_default();
        let scene = profile.and_then(|p| p.safe_scene).map(SceneId::from_raw);
        let mut reason = None;
        if target == SafeCutTarget::Scene {
            match scene.filter(|s| self.listed(*s)) {
                Some(scene) => match self.safe_cut_to_scene(scene, notify) {
                    Ok(()) => return Ok(()),
                    Err(why) => reason = Some(why),
                },
                None => reason = Some("no safe scene is set: the still picture was used".into()),
            }
        }
        self.outs[slot(c)].safe.reason = reason;
        self.safe_cut_still(c)
    }

    /// The scene target (decision 8): every delayed stream drops what is queued and
    /// waits, the program cuts to `scene`, and [`Host::drive_safe`] joins each canvas's
    /// streams at the first tick its compositor drew the safe scene. `Err` with the
    /// reason, having changed nothing, when the switch cannot be made at once.
    fn safe_cut_to_scene(&mut self, scene: SceneId, notify: &dyn Fn(Update)) -> Result<(), String> {
        // A switch held back for its texts would be drawn at an unknown later list.
        if self.scene != scene && self.studio.text_prepare(self.canvas, scene) {
            return Err("the safe scene's texts were not ready: the still picture was used".into());
        }
        let cut = self.studio.safe_cut_scene_begin();
        let changed = if self.scene == scene {
            false
        } else {
            self.studio.cancel_manual(self.canvas);
            self.program.held_switch = None;
            self.put_on_air(scene).map_err(|e| e.to_string())?
        };
        if changed {
            self.studio.set_transition_once(TransitionOnce::new(
                Some(rbs_scene::TransitionKind::Cut),
                None,
            ));
            self.apply(notify);
        }
        let now = self.clock.now();
        for c in self.output_canvases() {
            let canvas = self.canvas_id_of(c);
            if !cut.iter().any(|(_, on)| *on == canvas) {
                continue;
            }
            // Already on air: the list drawn now is the safe scene's.
            let generation = self.studio.program_generation(canvas).unwrap_or(0);
            let safe = &mut self.outs[slot(c)].safe;
            safe.reason = None;
            safe.scene_cut = Some(SceneCutWait {
                generation,
                asked: now,
            });
            self.refresh_stream_delay(c);
        }
        Ok(())
    }

    /// The still target on `c`'s stream (decision 8). A recording sharing the stream's
    /// encoder pauses first and the cut follows once the pause has begun, as a hold
    /// does (ADR-0124 decision 14); a stream on hold leaves that hold for the safe one.
    fn safe_cut_still(&mut self, c: OutputCanvas) -> Result<(), ApiError> {
        let id = self.delayed_anchor(c)?;
        // A user hold gives way: the safe hold owns the chain (decision 10).
        let held = self
            .studio
            .output_hold(id)
            .and_then(|h| h.picture)
            .is_some_and(|p| !p.is_safe());
        if held || self.outs[slot(c)].hold.pending.take().is_some() {
            let _ = self.studio.release_hold_scene(id, &self.adapters.sources);
            self.hold_own_encodings(c, None);
        }
        self.outs[slot(c)].safe.scene_cut = None;
        self.outs[slot(c)].safe.restoring = false;
        self.safe_engine(c, id, SafeKind::Cut)?;
        self.refresh_stream_hold(c);
        self.refresh_stream_delay(c);
        Ok(())
    }

    /// Asks the studio for a still safe cut or Restore delay's still on `id`, and on
    /// every destination of `c` with its own encoder chain (ADR-0127 decision 13); a
    /// refusal by one of those leaves it as it is. A chain shared with the recording
    /// pauses the recording first (`safe_pending`).
    fn safe_engine(
        &mut self,
        c: OutputCanvas,
        id: OutputId,
        kind: SafeKind,
    ) -> Result<(), ApiError> {
        let run = |studio: &mut rbs_record::Studio, id| match kind {
            SafeKind::Cut => studio.safe_cut(id),
            SafeKind::Restore => studio.restore_delay(id),
        };
        match run(&mut self.studio, id) {
            Ok(_) => {
                for other in self.own_encodings(c) {
                    let _ = run(&mut self.studio, other);
                }
                self.safe_applied(c, kind);
            }
            Err(DelayRefused::Hold(HoldRefused::SharedWithRecording)) => {
                let paused = self.outs[slot(c)]
                    .recording
                    .as_ref()
                    .and_then(|r| self.studio.output_pause(r.1))
                    .is_some_and(|p| p.paused);
                if !paused {
                    self.pause_recording(c, Some(true))?;
                    self.outs[slot(c)].hold.paused_recording = true;
                }
                self.outs[slot(c)].hold.safe_pending = Some(kind);
            }
            Err(e) => return Err(delay_error(e)),
        }
        Ok(())
    }

    /// What follows a still cut or Restore delay's still taking effect.
    fn safe_applied(&mut self, c: OutputCanvas, kind: SafeKind) {
        let safe = &mut self.outs[slot(c)].safe;
        if kind == SafeKind::Restore {
            safe.undelayed = false;
            safe.restoring = true;
        }
    }

    /// The outputs of `c`'s destinations with their own encoder chain, besides the
    /// anchor's.
    fn own_encodings(&self, c: OutputCanvas) -> Vec<OutputId> {
        let anchor = self.outs[slot(c)].streaming.as_ref().map(|s| s.2);
        self.outs[slot(c)]
            .destinations
            .iter()
            .filter(|d| d.own)
            .filter_map(|d| d.output)
            .filter(|id| Some(*id) != anchor)
            .collect()
    }

    /// Makes a still cut or Restore delay waiting for its recording's pause, once that
    /// pause has begun (called from [`Host::drive_hold`]). Returns how soon to look
    /// again while it still waits.
    pub(super) fn drive_safe_cut(&mut self, c: OutputCanvas) -> Option<Duration> {
        let kind = self.outs[slot(c)].hold.safe_pending?;
        let id = self.outs[slot(c)].streaming.as_ref()?.2;
        let result = match kind {
            SafeKind::Cut => self.studio.safe_cut(id),
            SafeKind::Restore => self.studio.restore_delay(id),
        };
        match result {
            Err(DelayRefused::Hold(HoldRefused::SharedWithRecording)) => {
                let paused = self.outs[slot(c)]
                    .recording
                    .as_ref()
                    .and_then(|r| self.studio.output_pause(r.1))
                    .is_some_and(|p| p.paused);
                if paused {
                    // The pause begins within two render periods.
                    return Some(ENDING_WAIT);
                }
                // The recording was resumed meanwhile: the cut is given up.
                self.outs[slot(c)].hold = HoldPlan::default();
            }
            Ok(_) => {
                self.outs[slot(c)].hold.safe_pending = None;
                for other in self.own_encodings(c) {
                    let _ = match kind {
                        SafeKind::Cut => self.studio.safe_cut(other),
                        SafeKind::Restore => self.studio.restore_delay(other),
                    };
                }
                self.safe_applied(c, kind);
            }
            Err(_) => self.outs[slot(c)].hold.safe_pending = None,
        }
        self.refresh_stream_hold(c);
        self.refresh_stream_delay(c);
        None
    }

    /// The scene cut's join and the 500 ms fallback, and Restore delay's return once
    /// the still's safe run holds two pictures (decisions 8 and 9). Returns how soon
    /// to look again while one waits.
    pub(super) fn drive_safe(&mut self, c: OutputCanvas) -> Option<Duration> {
        let id = self.outs[slot(c)].streaming.as_ref()?.2;
        if let Some(wait) = self.outs[slot(c)].safe.scene_cut {
            let canvas = self.canvas_id_of(c);
            let (generation, at, linked) = self.studio.program_taken(canvas)?;
            if generation >= wait.generation && linked {
                self.studio.safe_cut_scene_join(canvas, at);
                let safe = &mut self.outs[slot(c)].safe;
                safe.scene_cut = None;
                safe.undelayed = true;
                self.refresh_stream_delay(c);
                return None;
            }
            let late = self.clock.now().saturating_since(wait.asked) >= SCENE_CUT_WAIT;
            if late || generation >= wait.generation {
                // Not drawn whole in time: the still picture, at once.
                let reason = "the safe scene was not ready in time: the still picture was used";
                self.outs[slot(c)].safe.reason = Some(reason.into());
                let _ = self.safe_cut_still(c);
                return None;
            }
            return Some(SCENE_CUT_POLL);
        }
        if self.outs[slot(c)].safe.restoring {
            let ready = self
                .studio
                .output_delay(id)
                .is_some_and(|d| d.mode == DelayMode::Safe && d.safe_run >= 2);
            if !ready {
                return Some(SCENE_CUT_POLL);
            }
            self.outs[slot(c)].safe.restoring = false;
            let _ = self.return_to_program(c, id);
        }
        None
    }

    /// The canvas id of output canvas `c`.
    fn canvas_id_of(&self, c: OutputCanvas) -> CanvasId {
        self.output_canvas(c).ok().flatten().unwrap_or(self.canvas)
    }

    /// Back to program on `c`'s stream (`stream.safe_return`, ADR-0250 decision 9):
    /// the safe hold ends, the delay is rebuilt while viewers see the safe picture,
    /// and a recording the cut paused resumes. While undelayed after a scene cut it is
    /// a conflict: Restore delay rebuilds the delay then.
    pub(super) fn safe_return_stream(&mut self, c: OutputCanvas) -> Result<(), ApiError> {
        let id = self.delayed_anchor(c)?;
        if self.outs[slot(c)].safe.undelayed || self.outs[slot(c)].safe.scene_cut.is_some() {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "the stream is on its live safe scene: use Restore delay",
            ));
        }
        if self.outs[slot(c)].hold.safe_pending.take().is_some() {
            // The cut never began: nothing to rebuild.
            if std::mem::take(&mut self.outs[slot(c)].hold.paused_recording) {
                let _ = self.pause_recording(c, Some(false));
            }
            self.refresh_stream_hold(c);
            return Ok(());
        }
        self.outs[slot(c)].safe.restoring = false;
        self.return_to_program(c, id)
    }

    /// Takes every destination of `c` back to the program, rebuilding the delay, and
    /// resumes a recording the cut paused.
    fn return_to_program(&mut self, c: OutputCanvas, id: OutputId) -> Result<(), ApiError> {
        self.studio.safe_return(id).map_err(delay_error)?;
        for other in self.stream_outputs(c).into_iter().skip(1) {
            let _ = self.studio.safe_return(other);
        }
        if std::mem::take(&mut self.outs[slot(c)].hold.paused_recording) {
            // Ended meanwhile, or already resumed: nothing to resume.
            let _ = self.pause_recording(c, Some(false));
        }
        self.refresh_stream_hold(c);
        self.refresh_stream_delay(c);
        Ok(())
    }

    /// Restore delay (`stream.restore_delay`, ADR-0250 decision 9): only while
    /// undelayed after a cut to the live safe scene. The chain holds a pinned frame of
    /// the program (the safe scene) and the streams join it; once its safe run holds two
    /// pictures [`Host::drive_safe`] takes them back to the program, so viewers see the
    /// still for about one delay length and then the program with the full delay.
    pub(super) fn restore_stream_delay(&mut self, c: OutputCanvas) -> Result<(), ApiError> {
        let id = self.delayed_anchor(c)?;
        if !self.outs[slot(c)].safe.undelayed {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "the stream's delay is on: Restore delay follows a cut to a live safe scene",
            ));
        }
        self.safe_engine(c, id, SafeKind::Restore)?;
        self.refresh_stream_hold(c);
        self.refresh_stream_delay(c);
        Ok(())
    }

    /// End now (`stream.end_now`, ADR-0250 decision 6): every queue of `c`'s stream
    /// drops what viewers have not seen and the stream ends at once.
    pub(super) fn end_stream_now(
        &mut self,
        c: OutputCanvas,
        notify: &dyn Fn(Update),
    ) -> Result<(), ApiError> {
        self.delayed_anchor(c)?;
        for id in self.stream_outputs(c) {
            let _ = self.studio.end_now(id);
        }
        let with_stream = self.outs[slot(c)].auto_recording;
        let failure = self.end_stream(c, None, notify);
        if with_stream && failure.is_none() && self.outs[slot(c)].recording.is_some() {
            self.end_recording(c, notify);
        }
        Ok(())
    }

    /// Starts the end's countdown of `c`'s stream when it is delayed (ADR-0250
    /// decision 6): every destination ends now and sends what its queue holds up to
    /// that time; [`Host::drive_delayed_end`] stops the stream once every queue is
    /// empty. Returns false, doing nothing, for a stream without a delay.
    pub(super) fn begin_delayed_end(&mut self, c: OutputCanvas) -> bool {
        let Some(anchor) = self.outs[slot(c)].streaming.as_ref().map(|s| s.2) else {
            return false;
        };
        if self.studio.output_delay(anchor).is_none() {
            return false;
        }
        if !self.outs[slot(c)].stream_ending {
            for id in self.stream_outputs(c) {
                self.studio.end_output(id);
            }
            self.outs[slot(c)].stream_ending = true;
            self.refresh_stream_delay(c);
        }
        true
    }

    /// Stops a delayed stream in its end's countdown once every destination's queue
    /// has drained. Returns how soon to look again while it still drains.
    pub(super) fn drive_delayed_end(
        &mut self,
        c: OutputCanvas,
        notify: &dyn Fn(Update),
    ) -> Option<Duration> {
        if !self.outs[slot(c)].stream_ending {
            return None;
        }
        let outputs = self.stream_outputs(c);
        if outputs.iter().all(|id| self.studio.output_tail_done(*id)) {
            self.end_stream(c, None, notify);
            return None;
        }
        Some(ENDING_WAIT)
    }

    /// Puts the delay fields of `c`'s live stream into its stream state, published
    /// only when the delay's state or its shrink count changed (never per round).
    pub(super) fn refresh_stream_delay(&mut self, c: OutputCanvas) {
        let Some(id) = self.outs[slot(c)].streaming.as_ref().map(|s| s.2) else {
            return;
        };
        let Some(snap) = self.studio.output_delay(id) else {
            return;
        };
        let ending = self.outs[slot(c)].stream_ending;
        let undelayed = self.outs[slot(c)].safe.undelayed;
        let reason = self.outs[slot(c)].safe.reason.clone();
        let mut state = self.outs[slot(c)].stream_state.clone();
        if let api::StreamState::Live {
            delay_ms,
            delay_state,
            delay_held_ms,
            delay_shrunk,
            delay_reason,
            ..
        } = &mut state
        {
            let full_ms = delay_ms.unwrap_or(0);
            let held_ms = u64::try_from(snap.held.as_millis()).unwrap_or(u64::MAX);
            let now = Some(match api_delay_state(snap.mode, ending, held_ms, full_ms) {
                api::DelayState::Safe if undelayed => api::DelayState::Undelayed,
                other => other,
            });
            if now == *delay_state && snap.shrunk == *delay_shrunk && reason == *delay_reason {
                return;
            }
            *delay_state = now;
            *delay_held_ms = held_ms;
            *delay_shrunk = snap.shrunk;
            *delay_reason = reason;
            self.set_stream_state(c, state);
        }
    }

    /// Sends [`Update::StreamDelay`] when a delayed stream's delay changed since the
    /// last one sent (called from every publish; a compare when nothing streams).
    pub(super) fn publish_stream_delay(&mut self, notify: &dyn Fn(Update)) {
        let view = |c: OutputCanvas| match &self.outs[slot(c)].stream_state {
            api::StreamState::Live {
                delay_ms: Some(delay_ms),
                delay_state: Some(state),
                delay_held_ms,
                delay_reason,
                ..
            } => Some(StreamDelayView {
                delay_ms: *delay_ms,
                state: *state,
                held_ms: *delay_held_ms,
                reason: delay_reason.clone(),
            }),
            _ => None,
        };
        let now = [view(OutputCanvas::Main), view(OutputCanvas::Vertical)];
        if now != self.delay_sent {
            self.delay_sent = now.clone();
            notify(Update::StreamDelay(now));
        }
    }
}

/// One of the stream delay's commands (protocol 1.152).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DelayAsk {
    /// `stream.safe_cut`.
    SafeCut,
    /// `stream.safe_return`.
    SafeReturn,
    /// `stream.restore_delay`.
    RestoreDelay,
    /// `stream.end_now`.
    EndNow,
}

impl DelayAsk {
    /// The outcome an entry of a multi-canvas answer reports when it worked.
    fn outcome(self) -> api::OutputOutcome {
        match self {
            DelayAsk::SafeCut => api::OutputOutcome::Held,
            DelayAsk::SafeReturn | DelayAsk::RestoreDelay => api::OutputOutcome::Resumed,
            DelayAsk::EndNow => api::OutputOutcome::Stopped,
        }
    }
}

impl ApiTarget<'_> {
    /// A stream delay command (protocol 1.152, ADR-0250 decision 13) on one canvas,
    /// or on every canvas whose stream is delayed: one canvas answers `done` or its
    /// refusal; several answer one entry each, `conflict` when none changed.
    pub(super) fn delay_asked(
        &mut self,
        target: api::OutputTarget,
        ask: DelayAsk,
    ) -> Result<Response, ApiError> {
        let notify = self.notify;
        let host = &mut *self.host;
        let run = |host: &mut Host, c: OutputCanvas| match ask {
            DelayAsk::SafeCut => host.safe_cut_stream(c, notify),
            DelayAsk::SafeReturn => host.safe_return_stream(c),
            DelayAsk::RestoreDelay => host.restore_stream_delay(c),
            DelayAsk::EndNow => host.end_stream_now(c, notify),
        };
        if let Some(one) = target.single() {
            let c = host.api_canvas_of(Some(one))?;
            let done = run(host, c);
            notify(host.pause_update());
            notify(host.hold_update());
            host.publish(notify);
            return done.map(|()| Response::Done(Empty {}));
        }
        let mut outputs = Vec::new();
        let mut refusals = Vec::new();
        for c in host.output_canvases() {
            let delayed = host.outs[slot(c)]
                .streaming
                .as_ref()
                .is_some_and(|s| host.studio.output_delay(s.2).is_some());
            let (outcome, error) = if !delayed {
                (api::OutputOutcome::NotRunning, None)
            } else {
                match run(host, c) {
                    Ok(()) => (ask.outcome(), None),
                    Err(e) => {
                        let error = api::OutputError::from(&e);
                        refusals.push(e);
                        (api::OutputOutcome::Refused, Some(error))
                    }
                }
            };
            outputs.push(api::OutputEntry {
                canvas: c,
                kind: None,
                outcome,
                video_encoder: None,
                audio_encoder: None,
                error,
                estimate: None,
                skipped: Vec::new(),
            });
        }
        notify(host.pause_update());
        notify(host.hold_update());
        host.publish(notify);
        if !outputs.iter().any(|o| o.outcome == ask.outcome()) {
            return Err(refusals
                .into_iter()
                .next()
                .unwrap_or_else(|| ApiError::new(ErrorKind::Conflict, "no delayed stream runs")));
        }
        Ok(Response::Outputs(api::OutputsResult { outputs }))
    }
}

/// The control API's delay state for the queue's `mode`, an end's countdown
/// (`ending`), and `held_ms` queued out of a `full_ms` delay. The queue counts as
/// full within one 100 ms release step of the delay (decision 4).
pub(super) fn api_delay_state(
    mode: DelayMode,
    ending: bool,
    held_ms: u64,
    full_ms: u64,
) -> api::DelayState {
    match mode {
        _ if ending => api::DelayState::Ending,
        DelayMode::Cutting | DelayMode::Safe => api::DelayState::Safe,
        DelayMode::Rebuilding => api::DelayState::Rebuilding,
        DelayMode::Delayed if held_ms + 100 >= full_ms => api::DelayState::Full,
        DelayMode::Delayed => api::DelayState::Filling,
    }
}

/// A refused delay command as a control API error: `conflict` with the studio's
/// words; a refused hold as [`hold_error`] makes it.
pub(super) fn delay_error(e: DelayRefused) -> ApiError {
    match e {
        DelayRefused::Hold(h) => hold_error(h),
        DelayRefused::NotRunning => ApiError::new(ErrorKind::Conflict, "nothing streams"),
        e => ApiError::new(ErrorKind::Conflict, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delay_state_follows_the_queue_and_the_end() {
        use api::DelayState as S;
        assert_eq!(
            api_delay_state(DelayMode::Delayed, false, 0, 10_000),
            S::Filling
        );
        assert_eq!(
            api_delay_state(DelayMode::Delayed, false, 9_950, 10_000),
            S::Full
        );
        assert_eq!(
            api_delay_state(DelayMode::Cutting, false, 0, 10_000),
            S::Safe
        );
        assert_eq!(api_delay_state(DelayMode::Safe, false, 0, 10_000), S::Safe);
        assert_eq!(
            api_delay_state(DelayMode::Rebuilding, false, 0, 10_000),
            S::Rebuilding
        );
        assert_eq!(api_delay_state(DelayMode::Safe, true, 0, 10_000), S::Ending);
    }

    #[test]
    fn a_refused_safe_cut_is_a_conflict_in_the_studio_s_words() {
        let e = delay_error(DelayRefused::NotDelayed);
        assert_eq!(e.kind, ErrorKind::Conflict);
        assert_eq!(e.message, DelayRefused::NotDelayed.to_string());
        let e = delay_error(DelayRefused::Hold(HoldRefused::UnknownScene));
        assert_eq!(e.kind, ErrorKind::NotFound);
    }
}
