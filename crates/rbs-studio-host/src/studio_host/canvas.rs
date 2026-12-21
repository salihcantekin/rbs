//! The canvas and the settings: size and rate, the restart that changes them, the
//! control API's view of them, item layouts as shown and stored, and recovering from a
//! failed round.

use super::*;
use rbs_ui::text::Message;

impl Host {
    /// Restarts the studio with a new canvas and tells the UI what runs now (always,
    /// also when refused).
    pub(super) fn change_canvas(
        &mut self,
        size: Size,
        fps: FrameRate,
        notify: &dyn Fn(Update),
    ) -> Result<(), Refusal> {
        let before = self.api_canvas();
        let result = self.set_canvas(size, fps);
        self.canvas_changed(before, notify);
        result
    }

    /// Tells the window the canvas it runs and where its preview is.
    pub(super) fn tell_canvas(&mut self, notify: &dyn Fn(Update)) {
        let (size, fps) = self
            .collection
            .canvas(self.canvas)
            .map_or((Size::new(0, 0), FrameRate::FPS_30), |c| {
                (c.size, c.frame_rate)
            });
        self.canvas_told += 1;
        self.preview_told();
        notify(Update::Canvas {
            preview: self.studio.preview(),
            size,
            fps,
        });
    }

    /// After a restart: tells the UI the canvas (connect to the preview again), shows
    /// the rows anew and publishes a canvas change to control API clients.
    pub(super) fn canvas_changed(&mut self, before: api::Canvas, notify: &dyn Fn(Update)) {
        self.tell_canvas(notify);
        self.rows.clear();
        self.heard.clear();
        // The window drops its lists on a collection switch, so the Scenes list and the
        // global sources are sent again even when the new collection's are the same
        // (a duplicated collection).
        self.globals_shown.clear();
        self.scenes_shown = None;
        // The rows were cleared: build them again even if nothing else changed.
        self.list_stamp = None;
        self.scene_preview_sent = None;
        self.verticals.vertical_preview_sent = None;
        self.publish(notify);
        let now = self.api_canvas();
        if now != before {
            self.events
                .changed(StateKey::topic(Topic::CanvasChanged), || {
                    EventPayload::CanvasChanged(now)
                });
            self.settings_changed();
        }
    }

    /// The main canvas in pixels, for an output size fitted to it (ADR-0102).
    pub(super) fn main_canvas_size(&self) -> (u32, u32) {
        let canvas = self.api_canvas();
        (canvas.width, canvas.height)
    }

    /// The canvas as the control API shows it.
    pub(super) fn api_canvas(&self) -> api::Canvas {
        let (size, rate) = self
            .collection
            .canvas(self.canvas)
            .map_or((Size::new(0, 0), FrameRate::FPS_30), |c| {
                (c.size, c.frame_rate)
            });
        let r = rate.per_second();
        api::Canvas {
            width: size.width,
            height: size.height,
            fps_num: r.num(),
            fps_den: r.den(),
        }
    }

    /// The settings the control thread owns, as the control API shows them.
    pub(super) fn api_settings(&self) -> api::Settings {
        let mut s = api::Settings {
            profiles: vec![self.recording.profile.to_api()],
            canvas: self.api_canvas(),
            stream: self
                .streaming
                .stream_profile
                .as_ref()
                .map(|p| Box::new(p.to_api())),
            vertical: Some(self.verticals.vertical_flags.to_api()),
            loudness: Some(api::LoudnessSettings {
                target: self.loudness_state.loudness_settings.target,
                true_peak_limit: self.loudness_state.loudness_settings.true_peak_limit,
            }),
            swap_after_transition: None,
            separate_files: None,
            replay: None,
            vertical_profile: None,
            vertical_stream: None,
            cursor_track: None,
        };
        self.api_output_settings(&mut s);
        s
    }

    pub(super) fn settings_changed(&mut self) {
        let settings = self.api_settings();
        self.events
            .changed(StateKey::topic(Topic::SettingsChanged), || {
                EventPayload::SettingsChanged(settings)
            });
    }

