//! Recording protection on the control thread (ADR-0090 phase one, spec
//! `docs/specs/recording-protection.md`).
//!
//! While a recording or stream runs, the host keeps an `rbs_record::protection::Guard`
//! and one probe worker. Once a second it hands the guard the outputs' counters and
//! whatever the probe answered, ends the recordings the guard asks to stop through the
//! normal tail (`end_recording`, ADR-0045), tells the user about new warnings with the
//! existing error notice, and publishes `protection.changed`. With no output running
//! there is no guard, no worker and no wake-up (P13).

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rbs_api::event::{EventPayload, StateKey, Topic};
use rbs_api::types as api;
use rbs_core::time::Timestamp;
use rbs_record::protection::{
    AdaptiveBitrate, AdaptiveSettings, AlertKind, Guard, GuardStatus, Level, OutputSample,
    ProbeOutcome, ProbeStep, ProbeWorker, Probed, ProtectionSettings, Sample, SystemProbe,
    VolumeKey,
};
use rbs_record::{AdaptState, AdaptUnavailable, OutputId};
use rbs_ui::text::Message;

use super::problems::{
    FailedSource, OutputKey, Problem, ProblemKind, ProblemWatch, WatchAlert, WatchSample,
    WatchedDestination, WatchedOutput,
};
use super::{DestinationState, Host, OutputCanvas, SourceStatus, Update, slot};

/// How often the guard steps while an output runs.
const STEP_INTERVAL: Duration = Duration::from_secs(1);

/// Makes the probe for a new guard: the OS probe in the app, a fake in tests.
#[derive(Clone)]
pub struct SystemProbeFactory(Arc<dyn Fn() -> Box<dyn SystemProbe> + Send + Sync>);

impl SystemProbeFactory {
    /// A factory calling `make` for each guard.
    pub fn new(make: impl Fn() -> Box<dyn SystemProbe> + Send + Sync + 'static) -> Self {
        Self(Arc::new(make))
    }
}

impl fmt::Debug for SystemProbeFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SystemProbeFactory")
    }
}

/// The guard of the running take.
struct Running {
    guard: Guard,
    /// `None` without a probe factory or when the worker could not start: disk and
    /// memory stay unavailable, lag is still watched.
    probe: Option<ProbeWorker>,
    /// Each recording folder's volume, from the probe's last answer.
    volumes: HashMap<PathBuf, VolumeKey>,
    /// Alerts at `warning` or above already told to the user.
    told: BTreeSet<(AlertKind, Option<OutputId>, Level)>,
    /// The take's problems by cause (ADR-0237).
    problems: ProblemWatch,
    /// The problems last sent to the window.
    shown: Vec<Problem>,
    /// Each stream output that follows the network, by output (ADR-0090 decision 5).
    adaptive: HashMap<OutputId, AdaptiveBitrate>,
    /// Streams already told why they cannot follow the network, or that their
    /// bitrate was lowered, this take: each is told once.
    adaptive_told: BTreeSet<(OutputId, bool)>,
}

/// The host's protection state.
#[derive(Default)]
pub(super) struct ProtectionHost {
    factory: Option<SystemProbeFactory>,
    running: Option<Running>,
    due: Option<Timestamp>,
    /// `protection.changed` as last published.
    published: Option<api::ProtectionStatus>,
}

impl fmt::Debug for ProtectionHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectionHost")
            .field("guarded", &self.running.is_some())
            .finish()
    }
}

impl ProtectionHost {
    pub(super) fn new(factory: Option<SystemProbeFactory>) -> Self {
        Self {
            factory,
            ..Self::default()
        }
    }
}

/// One running output as the host names it.
struct Watched {
    canvas: OutputCanvas,
    stream: bool,
    id: OutputId,
    folder: Option<PathBuf>,
}

fn level(l: Level) -> api::ProtectionLevel {
    match l {
        Level::Unavailable => api::ProtectionLevel::Unavailable,
        Level::Ok => api::ProtectionLevel::Ok,
        Level::Notice => api::ProtectionLevel::Notice,
        Level::Warning => api::ProtectionLevel::Warning,
        Level::Critical => api::ProtectionLevel::Critical,
    }
}

fn kind(k: AlertKind) -> api::ProtectionKind {
    match k {
        AlertKind::Disk => api::ProtectionKind::Disk,
        AlertKind::Lag => api::ProtectionKind::Lag,
        AlertKind::Render => api::ProtectionKind::Render,
        AlertKind::Audio => api::ProtectionKind::Audio,
        AlertKind::Memory => api::ProtectionKind::Memory,
    }
}

