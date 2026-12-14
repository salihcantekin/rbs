//! Device sends in the host (ADR-0246; control API 1.149): this computer's sends
//! (`device-sends.toml`), when each send's device opens, the feedback guard, the
//! `device_send.*` methods and the topic `device_send.changed`.
//!
//! A device is opened on this (the control) thread only while its send is enabled, the
//! studio has a mixer and the send's bus exists; a failed device is closed and opened
//! again with back-off, one [`MonitorControl`] per send (decision 4). With no send set,
//! the host's round costs one length check (decision 5, P13).

use std::collections::BTreeSet;
use std::time::Duration;

use rbs_api::error::{ApiError, ErrorKind};
use rbs_api::event::{EventPayload, StateKey, Topic};
use rbs_api::request::{self as req, DeviceSendCommand, Empty, Response};
use rbs_audio::OutputMix;
use rbs_core::time::Timestamp;
use rbs_record::DeviceSendTap;
use rbs_scene::model::{LeftOut, SettingValue, Source, SourceId};
use rbs_sources::types::{AUDIO_INPUT_SOURCE, AUDIO_OUTPUT_SOURCE, keys};

use super::{Host, Update};
use crate::device_send_settings::{
    self as settings, DeviceSend, DeviceSendSettings, MAX_SENDS, volume_is_valid,
};
use crate::monitor_settings::{MonitorControl, MonitorStep};

/// One send's run state in the host.
#[derive(Default)]
struct SendSlot {
    control: MonitorControl,
    /// Why the device last failed to open or play, or why the send cannot play (its
    /// bus is gone), until it plays again.
    problem: Option<String>,
    /// The capture endpoints, as `(adapter, target)`, that share the send device's
    /// `device_key`, read when the device opened.
    captures: Vec<(String, String)>,
    /// The sources left out because they capture the send's device.
    feedback: BTreeSet<SourceId>,
    /// The collection the feedback was worked out for.
    seen_collection: (u64, u64),
    /// Whether it was wanted, playing and failing at the last round.
    seen: (bool, bool, bool),
}

/// What the host keeps of the device sends.
pub(super) struct DeviceSendHost {
    settings: DeviceSendSettings,
    slots: [SendSlot; MAX_SENDS as usize],
    /// The statuses `device_send.changed` carried last.
    api_published: Option<Vec<req::DeviceSendStatus>>,
    /// Whether the UI has the API's last view ([`Update::DeviceSends`]).
    ui_dirty: bool,
}

impl DeviceSendHost {
    pub(super) fn new(settings: DeviceSendSettings) -> Self {
        Self {
            settings,
            slots: Default::default(),
            api_published: None,
            ui_dirty: true,
        }
    }

    /// Nothing is set and nothing plays: the round has nothing to do.
    fn idle(&self) -> bool {
        self.settings.sends.is_empty() && self.slots.iter().all(|s| s.seen == (false, false, false))
    }
}

/// Whether `source` captures one of `captures` and could carry the send's own sound
/// back into it (ADR-0246 decision 8): an audio input, or an output loopback that
/// does not leave RBS's own sound out (`exclude_own_process` off, or unsupported).
fn captures_device(source: &Source, captures: &[(String, String)], can_exclude: bool) -> bool {
    let text = |key: &str| match source.settings.get(key) {
        Some(SettingValue::Text(t)) => Some(t.as_str()),
        _ => None,
    };
    let kind = source.type_id.as_str();
    let counts = if kind == AUDIO_INPUT_SOURCE {
        true
    } else if kind == AUDIO_OUTPUT_SOURCE {
        let excluded = matches!(
            source.settings.get(keys::EXCLUDE_OWN_PROCESS),
            Some(SettingValue::Bool(true))
        );
        !(can_exclude && excluded)
    } else {
        false
    };
    if !counts {
        return false;
    }
    let (Some(adapter), Some(target)) = (text(keys::ADAPTER), text(keys::TARGET)) else {
        return false;
    };
    captures
        .iter()
        .any(|(a, t)| a.as_str() == adapter && t.as_str() == target)
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorKind::InvalidParams, message.into())
}

fn not_found(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorKind::NotFound, message.into())
}

fn check_number(n: u8) -> Result<usize, ApiError> {
    if (1..=MAX_SENDS).contains(&n) {
        Ok(usize::from(n - 1))
    } else {
        Err(invalid(format!("send must be 1 to {MAX_SENDS}, got {n}")))
    }
}