    /// Puts meters on the mixer while the Mixer is shown or a client samples levels,
    /// and keeps the audio branch awake until [`AUDIO_REST_AFTER`] after the last of
    /// them left (ADR-0169 decisions 6 and 7).
    pub(super) fn sync_meters(&mut self) {
        let on = self.meters_ui
            || self.events.subscribed(rbs_api::Topic::AudioLevels)
            || self.automation.wants_levels;
        if on != self.meters_applied {
            rbs_core::debug!(
                rbs_core::log::Area::Audio,
                "level readers: window {}, control api {}",
                self.meters_ui,
                on && !self.meters_ui
            );
            self.studio.set_meters_on(on);
            self.meters_applied = on;
        }
        // A voice check needs the sound branch awake but reads no levels (ADR-0236).
        if on || self.voice.wants_audio() {
            self.audio_rest_at = None;
            if !self.studio.audio_awake() {
                let failed = self.studio.set_audio_awake(true);
                rbs_core::debug!(rbs_core::log::Area::Audio, "the audio branch woke");
                log_audio_failures("woke", &failed);
            }
        } else if self.studio.audio_awake() && self.audio_rest_at.is_none() {
            self.audio_rest_at = Some(self.clock.now() + AUDIO_REST_AFTER);
        }
    }

    /// Lets the audio branch rest once its grace ended; the time left otherwise.
    pub(super) fn drive_audio_rest(&mut self, now: Timestamp) -> Option<Duration> {
        let at = self.audio_rest_at?;
        if now < at {
            return Some(at.saturating_since(now));
        }
        self.audio_rest_at = None;
        let failed = self.studio.set_audio_awake(false);
        rbs_core::debug!(rbs_core::log::Area::Audio, "the audio branch rests");
        log_audio_failures("rested", &failed);
        None
    }

    /// Serves one waiting control API request; true when one was served.
    pub(super) fn serve_api(&mut self, notify: &dyn Fn(Update)) -> bool {
        let Some(api) = self.api.take() else {
            return false;
        };
        // The endpoint answers `events.subscribe` from the publisher it is given, and
        // the target publishes through `self.events`: the publisher moves out for the
        // call and `ApiTarget` swaps it back in while a command runs.
        let mut events = std::mem::take(&mut self.events);
        let served = api.serve_one(
            &mut ApiTarget {
                host: self,
                notify,
                window: false,
            },
            &mut events,
            notify,
        );
        self.events = events;
        self.api = Some(api);
        served
    }

    /// `item`'s box as the studio's canvas draws it now (ADR-0110).
    pub(super) fn shown_layout(&self, item: &SceneItem) -> Layout {
        self.collection
            .placed_layout(self.canvas, item.layout_on(self.canvas))
    }

    /// `live`, which is in the studio canvas's current pixels, in the layout space
    /// the document stores (ADR-0110).
    pub(super) fn stored_layout(&self, live: &Layout) -> Layout {
        self.collection.stored_layout(self.canvas, live)
    }

    /// Stores `live` (current canvas pixels) as the item's layout. One undo record.
    pub(super) fn save_live_layout(
        &mut self,
        id: ItemId,
        canvas: Option<CanvasId>,
        live: Layout,
    ) -> Result<Undo, SceneError> {
        // An own layout is stored in its canvas's space, the default in the studio's.
        let space = canvas.unwrap_or(self.canvas);
        let stored = self.collection.stored_layout(space, &live);
        self.collection.set_item_layout(id, canvas, stored)
    }

