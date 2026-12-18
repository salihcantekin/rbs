//! Device sends on a running studio (ADR-0246; spec `docs/specs/recording.md`, "Device
//! sends").
//!
//! The main canvas's mixer always declares its `send1` and `send2` pins; a pin does
//! work only while a node reads it. [`Studio::set_device_send_tap`] tells the mixer
//! what a tap carries (a bus minus the sources left out of it);
//! [`Studio::start_device_send`] adds an [`OutputNode`] for a device output the host
//! opened and links it to the tap's pin; [`Studio::stop_device_send`] removes it with
//! a plain swap and drops the device off the audio thread, like the monitor. While no
//! send is set, nothing of it exists (ADR-0013); opening, closing and retrying the
//! device stay with the host (decision 4).

use rbs_audio::{
    DEFAULT_OUTPUT_TARGET, MAX_OUTPUT_VOLUME, MAX_SEND_TAPS, OutputMix, OutputNode,
    OutputNodeStats, OutputParams, SEND_PINS,
};
use rbs_audio_io::AudioOutput;

use super::buses::{DeviceSendTap, mixer_params};
use super::monitor::MonitorState;
use super::*;

/// One device send while it plays.
pub(super) struct DeviceSendRun {
    node: Added,
    params: ParamSender<OutputParams>,
    stats: Arc<OutputNodeStats>,
    latency: Duration,
    pub(super) failure: Option<String>,
}

impl DeviceSendRun {
    pub(super) fn node(&self) -> NodeId {
        self.node.node
    }
}

impl Studio {
    /// Sets (or with `None` clears) what device send tap `tap` (send number minus one)
    /// carries and sends the mixer the new strips (ADR-0246 decision 2). A tap past
    /// [`MAX_SEND_TAPS`] is refused with false; so is a bus the main canvas does not
    /// have (decision 6: never a fall back to `main`). The tap is kept when there is
    /// no mixer yet and applies once there is.
    pub fn set_device_send_tap(&mut self, tap: usize, value: Option<DeviceSendTap>) -> bool {
        if tap >= MAX_SEND_TAPS {
            return false;
        }
        if let Some(v) = &value
            && !self.buses.has_bus(&v.bus)
        {
            return false;
        }
        if self.buses.set_device_send(tap, value)
            && let Some(mixer) = &mut self.mixer
        {
            let _ = mixer.params.send(mixer_params(
                &self.strips,
                &mixer.master,
                &self.buses,
                &self.solo,
                self.meters_on,
            ));
            // The send runs its bus's chain as its own instance (ADR-0246 decision 3).
            self.apply_bus_sinks();
        }
        true
    }

    /// What device send tap `tap` carries now.
    pub fn device_send_tap(&self, tap: usize) -> Option<&DeviceSendTap> {
        self.buses.device_send(tap)
    }

    /// Whether the main canvas has a bus called `name` (`main` always): a send naming
    /// another bus does not play (ADR-0246 decision 6).
    pub fn has_bus(&self, name: &str) -> bool {
        self.buses.has_bus(name)
    }

