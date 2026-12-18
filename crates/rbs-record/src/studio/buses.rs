//! The buses of the main canvas's mixer (ADR-0097 F2, ADR-0170): which mixer bus pin
//! carries each bus, its fader and meter, each source's sends, and the mixer
//! parameters built from them. Control path only: the mixer gets them as parameters.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rbs_audio::{
    LevelMeter, MAX_BUS_OUTPUTS, MAX_RETURN_TAPS, MAX_SEND_TAPS, MixerParams, MonitorMode, Strip,
};
use rbs_scene::SceneCollection;
use rbs_scene::model::{
    BusId, CanvasId, Filter, MAIN_BUS_NAME, MAX_BUSES, MasterAudio, Sends, SourceId, SourceMonitor,
};

use super::{MixStrip, OutputSettings};
use crate::recording::RecordError;

// Every bus but `main` has a mixer pin of its own.
const _: () = assert!(MAX_BUSES - 1 == MAX_BUS_OUTPUTS);

/// The mixer's `main` pin.
pub(super) const MAIN_PIN: &str = "main";

/// The `audio_bus` name of an output that reads return tap `n`: `rbs:return:<n>`
/// ([`return_bus_name`]).
pub const RETURN_BUS_PREFIX: &str = "rbs:return:";

/// The `OutputSettings::audio_bus` that makes an output's audio chain read return tap
/// `tap` (a return output's sound, ADR-0206 decision 6).
pub fn return_bus_name(tap: usize) -> String {
    format!("{RETURN_BUS_PREFIX}{tap}")
}

/// What one return tap carries (ADR-0206 decision 5, ADR-0208 rules 4 and 4b): the
/// sound sent back to one guest pairing, never that pairing's own sources.
#[derive(Debug, Clone, PartialEq)]
pub struct ReturnTap {
    /// What is sent back.
    pub sound: ReturnSound,
    /// The sources of the pairing the tap serves: left out by an exclusion mask (their
    /// send is 0), never subtracted from a rendered mix.
    pub excluded: BTreeSet<SourceId>,
    /// The tap's fader: the master's gain for a whole-mix return.
    pub gain: f32,
}

/// The sound of a return tap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReturnSound {
    /// Only these sources, at their faders (default: the host's microphone).
    Sources(BTreeSet<SourceId>),
    /// Every source that is on the main mix (`main_send` above 0), including other
    /// guests (ADR-0208 rule 4b), minus the excluded ones.
    WholeMix,
}

/// What one device send tap carries (ADR-0246 decision 2): one bus of the main canvas,
/// minus the sources the collection leaves out of the send and the sources that
/// capture the send's own device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSendTap {
    /// The bus it plays, by name; [`MAIN_BUS_NAME`] is the canvas master.
    pub bus: String,
    /// Sources left out while the send plays because they capture its device (the
    /// feedback guard, decision 8); the stored left-out set is not changed.
    pub feedback: BTreeSet<SourceId>,
}

/// The buses the mixer carries, by bus pin slot.
pub(super) struct MixBuses {
    /// The canvas's master volume and mute (ADR-0081); applies to `main` only.
    pub(super) master: MasterAudio,
    /// The bus on each slot. A slot keeps its bus while the bus exists, so the pin a
    /// running output reads never changes bus when another bus is added or removed.
    /// A removed bus's slot is given to another bus only once no chain reads it.
    slots: [Option<BusId>; MAX_BUS_OUTPUTS],
    /// The slot's bus name, `None` once the bus left the canvas.
    names: [Option<String>; MAX_BUS_OUTPUTS],
    /// The slot's bus fader (muted once the bus left the canvas).
    levels: [MasterAudio; MAX_BUS_OUTPUTS],
    /// The slot's meter, given to the mixer while meters are on.
    meters: [Arc<LevelMeter>; MAX_BUS_OUTPUTS],
    /// Each source's stored sends (absent: the default sends).
    sends: BTreeMap<SourceId, Sends>,
    /// The return taps, by tap: one per guest pairing that has a return sound.
    returns: [Option<ReturnTap>; MAX_RETURN_TAPS],
    /// Guest sources (ADR-0233 decision 1): while muted they are backstage, heard on
    /// the monitor and on nothing else.
    backstage: BTreeSet<SourceId>,
    /// The device send taps, by tap (send number minus one).
    device_sends: [Option<DeviceSendTap>; MAX_SEND_TAPS],
    /// Whether `main` (0) and each bus slot (`slot + 1`) runs filters: its meter is
    /// then its bus out's, not the mixer's (recording spec, "Bus filter chains").
    chained: [bool; 1 + MAX_BUS_OUTPUTS],
    /// Every bus's filter chain by bus and name, `main` first: what the bus chains are
    /// brought in line with (taken in `refresh`, so `set_mix` sees the edits too).
    filters: Vec<(BusId, String, Vec<Filter>)>,
}

