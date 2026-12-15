//! Stream delay (ADR-0250): Cut to safe, Back to program, Restore delay, End now and
//! the countdown of a delayed stream's end, and the delay fields of its stream state.

use super::*;
use rbs_record::{DelayMode, DelayRefused, HoldRefused};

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

    /// Cut to safe on `c`'s stream (`stream.safe_cut`, ADR-0250 decision 8, the still
    /// target). A recording sharing the stream's encoder pauses first and the cut
    /// follows once the pause has begun, as a hold does (ADR-0124 decision 14); a
    /// stream on hold leaves that hold for the safe one. During the end's countdown
    /// it is End now (decision 6).
    pub(super) fn safe_cut_stream(
        &mut self,
        c: OutputCanvas,
        notify: &dyn Fn(Update),
    ) -> Result<(), ApiError> {
        let id = self.delayed_anchor(c)?;
        if self.outs[slot(c)].stream_ending {
            return self.end_stream_now(c, notify);
        }
        if self.outs[slot(c)].hold.safe_pending {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "a safe cut already waits for the recording to pause",
            ));
        }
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
        match self.studio.safe_cut(id) {
            Ok(_) => self.safe_cut_own_encodings(c),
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
                self.outs[slot(c)].hold.safe_pending = true;
            }
            Err(e) => return Err(delay_error(e)),
        }
        self.refresh_stream_hold(c);
        self.refresh_stream_delay(c);
        Ok(())
    }

    /// Cuts every destination of `c` with its own encoder chain to safe too, so the
    /// whole stream drops what viewers have not seen (ADR-0127 decision 13). A
    /// destination that refuses keeps its delay: it is only one of the stream's.
    fn safe_cut_own_encodings(&mut self, c: OutputCanvas) {
        let anchor = self.outs[slot(c)].streaming.as_ref().map(|s| s.2);
        let own: Vec<OutputId> = self.outs[slot(c)]
            .destinations
            .iter()
            .filter(|d| d.own)
            .filter_map(|d| d.output)
            .filter(|id| Some(*id) != anchor)
            .collect();
        for id in own {
            let _ = self.studio.safe_cut(id);
        }
    }

    /// Cuts a stream whose safe cut waits for its recording's pause, once that pause
    /// has begun (called from [`Host::drive_hold`]). Returns how soon to look again
    /// while it still waits.
    pub(super) fn drive_safe_cut(&mut self, c: OutputCanvas) -> Option<Duration> {
        let id = self.outs[slot(c)].streaming.as_ref()?.2;
        match self.studio.safe_cut(id) {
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
                self.outs[slot(c)].hold.safe_pending = false;
                self.safe_cut_own_encodings(c);
            }
            Err(_) => self.outs[slot(c)].hold.safe_pending = false,
        }
        self.refresh_stream_hold(c);
        self.refresh_stream_delay(c);
        None
    }

    /// Back to program on `c`'s stream (`stream.safe_return`, ADR-0250 decision 9):
    /// the safe hold ends, the delay is rebuilt while viewers see the safe picture,
    /// and a recording the cut paused resumes.
    pub(super) fn safe_return_stream(&mut self, c: OutputCanvas) -> Result<(), ApiError> {
        let id = self.delayed_anchor(c)?;
        if std::mem::take(&mut self.outs[slot(c)].hold.safe_pending) {
            // The cut never began: nothing to rebuild.
            if std::mem::take(&mut self.outs[slot(c)].hold.paused_recording) {
                let _ = self.pause_recording(c, Some(false));
            }
            self.refresh_stream_hold(c);
            return Ok(());
        }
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

    /// Restore delay (`stream.restore_delay`, ADR-0250 decision 9): only after a cut to
    /// a live safe scene, which leaves the stream undelayed. That target is not built
    /// yet, so no stream is ever undelayed and the answer is `conflict`.
    pub(super) fn restore_stream_delay(&mut self, c: OutputCanvas) -> Result<(), ApiError> {
        self.delayed_anchor(c)?;
        Err(ApiError::new(
            ErrorKind::Conflict,
            "the stream's delay is on: Restore delay follows a cut to a live safe scene",
        ))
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
        let mut state = self.outs[slot(c)].stream_state.clone();
        if let api::StreamState::Live {
            delay_ms,
            delay_state,
            delay_held_ms,
            delay_shrunk,
            ..
        } = &mut state
        {
            let full_ms = delay_ms.unwrap_or(0);
            let held_ms = u64::try_from(snap.held.as_millis()).unwrap_or(u64::MAX);
            let now = Some(api_delay_state(snap.mode, ending, held_ms, full_ms));
            if now == *delay_state && snap.shrunk == *delay_shrunk {
                return;
            }
            *delay_state = now;
            *delay_held_ms = held_ms;
            *delay_shrunk = snap.shrunk;
            self.set_stream_state(c, state);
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