fn output_kind(stream: bool) -> api::OutputKind {
    if stream {
        api::OutputKind::Stream
    } else {
        api::OutputKind::Record
    }
}

/// Rounds seconds to whole minutes, so the published state changes once a minute.
fn to_minute(secs: u64) -> u64 {
    (secs + 30) / 60 * 60
}

/// Rounds bytes to a tenth of a GiB, for the same reason.
fn to_tenth_gib(bytes: u64) -> u64 {
    let step = (1u64 << 30) / 10;
    bytes / step * step
}

/// The API's view of `st`.
fn api_status(
    st: &GuardStatus,
    watched: &[Watched],
    volumes: &HashMap<PathBuf, VolumeKey>,
    bitrates: &HashMap<OutputId, AdaptState>,
) -> api::ProtectionStatus {
    let of = |id: OutputId| watched.iter().find(|w| w.id == id);
    let disks = st
        .disks
        .iter()
        .map(|d| api::ProtectionDisk {
            level: level(d.level),
            free_bytes: d.free_bytes.map(to_tenth_gib),
            seconds_left: d.seconds_left.map(to_minute),
            recordings: watched
                .iter()
                .filter(|w| {
                    !w.stream
                        && w.folder
                            .as_ref()
                            .and_then(|f| volumes.get(f))
                            .is_some_and(|v| *v == d.volume)
                })
                .map(|w| w.canvas)
                .collect(),
        })
        .collect();
    let outputs = st
        .outputs
        .iter()
        .filter_map(|o| {
            of(o.output).map(|w| api::ProtectionOutput {
                canvas: w.canvas,
                output: output_kind(w.stream),
                level: level(o.level),
                bitrate: bitrates.get(&o.output).map(|s| api_bitrate(*s)),
            })
        })
        .collect();
    let alerts = st
        .alerts
        .iter()
        .map(|a| {
            let w = a.output.and_then(of);
            api::ProtectionAlert {
                kind: kind(a.kind),
                level: level(a.level),
                text: crate::error_text::protection_alert(&a.why, &a.text).english(),
                canvas: w.map(|w| w.canvas),
                output: w.map(|w| output_kind(w.stream)),
            }
        })
        .collect();
    api::ProtectionStatus {
        guarded: true,
        level: level(st.level()),
        disks,
        outputs,
        render: level(st.render.unwrap_or(Level::Ok)),
        audio: level(st.audio.unwrap_or(Level::Ok)),
        memory: api::ProtectionMemory {
            level: level(st.memory.unwrap_or(Level::Unavailable)),
            available_bytes: st.available_memory.map(to_tenth_gib),
        },
        alerts,
    }
}

/// The API's view of a stream that asked to follow the network (protocol 1.159).
fn api_bitrate(state: AdaptState) -> api::AdaptiveBitrate {
    match state {
        AdaptState::Ready {
            configured_bps,
            current_bps,
        } => api::AdaptiveBitrate {
            configured_bps: Some(configured_bps),
            current_bps: Some(current_bps),
            unavailable: None,
        },
        AdaptState::Unavailable(why) => api::AdaptiveBitrate {
            configured_bps: None,
            current_bps: None,
            unavailable: Some(match why {
                AdaptUnavailable::NotCbr => api::AdaptiveUnavailable::NotCbr,
                AdaptUnavailable::NotSupported => api::AdaptiveUnavailable::NotSupported,
                AdaptUnavailable::Shared => api::AdaptiveUnavailable::Shared,
            }),
        },
    }
}

/// Why a stream cannot follow the network, in words.
fn unavailable_text(why: AdaptUnavailable) -> Message {
    match why {
        AdaptUnavailable::NotCbr => Message::stream_adaptive_needs_cbr(),
        AdaptUnavailable::NotSupported => Message::stream_adaptive_not_supported(),
        AdaptUnavailable::Shared => Message::stream_adaptive_shared(),
    }
}