impl Host {
    /// Opens, closes and retries each send's device as wanted (ADR-0246 decisions 4
    /// and 5), keeps the feedback guard current while a send plays, then publishes
    /// `device_send.changed` if the API's view changed. Returns the time until the
    /// next attempt, if one waits.
    pub(super) fn drive_device_sends(&mut self, now: Timestamp) -> Option<Duration> {
        if self.device_sends.idle() {
            return None;
        }
        let mut next: Option<Duration> = None;
        let mut changed = false;
        for tap in 0..usize::from(MAX_SENDS) {
            let (wait, slot_changed) = self.drive_device_send(tap, now);
            changed |= slot_changed;
            if let Some(w) = wait {
                next = Some(next.map_or(w, |n| n.min(w)));
            }
        }
        if changed {
            self.device_sends_changed();
        }
        next
    }

    /// One send's round; returns the wait and whether the API's view may have changed.
    fn drive_device_send(&mut self, tap: usize, now: Timestamp) -> (Option<Duration>, bool) {
        let n = tap as u8 + 1;
        let entry = self.device_sends.settings.get(n).cloned();
        let problem_before = self.device_sends.slots[tap].problem.clone();
        if !entry.as_ref().is_some_and(|e| e.enabled) {
            // A send that is not wanted reports no reason.
            self.device_sends.slots[tap].problem = None;
        }
        let has_mixer = self.studio.can_send();
        let bus_missing = entry
            .as_ref()
            .is_some_and(|e| e.enabled && has_mixer && !self.studio.has_bus(&e.bus));
        let wanted = entry
            .as_ref()
            .is_some_and(|e| e.enabled && has_mixer && !bus_missing);
        let state = self.studio.device_send(tap);
        let failure = state.as_ref().and_then(|m| m.failure.clone());
        let seen = (wanted, state.is_some(), failure.is_some());
        let (step, wait) = self.device_sends.slots[tap].control.step(
            wanted,
            state.is_some(),
            failure.is_some(),
            now,
        );
        let wait = match step {
            MonitorStep::Keep => {
                if state.is_some() && failure.is_none() {
                    self.device_sends.slots[tap].problem = None;
                    self.refresh_feedback(tap);
                }
                wait
            }
            MonitorStep::Close => {
                if failure.is_some() {
                    self.device_sends.slots[tap].problem = failure;
                }
                self.close_device_send(tap);
                wait
            }
            MonitorStep::Open => match entry.as_ref().map(|e| self.open_device_send(tap, e)) {
                Some(Ok(())) | None => None,
                Some(Err(why)) => {
                    self.studio.set_device_send_tap(tap, None);
                    let slot = &mut self.device_sends.slots[tap];
                    slot.problem = Some(why);
                    Some(slot.control.failed(now))
                }
            },
        };
        if bus_missing {
            let bus = entry.as_ref().map(|e| e.bus.as_str()).unwrap_or_default();
            self.device_sends.slots[tap].problem = Some(format!("there is no bus {bus:?}"));
        }
        let slot = &mut self.device_sends.slots[tap];
        let changed =
            step != MonitorStep::Keep || seen != slot.seen || slot.problem != problem_before;
        slot.seen = seen;
        (wait, changed)
    }

    /// Opens send `tap`'s device, works out the feedback guard, sets the tap and
    /// starts the send.
    fn open_device_send(&mut self, tap: usize, entry: &DeviceSend) -> Result<(), String> {
        let sources = &self.adapters.sources;
        let send_key = sources
            .monitor_devices()
            .into_iter()
            .find(|d| d.target == entry.device)
            .and_then(|d| d.device_key);
        let captures = send_key
            .map(|key| {
                sources
                    .capture_device_keys()
                    .into_iter()
                    .filter(|(_, _, k)| *k == key)
                    .map(|(a, t, _)| (a.as_str().to_owned(), t))
                    .collect()
            })
            .unwrap_or_default();
        let (output, _, _) = sources
            .open_monitor(Some(&entry.device))
            .map_err(|e| e.to_string())?;
        self.device_sends.slots[tap].captures = captures;
        let feedback = self.feedback_for(tap);
        let slot = &mut self.device_sends.slots[tap];
        slot.feedback = feedback.clone();
        slot.seen_collection = (self.collection_epoch, self.collection.generation());
        if !self.studio.set_device_send_tap(
            tap,
            Some(DeviceSendTap {
                bus: entry.bus.clone(),
                feedback,
            }),
        ) {
            return Err(format!("there is no bus {:?}", entry.bus));
        }
        let mix = if entry.mono {
            OutputMix::Mono
        } else {
            OutputMix::Stereo
        };
        self.studio
            .start_device_send(tap, output, entry.volume, mix)
            .map_err(|e| e.to_string())
    }