impl MixBuses {
    /// No buses, meters of `channels` channels.
    pub(super) fn new(channels: usize) -> Self {
        Self {
            master: MasterAudio::default(),
            slots: [None; MAX_BUS_OUTPUTS],
            names: Default::default(),
            levels: [MasterAudio::default(); MAX_BUS_OUTPUTS],
            meters: std::array::from_fn(|_| Arc::new(LevelMeter::new(channels))),
            sends: BTreeMap::new(),
            returns: Default::default(),
            backstage: BTreeSet::new(),
            device_sends: Default::default(),
            chained: [false; 1 + MAX_BUS_OUTPUTS],
            filters: Vec::new(),
        }
    }

    /// The bus a slot carries now.
    pub(super) fn bus_on(&self, slot: usize) -> Option<BusId> {
        self.slots.get(slot).copied().flatten()
    }

    /// Which mixes run filters now (`main` first, then the bus slots).
    pub(super) fn set_chained(&mut self, chained: [bool; 1 + MAX_BUS_OUTPUTS]) {
        self.chained = chained;
    }

    /// Whether `main` runs a master chain now.
    pub(super) fn main_chained(&self) -> bool {
        self.chained[0]
    }

    /// The meters of `main` (given `master`) and the bus slots, for their bus outs.
    pub(super) fn out_meters<'a>(
        &'a self,
        master: &'a Arc<LevelMeter>,
        meters_on: bool,
    ) -> [Option<&'a Arc<LevelMeter>>; 1 + MAX_BUS_OUTPUTS] {
        std::array::from_fn(|i| {
            if !meters_on {
                return None;
            }
            match i.checked_sub(1) {
                None => Some(master),
                Some(slot) => self.slots[slot].is_some().then(|| &self.meters[slot]),
            }
        })
    }

    /// Sets the guest sources that are backstage while muted. Returns whether anything
    /// changed.
    pub(super) fn set_backstage(&mut self, sources: BTreeSet<SourceId>) -> bool {
        if self.backstage == sources {
            return false;
        }
        self.backstage = sources;
        true
    }

    /// Whether `source`, muted as `muted`, is backstage now.
    pub(super) fn is_backstage(&self, source: SourceId, muted: bool) -> bool {
        muted && self.backstage.contains(&source)
    }

    /// Sets (or with `None` clears) return tap `tap`; a tap past [`MAX_RETURN_TAPS`] is
    /// ignored. Returns whether anything changed.
    pub(super) fn set_return(&mut self, tap: usize, value: Option<ReturnTap>) -> bool {
        match self.returns.get_mut(tap) {
            Some(slot) if *slot != value => {
                *slot = value;
                true
            }
            _ => false,
        }
    }

    /// Sets (or with `None` clears) device send tap `tap`; a tap past
    /// [`MAX_SEND_TAPS`] is ignored. Returns whether anything changed.
    pub(super) fn set_device_send(&mut self, tap: usize, value: Option<DeviceSendTap>) -> bool {
        match self.device_sends.get_mut(tap) {
            Some(slot) if *slot != value => {
                *slot = value;
                true
            }
            _ => false,
        }
    }

    /// Device send tap `tap`, if one is set.
    pub(super) fn device_send(&self, tap: usize) -> Option<&DeviceSendTap> {
        self.device_sends.get(tap)?.as_ref()
    }

    /// Whether the main canvas has a bus called `name` (`main` always).
    pub(super) fn has_bus(&self, name: &str) -> bool {
        name == MAIN_BUS_NAME || self.names.iter().any(|n| n.as_deref() == Some(name))
    }

    /// The return tap `tap` currently serves, if any.
    pub(super) fn return_tap(&self, tap: usize) -> Option<&ReturnTap> {
        self.returns.get(tap)?.as_ref()
    }

    /// The master, buses and sends of `canvas`, meters of `channels`.
    pub(super) fn of(
        collection: &SceneCollection,
        canvas: CanvasId,
        channels: rbs_core::media::ChannelLayout,
    ) -> Self {
        let mut b = Self::new(channels.channels());
        b.refresh(collection, canvas, |_| false);
        b
    }

    /// Takes the master, buses and sends of `canvas` from `collection`. `read(slot)` is true
    /// while a running chain reads the slot's pin; such a slot keeps its bus even when
    /// the bus is gone (it is then silent).
    pub(super) fn refresh(
        &mut self,
        collection: &SceneCollection,
        canvas: CanvasId,
        read: impl Fn(usize) -> bool,
    ) {
        self.master = master_of(collection, canvas);
        let buses = collection.buses(canvas).unwrap_or(&[]);
        for slot in 0..MAX_BUS_OUTPUTS {
            let Some(id) = self.slots[slot] else { continue };
            match buses.iter().find(|b| b.id == id) {
                Some(bus) => {
                    self.names[slot] = Some(bus.name.clone());
                    self.levels[slot] = bus.level;
                }
                None => {
                    self.names[slot] = None;
                    self.levels[slot] = MasterAudio::new(0.0, true);
                    if !read(slot) {
                        self.slots[slot] = None;
                    }
                }
            }
        }
        for bus in buses {
            if self.slots.contains(&Some(bus.id)) {
                continue;
            }
            // A bus with no free slot (every slot held by a gone bus a chain still
            // reads) has no pin until one frees; an output naming it is refused.
            if let Some(slot) = self.slots.iter().position(Option::is_none) {
                self.slots[slot] = Some(bus.id);
                self.names[slot] = Some(bus.name.clone());
                self.levels[slot] = bus.level;
            }
        }
        self.sends = collection
            .canvas(canvas)
            .map(|c| c.sends.clone())
            .unwrap_or_default();
        self.filters.clear();
        if let Some(c) = collection.canvas(canvas) {
            self.filters.push((
                BusId::MAIN,
                MAIN_BUS_NAME.to_owned(),
                c.master_filters.clone(),
            ));
        }
        self.filters.extend(
            buses
                .iter()
                .map(|b| (b.id, b.name.clone(), b.filters.clone())),
        );
    }

    /// The filter chain of `bus` as last refreshed; empty for an unknown bus.
    pub(super) fn filters_of(&self, bus: BusId) -> &[Filter] {
        self.filters
            .iter()
            .find(|(id, ..)| *id == bus)
            .map_or(&[], |(.., f)| f.as_slice())
    }

    /// The bus called `name` as last refreshed (`main` included).
    pub(super) fn bus_named(&self, name: &str) -> Option<BusId> {
        self.filters
            .iter()
            .find(|(_, n, _)| n == name)
            .map(|(id, ..)| *id)
    }

    /// The slot of the bus an output names: `None` for `main` (or no name).
    pub(super) fn slot_of(&self, name: Option<&str>) -> Result<Option<usize>, RecordError> {
        match name {
            None | Some(MAIN_BUS_NAME) => Ok(None),
            // A return tap, named like `rbs:return:2` (no user bus can have this name:
            // the prefix is reserved by the host). Only a tap that serves a pairing.
            Some(name) if name.starts_with(RETURN_BUS_PREFIX) => name[RETURN_BUS_PREFIX.len()..]
                .parse::<usize>()
                .ok()
                .filter(|tap| self.return_tap(*tap).is_some())
                .map(|tap| Some(return_slot(tap)))
                .ok_or_else(|| RecordError::UnknownBus(name.to_owned())),
            Some(name) => self
                .names
                .iter()
                .position(|n| n.as_deref() == Some(name))
                .map(Some)
                .ok_or_else(|| RecordError::UnknownBus(name.to_owned())),
        }
    }

    /// The slots whose bus is on the canvas and has at least one non-zero send: each
    /// gets a meter sink on its pin (ADR-0170 decision 2). A bus without sends shows an
    /// idle meter.
    pub(super) fn metered(&self) -> [bool; MAX_BUS_OUTPUTS] {
        std::array::from_fn(|slot| match (self.slots[slot], &self.names[slot]) {
            (Some(bus), Some(_)) => self.sends.values().any(|s| s.level(bus) > 0.0),
            _ => false,
        })
    }

    /// The meter of the bus called `name` (not `main`).
    pub(super) fn meter(&self, name: &str) -> Option<&Arc<LevelMeter>> {
        let slot = self.slot_of(Some(name)).ok()??;
        Some(&self.meters[slot])
    }

    /// `strip` with `source`'s sends.
    fn sends_of(&self, strip: Strip, source: SourceId) -> Strip {
        let Some(sends) = self.sends.get(&source) else {
            return strip;
        };
        let mut strip = strip.with_main_send(sends.level(BusId::MAIN));
        for (slot, bus) in self.slots.iter().enumerate() {
            if let Some(bus) = bus {
                strip = strip.with_send(slot, sends.level(*bus));
            }
        }
        strip
    }

    /// `strip` with `source`'s sends to the return taps: 0 where the tap leaves the
    /// source out (its pairing's own sources, or a source a chosen-sources tap did not
    /// pick), the strip's `main` send for a whole-mix tap, 1 for a chosen source.
    fn returns_of(&self, mut strip: Strip, source: SourceId) -> Strip {
        for (tap, ret) in self.returns.iter().enumerate() {
            let Some(ret) = ret else { continue };
            let level = if ret.excluded.contains(&source) {
                0.0
            } else {
                match &ret.sound {
                    ReturnSound::Sources(set) if set.contains(&source) => 1.0,
                    ReturnSound::Sources(_) => 0.0,
                    ReturnSound::WholeMix => strip.main_send,
                }
            };
            strip = strip.with_return_send(tap, level);
        }
        strip
    }

    /// `strip` with `source`'s sends to the device send taps (ADR-0246 decision 2): 0
    /// where the send leaves the source out (the collection's mask or the feedback
    /// guard), otherwise the strip's send to the send's bus. Call after
    /// [`Self::sends_of`], so the strip carries its bus sends.
    fn device_sends_of(&self, mut strip: Strip, source: SourceId) -> Strip {
        for (tap, send) in self.device_sends.iter().enumerate() {
            let Some(send) = send else { continue };
            let number = u8::try_from(tap + 1).unwrap_or(u8::MAX);
            let left_out = send.feedback.contains(&source)
                || self
                    .sends
                    .get(&source)
                    .is_some_and(|s| s.left_out().contains(number));
            let level = if left_out {
                0.0
            } else if send.bus == MAIN_BUS_NAME {
                strip.main_send
            } else {
                self.names
                    .iter()
                    .position(|n| n.as_deref() == Some(send.bus.as_str()))
                    .and_then(|slot| strip.sends.get(slot).copied())
                    .unwrap_or(0.0)
            };
            strip = strip.with_device_send(tap, level);
        }
        strip
    }

    /// The fader of the bus called `name`: the master for `main`, silence for a bus
    /// the canvas does not have.
    fn bus_gain(&self, name: &str) -> f32 {
        if name == MAIN_BUS_NAME {
            return self.master.gain();
        }
        self.names
            .iter()
            .position(|n| n.as_deref() == Some(name))
            .map_or(0.0, |slot| self.levels[slot].gain())
    }

    /// `params` with every carried bus's fader, and its meter while `meters_on`.
    fn outputs(&self, mut params: MixerParams, meters_on: bool) -> MixerParams {
        for (slot, bus) in self.slots.iter().enumerate() {
            if bus.is_some() {
                // A bus with filters is metered by its bus out, after them.
                let meter =
                    (meters_on && !self.chained[1 + slot]).then(|| Arc::clone(&self.meters[slot]));
                params = params.with_bus(slot, self.levels[slot].gain(), meter);
            }
        }
        for (tap, ret) in self.returns.iter().enumerate() {
            if let Some(ret) = ret {
                params = params.with_return_output(tap, ret.gain, None);
            }
        }
        for (tap, send) in self.device_sends.iter().enumerate() {
            if let Some(send) = send {
                params = params.with_send_output(tap, self.bus_gain(&send.bus), None);
            }
        }
        params
    }
}

