//! The control API on the control thread: the target that answers one request at a time, and its dispatch (ADR-0159 decision 8).

use super::*;

mod family;
use family::{Family, family};
mod api_add;
mod api_bus;
mod api_canvas;
mod api_collection;
mod api_cursor_track;
mod api_edit_apply;
mod api_group;
pub(super) mod api_guest;
mod api_guest_source;
mod api_item;
mod api_item2;
mod api_item3;
mod api_output_settings;
mod api_permissions;
mod api_record;
mod api_scene;
mod api_settings;
mod api_source;
mod api_source2;
mod api_source3;
mod api_source_schema;
mod api_studio;
mod api_vcam;
mod window_answers;

/// The control API's view of the host: one request at a time on the control thread.
pub(super) struct ApiTarget<'a> {
    pub(super) host: &'a mut Host,
    pub(super) notify: &'a dyn Fn(Update),
    /// The window's own call ([`Command::Api`]): a refused output start is also told
    /// as the window's start update, as its button's start was (ADR-0164 decision 3).
    pub(super) window: bool,
}

/// Clears [`WINDOW_GESTURE`] from a gesture any caller but the window sent, so a
/// client's drag never joins a window step; the value is masked, never refused
/// (ADR-0164 decision 2).
/// A listed target as `source.targets` and `settings.recent_targets` give it: the
/// fields of protocol 1.0 (1.101's are added by `source.targets` only).
fn api_target(t: Target) -> api::CaptureTarget {
    api::CaptureTarget {
        name: t.name,
        adapter: t.adapter,
        target: t.target,
        is_default: t.is_default,
        size: t
            .size
            .map(|(width, height)| api::Dimensions { width, height }),
        presence: t.presence,
        display: t.display,
        ..api::CaptureTarget::default()
    }
}

fn clear_window_gesture(command: &mut rbs_api::Command) {
    if let Some(gesture) = gesture_of(command) {
        *gesture &= !WINDOW_GESTURE;
    }
}

/// The gesture number a command carries, if it has one.
fn gesture_of(command: &mut rbs_api::Command) -> Option<&mut u64> {
    use rbs_api::Command as C;
    let gesture = match command {
        C::ItemSetBox(p) => &mut p.gesture,
        C::ItemSetVisible(p) => &mut p.gesture,
        C::ItemRemove(p) => &mut p.gesture,
        C::ItemSetLocked(p) => &mut p.gesture,
        C::ItemSetCrop(p) => &mut p.gesture,
        C::ItemSetRotation(p) => &mut p.gesture,
        C::ItemSetOpacity(p) => &mut p.gesture,
        C::ItemAlignItems(p) => &mut p.gesture,
        C::ItemDistribute(p) => &mut p.gesture,
        C::ItemSetStyle(p) => &mut p.gesture,
        C::ItemSetScroll(p) => &mut p.gesture,
        C::ItemFlip(p) => &mut p.gesture,
        C::ItemRotate(p) => &mut p.gesture,
        C::ItemFit(p) => &mut p.gesture,
        C::ItemAlign(p) => &mut p.gesture,
        C::ItemResetTransform(p) => &mut p.gesture,
        C::SourceSetSettings(p) => &mut p.gesture,
        C::GroupApply(p) => &mut p.gesture,
        _ => return None,
    };
    Some(gesture)
}

