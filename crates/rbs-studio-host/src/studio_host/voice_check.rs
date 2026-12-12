//! The voice check in the host (ADR-0236): the `voice_check.*` methods, driving the
//! studio's recording from the control loop, the analysis on a worker thread, the
//! topic `voice_check.changed`, and Apply as one undo step.
//!
//! Nothing of it exists while no check runs and none is kept (ADR-0013): no thread, no
//! buffer, no wake.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use rbs_api::error::{ApiError, ErrorKind};
use rbs_api::event::{EventPayload, StateKey, Topic};
use rbs_api::request::{self as req, Empty, Response, VoiceCheckCommand};
use rbs_audio_filters::AudioFilterType;
use rbs_core::time::Timestamp;
use rbs_record::{VoiceCheckFailure, VoiceCheckRefused, VoiceCheckState};
use rbs_scene::Undo;
use rbs_scene::model::{FilterId, Settings, SourceId};
use rbs_sources::{filter_settings, filter_values_lenient};
use rbs_ui::text::Message;
use rbs_voice_check as vc;

use super::filters::{AnyFilter, api_settings};
use super::{Host, SourceKind, Update, api_error_of};
use crate::edit_history::EditKind;

/// How often the control loop reads a running check or a job.
pub(super) const VOICE_POLL: Duration = Duration::from_millis(100);
/// How long a finished check's recording is kept for new goals and Apply
/// (ADR-0236 decision 11).
pub(super) const KEEP_FOR: Duration = Duration::from_secs(600);

/// The host's voice check state.
#[derive(Default)]
pub(super) struct VoiceHost {
    next_id: u64,
    /// The check while the studio records it.
    run: Option<VoiceRun>,
    /// A finished recording, kept for new goals and Apply.
    kept: Option<Kept>,
    /// The worker computing a measurement or a suggestion.
    job: Option<Job>,
    generation: u64,
    published: Option<req::VoiceCheckChanged>,
    /// The test seam that replaces recorded samples (ADR-0236).
    #[cfg(feature = "fault-injection")]
    samples: Option<super::VoiceSamples>,
}

impl VoiceHost {
    /// The host's voice check state at start: none runs.
    pub(super) fn of(config: &super::HostConfig) -> Self {
        #[cfg(feature = "fault-injection")]
        return Self {
            samples: config.voice_samples,
            ..Self::default()
        };
        #[cfg(not(feature = "fault-injection"))]
        {
            let _ = config;
            Self::default()
        }
    }

    /// A check runs, is analysed or is kept: the control loop polls or waits for it.
    fn busy(&self) -> bool {
        self.run.is_some() || self.job.is_some()
    }

    /// The audio branch must stay awake: the studio records.
    pub(super) fn wants_audio(&self) -> bool {
        self.run.is_some()
    }
}

struct VoiceRun {
    id: u64,
    studio_id: u64,
    source: SourceId,
    goals: vc::Goals,
}

struct Kept {
    id: u64,
    source: SourceId,
    goals: vc::Goals,
    recording: Arc<vc::Recording>,
    measured: Option<vc::Measured>,
    /// The suggestion for `goals` and the managed filters it was made from.
    made: Option<(vc::Suggestion, Managed)>,
    until: Timestamp,
}

/// The source's filters of the managed types, as they were: type, id, on, settings.
type Managed = Vec<(String, FilterId, bool, Settings)>;

enum JobOut {
    Done(vc::Measured, vc::Suggestion),
    NotMeasured(vc::MeasureError),
    Failed(String),
}

struct Job {
    generation: u64,
    managed: Managed,
    rx: Receiver<JobOut>,
}

/// A refusal with its `error.data.reason` and the message the window renders.
fn refusal(kind: ErrorKind, reason: &str, m: &Message) -> ApiError {
    let mut data = serde_json::Map::new();
    data.insert("reason".into(), serde_json::Value::String(reason.into()));
    ApiError::with_data(kind, m.english(), data).with_text(super::failures::message_json(m))
}

fn not_found(check: &str) -> ApiError {
    api_error_of(
        ErrorKind::NotFound,
        &Message::audio_voice_check_missing(check),
    )
}

fn busy() -> ApiError {
    refusal(
        ErrorKind::Conflict,
        "busy",
        &Message::audio_voice_check_runs_already(),
    )
}