    /// The sources of the collection that capture send `tap`'s device.
    fn feedback_for(&self, tap: usize) -> BTreeSet<SourceId> {
        let captures = &self.device_sends.slots[tap].captures;
        if captures.is_empty() {
            return BTreeSet::new();
        }
        let can_exclude = self.adapters.sources.can_exclude_own_sound();
        self.collection
            .sources()
            .filter(|s| captures_device(s, captures, can_exclude))
            .map(|s| s.id)
            .collect()
    }

    /// While send `tap` plays, works the feedback guard out again after a collection
    /// change (a source added or pointed at the send's device).
    fn refresh_feedback(&mut self, tap: usize) {
        let now = (self.collection_epoch, self.collection.generation());
        if self.device_sends.slots[tap].seen_collection == now {
            return;
        }
        self.device_sends.slots[tap].seen_collection = now;
        let feedback = self.feedback_for(tap);
        if feedback == self.device_sends.slots[tap].feedback {
            return;
        }
        self.device_sends.slots[tap].feedback = feedback.clone();
        if let Some(bus) = self.studio.device_send_tap(tap).map(|t| t.bus.clone()) {
            self.studio
                .set_device_send_tap(tap, Some(DeviceSendTap { bus, feedback }));
        }
        self.device_sends_changed();
    }

    /// Stops send `tap` and clears its tap.
    fn close_device_send(&mut self, tap: usize) {
        self.studio.stop_device_send(tap);
        self.studio.set_device_send_tap(tap, None);
        let slot = &mut self.device_sends.slots[tap];
        slot.feedback.clear();
        slot.captures.clear();
    }

    /// The `device_send.*` methods (protocol 1.149).
    pub(super) fn answer_device_send(
        &mut self,
        command: DeviceSendCommand,
    ) -> Result<Response, ApiError> {
        match command {
            DeviceSendCommand::List => Ok(Response::DeviceSends(self.api_device_send_list())),
            DeviceSendCommand::Set(p) => {
                self.set_device_send(p)?;
                Ok(Response::Done(Empty {}))
            }
            DeviceSendCommand::Remove(p) => {
                let tap = check_number(p.send)?;
                let mut next = self.device_sends.settings.clone();
                if !next.remove(p.send) {
                    return Err(not_found(format!("there is no device send {}", p.send)));
                }
                self.save_device_sends(&next)?;
                self.device_sends.settings = next;
                self.restart_device_send(tap);
                Ok(Response::Done(Empty {}))
            }
            DeviceSendCommand::SetLeftOut(p) => {
                self.set_device_send_left_out(p.send, &p.sources)?;
                Ok(Response::Done(Empty {}))
            }
        }
    }

    /// `device_send.set`: creates or changes a send, saves, and rebuilds it on the
    /// next round unless only its volume changed (that ramps).
    fn set_device_send(&mut self, p: req::DeviceSendSet) -> Result<(), ApiError> {
        let tap = check_number(p.send)?;
        let old = self.device_sends.settings.get(p.send).cloned();
        let mut send = match (&old, &p.device) {
            (Some(o), _) => o.clone(),
            (None, Some(d)) => DeviceSend::new(p.send, d.clone()),
            (None, None) => {
                return Err(invalid(format!(
                    "device send {} does not exist yet: give a device",
                    p.send
                )));
            }
        };
        if let Some(d) = p.device {
            let d = d.trim().to_owned();
            if old.as_ref().is_none_or(|o| o.device != d)
                && !self
                    .adapters
                    .sources
                    .monitor_devices()
                    .iter()
                    .any(|m| m.target == d)
            {
                return Err(not_found(format!("there is no playback device {d:?}")));
            }
            send.device = d;
        }
        if let Some(bus) = p.bus {
            let bus = bus.trim().to_owned();
            if self.collection.bus_by_name(self.canvas, &bus).is_none() {
                return Err(not_found(format!("there is no bus {bus:?}")));
            }
            send.bus = bus;
        }
        if let Some(v) = p.volume {
            if !volume_is_valid(v) {
                return Err(invalid("volume must be a number from 0 to 1"));
            }
            send.volume = v;
        }
        if let Some(e) = p.enabled {
            send.enabled = e;
        }
        if let Some(m) = p.mono {
            send.mono = m;
        }
        if old.as_ref() == Some(&send) {
            return Ok(());
        }
        let only_volume = old.as_ref().is_some_and(|o| {
            DeviceSend {
                volume: send.volume,
                ..o.clone()
            } == send
        });
        let mut next = self.device_sends.settings.clone();
        next.put(send.clone());
        self.save_device_sends(&next)?;
        self.device_sends.settings = next;
        if only_volume && self.studio.set_device_send_volume(tap, send.volume) {
            self.device_sends_changed();
        } else {
            self.restart_device_send(tap);
        }
        Ok(())
    }