impl ControlTarget for ApiTarget<'_> {
    fn handle_as(
        &mut self,
        caller: &rbs_api::Caller,
        mut command: rbs_api::Command,
        events: &mut EventPublisher,
    ) -> Result<Response, ApiError> {
        clear_window_gesture(&mut command);
        // Each operation passes the checks below as the single call would.
        if let rbs_api::Command::EditApply(p) = command {
            return self.edit_apply(caller, p, events);
        }
        self.host.check_on_air(caller.irreversible, &command)?;
        self.host.check_network(caller.irreversible, &command)?;
        self.host.check_text_file(&command)?;
        self.host
            .check_local_only(caller.token.is_some(), &command)?;
        // `automation.set` stores who sent it (ADR-0200 decision 5); an action of a
        // rule never reaches `automation.*`.
        if let rbs_api::Command::Automation(_) = &command {
            if caller.automation.is_some() {
                return Err(rbs_api::control::unsupported(&command));
            }
            self.host.automation.author = Some(automation::author_of(caller));
        }
        let result = self.handle(command, events);
        self.host.automation.author = None;
        result
    }

    fn handle(
        &mut self,
        command: rbs_api::Command,
        events: &mut EventPublisher,
    ) -> Result<Response, ApiError> {
        // The real publisher comes back into the host for the command (see
        // `Host::serve_api`), so its changes publish with the right `seq`.
        std::mem::swap(&mut self.host.events, events);
        // A panic fails this request only (ADR-0055 decision 3); the control loop
        // reconciles the host after the round.
        let method = command.method();
        let result = rbs_crash::contain(|| self.run(command));
        std::mem::swap(&mut self.host.events, events);
        let result = result.unwrap_or_else(|_| {
            self.host.caught = true;
            Err(ApiError::new(ErrorKind::Internal, rbs_crash::CAUGHT_TEXT))
        });
        if let Err(e) = &result {
            failures::log_api_refusal(method, e);
        }
        result
    }
}