impl super::Studio {
    /// Sets (or with `None` clears) the sound return tap `tap` carries for one guest
    /// pairing and sends the mixer the strips with their new return sends (ADR-0206
    /// decision 5; the exclusion mask is `tap.excluded`). A tap past
    /// [`MAX_RETURN_TAPS`] is refused. Returns false without a mixer or when the tap
    /// is out of range; the tap is kept when there is no mixer yet and applies once
    /// there is.
    pub fn set_return_tap(&mut self, tap: usize, value: Option<ReturnTap>) -> bool {
        if tap >= MAX_RETURN_TAPS {
            return false;
        }
        if !self.buses.set_return(tap, value) {
            return self.mixer.is_some();
        }
        let Some(mixer) = &mut self.mixer else {
            return false;
        };
        let _ = mixer.params.send(mixer_params(
            &self.strips,
            &mixer.master,
            &self.buses,
            &self.solo,
            self.meters_on,
        ));
        // A whole-mix return runs the master chain as its own instance (ADR-0206
        // decision 5); a return of chosen sources runs none.
        self.apply_bus_sinks();
        true
    }

    /// Sets the guest sources that are backstage while muted (ADR-0233 decision 1) and
    /// sends the mixer the new strips when that changed. Returns whether it changed.
    pub fn set_backstage(&mut self, sources: BTreeSet<SourceId>) -> bool {
        if !self.buses.set_backstage(sources) {
            return false;
        }
        if let Some(mixer) = &mut self.mixer {
            let _ = mixer.params.send(mixer_params(
                &self.strips,
                &mixer.master,
                &self.buses,
                &self.solo,
                self.meters_on,
            ));
        }
        true
    }