impl Host {
    /// The stream outputs that may follow the network, with what each lost on the
    /// network so far: each destination's own output, or the stream's one output.
    fn network_losses(&self) -> Vec<(OutputId, u64)> {
        let mut out = Vec::new();
        for c in OutputCanvas::ALL {
            let o = &self.outs[slot(c)];
            let Some((_, _, id)) = &o.streaming else {
                continue;
            };
            if o.destinations.is_empty() {
                let lost = self
                    .studio
                    .output_counters(*id)
                    .map_or(0, |p| p.transport_drops);
                out.push((*id, lost));
            } else {
                for d in &o.destinations {
                    if let Some(id) = d.output {
                        out.push((id, d.link.transport_drops));
                    }
                }
            }
        }
        out
    }

    /// One step of every stream that follows the network (ADR-0090 decision 5): the
    /// controller's new bitrate goes to the stream's encoder. A stream that cannot
    /// adapt is told why once a take, and a first lowering once a take. Returns each
    /// asking stream's state for `protection.status`.
    fn step_adaptive(
        &mut self,
        now: Timestamp,
        tell: &mut Vec<Message>,
    ) -> HashMap<OutputId, AdaptState> {
        let losses = self.network_losses();
        let mut states = HashMap::new();
        let Some(run) = self.protection.running.as_mut() else {
            return states;
        };
        run.adaptive
            .retain(|id, _| losses.iter().any(|(o, _)| o == id));
        for (id, lost) in losses {
            let Some(state) = self.studio.adaptive_bitrate(id) else {
                continue;
            };
            let AdaptState::Ready {
                configured_bps,
                current_bps,
            } = state
            else {
                // A shared encoder keeps its bitrate; the controller starts again
                // from the studio's state once it is the stream's alone.
                run.adaptive.remove(&id);
                if let AdaptState::Unavailable(why) = state
                    && run.adaptive_told.insert((id, false))
                {
                    rbs_core::info!(
                        rbs_core::log::Area::Record,
                        "adaptive bitrate unavailable: {why:?}"
                    );
                    tell.push(unavailable_text(why));
                }
                states.insert(id, state);
                continue;
            };
            let controller = run.adaptive.entry(id).or_insert_with(|| {
                AdaptiveBitrate::new(configured_bps, current_bps, AdaptiveSettings::default())
            });
            let mut current = current_bps;
            if let Some(bps) = controller.step(now, lost, run.guard.settings()) {
                match self.studio.set_adaptive_bitrate(id, bps) {
                    Ok(()) => {
                        rbs_core::info!(
                            rbs_core::log::Area::Record,
                            "stream bitrate {} kbit/s of {} kbit/s",
                            bps / 1000,
                            configured_bps / 1000
                        );
                        if bps < current_bps && run.adaptive_told.insert((id, true)) {
                            tell.push(Message::stream_bitrate_lowered(bps / 1000));
                        }
                        current = bps;
                    }
                    Err(e) => {
                        rbs_core::warn!(
                            rbs_core::log::Area::Record,
                            "stream bitrate change refused: {e}"
                        );
                    }
                }
            }
            states.insert(
                id,
                AdaptState::Ready {
                    configured_bps,
                    current_bps: current,
                },
            );
        }
        states
    }

    /// The running outputs the guard watches, main canvas first.
    fn watched(&self) -> Vec<Watched> {
        let mut out = Vec::new();
        for c in OutputCanvas::ALL {
            let o = &self.outs[slot(c)];
            if let Some((path, id)) = &o.recording {
                out.push(Watched {
                    canvas: c,
                    stream: false,
                    id: *id,
                    folder: path.parent().map(Path::to_path_buf),
                });
            }
            if let Some((_, _, id)) = &o.streaming {
                out.push(Watched {
                    canvas: c,
                    stream: true,
                    id: *id,
                    folder: None,
                });
            }
        }
        out
    }