impl ApiTarget<'_> {
    pub(super) fn run(&mut self, command: rbs_api::Command) -> Result<Response, ApiError> {
        let command = with_transition_ids(command)?;
        if self.window {
            self.run_for_window(command)
        } else {
            self.route(command)
        }
    }

    /// Answers `command` for any caller; [`ApiTarget::run_for_window`] adds what the
    /// window waits for.
    /// An output's refusal of `command`, before it is routed.
    fn refuse_output(&mut self, command: &rbs_api::Command) -> Result<(), ApiError> {
        let Some(e) = output_refusal(self.host, command) else {
            return Ok(());
        };
        // The window's start waits for its output's state (ADR-0164 decision 3).
        if self.window {
            let waited = match command {
                rbs_api::Command::VcamStart => {
                    Some(Update::VirtualCamera(self.host.camera_status()))
                }
                call => failures::start_refused(call, &failures::api_message(&e)),
            };
            waited.into_iter().for_each(self.notify);
        }
        Err(e)
    }

    fn route(&mut self, command: rbs_api::Command) -> Result<Response, ApiError> {
        self.refuse_output(&command)?;
        match command {
            // An SRT source has no short name and no target (ADR-0275).
            rbs_api::Command::SourceAdd(p)
                if p.kind.is_none() && Host::is_srt_type(p.type_id.as_deref()) =>
            {
                self.add_srt(p)
            }
            // A sound file has no short name either (ADR-0277 decision 2).
            rbs_api::Command::SourceAdd(p)
                if p.kind.is_none() && Host::is_audio_file_type(p.type_id.as_deref()) =>
            {
                self.add_audio_file(p)
            }
            command => self.dispatch(command),
        }
    }

    /// Hands `command` to the answer of its group.
    fn dispatch(&mut self, command: rbs_api::Command) -> Result<Response, ApiError> {
        use rbs_api::Command as C;
        match family(&command) {
            Family::Studio => self.answer_studio(command),
            Family::Scene => self.answer_scene(command),
            Family::Source => self.answer_source(command),
            Family::Canvas => self.answer_canvas(command),
            Family::Source2 => self.answer_source2(command),
            Family::Item3 => self.answer_item3(command),
            Family::Item => self.answer_item(command),
            Family::Item2 => self.answer_item2(command),
            Family::Record => self.answer_record(command),
            Family::Vcam => self.answer_vcam(command),
            Family::Settings => self.answer_settings(command),
            Family::Add => self.answer_add(command),
            Family::Collection => self.answer_collection(command),
            Family::Source3 => self.answer_source3(command),
            Family::Group => self.answer_group(command),
            Family::Nested => match command {
                C::Bus(b) => self.answer_bus(b),
                C::Guest(g) => self.answer_guest(g),
                C::Automation(a) => self.host.answer_automation(a, self.notify),
                C::SourceSchema(s) => self.host.answer_source_schema(s),
                C::VoiceCheck(v) => self.host.answer_voice_check(v, self.notify),
                C::DeviceSend(d) => self.host.answer_device_send(d),
                C::BrowserPanel(b) => self.host.answer_browser_panel(b),
                // Answered by `handle_as`, which knows the caller.
                other => Err(rbs_api::control::unsupported(&other)),
            },
        }
    }

    /// Starts recording canvas `c` with its saved settings into `path`.
    pub(super) fn record(
        &mut self,
        c: OutputCanvas,
        path: PathBuf,
        explicit: bool,
        iso: bool,
        gate: StartGate,
    ) -> Result<Response, ApiError> {
        let result = self.record_or_refuse(c, path, explicit, iso, gate);
        if self.window
            && let Err(e) = &result
        {
            let why = RecordingUpdate::NotStarted(failures::api_message(e));
            (self.notify)(recording_update(c, why));
        }
        result
    }

    fn record_or_refuse(
        &mut self,
        c: OutputCanvas,
        path: PathBuf,
        explicit: bool,
        iso: bool,
        gate: StartGate,
    ) -> Result<Response, ApiError> {
        let notify = self.notify;
        let host = &mut *self.host;
        if explicit && !path.is_absolute() {
            return Err(ApiError::new(
                ErrorKind::InvalidParams,
                format!("{} is not a full path", path.display()),
            ));
        }
        if explicit && path.exists() {
            return Err(ApiError::new(
                ErrorKind::FileExists,
                format!("{} already exists", path.display()),
            ));
        }
        host.note_encoders(notify);
        if !host.record_profile(c).format.is_audio_only()
            && let Some(why) = &host.recording.cannot_record
        {
            return Err(failed_because("recording_blocked", why.english()));
        }
        if host.outs[slot(c)].recording.is_some() {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "a recording is already running",
            ));
        }
        let mut request = host.profile_request(c, path).map_err(|why| match c {
            OutputCanvas::Main => failed_because("profile_problem", why.into_text()),
            OutputCanvas::Vertical => {
                failed_because("profile_problem", format!("the vertical recording: {why}"))
            }
        })?;
        request.iso = iso;
        request.take_folder = !explicit;
        let profile = (!explicit).then(|| API_PROFILE_ID.to_owned());
        let result = host.start_recording(c, &request, profile, gate);
        // The rows follow the start, as the window shows them.
        let answer = match result {
            Ok(update) => {
                let started = match &update {
                    RecordingUpdate::Started {
                        video_encoder,
                        audio_encoder,
                        ..
                    } => RecordStarted {
                        video_encoder: video_encoder.clone(),
                        audio_encoder: audio_encoder.clone(),
                        estimate: host.running_estimate(c),
                        // A one-file take (every video file skipped, ADR-0087
                        // decision 7) has its skipped files only in its state.
                        skipped: match &host.outs[slot(c)].record_state {
                            api::RecordState::Recording { skipped, .. } => skipped.clone(),
                            _ => Vec::new(),
                        },
                    },
                    _ => {
                        host.publish(notify);
                        return Err(failed("the recording did not start"));
                    }
                };
                // The UI shows the recording as if its own button started it.
                notify(recording_update(c, update));
                Ok(Response::RecordStarted(started))
            }
            Err(why) => Err(why.into_api()),
        };
        host.publish(notify);
        answer
    }
}