    /// The output slot of return tap `tap`, for an audio chain that reads it.
    pub const fn return_tap_slot(tap: usize) -> usize {
        return_slot(tap)
    }

    /// The return tap `tap` serves now.
    pub fn return_tap(&self, tap: usize) -> Option<&ReturnTap> {
        self.buses.return_tap(tap)
    }

    /// Takes the main canvas's buses and sends from `collection`; a slot a running
    /// audio chain reads keeps its bus.
    pub(super) fn refresh_buses(&mut self, collection: &SceneCollection) {
        let chains = &self.encoders.chains.audio;
        self.buses
            .refresh(collection, self.settings.canvas, |slot| {
                chains.iter().flatten().any(|c| c.reads(slot))
            });
    }

    /// The bus slots of `out`'s tracks, track 1 first (ADR-0170 decision 3). A name
    /// the main canvas has no bus for is `UnknownBus`, a bus named twice
    /// `RepeatedTrack`; neither ever falls back to `main`.
    pub(super) fn track_slots(
        &self,
        out: &OutputSettings,
    ) -> Result<Vec<Option<usize>>, RecordError> {
        let mut slots = Vec::with_capacity(1 + out.more_tracks.len());
        slots.push(self.buses.slot_of(out.audio_bus.as_deref())?);
        for name in &out.more_tracks {
            let slot = self.buses.slot_of(Some(name))?;
            if slots.contains(&slot) {
                return Err(RecordError::RepeatedTrack(name.clone()));
            }
            slots.push(slot);
        }
        Ok(slots)
    }