    /// Closes send `tap` for a fresh start: no back-off from the old settings; the
    /// next round opens it again if it is wanted.
    fn restart_device_send(&mut self, tap: usize) {
        self.close_device_send(tap);
        let slot = &mut self.device_sends.slots[tap];
        slot.control = MonitorControl::default();
        slot.problem = None;
        // A round must run even when the send was idle before.
        slot.seen = (true, false, false);
        self.device_sends_changed();
    }

    /// `device_send.set_left_out`: the sources of the main canvas send `n` leaves out
    /// (ADR-0246 decision 7), a live control sent to the mixer without rebinding, not
    /// an undo step.
    fn set_device_send_left_out(&mut self, n: u8, sources: &[u32]) -> Result<(), ApiError> {
        check_number(n)?;
        let mut wanted = BTreeSet::new();
        for raw in sources {
            let id = SourceId::from_raw(*raw);
            if self.collection.source(id).is_none() {
                return Err(not_found(format!("there is no source {raw}")));
            }
            wanted.insert(id);
        }
        let ids: Vec<SourceId> = self.collection.sources().map(|s| s.id).collect();
        let mut changed = false;
        for id in ids {
            let now = self.collection.sends(self.canvas, id).left_out();
            let mut numbers: Vec<u8> = now.numbers().filter(|k| *k != n).collect();
            if wanted.contains(&id) {
                numbers.push(n);
            }
            let next = LeftOut::of(numbers).unwrap_or(now);
            if next != now {
                self.collection
                    .set_left_out(self.canvas, id, next)
                    .map_err(|e| invalid(e.to_string()))?;
                changed = true;
            }
        }
        if changed {
            self.studio.set_mix(&self.collection);
            self.device_sends_changed();
        }
        Ok(())
    }

    /// Writes `next` to the config folder; without one (tests, a headless host) the
    /// sends are kept in memory only.
    fn save_device_sends(&self, next: &DeviceSendSettings) -> Result<(), ApiError> {
        let Some(dir) = &self.config_dir else {
            return Ok(());
        };
        settings::save(dir, next).map_err(|e| {
            ApiError::new(
                ErrorKind::Internal,
                format!("the device sends were not saved: {e}"),
            )
        })
    }

    /// Every send as `device_send.list` and `device_send.changed` show it.
    fn api_device_sends(&self) -> Vec<req::DeviceSendStatus> {
        let monitor_device = self.monitor_device();
        self.device_sends
            .settings
            .sends
            .iter()
            .map(|s| {
                let tap = usize::from(s.send - 1);
                let state = self.studio.device_send(tap);
                let failure = state.as_ref().and_then(|m| m.failure.clone());
                let slot = &self.device_sends.slots[tap];
                req::DeviceSendStatus {
                    send: s.send,
                    enabled: s.enabled,
                    device: s.device.clone(),
                    bus: s.bus.clone(),
                    volume: s.volume,
                    mono: s.mono,
                    left_out: self
                        .collection
                        .left_out_of(self.canvas, s.send)
                        .into_iter()
                        .map(SourceId::get)
                        .collect(),
                    playing: state.is_some() && failure.is_none(),
                    latency_ms: state
                        .as_ref()
                        .filter(|_| failure.is_none())
                        .map(|m| u32::try_from(m.latency.as_millis()).unwrap_or(u32::MAX)),
                    error: failure.or_else(|| slot.problem.clone()),
                    feedback: slot.feedback.iter().map(|id| id.get()).collect(),
                    same_as_monitor: monitor_device == Some(s.device.as_str()),
                }
            })
            .collect()
    }