/// How a `record.start` asks for its separate video files (protocol 1.54): with
/// neither new parameter it is an older request; `cpu` is refused until the CPU
/// encoder for separate files exists (ADR-0119 step (c), owner record on ADR-0087).
pub(super) fn start_gate(
    p: &rbs_api::request::RecordStart,
    profile: (LimitPolicy, bool),
) -> Result<StartGate, ApiError> {
    use rbs_api::request::HardwareLimitPolicy as P;
    if p.acknowledge_heavy.is_none() && p.on_hardware_limit.is_none() {
        return Ok(StartGate::Older);
    }
    let policy = match p.on_hardware_limit {
        Some(P::Ask) => LimitPolicy::Ask,
        Some(P::Skip) => LimitPolicy::Skip,
        Some(P::Cpu) => {
            return Err(ApiError::new(
                ErrorKind::InvalidParams,
                "the CPU encoder for separate files comes with a later version",
            ));
        }
        None => {
            if !profile.1 {
                let what = "recording.iso.on_hardware_limit: unknown value; \"ask\"";
                rbs_core::warn!(rbs_core::log::Area::Record, "{what}");
            }
            profile.0
        }
    };
    Ok(StartGate::Asked {
        acknowledge_heavy: p.acknowledge_heavy.unwrap_or(false),
        policy,
    })
}

/// Why no output may start for `command` now: a profile or collection switch is
/// still being made, or *Test this computer* runs (ADR-0087 step D1).
fn output_refusal(host: &Host, command: &rbs_api::Command) -> Option<ApiError> {
    use rbs_api::Command as C;
    // An output started now would run with what the switch replaces.
    if host.switch_pending.is_some()
        && matches!(
            command,
            C::RecordStart(_) | C::RecordStartToFile(_) | C::StreamStart(_)
        )
    {
        return Some(ApiError::new(
            ErrorKind::Conflict,
            "a switch of output profiles or scene collections is still being made; try again",
        ));
    }
    // No output starts while *Test this computer* runs (ADR-0087 step D1).
    if matches!(
        command,
        C::RecordStart(_)
            | C::RecordStartToFile(_)
            | C::StreamStart(_)
            | C::VcamStart
            | C::ReplayArm
    ) && let Some(why) = host.calibration_blocks()
    {
        return Some(api_error_of(ErrorKind::Conflict, &why));
    }
    None
}

/// Resolves the transition kinds a request names by type id (protocol 1.137, ADR-0221
/// decision 11) into `kind`, so every handler reads `kind`. `kind_id` stays on the
/// requests that set a stored kind: naming a kind by id replaces a missing kind, even
/// with Cut (decision 10). A pair that disagrees, an unknown id, or a `kind_id` with no
/// override to give it to is `invalid_params`.
fn with_transition_ids(mut command: rbs_api::Command) -> Result<rbs_api::Command, ApiError> {
    use api::TransitionKind as K;
    use rbs_api::Command as C;
    let invalid = |text: String| ApiError::new(ErrorKind::InvalidParams, text);
    match &mut command {
        C::CollectionSetTransition(p) => {
            p.kind = K::named(p.kind, p.kind_id.as_deref()).map_err(invalid)?;
            p.direct_kind =
                K::named(p.direct_kind, p.direct_kind_id.as_deref()).map_err(invalid)?;
        }
        C::CanvasTransition(p) => {
            p.kind = K::named(p.kind, p.kind_id.take().as_deref()).map_err(invalid)?;
        }
        C::SceneSwitch(p) => {
            p.kind = K::named(p.kind, p.kind_id.take().as_deref()).map_err(invalid)?;
        }
        C::SceneSetTransition(p) => match (&mut p.transition, p.kind_id.as_deref()) {
            (_, None) => {}
            (None, Some(_)) => {
                return Err(invalid(
                    "`kind_id` needs a `transition` to set; leave it out to clear the override."
                        .into(),
                ));
            }
            (Some(t), id) => t.kind = K::named(t.kind, id).map_err(invalid)?,
        },
        _ => {}
    }
    Ok(command)
}