    /// Restarts the studio with the canvas at `size` and `fps`. Stored item boxes stay
    /// in the canvas's layout space and are fitted when drawn (ADR-0110). When the new
    /// canvas does not start, the old one starts again and the error says why; when
    /// that fails too, `dead` says why.
    pub(super) fn set_canvas(&mut self, size: Size, fps: FrameRate) -> Result<(), Refusal> {
        if self.any_recording() {
            return Err(Refusal::Conflict(
                Message::canvas_stop_recording_before_changing_canvas(),
            ));
        }
        if self.any_streaming() {
            return Err(Refusal::Conflict(
                Message::canvas_end_stream_before_changing_canvas(),
            ));
        }
        // A restart ends every share and guest pairing, and the other side would
        // need new codes (ADR-0203), so the change waits for them like an output.
        if self.guests.shares.any_running() {
            return Err(Refusal::Conflict(
                Message::canvas_stop_sharing_before_changing_canvas(),
            ));
        }
        if self.guests.sources.any_pairing() {
            return Err(Refusal::Conflict(
                Message::canvas_remove_connected_guests_before_changing(),
            ));
        }
        let canvas = self
            .collection
            .canvas(self.canvas)
            .ok_or_else(|| Refusal::Failed(Message::canvas_canvas_gone()))?;
        let (old_size, old_fps) = (canvas.size, canvas.frame_rate);
        if (old_size, old_fps) == (size, fps) {
            return Ok(());
        }
        let before = self.collection.clone();
        self.collection
            .set_canvas_format(self.canvas, size, fps)
            .map_err(|e| Refusal::Failed(edit_error(&e)))?;
        // Layouts stay in the canvas's layout space (ADR-0110). Flattening fits them
        // into `size`; returning to the layout size shows the stored boxes again.
        self.restarting = true;
        let _ = self.studio.shutdown();
        let restarted = self.restart();
        // Still restarting: a panic here leaves the studio dead (ADR-0055 decision 3).
        inject!(self, Fault::DuringCanvasRestart);
        self.restarting = false;
        match restarted {
            Ok(()) => {
                // A canvas change is not an undo step (control API). The layout space is
                // unchanged, so earlier box edits stay valid; they are dropped with the
                // restart so undo cannot cross it.
                self.edits.history.clear();
                Ok(())
            }
            Err(why) => {
                self.note_collection();
                self.collection = before;
                self.restarting = true;
                let again = self.restart();
                self.restarting = false;
                match again {
                    Ok(()) => Err(Refusal::Failed(Message::canvas_canvas_x_used(
                        size.width,
                        size.height,
                        &why,
                    ))),
                    Err(again) => {
                        self.dead = Some(again.into_message());
                        Err(why)
                    }
                }
            }
        }
    }

    /// Brings the host's bookkeeping back in line with the studio after a caught panic
    /// (ADR-0055 decision 3), `in_row` being how many rounds in a row panicked:
    /// - the command that panicked gets the answer the UI waits for, if any;
    /// - a panic during a canvas restart leaves the studio stopped: it is dead;
    /// - an output the studio runs but the host does not track (a start that panicked
    ///   half-way) is stopped, so no file grows that Stop cannot end;
    /// - a tracked recording or stream that no longer runs (a stop that panicked
    ///   half-way) is ended again;
    /// - after [`CAUGHT_LIMIT`] panics in a row the studio counts as failed, and its
    ///   outputs end, each step under its own boundary.
    ///
    /// Every step runs under its own boundary, so one that panics again does not skip
    /// the others.
    pub(super) fn recover(
        &mut self,
        failed: &mut Option<Message>,
        in_row: u32,
        notify: &dyn Fn(Update),
    ) {
        let why = Message::canvas_internal_error_ended_it;
        if let Some(answer) = self.unanswered.take() {
            notify(answer);
        }
        if std::mem::take(&mut self.restarting) {
            let why = self
                .dead
                .take()
                .unwrap_or_else(Message::canvas_internal_error_stopped_studio_while);
            // The round that panicked does not reach its own dead check, and the next
            // round may not run until something wakes the thread. Say it failed now.
            self.fail(failed, why, notify);
        }
        let running = self.studio.outputs();
        let tracked = |o: &CanvasOutputs| {
            (
                o.recording.as_ref().map(|(_, id)| *id),
                o.streaming.as_ref().map(|(_, _, id)| *id),
            )
        };
        let mut stopped = 0;
        for id in &running {
            let known = self.outs.iter().any(|o| {
                let (r, s) = tracked(o);
                r == Some(*id)
                    || s == Some(*id)
                    || o.destinations.iter().any(|d| d.output == Some(*id))
            });
            if !known {
                let _ = rbs_crash::contain(|| self.studio.stop_output(*id));
                stopped += 1;
            }
        }
        // Separate files without their master: a start that panicked half-way, or a
        // master that is no longer tracked.
        if self.outs[slot(OutputCanvas::Main)].recording.is_none() {
            self.recording.iso = None;
        }
        if self.recording.iso.is_none() && self.studio.iso_video_running() {
            let _ = rbs_crash::contain(|| self.studio.stop_iso_video());
        }
        if self.recording.iso.is_none() && self.studio.iso_audio_running() {
            let _ = rbs_crash::contain(|| self.studio.stop_iso_audio());
        }
        #[cfg(feature = "fault-injection")]
        notify(Update::Recovered { stopped });
        let _ = stopped;
        for c in OutputCanvas::ALL {
            let (recording, streaming) = tracked(&self.outs[slot(c)]);
            if recording.is_some_and(|id| !running.contains(&id)) {
                let _ = rbs_crash::contain(|| self.stop_recording(c, Some(why()), notify));
            }
            if streaming.is_some_and(|id| !running.contains(&id)) {
                let _ = rbs_crash::contain(|| self.end_stream(c, Some(why()), notify));
            }
        }
        if self.vcam.camera.is_some() != self.studio.virtual_camera().is_some() {
            self.studio.stop_virtual_camera();
            self.vcam.camera = None;
            notify(Update::VirtualCamera(None));
            self.camera_changed();
        }
        if in_row >= CAUGHT_LIMIT {
            let why = Message::canvas_rbs_stopped_studio_after_repeated();
            self.fail(failed, why, notify);
        }
        let _ = rbs_crash::contain(|| self.publish(notify));
    }