    /// What the problem watch reads this step, apart from the guard's alerts: each
    /// output's loss counters, each stream destination, and the failed sources on air
    /// (ADR-0237 decisions 1 to 4).
    fn watch_sample(&self, watched: &[Watched]) -> WatchSample {
        let mut sample = WatchSample::default();
        for w in watched {
            let Some(p) = self.studio.output_counters(w.id) else {
                continue;
            };
            let dests = &self.outs[slot(w.canvas)].destinations;
            let network = if !w.stream {
                0
            } else if dests.is_empty() {
                p.transport_drops
            } else {
                dests
                    .iter()
                    .filter(|d| d.output.is_some())
                    .map(|d| d.link.transport_drops)
                    .sum()
            };
            sample.outputs.push(WatchedOutput {
                key: OutputKey {
                    canvas: w.canvas,
                    stream: w.stream,
                },
                run: {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    w.id.hash(&mut h);
                    h.finish()
                },
                encoder: p.encoder_skipped.saturating_add(p.encoder_drops),
                gpu: p.export_drops,
                network,
            });
            if w.stream {
                for d in dests {
                    if d.output.is_some() || d.state == DestinationState::Failed {
                        sample.destinations.push(WatchedDestination {
                            canvas: w.canvas,
                            id: d.id,
                            name: d.label(),
                            state: d.state,
                        });
                    }
                }
            }
        }
        for row in self.globals_shown.iter().chain(self.heard.iter()) {
            let failed = matches!(
                row.status,
                SourceStatus::Failed(_) | SourceStatus::Unavailable { .. }
            );
            let on_air = row.visible || row.layout.is_none();
            if failed
                && on_air
                && row.active
                && !sample.failed_sources.iter().any(|f| f.id == row.id)
            {
                sample.failed_sources.push(FailedSource {
                    id: row.id,
                    name: row.name.clone(),
                });
            }
        }
        sample
    }