    /// The meter of the bus called `name` on the main canvas (not `main`: that is
    /// [`Studio::master_meter`](super::Studio::master_meter)). It reads levels only
    /// while an output takes the bus and meters are on.
    pub fn bus_meter(&self, name: &str) -> Option<&Arc<LevelMeter>> {
        self.mixer.as_ref()?;
        self.buses.meter(name)
    }

    /// Whether the running output `id` reads the bus called `name` (not `main`) on one
    /// of its tracks: the host refuses to remove such a bus (ADR-0097 decision 12).
    pub fn output_reads_bus(&self, id: super::OutputId, name: &str) -> bool {
        let Ok(Some(slot)) = self.buses.slot_of(Some(name)) else {
            return false;
        };
        self.outputs
            .running
            .iter()
            .filter(|a| a.id == id)
            .filter_map(|a| a.audio)
            .filter_map(|i| self.encoders.chains.audio.get(i)?.as_ref())
            .any(|c| c.reads(slot))
    }
}

/// The mixer pin of a slot (`None`: `main`). Slots `0..MAX_BUS_OUTPUTS` are the buses;
/// the slots after them are the return taps (`MAX_BUS_OUTPUTS + tap`). Readers link
/// the slot's bus out (`bus_chains`), which reads this pin.
#[cfg(test)]
pub(super) fn pin(slot: Option<usize>) -> &'static str {
    slot.and_then(|s| match s.checked_sub(MAX_BUS_OUTPUTS) {
        Some(tap) => rbs_audio::RETURN_PINS.get(tap).copied(),
        None => rbs_audio::BUS_PINS.get(s).copied(),
    })
    .unwrap_or(MAIN_PIN)
}

/// The output slot of return tap `tap`, as [`pin`] reads it.
pub(super) const fn return_slot(tap: usize) -> usize {
    MAX_BUS_OUTPUTS + tap
}

/// The mixer's monitor mode for a source's saved one (ADR-0097 decision 5).
/// A muted guest's strip backstage (ADR-0233 decision 1): heard on the monitor at its
/// fader, sent to no mix, no bus and no return, so the host hears the guest and the
/// audience, the recordings and the other guests do not. The mute itself is lifted
/// only here: a muted strip is silent on the monitor too.
fn backstage(strip: Strip) -> Strip {
    let mut strip = strip
        .with_muted(false)
        .with_main_send(0.0)
        .with_monitor(MonitorMode::Also);
    for slot in 0..MAX_BUS_OUTPUTS {
        strip = strip.with_send(slot, 0.0);
    }
    for tap in 0..MAX_RETURN_TAPS {
        strip = strip.with_return_send(tap, 0.0);
    }
    for tap in 0..MAX_SEND_TAPS {
        strip = strip.with_device_send(tap, 0.0);
    }
    strip
}