    /// Starts device send `tap` on `output`, a device output the host opened (in
    /// Standby) for the audio graph's format: adds an [`OutputNode`] with channel mix
    /// `mix` on the audio partition, links the tap's pin to it and applies, at
    /// `volume` (clamped to `0.0..=MAX_OUTPUT_VOLUME`). The tap must be set first
    /// ([`Studio::set_device_send_tap`]). Fails with `DeviceSendPlaying` while that
    /// send plays, `NotBound("mixer")` without audio and `NotBound("device send")`
    /// for a tap out of range or not set; on any failure nothing of the send stays and
    /// the output is dropped.
    pub fn start_device_send(
        &mut self,
        tap: usize,
        output: Box<dyn AudioOutput>,
        volume: f32,
        mix: OutputMix,
    ) -> Result<(), RecordError> {
        if tap >= SEND_PINS.len() {
            return Err(RecordError::NotBound("device send"));
        }
        if self.buses.device_send(tap).is_none() {
            return Err(RecordError::NotBound("device send"));
        }
        if self.device_sends[tap].is_some() {
            return Err(RecordError::DeviceSendPlaying);
        }
        let Some(mixer) = &self.mixer else {
            return Err(RecordError::NotBound("mixer"));
        };
        // The send's bus out: after the send's own instance of its bus's chain
        // (ADR-0246 decision 3).
        let send_out = mixer
            .outs
            .node(bus_chains::send_out(tap))
            .ok_or(RecordError::NotBound("device send"))?;
        let partition = self.settings.partitions.audio;
        let (node, mut params, stats) = OutputNode::with_mix(
            output,
            self.settings.audio_graph,
            DEFAULT_OUTPUT_TARGET,
            mix,
        );
        let latency = node.latency();
        let _ = params.send(OutputParams::with_volume(clamp_volume(volume)));
        let mut graph = self.graph.clone();
        let id = add_active(&mut graph, Node::<()>::descriptor(&node), partition)?;
        graph.connect(send_out, "out", id, "in")?;
        // A refused adoption drops the node, and with it the output, here.
        self.engine.adopt::<()>(partition, id, Box::new(node))?;
        let added = Added {
            node: id,
            partition,
            gpu: false,
        };
        let applied = match self.send_graph(Some(&graph), false) {
            Ok(applied) => applied,
            Err(e) => {
                if !take(&mut self.engine, added) {
                    self.pending_takes.push((added, None));
                }
                return Err(e.into());
            }
        };
        // A device that cannot start fails the node's prepare: the send stays,
        // reports why and plays nothing; the host closes it and retries.
        let failure = applied
            .reports
            .values()
            .flat_map(|r| r.failed.iter())
            .find(|(n, _)| *n == id)
            .map(|(_, why)| why.to_string());
        self.graph = graph;
        self.device_sends[tap] = Some(DeviceSendRun {
            node: added,
            params,
            stats,
            latency,
            failure,
        });
        Ok(())
    }

    /// Stops device send `tap`: unlinks and removes its node with a plain swap. The
    /// node comes back through the pending takes and is dropped on this (the control)
    /// thread with its device, never on the audio thread. The tap stays set; clear it
    /// with [`Studio::set_device_send_tap`]. False when the send did not play.
    pub fn stop_device_send(&mut self, tap: usize) -> bool {
        let Some(run) = self.device_sends.get_mut(tap).and_then(Option::take) else {
            return false;
        };
        let _ = self.graph.set_state(run.node.node, Lifecycle::Standby);
        let _ = self.graph.remove_node(run.node.node);
        let _ = self.send_graph(None, false);
        if !take(&mut self.engine, run.node) {
            self.pending_takes.push((run.node, None));
        }
        true
    }

    /// Sets device send `tap`'s volume (clamped to `0.0..=MAX_OUTPUT_VOLUME`); the
    /// node ramps to it. False when the send does not play.
    pub fn set_device_send_volume(&mut self, tap: usize, volume: f32) -> bool {
        let Some(run) = self.device_sends.get_mut(tap).and_then(Option::as_mut) else {
            return false;
        };
        let _ = run
            .params
            .send(OutputParams::with_volume(clamp_volume(volume)));
        true
    }

    /// Device send `tap` while it plays: latency, counters and failure, as for the
    /// monitor.
    pub fn device_send(&self, tap: usize) -> Option<MonitorState> {
        self.device_sends.get(tap)?.as_ref().map(|m| MonitorState {
            latency: m.latency,
            stats: Arc::clone(&m.stats),
            failure: m.failure.clone(),
        })
    }

    /// Whether the studio can play a device send now: it has a mixer.
    pub fn can_send(&self) -> bool {
        self.mixer.is_some()
    }

    /// The device send whose node is `node`, for runtime events.
    pub(super) fn device_send_of(&mut self, node: NodeId) -> Option<&mut DeviceSendRun> {
        self.device_sends
            .iter_mut()
            .flatten()
            .find(|r| r.node() == node)
    }
}

fn clamp_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, MAX_OUTPUT_VOLUME)
    } else {
        0.0
    }
}