    /// One pass of the guard when it is due (ADR-0090 decision 1). Returns how long the
    /// loop may wait; `None` while no output runs, so nothing is armed.
    pub(super) fn drive_protection(
        &mut self,
        now: Timestamp,
        notify: &dyn Fn(Update),
    ) -> Option<Duration> {
        let watched = self.watched();
        if watched.is_empty() {
            if let Some(run) = self.protection.running.take() {
                self.protection.due = None;
                // The take ended: the window drops the strip, and one notice counts
                // what went wrong (ADR-0237 decision 10).
                if !run.shown.is_empty() {
                    notify(Update::Problems(Vec::new()));
                }
                if let Some(summary) = run.problems.summary() {
                    notify(Update::Error(summary));
                }
            }
            self.publish_protection(api::ProtectionStatus::idle(), notify);
            return None;
        }
        if self.protection.running.is_none() {
            let probe = self.protection.factory.as_ref().and_then(|f| {
                ProbeWorker::spawn((f.0)(), now)
                    .map_err(|e| {
                        rbs_core::error!(
                            rbs_core::log::Area::Record,
                            "protection probe did not start: {e}"
                        );
                    })
                    .ok()
            });
            self.protection.running = Some(Running {
                guard: Guard::new(ProtectionSettings::default()),
                probe,
                volumes: HashMap::new(),
                told: BTreeSet::new(),
                problems: ProblemWatch::new(),
                shown: Vec::new(),
                adaptive: HashMap::new(),
                adaptive_told: BTreeSet::new(),
            });
        }
        let due = *self.protection.due.get_or_insert(now);
        if now < due {
            return Some(due.saturating_since(now));
        }
        self.protection.due = Some(now + STEP_INTERVAL);
        let folders: Vec<PathBuf> = {
            let mut f: Vec<PathBuf> = watched.iter().filter_map(|w| w.folder.clone()).collect();
            f.sort();
            f.dedup();
            f
        };
        let watch = self.watch_sample(&watched);
        let mut outputs = Vec::with_capacity(watched.len());
        let mut late = (0, 0);
        for w in &watched {
            if let Some(p) = self.studio.output_counters(w.id) {
                late = (p.late_render_ticks, p.late_audio_ticks);
                outputs.push((w, p));
            }
        }
        // Lag first (the guard's settings), then the guard's own step below.
        let mut tell = Vec::new();
        let bitrates = self.step_adaptive(now, &mut tell);
        let Some(run) = self.protection.running.as_mut() else {
            return Some(STEP_INTERVAL);
        };
        let probe = match run.probe.as_mut().and_then(|p| p.poll(now, &folders)) {
            Some(ProbeOutcome::Reading(r)) => {
                for (folder, space) in &r.folders {
                    match space {
                        Probed::Value(s) => {
                            run.volumes.insert(folder.clone(), s.volume);
                        }
                        Probed::Unknown | Probed::Unsupported => {
                            run.volumes.remove(folder);
                        }
                    }
                }
                Some(ProbeStep::of(ProbeOutcome::Reading(r)))
            }
            Some(ProbeOutcome::TimedOut) => Some(ProbeStep::TimedOut),
            None => None,
        };
        let sample = Sample {
            outputs: outputs
                .into_iter()
                .map(|(w, counters)| OutputSample {
                    output: w.id,
                    stream: w.stream,
                    volume: w.folder.as_ref().and_then(|f| run.volumes.get(f).copied()),
                    counters,
                })
                .collect(),
            late_render_ticks: late.0,
            late_audio_ticks: late.1,
            probe,
        };
        let stops = run.guard.step(now, &sample);
        let status = run.guard.status().clone();
        // Tell the user once about each new warning or worse (decision 7). A stop says
        // why itself, below.
        let now_told: BTreeSet<_> = status
            .alerts
            .iter()
            .filter(|a| a.level >= Level::Warning)
            .map(|a| (a.kind, a.output, a.level))
            .collect();
        for a in &status.alerts {
            let key = (a.kind, a.output, a.level);
            if a.level >= Level::Warning && !run.told.contains(&key) {
                rbs_core::info!(rbs_core::log::Area::Record, "protection: {}", a.text);
                let stopping =
                    a.kind == AlertKind::Disk && a.level == Level::Critical && !stops.is_empty();
                // Lag, render and audio are told by the problem watch, by cause.
                let by_cause = matches!(
                    a.kind,
                    AlertKind::Lag | AlertKind::Render | AlertKind::Audio
                );
                if !stopping && !by_cause {
                    tell.push(crate::error_text::protection_alert(&a.why, &a.text));
                }
            }
        }
        run.told = now_told;
        let api = api_status(&status, &watched, &run.volumes, &bitrates);
        let mut watch = watch;
        watch.alerts = status
            .alerts
            .iter()
            .map(|a| WatchAlert {
                kind: a.kind,
                level: a.level,
                output: a
                    .output
                    .and_then(|id| watched.iter().find(|w| w.id == id))
                    .map(|w| OutputKey {
                        canvas: w.canvas,
                        stream: w.stream,
                    }),
                text: crate::error_text::protection_alert(&a.why, &a.text),
            })
            .collect();
        let step = run.problems.step(now, &watch);
        for p in &step.new {
            // Disk and memory were told above; a failed destination has its own notice.
            if !matches!(
                p.kind,
                ProblemKind::Disk | ProblemKind::Memory | ProblemKind::DestinationFailed
            ) {
                // The guard logged its own alerts above; these are the watch's.
                if matches!(p.kind, ProblemKind::Connection | ProblemKind::Source(_)) {
                    rbs_core::info!(rbs_core::log::Area::Record, "problem: {}", p.text.english());
                }
                tell.push(p.text.clone());
            }
        }
        if step.problems != run.shown {
            run.shown = step.problems.clone();
            notify(Update::Problems(step.problems));
        }
        for t in tell {
            notify(Update::Error(t));
        }
        for stop in stops {
            let Some(w) = watched.iter().find(|w| w.id == stop.output && !w.stream) else {
                continue;
            };
            rbs_core::info!(rbs_core::log::Area::Record, "protection: {}", stop.reason);
            let why = crate::error_text::protection_alert(&stop.why, &stop.reason);
            self.outs[slot(w.canvas)].protection_stop = Some(why.clone());
            notify(Update::Error(why));
            self.end_recording(w.canvas, notify);
        }
        self.publish_protection(api, notify);
        // The probe is polled on these steps too: its five-second requests and its
        // timeout are seen within a second.
        Some(STEP_INTERVAL)
    }

    /// Publishes `protection.changed` when the state differs from the last one.
    fn publish_protection(&mut self, status: api::ProtectionStatus, notify: &dyn Fn(Update)) {
        if self.protection.published.as_ref() == Some(&status) {
            return;
        }
        // The window's "about N min left" follows the same once-a-minute rounding.
        let left = |s: &api::ProtectionStatus| s.disks.iter().filter_map(|d| d.seconds_left).min();
        let now_left = left(&status);
        if self.protection.published.as_ref().map(left) != Some(now_left) {
            notify(Update::DiskLeft(now_left.map(|s| s / 60)));
        }
        let payload = status.clone();
        self.events
            .changed(StateKey::topic(Topic::ProtectionChanged), || {
                EventPayload::ProtectionChanged(payload)
            });
        self.protection.published = Some(status);
    }

    /// `protection.status`: the state as last published (the idle state before any).
    pub(super) fn api_protection(&self) -> api::ProtectionStatus {
        self.protection
            .published
            .clone()
            .unwrap_or_else(api::ProtectionStatus::idle)
    }
}