fn api_noise(n: vc::NoiseGoal) -> req::VoiceNoise {
    match n {
        vc::NoiseGoal::Off => req::VoiceNoise::Off,
        vc::NoiseGoal::Light => req::VoiceNoise::Light,
        vc::NoiseGoal::Strong => req::VoiceNoise::Strong,
        _ => req::VoiceNoise::Auto,
    }
}

fn api_reason(r: vc::Reason) -> req::VoiceReason {
    use vc::Reason as R;
    match r {
        R::NoiseAudible => req::VoiceReason::NoiseAudible,
        R::NoiseRequested => req::VoiceReason::NoiseRequested,
        R::QuietRoom => req::VoiceReason::QuietRoom,
        R::NoiseOff => req::VoiceReason::NoiseOff,
        R::RateUnsupported => req::VoiceReason::RateUnsupported,
        R::LowCut => req::VoiceReason::LowCut,
        R::Rumble => req::VoiceReason::Rumble,
        R::ToTarget => req::VoiceReason::ToTarget,
        R::CompressNatural => req::VoiceReason::CompressNatural,
        R::CompressEven => req::VoiceReason::CompressEven,
        R::KeyCleared => req::VoiceReason::KeyCleared,
        R::PeakLimit => req::VoiceReason::PeakLimit,
        _ => req::VoiceReason::Other,
    }
}

/// A finite level for the wire (JSON has no infinity).
fn level(v: f32) -> f32 {
    if v.is_finite() { v } else { vc::SILENT_DBFS }
}

fn managed_type(type_id: &str) -> Option<&'static dyn AudioFilterType> {
    vc::Managed::of(type_id)?;
    rbs_audio_filters::registry().find(type_id)
}

impl Host {
    /// Answers a `voice_check.*` call (protocol 1.142).
    pub(super) fn answer_voice_check(
        &mut self,
        command: VoiceCheckCommand,
        notify: &dyn Fn(Update),
    ) -> Result<Response, ApiError> {
        match command {
            VoiceCheckCommand::Start(p) => {
                let id = self.start_voice_check(SourceId::from_raw(p.source), p.goals, notify)?;
                Ok(Response::VoiceCheckStarted(req::VoiceCheckStarted {
                    check: id,
                }))
            }
            VoiceCheckCommand::SetGoals(p) => {
                self.set_voice_goals(&p.check, p.goals, notify)?;
                Ok(Response::Done(Empty {}))
            }
            VoiceCheckCommand::Apply(p) => {
                let changed = self.apply_voice_check(&p.check, notify)?;
                Ok(Response::VoiceCheckApplied(req::VoiceCheckApplied {
                    changed,
                }))
            }
            VoiceCheckCommand::Cancel(p) => {
                self.cancel_voice_check(&p.check, notify)?;
                Ok(Response::Done(Empty {}))
            }
            VoiceCheckCommand::Status => {
                Ok(Response::VoiceCheckStatus(req::VoiceCheckStatusInfo {
                    last: self.voice.published.clone(),
                    sources: self.voice_sources(),
                }))
            }
        }
    }

    /// The audio input sources of the collection, in any scene or none.
    fn voice_sources(&self) -> Vec<req::VoiceCheckSource> {
        self.collection
            .sources()
            .filter(|s| SourceKind::of(&s.type_id) == Some(SourceKind::AudioInput))
            .map(|s| req::VoiceCheckSource {
                source: s.id.get(),
                name: s.name.clone(),
            })
            .collect()
    }

    /// The goals with the defaults filled in: the Loudness card's target and limit.
    fn voice_goals(&self, g: Option<req::VoiceCheckGoals>) -> Result<vc::Goals, ApiError> {
        let g = g.unwrap_or_default();
        let loud = &self.loudness_state.loudness_settings;
        let target = g.target.unwrap_or(loud.target);
        let peak = g.peak_limit.unwrap_or(loud.true_peak_limit);
        // The Loudness card's ranges (ADR-0092).
        if let Some(m) = crate::loudness_settings::problem(target, peak) {
            return Err(refusal(ErrorKind::InvalidParams, "goals", &m));
        }
        Ok(vc::Goals {
            target,
            noise: match g.noise.unwrap_or_default() {
                req::VoiceNoise::Off => vc::NoiseGoal::Off,
                req::VoiceNoise::Light => vc::NoiseGoal::Light,
                req::VoiceNoise::Strong => vc::NoiseGoal::Strong,
                req::VoiceNoise::Auto => vc::NoiseGoal::Auto,
            },
            speech: match g.speech.unwrap_or_default() {
                req::VoiceSpeech::Even => vc::SpeechGoal::Even,
                req::VoiceSpeech::Natural => vc::SpeechGoal::Natural,
            },
            peak_limit: peak,
        })
    }