    /// `device_send.list`'s answer: the sends and the schema, the options of its host
    /// lists (`playback_devices`, `buses`) filled in now (enumerates the playback
    /// devices: only on request).
    pub(super) fn api_device_send_list(&self) -> req::DeviceSendList {
        use rbs_sources::device_send::{BUSES_LIST, DEVICES_LIST, FIELDS};
        let option = |key: String, label: String| req::SettingOption { key, label };
        let devices: Vec<_> = self
            .adapters
            .sources
            .monitor_devices()
            .into_iter()
            .map(|d| option(d.target, d.name))
            .collect();
        let mut buses = vec![option(
            settings::DEFAULT_BUS.to_owned(),
            settings::DEFAULT_BUS.to_owned(),
        )];
        if let Ok(list) = self.collection.buses(self.canvas) {
            buses.extend(list.iter().map(|b| option(b.name.clone(), b.name.clone())));
        }
        let fields = FIELDS
            .iter()
            .map(|f| {
                let mut field = rbs_automation::describe::setting_field(f);
                match field.list.as_deref() {
                    Some(l) if l == DEVICES_LIST => field.options.clone_from(&devices),
                    Some(l) if l == BUSES_LIST => field.options.clone_from(&buses),
                    _ => {}
                }
                field
            })
            .collect();
        req::DeviceSendList {
            max: MAX_SENDS,
            sends: self.api_device_sends(),
            fields,
        }
    }

    /// Publishes `device_send.changed` when the API's view of the sends differs.
    pub(super) fn device_sends_changed(&mut self) {
        let now = self.api_device_sends();
        if self.device_sends.api_published.as_ref() == Some(&now) {
            return;
        }
        self.device_sends.api_published = Some(now.clone());
        self.device_sends.ui_dirty = true;
        self.events
            .changed(StateKey::topic(Topic::DeviceSendChanged), || {
                EventPayload::DeviceSendChanged(req::DeviceSendChanged { sends: now })
            });
    }

    /// Tells the UI the sends once at the start and after each change of the API's
    /// view: a flag read per round otherwise (P13).
    pub(super) fn report_device_sends(&mut self, notify: &dyn Fn(Update)) {
        if !self.device_sends.ui_dirty {
            return;
        }
        self.device_sends.ui_dirty = false;
        notify(Update::DeviceSends(req::DeviceSendChanged {
            sends: self.api_device_sends(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_graph::node::NodeTypeId;

    fn source(type_id: &str, adapter: &str, target: &str, exclude: bool) -> Source {
        let settings = [
            (keys::ADAPTER.to_owned(), SettingValue::Text(adapter.into())),
            (keys::TARGET.to_owned(), SettingValue::Text(target.into())),
            (
                keys::EXCLUDE_OWN_PROCESS.to_owned(),
                SettingValue::Bool(exclude),
            ),
        ]
        .into_iter()
        .collect();
        Source::new(
            SourceId::from_raw(1),
            "s",
            NodeTypeId::new(type_id),
            settings,
        )
    }

    #[test]
    fn only_inputs_and_loopbacks_that_carry_rbs_back_count_as_feedback() {
        let caps = vec![("wasapi".to_owned(), "cap:cable".to_owned())];
        assert!(captures_device(
            &source(AUDIO_INPUT_SOURCE, "wasapi", "cap:cable", false),
            &caps,
            true
        ));
        assert!(!captures_device(
            &source(AUDIO_INPUT_SOURCE, "wasapi", "cap:mic", false),
            &caps,
            true
        ));
        // A loopback that leaves RBS's own sound out carries nothing back.
        assert!(!captures_device(
            &source(AUDIO_OUTPUT_SOURCE, "wasapi", "cap:cable", true),
            &caps,
            true
        ));
        // ...unless the adapter cannot leave it out.
        assert!(captures_device(
            &source(AUDIO_OUTPUT_SOURCE, "wasapi", "cap:cable", true),
            &caps,
            false
        ));
        assert!(!captures_device(
            &source("org.rbs.source.display", "wasapi", "cap:cable", false),
            &caps,
            false
        ));
    }
}