    /// Starts a new studio for the collection as it is.
    pub(super) fn restart(&mut self) -> Result<(), Refusal> {
        #[cfg(feature = "fault-injection")]
        if self.fault == Some(Fault::RestartFails) {
            return Err(Refusal::Failed(
                Message::canvas_injected_fault_restartfails(),
            ));
        }
        // A share's output and slots go with the old studio; new codes are needed.
        self.end_guest_shares();
        // A collection switched in may be the first with a browser source.
        self.ensure_browser_engine();
        let resting = self.studio_resting_types();
        let canvas = self
            .collection
            .canvas(self.canvas)
            .ok_or_else(|| Refusal::Failed(Message::canvas_canvas_gone()))?;
        let mut settings = StudioSettings::new(self.canvas);
        settings.group_ids = self.group_ids.clone();
        settings.resting_filter_types = resting;
        let preview = self
            .preview_surfaces
            .map(|_| preview_desc(canvas.size, canvas.frame_rate));
        self.preview_surfaces = preview.map(|desc| desc.surfaces);
        settings.preview = preview;
        settings.scene_preview = SCENE_PICTURE;
        settings.audio_offsets = filters::audio_offsets(&self.collection);
        settings.media_pause_release = self.media_pause_release;
        // The audio branch and the meters stay as they were (ADR-0169 decision 8).
        settings.audio_awake = self.studio.audio_awake();
        settings.picture_awake = self.pictures_awake();
        if let Some(v) = self
            .verticals
            .vertical
            .filter(|v| self.collection.canvas(v.canvas).is_some())
        {
            settings.extra_canvases = vec![self.vertical_extra(v.canvas)];
        } else if self.verticals.vertical.take().is_some() {
            self.forget_vertical_outputs();
        }
        let previous_held = self.program.held.clone();
        let previous_held_was = self.program.held_was;
        let previous_held_id_was = self.program.held_id_was;
        let run = self.run_collection();
        let matching = match (&self.program.held, &self.program.applied_cues) {
            (Some(held), Some(applied)) => Arc::ptr_eq(&held.cue_identity, applied),
            _ => false,
        };
        let held_cues = if matching {
            Ok(self.studio.held_cues().cloned())
        } else {
            match self.program.held.as_ref() {
                None => Ok(None),
                Some(held) => held
                    .cues
                    .as_ref()
                    .ok_or(None)
                    .and_then(|cues| cues.clone().map(Some).map_err(Some)),
            }
        };
        let held_cues = match held_cues {
            Ok(cues) => cues,
            Err(item) => {
                self.program.held = previous_held;
                self.program.held_was = previous_held_was;
                self.program.held_id_was = previous_held_id_was;
                let target = item.map_or_else(String::new, |id| format!(" for item {}", id.get()));
                return Err(Refusal::Failed(Message::studio_held_show_cue_captured(
                    &target,
                )));
            }
        };
        // Tickers go on where they were (ADR-0150 decision 5).
        settings.scene_origins = scene_origins(self.program.held.as_ref());
        settings.scroll_runs = Some(self.studio.scroll_handover());
        // Timers and elapsed times run on across the restart (ADR-0129 decision 11).
        let timers = self.studio.text_timers();
        let engine = (self.engine)();
        let clock = engine.clock();
        let old_now = self.clock.now();
        let new_now = clock.now();
        settings.held_cues = held_cues.map(|cues| cues.rebased(old_now, new_now));
        let result = Studio::start_with_tree(
            engine,
            Arc::clone(&self.gpu),
            run.as_ref().unwrap_or(&self.collection),
            &self.adapters.sources,
            &settings,
            self.browser_tree.clone(),
        );
        let studio = match result {
            Ok(studio) => studio,
            Err(error) => {
                self.program.held = previous_held;
                self.program.held_was = previous_held_was;
                self.program.held_id_was = previous_held_id_was;
                return Err(Refusal::Failed(crate::error_text::record_error(&error)));
            }
        };
        self.studio = studio;
        self.clock = clock;
        // The new studio's SRT sources are new instances: they start now too.
        self.start_srt_sources();
        if let Some(held) = &mut self.program.held {
            held.cues = self.studio.held_cues().cloned().map(Ok);
        }
        self.program.applied_held = self.program.held.clone();
        self.program.applied_cues = self
            .program
            .held
            .as_ref()
            .map(|h| Arc::clone(&h.cue_identity));
        self.studio.set_meters_on(self.meters_applied);
        self.audio_rest_at = self
            .audio_rest_at
            .map(|at| self.clock.now() + at.saturating_since(old_now));
        self.restart_picture_rest(old_now);
        self.studio.set_text_timers(&timers);
        self.texts.text_elapsed = self.texts.text_elapsed.moved(old_now, self.clock.now());
        self.waiting = self.studio.waiting();
        // Pictures belonged to the old studio; the next publish adds them again with
        // the canvas's size now (ADR-0125 decision 3).
        for p in &mut self.projectors {
            p.picture = None;
        }
        self.restart_interacts();
        self.browser_panels.pictures.restarted();
        self.restart_studio_grab();
        self.restart_screenshot();
        self.restart_scene_grabs();
        // The camera keeps sending across a canvas change; when it cannot, the next
        // round says so.
        if let Some(settings) = self.vcam.camera.take()
            && self.start_camera(settings).is_err()
        {
            self.vcam.camera_due = Some(self.clock.now());
        }
        self.camera_changed();
        // A collection opened with a saved vertical canvas runs it again (ADR-0093
        // decision 9).
        self.restore_vertical();
        // The replay buffer keeps its place: it is armed again in the new studio.
        self.rearm_replay(&|_| {});
        // The loudness meter measures again, from scratch, in the new studio.
        self.restore_loudness();
        rbs_core::info!(rbs_core::log::Area::Studio, "the studio restarted");
        Ok(())
    }
}

/// How long the audio branch stays awake after the last meter reader left: longer
/// than a tab switch or a quick minimise, so device streams do not stop and start for
/// them (ADR-0169 decision 7).
pub const AUDIO_REST_AFTER: Duration = Duration::from_secs(2);

fn log_audio_failures(what: &str, failed: &[rbs_record::StartFailure]) {
    if !failed.is_empty() {
        rbs_core::warn!(
            rbs_core::log::Area::Audio,
            "the audio branch {what} with {} failures",
            failed.len()
        );
    }
}