    /// `voice_check.start`: refused for an unknown source, one without its own sound
    /// chain, a Deactivated one, or while a check runs. A kept recording is dropped.
    fn start_voice_check(
        &mut self,
        source: SourceId,
        goals: Option<req::VoiceCheckGoals>,
        notify: &dyn Fn(Update),
    ) -> Result<String, ApiError> {
        let s = self.collection.source(source).ok_or_else(|| {
            api_error_of(
                ErrorKind::NotFound,
                &Message::sync_there_source(source.get()),
            )
        })?;
        if !SourceKind::of(&s.type_id).is_some_and(SourceKind::is_audio) {
            return Err(refusal(
                ErrorKind::InvalidParams,
                "not_audio",
                &Message::audio_voice_check_not_sound(&s.name),
            ));
        }
        if s.standby() {
            return Err(refusal(
                ErrorKind::Failed,
                "source_off",
                &Message::audio_voice_check_source_off(&s.name),
            ));
        }
        if self.voice.busy() {
            return Err(busy());
        }
        let goals = self.voice_goals(goals)?;
        let rate = self.studio.settings().audio_graph.format.sample_rate.hz();
        let frames = vc::Phases::CHECK.total_frames(rate);
        let studio_id = self
            .studio
            .start_voice_check(source, frames)
            .map_err(|e| match e {
                VoiceCheckRefused::Busy => busy(),
                other => ApiError::new(ErrorKind::Failed, format!("{other:?}")),
            })?;
        self.voice.kept = None;
        self.voice.next_id += 1;
        let id = self.voice.next_id;
        self.voice.run = Some(VoiceRun {
            id,
            studio_id,
            source,
            goals,
        });
        rbs_core::info!(rbs_core::log::Area::Audio, "voice check {id} started");
        self.sync_meters();
        // The source opens (and an off-air one joins the listened set) at once.
        self.apply(notify);
        self.publish_voice(id, source, req::VoiceCheckState::Waiting, notify);
        Ok(id.to_string())
    }

    /// `voice_check.set_goals`: computes the suggestion again from the kept recording.
    fn set_voice_goals(
        &mut self,
        check: &str,
        goals: req::VoiceCheckGoals,
        notify: &dyn Fn(Update),
    ) -> Result<(), ApiError> {
        let goals = self.voice_goals(Some(goals))?;
        if let Some(run) = self
            .voice
            .run
            .as_mut()
            .filter(|r| r.id.to_string() == check)
        {
            run.goals = goals;
            return Ok(());
        }
        let Some(kept) = self
            .voice
            .kept
            .as_mut()
            .filter(|k| k.id.to_string() == check)
        else {
            return Err(not_found(check));
        };
        kept.goals = goals;
        kept.made = None;
        let (id, source) = (kept.id, kept.source);
        self.spawn_voice_job();
        self.publish_voice(id, source, req::VoiceCheckState::Analysing, notify);
        Ok(())
    }

    /// `voice_check.cancel`: ends a running check or drops a kept one.
    fn cancel_voice_check(&mut self, check: &str, notify: &dyn Fn(Update)) -> Result<(), ApiError> {
        let (id, source) = if let Some(run) = self
            .voice
            .run
            .as_ref()
            .filter(|r| r.id.to_string() == check)
        {
            (run.id, run.source)
        } else if let Some(k) = self
            .voice
            .kept
            .as_ref()
            .filter(|k| k.id.to_string() == check)
        {
            (k.id, k.source)
        } else {
            return Err(not_found(check));
        };
        if self.voice.run.take().is_some() {
            let _ = self.studio.cancel_voice_check();
            self.sync_meters();
            self.apply(notify);
        }
        self.voice.kept = None;
        self.voice.job = None;
        self.publish_voice(
            id,
            source,
            req::VoiceCheckState::Failed {
                reason: req::VoiceCheckFailure::Cancelled,
            },
            notify,
        );
        Ok(())
    }