fn monitor_mode(m: SourceMonitor) -> MonitorMode {
    match m {
        SourceMonitor::Off => MonitorMode::Off,
        SourceMonitor::Only => MonitorMode::Only,
        SourceMonitor::Also => MonitorMode::Also,
    }
}

/// The canvas's master volume and mute (the defaults for a canvas that is gone).
pub(super) fn master_of(collection: &SceneCollection, canvas: CanvasId) -> MasterAudio {
    collection
        .canvas(canvas)
        .map(|c| c.master)
        .unwrap_or_default()
}

/// The mixer's parameters for `strips` (each at its source's volume, mute and sends),
/// the master gain (its volume, or silence while muted), the bus faders and the
/// meters.
pub(super) fn mixer_params(
    strips: &[MixStrip],
    meter: &Arc<LevelMeter>,
    buses: &MixBuses,
    solo: &BTreeSet<SourceId>,
    meters_on: bool,
) -> MixerParams {
    let strips = strips
        .iter()
        .map(|s| {
            let strip = Strip::new(s.producer, s.audio.volume)
                .with_muted(s.audio.muted)
                .with_monitor(monitor_mode(s.audio.monitor))
                .with_solo(solo.contains(&s.source))
                .with_ramp_override(s.ramp);
            let strip = buses.returns_of(buses.sends_of(strip, s.source), s.source);
            let strip = buses.device_sends_of(strip, s.source);
            let strip = if buses.is_backstage(s.source, s.audio.muted) {
                backstage(strip)
            } else {
                strip
            };
            match &s.meter {
                Some(m) if meters_on => strip.with_meter(Arc::clone(m)),
                _ => strip,
            }
        })
        .collect();
    let params = buses.outputs(
        MixerParams::new(strips).with_master(buses.master.gain()),
        meters_on,
    );
    // A master chain meters `main` at its bus out, after the filters (ADR-0092
    // decision 2).
    if meters_on && !buses.main_chained() {
        params.with_master_meter(Arc::clone(meter))
    } else {
        params
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rbs_core::media::Size;
    use rbs_core::timing::FrameRate;
    use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};

    fn any_node() -> rbs_graph::description::NodeId {
        let mut g = rbs_graph::description::GraphDescription::new();
        let d = NodeDescriptor::new(
            NodeTypeId::new_static("test.node"),
            NodeKind::Source,
            vec![],
            vec![Pin::one("audio", LinkKind::Audio)],
        );
        g.add_node(Arc::new(d)).unwrap()
    }

    fn canvas() -> (SceneCollection, CanvasId) {
        let mut col = SceneCollection::new();
        let (canvas, _) = col
            .add_canvas("Main", Size::new(64, 36), FrameRate::FPS_30)
            .unwrap();
        (col, canvas)
    }

    #[test]
    fn a_slot_keeps_its_bus_while_another_bus_leaves() {
        let (mut col, canvas) = canvas();
        col.add_bus(canvas, "Music").unwrap();
        col.add_bus(canvas, "Voice").unwrap();
        let mut b = MixBuses::new(2);
        b.refresh(&col, canvas, |_| false);
        assert_eq!(b.slot_of(Some("Music")).unwrap(), Some(0));
        assert_eq!(b.slot_of(Some("Voice")).unwrap(), Some(1));
        assert_eq!(b.slot_of(None).unwrap(), None);
        assert_eq!(b.slot_of(Some("main")).unwrap(), None);
        let music = col.bus_by_name(canvas, "Music").unwrap();
        col.remove_bus(canvas, music).unwrap();
        b.refresh(&col, canvas, |_| false);
        assert_eq!(b.slot_of(Some("Voice")).unwrap(), Some(1), "no shift");
        assert!(matches!(
            b.slot_of(Some("Music")),
            Err(RecordError::UnknownBus(n)) if n == "Music"
        ));
        assert_eq!(pin(Some(1)), "bus2");
        assert_eq!(pin(None), "main");
    }

    #[test]
    fn a_read_slot_of_a_gone_bus_stays_silent_and_is_not_given_away() {
        let (mut col, canvas) = canvas();
        col.add_bus(canvas, "Music").unwrap();
        let mut b = MixBuses::new(2);
        b.refresh(&col, canvas, |_| false);
        let music = col.bus_by_name(canvas, "Music").unwrap();
        col.remove_bus(canvas, music).unwrap();
        col.add_bus(canvas, "Voice").unwrap();
        b.refresh(&col, canvas, |slot| slot == 0);
        assert_eq!(b.slot_of(Some("Voice")).unwrap(), Some(1));
        assert_eq!(b.levels[0].gain(), 0.0);
        // Once nothing reads it, the slot is free for the next bus.
        b.refresh(&col, canvas, |_| false);
        col.add_bus(canvas, "Chat").unwrap();
        b.refresh(&col, canvas, |_| false);
        assert_eq!(b.slot_of(Some("Chat")).unwrap(), Some(0));
    }

    #[test]
    fn sends_and_bus_faders_reach_the_mixer_parameters() {
        let (mut col, canvas) = canvas();
        let (mic, _) = col
            .add_source(
                "Mic",
                NodeTypeId::new_static(rbs_sources::types::AUDIO_INPUT_SOURCE),
                rbs_scene::model::Settings::new(),
            )
            .unwrap();
        let (music, _) = col.add_bus(canvas, "Music").unwrap();
        col.set_send(canvas, mic, music, 0.5).unwrap();
        col.set_send(canvas, mic, BusId::MAIN, 0.0).unwrap();
        col.set_bus_volume(canvas, music, 0.25).unwrap();
        let mut b = MixBuses::new(2);
        b.refresh(&col, canvas, |_| false);
        let strip = b.sends_of(Strip::new(any_node(), 1.0), mic);
        assert_eq!(strip.main_send, 0.0);
        assert_eq!(strip.sends[0], 0.5);
        let params = b.outputs(MixerParams::new(Vec::new()), false);
        assert_eq!(params.buses[0].gain, 0.25);
        assert!(params.buses[0].meter.is_none());
        let params = b.outputs(MixerParams::new(Vec::new()), true);
        assert!(params.buses[0].meter.is_some());
        assert!(b.meter("Music").is_some() && b.meter("Chat").is_none());
    }

    #[test]
    fn a_return_tap_leaves_out_its_pairings_sources_and_hears_the_other_guests() {
        let id = |n| SourceId::from_raw(n);
        let (guest_a, guest_b, mic) = (id(1), id(2), id(3));
        let mut b = MixBuses::new(2);
        // Tap 0 serves guest A: the whole mix minus A. Tap 1 serves guest B: the mic only.
        assert!(b.set_return(
            0,
            Some(ReturnTap {
                sound: ReturnSound::WholeMix,
                excluded: [guest_a].into(),
                gain: 2.0,
            })
        ));
        assert!(b.set_return(
            1,
            Some(ReturnTap {
                sound: ReturnSound::Sources([mic].into()),
                excluded: [guest_b].into(),
                gain: 1.0,
            })
        ));
        let send = |source, tap: usize| {
            b.returns_of(Strip::new(any_node(), 1.0), source)
                .return_sends[tap]
        };
        assert_eq!(
            (send(guest_a, 0), send(guest_b, 0), send(mic, 0)),
            (0.0, 1.0, 1.0)
        );
        assert_eq!(
            (send(guest_a, 1), send(guest_b, 1), send(mic, 1)),
            (0.0, 0.0, 1.0)
        );
        // A guest source with `main` send 0 stays out of a whole-mix return.
        let quiet = Strip::new(any_node(), 1.0).with_main_send(0.0);
        assert_eq!(b.returns_of(quiet, guest_b).return_sends[0], 0.0);
        assert_eq!(
            b.outputs(MixerParams::new(Vec::new()), false)
                .return_outputs[0]
                .gain,
            2.0
        );
        // Same value again changes nothing; clearing a tap does.
        assert!(!b.set_return(5, None));
        assert!(b.set_return(0, None));
        assert!(b.return_tap(0).is_none() && b.return_tap(1).is_some());
        assert_eq!(pin(Some(return_slot(2))), "return3");
        assert_eq!(pin(Some(0)), "bus1");
        assert_eq!(
            b.slot_of(Some(&return_bus_name(1))).unwrap(),
            Some(return_slot(1))
        );
        assert!(b.slot_of(Some(&return_bus_name(2))).is_err());
        assert!(b.slot_of(Some("rbs:return:x")).is_err());
    }

    #[test]
    fn a_device_send_plays_its_bus_without_the_left_out_and_feedback_sources() {
        use rbs_scene::model::LeftOut;
        let (mut col, canvas) = canvas();
        let ty = || NodeTypeId::new_static(rbs_sources::types::AUDIO_INPUT_SOURCE);
        let mut add = |name| {
            col.add_source(name, ty(), rbs_scene::model::Settings::new())
                .unwrap()
                .0
        };
        let (call, mic, cable) = (add("Call"), add("Mic"), add("Cable"));
        let (music, _) = col.add_bus(canvas, "Music").unwrap();
        col.set_send(canvas, mic, music, 0.5).unwrap();
        col.set_left_out(canvas, call, LeftOut::of([1]).unwrap())
            .unwrap();
        col.set_canvas_master_volume(canvas, 0.5).unwrap();
        col.set_bus_volume(canvas, music, 0.25).unwrap();
        let mut b = MixBuses::new(2);
        b.refresh(&col, canvas, |_| false);
        assert!(b.has_bus("main") && b.has_bus("Music") && !b.has_bus("Chat"));
        // Send 1 plays `main` minus the call (stored) and the cable (feedback); send 2
        // plays `Music` and leaves nothing out.
        assert!(b.set_device_send(
            0,
            Some(DeviceSendTap {
                bus: MAIN_BUS_NAME.to_owned(),
                feedback: [cable].into(),
            })
        ));
        assert!(b.set_device_send(
            1,
            Some(DeviceSendTap {
                bus: "Music".to_owned(),
                feedback: BTreeSet::new(),
            })
        ));
        fn level(b: &MixBuses, source: SourceId, tap: usize) -> f32 {
            let strip = b.sends_of(Strip::new(any_node(), 1.0), source);
            b.device_sends_of(strip, source).device_sends[tap]
        }
        let level = |source, tap| level(&b, source, tap);
        assert_eq!(
            (level(call, 0), level(mic, 0), level(cable, 0)),
            (0.0, 1.0, 0.0)
        );
        assert_eq!(
            (level(call, 1), level(mic, 1), level(cable, 1)),
            (0.0, 0.5, 0.0)
        );
        let params = b.outputs(MixerParams::new(Vec::new()), false);
        assert_eq!(params.send_outputs[0].gain, 0.5, "the master's fader");
        assert_eq!(params.send_outputs[1].gain, 0.25, "the bus's fader");
        // A backstage guest is in no send.
        assert_eq!(
            backstage(Strip::new(any_node(), 1.0).with_device_send(0, 1.0)).device_sends[0],
            0.0
        );
        // The same value changes nothing; a tap out of range is ignored.
        assert!(!b.set_device_send(1, b.device_send(1).cloned()));
        assert!(!b.set_device_send(2, None));
        assert!(b.set_device_send(0, None));
        let strip = b.sends_of(Strip::new(any_node(), 1.0), mic);
        assert_eq!(
            b.device_sends_of(strip, mic).device_sends[0],
            0.0,
            "a cleared tap"
        );
    }

    #[test]
    fn a_muted_guest_is_heard_on_the_monitor_only_and_an_unmuted_one_is_on_air() {
        use super::super::MixStrip;
        let (mut col, canvas) = canvas();
        let (guest, _) = col
            .add_source(
                "Guest",
                NodeTypeId::new_static(rbs_sources::types::GUEST_SOURCE),
                rbs_scene::model::Settings::new(),
            )
            .unwrap();
        col.add_bus(canvas, "Music").unwrap();
        let mut b = MixBuses::new(2);
        b.refresh(&col, canvas, |_| false);
        b.set_return(
            0,
            Some(ReturnTap {
                sound: ReturnSound::WholeMix,
                excluded: BTreeSet::new(),
                gain: 1.0,
            }),
        );
        assert!(b.set_backstage(BTreeSet::from([guest])));
        assert!(!b.set_backstage(BTreeSet::from([guest])), "unchanged");
        let strip = |muted: bool| MixStrip {
            producer: any_node(),
            source: guest,
            meter: None,
            audio: rbs_scene::model::SourceAudio::new(1.0, muted),
            ramp: None,
        };
        let meter = Arc::new(LevelMeter::new(2));
        let backstage = mixer_params(&[strip(true)], &meter, &b, &BTreeSet::new(), false);
        let s = &backstage.strips[0];
        assert!(!s.muted, "heard on the monitor");
        assert_eq!(s.monitor, MonitorMode::Also);
        assert_eq!(s.main_send, 0.0, "not on air");
        assert!(s.sends.iter().all(|l| *l == 0.0), "not on a bus or a track");
        assert!(
            s.return_sends.iter().all(|l| *l == 0.0),
            "not to other guests"
        );
        let on_air = mixer_params(&[strip(false)], &meter, &b, &BTreeSet::new(), false);
        let s = &on_air.strips[0];
        assert_eq!(s.main_send, 1.0);
        assert_eq!(s.monitor, MonitorMode::Off);
        assert_eq!(s.return_sends[0], 1.0);
        // A muted source that is not a guest stays silent.
        b.set_backstage(BTreeSet::new());
        let quiet = mixer_params(&[strip(true)], &meter, &b, &BTreeSet::new(), false);
        assert!(quiet.strips[0].muted);
    }
}