    /// The source's filters of the managed types now.
    fn voice_managed(&self, source: SourceId) -> Managed {
        self.collection
            .source(source)
            .map(|s| {
                s.filters
                    .iter()
                    .filter(|f| vc::Managed::of(f.type_id.as_str()).is_some())
                    .map(|f| {
                        (
                            f.type_id.as_str().to_owned(),
                            f.id,
                            f.enabled,
                            f.settings.clone(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The first filter of each managed type, as values.
    fn voice_current(managed: &Managed) -> vc::Current {
        let mut current = vc::Current::default();
        for kind in vc::Managed::ALL {
            let found = managed.iter().find(|(t, ..)| t == kind.type_id());
            if let (Some((_, _, _, settings)), Some(ty)) = (found, managed_type(kind.type_id())) {
                current.0[kind.index()] = Some(filter_values_lenient(ty, settings).0);
            }
        }
        current
    }

    /// Starts the worker for the kept recording: measure (once) and suggest.
    fn spawn_voice_job(&mut self) {
        let Some(kept) = &self.voice.kept else {
            return;
        };
        self.voice.generation += 1;
        let generation = self.voice.generation;
        let managed = self.voice_managed(kept.source);
        let current = Self::voice_current(&managed);
        let recording = Arc::clone(&kept.recording);
        let measured = kept.measured;
        let goals = kept.goals;
        let block = self.studio.settings().audio_graph.block_frames;
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("rbs-voice-check".into())
            .spawn(move || {
                let out = match measured.map_or_else(|| vc::measure(&recording), Ok) {
                    Err(e) => JobOut::NotMeasured(e),
                    Ok(m) => match vc::suggest(&recording, &m, &goals, &current, block) {
                        Ok(s) => JobOut::Done(m, s),
                        Err(e) => JobOut::Failed(e.to_string()),
                    },
                };
                let _ = tx.send(out);
            });
        match spawned {
            Ok(_) => {
                self.voice.job = Some(Job {
                    generation,
                    managed,
                    rx,
                });
            }
            Err(e) => {
                rbs_core::warn!(rbs_core::log::Area::Audio, "voice check worker: {e}");
                let (tx, rx) = mpsc::channel();
                let _ = tx.send(JobOut::Failed(e.to_string()));
                self.voice.job = Some(Job {
                    generation,
                    managed,
                    rx,
                });
            }
        }
    }

    /// Reads the running check and the worker and publishes what changed. The wait
    /// until the next read; `None` while nothing runs (P13).
    pub(super) fn drive_voice_check(
        &mut self,
        now: Timestamp,
        notify: &dyn Fn(Update),
    ) -> Option<Duration> {
        self.voice_source_gone(notify);
        self.drive_voice_run(now, notify);
        self.drive_voice_job(notify);
        if self.voice.busy() {
            return Some(VOICE_POLL);
        }
        let until = self.voice.kept.as_ref()?.until;
        if now >= until {
            rbs_core::debug!(rbs_core::log::Area::Audio, "voice check recording freed");
            self.voice.kept = None;
            return None;
        }
        Some(until.saturating_since(now))
    }

    fn drive_voice_run(&mut self, now: Timestamp, notify: &dyn Fn(Update)) {
        let Some(run) = self.voice.run.as_ref() else {
            return;
        };
        let (id, source, studio_id, goals) = (run.id, run.source, run.studio_id, run.goals);
        let (state, restarted) = match self.studio.voice_check() {
            Some(s) if s.id == studio_id => (s.state, false),
            // A new studio (a canvas change, a collection switch) has none of it.
            _ => (
                VoiceCheckState::Failed(VoiceCheckFailure::SourceChanged),
                true,
            ),
        };
        let rate = self.studio.settings().audio_graph.format.sample_rate.hz();
        let phases = vc::Phases::CHECK;
        let api_state = match state {
            VoiceCheckState::Waiting => req::VoiceCheckState::Waiting,
            VoiceCheckState::Recording { frames, total } => {
                let quiet = phases.quiet_frames(rate);
                // Steps of 5 % keep the topic quiet.
                let step = |v: f32| ((v * 20.0).floor() / 20.0).clamp(0.0, 1.0);
                if frames < quiet {
                    req::VoiceCheckState::Quiet {
                        progress: step(frames as f32 / quiet.max(1) as f32),
                    }
                } else {
                    req::VoiceCheckState::Speak {
                        progress: step(
                            (frames - quiet) as f32 / total.saturating_sub(quiet).max(1) as f32,
                        ),
                    }
                }
            }
            VoiceCheckState::Recorded { rate, channels } => {
                #[cfg(feature = "fault-injection")]
                let channels = match self.voice.samples {
                    Some(samples) => samples(rate, channels.first().map_or(0, Vec::len)),
                    None => channels,
                };
                self.voice.run = None;
                self.sync_meters();
                self.apply(notify);
                match vc::Recording::new(rate, channels, phases) {
                    Some(recording) => {
                        self.voice.kept = Some(Kept {
                            id,
                            source,
                            goals,
                            recording: Arc::new(recording),
                            measured: None,
                            made: None,
                            until: now + KEEP_FOR,
                        });
                        self.spawn_voice_job();
                        req::VoiceCheckState::Analysing
                    }
                    None => req::VoiceCheckState::Failed {
                        reason: req::VoiceCheckFailure::NoSound,
                    },
                }
            }
            VoiceCheckState::Failed(f) => {
                self.voice.run = None;
                self.sync_meters();
                if !restarted {
                    self.apply(notify);
                }
                req::VoiceCheckState::Failed {
                    reason: if restarted {
                        req::VoiceCheckFailure::StudioRestarted
                    } else {
                        match f {
                            VoiceCheckFailure::NoSound => req::VoiceCheckFailure::NoSound,
                            VoiceCheckFailure::Cancelled => req::VoiceCheckFailure::Cancelled,
                            _ => req::VoiceCheckFailure::SourceChanged,
                        }
                    },
                }
            }
            _ => req::VoiceCheckState::Waiting,
        };
        self.publish_voice(id, source, api_state, notify);
    }

    fn drive_voice_job(&mut self, notify: &dyn Fn(Update)) {
        let Some(job) = self.voice.job.as_ref() else {
            return;
        };
        let out = match job.rx.try_recv() {
            Ok(out) => out,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => JobOut::Failed("the worker ended".into()),
        };
        let Some(job) = self.voice.job.take() else {
            return;
        };
        if job.generation != self.voice.generation {
            return;
        }
        let Some(kept) = self.voice.kept.as_mut() else {
            return;
        };
        let (id, source) = (kept.id, kept.source);
        let state = match out {
            JobOut::Done(m, s) => {
                kept.measured = Some(m);
                kept.made = Some((s, job.managed));
                self.voice_done_state()
            }
            JobOut::NotMeasured(e) => {
                self.voice.kept = None;
                req::VoiceCheckState::Failed {
                    reason: match e {
                        vc::MeasureError::NoSpeech => req::VoiceCheckFailure::NoSpeech,
                        _ => req::VoiceCheckFailure::NoSound,
                    },
                }
            }
            JobOut::Failed(why) => {
                rbs_core::warn!(rbs_core::log::Area::Audio, "voice check: {why}");
                self.voice.kept = None;
                req::VoiceCheckState::Failed {
                    reason: req::VoiceCheckFailure::Failed,
                }
            }
        };
        self.publish_voice(id, source, state, notify);
    }

    /// The `done` state of the kept check.
    fn voice_done_state(&self) -> req::VoiceCheckState {
        let Some(kept) = &self.voice.kept else {
            return req::VoiceCheckState::Analysing;
        };
        let (Some(m), Some((s, managed))) = (kept.measured, kept.made.as_ref()) else {
            return req::VoiceCheckState::Analysing;
        };
        let exists = |kind: vc::Managed| managed.iter().any(|(t, ..)| t == kind.type_id());
        let filters = s
            .filters
            .iter()
            .filter_map(|f| {
                let ty = AnyFilter::find(f.kind.type_id())?;
                Some(req::VoiceSuggestedFilter {
                    type_id: f.kind.type_id().to_owned(),
                    settings: api_settings(&ty, &f.values),
                    reasons: f.reasons.iter().copied().map(api_reason).collect(),
                    exists: exists(f.kind),
                })
            })
            .collect();
        let off = s
            .off
            .iter()
            .map(|(kind, reason)| req::VoiceFilterOff {
                type_id: kind.type_id().to_owned(),
                reason: api_reason(*reason),
                exists: exists(*kind),
            })
            .collect();
        let mut advice: Vec<req::VoiceAdvice> = s
            .advice
            .iter()
            .map(|a| match a {
                vc::Advice::RaiseInput => req::VoiceAdvice::RaiseInput,
                vc::Advice::LowerInput => req::VoiceAdvice::LowerInput,
                _ => req::VoiceAdvice::Other,
            })
            .collect();
        let fader = self
            .collection
            .source(kept.source)
            .map_or(1.0, |s| s.audio.volume);
        if fader < 0.999 {
            advice.push(req::VoiceAdvice::FaderNotZero);
        }
        req::VoiceCheckState::Done {
            measured: req::VoiceMeasured {
                noise_dbfs: level(m.noise_dbfs),
                noise_lufs: m.noise_lufs.filter(|v| v.is_finite()),
                speech_lufs: level(m.speech_lufs),
                true_peak: level(m.true_peak),
                dynamics_lu: if m.dynamics_lu.is_finite() {
                    m.dynamics_lu
                } else {
                    0.0
                },
                clipped: m.clipped,
            },
            suggestion: req::VoiceSuggestion {
                goals: req::VoiceGoalsUsed {
                    target: kept.goals.target,
                    noise: api_noise(kept.goals.noise),
                    speech: match kept.goals.speech {
                        vc::SpeechGoal::Even => req::VoiceSpeech::Even,
                        _ => req::VoiceSpeech::Natural,
                    },
                    peak_limit: kept.goals.peak_limit,
                },
                filters,
                off,
                predicted: req::VoicePrediction {
                    speech_lufs: level(s.predicted.speech_lufs),
                    true_peak: level(s.predicted.true_peak),
                    noise_dbfs: level(s.predicted.noise_dbfs),
                },
                advice,
            },
        }
    }

    /// `voice_check.apply` (ADR-0236 decision 9): the suggestion as one undo step.
    /// `Ok(false)` when the filters already were so.
    fn apply_voice_check(
        &mut self,
        check: &str,
        notify: &dyn Fn(Update),
    ) -> Result<bool, ApiError> {
        if self
            .voice
            .run
            .as_ref()
            .is_some_and(|r| r.id.to_string() == check)
        {
            return Err(refusal(
                ErrorKind::Conflict,
                "busy",
                &Message::audio_voice_check_still_recording(),
            ));
        }
        let Some(kept) = self
            .voice
            .kept
            .as_ref()
            .filter(|k| k.id.to_string() == check)
        else {
            return Err(not_found(check));
        };
        let computing = || {
            refusal(
                ErrorKind::Conflict,
                "busy",
                &Message::audio_voice_check_computing(),
            )
        };
        if self.voice.job.is_some() {
            return Err(computing());
        }
        let Some((suggestion, managed)) = kept.made.clone() else {
            return Err(computing());
        };
        let source = kept.source;
        if self.voice_managed(source) != managed {
            return Err(refusal(
                ErrorKind::Conflict,
                "stale",
                &Message::audio_voice_check_stale(),
            ));
        }
        let name = self
            .collection
            .source(source)
            .map(|s| s.name.clone())
            .ok_or_else(|| not_found(check))?;
        let mut records: Vec<Undo> = Vec::new();
        let result = self.write_voice_chain(source, &suggestion, &mut records);
        match result {
            Ok(()) if records.is_empty() => Ok(false),
            Ok(()) => {
                self.edits
                    .history
                    .record(EditKind::Filter, &name, 0, records);
                // The next Apply would see these filters as changed: suggest again.
                let after = self.voice_managed(source);
                if let Some(k) = self.voice.kept.as_mut() {
                    k.made = Some((suggestion, after));
                }
                self.apply(notify);
                Ok(true)
            }
            Err(e) => {
                self.roll_back(records);
                Err(ApiError::new(ErrorKind::Failed, e))
            }
        }
    }

    /// Writes the suggestion into the source's filters, pushing an undo record per
    /// change (ADR-0236 decision 9).
    fn write_voice_chain(
        &mut self,
        source: SourceId,
        suggestion: &vc::Suggestion,
        records: &mut Vec<Undo>,
    ) -> Result<(), String> {
        let first = |host: &Self, kind: vc::Managed| {
            host.collection.source(source).and_then(|s| {
                s.filters
                    .iter()
                    .find(|f| f.type_id.as_str() == kind.type_id())
                    .map(|f| (f.id, f.enabled, f.settings.clone()))
            })
        };
        let mut placed: Vec<FilterId> = Vec::new();
        for kind in vc::Managed::ALL {
            let existing = first(self, kind);
            if let Some(f) = suggestion.filter(kind) {
                let ty = managed_type(kind.type_id()).ok_or("a filter type is missing")?;
                let settings = filter_settings(ty, &f.values);
                let id = match existing {
                    Some((id, enabled, old)) => {
                        if old != settings {
                            records.push(
                                self.collection
                                    .set_filter_settings(source, id, settings)
                                    .map_err(|e| e.to_string())?,
                            );
                        }
                        if !enabled {
                            records.push(
                                self.collection
                                    .set_filter_enabled(source, id, true)
                                    .map_err(|e| e.to_string())?,
                            );
                        }
                        id
                    }
                    None => {
                        let (id, undo) = self
                            .collection
                            .add_filter(source, ty.type_id(), settings)
                            .map_err(|e| e.to_string())?;
                        records.push(undo);
                        id
                    }
                };
                placed.push(id);
            } else if let Some((id, enabled, _)) = existing {
                if enabled && suggestion.off.iter().any(|(k, _)| *k == kind) {
                    records.push(
                        self.collection
                            .set_filter_enabled(source, id, false)
                            .map_err(|e| e.to_string())?,
                    );
                }
                placed.push(id);
            }
        }
        // The managed filters in the managed order, among the places they hold.
        let index_of = |host: &Self, id: FilterId| {
            host.collection
                .source(source)
                .and_then(|s| s.filters.iter().position(|f| f.id == id))
        };
        let mut slots: Vec<usize> = placed.iter().filter_map(|id| index_of(self, *id)).collect();
        slots.sort_unstable();
        for (slot, id) in slots.into_iter().zip(placed) {
            if index_of(self, id) != Some(slot) {
                records.push(
                    self.collection
                        .move_filter(source, id, slot)
                        .map_err(|e| e.to_string())?,
                );
            }
        }
        Ok(())
    }

    /// Ends a running or kept check whose source was removed.
    fn voice_source_gone(&mut self, notify: &dyn Fn(Update)) {
        let gone = |host: &Self, s: SourceId| host.collection.source(s).is_none();
        if let Some(r) = &self.voice.run
            && gone(self, r.source)
        {
            let (id, source) = (r.id, r.source);
            self.voice.run = None;
            let _ = self.studio.cancel_voice_check();
            self.sync_meters();
            self.publish_voice(
                id,
                source,
                req::VoiceCheckState::Failed {
                    reason: req::VoiceCheckFailure::SourceChanged,
                },
                notify,
            );
        }
        if let Some(k) = &self.voice.kept
            && gone(self, k.source)
        {
            let (id, source) = (k.id, k.source);
            self.voice.kept = None;
            self.voice.job = None;
            self.publish_voice(
                id,
                source,
                req::VoiceCheckState::Failed {
                    reason: req::VoiceCheckFailure::SourceChanged,
                },
                notify,
            );
        }
    }

    fn publish_voice(
        &mut self,
        id: u64,
        source: SourceId,
        state: req::VoiceCheckState,
        notify: &dyn Fn(Update),
    ) {
        let changed = req::VoiceCheckChanged {
            check: id.to_string(),
            source: source.get(),
            state,
        };
        if self.voice.published.as_ref() == Some(&changed) {
            return;
        }
        let payload = changed.clone();
        self.events
            .changed(StateKey::topic(Topic::VoiceCheckChanged), || {
                EventPayload::VoiceCheckChanged(payload)
            });
        notify(Update::VoiceCheck(changed.clone()));
        self.voice.published = Some(changed);
    }
}
