//! The replay buffer on a running studio (ADR-0088, spec `docs/specs/recording.md`,
//! "Replay buffer").
//!
//! Arming adds a [`ReplayRingNode`] on the replay output partition
//! ([`Partitions::replay`]) and feeds it from encoder chains (ADR-0088 decision 2): a
//! running recording's video and audio encoders when their settings equal the
//! buffer's at the canvas size, else new chains in free chain slots, which a later
//! output with equal settings shares in turn. The buffer counts as a user of its
//! chains, so they outlive the outputs that opened them, and a recording that shares
//! one pauses at its output cut, never on the chain. The buffer and a stream that can
//! be held never share a chain: a hold would put its picture and silence in the
//! buffer. Disarming removes the ring, and the chains nobody else uses, and frees the
//! buffered past. A disarmed buffer has no node, thread or memory (ADR-0013).

use std::time::Duration;

use rbs_core::media::StreamIndex;
use rbs_nodes::replay::{Clip, ClipError, ReplayLimits};
use rbs_nodes::replay_node::{ReplayHandle, ReplayRingNode, ReplayStatus, RequestError};

use super::audio_chain;
use super::*;

/// Audio packets per second the capacity estimate allows for (AAC at 48 kHz is about
/// 47, Opus at 20 ms is 50); generous so a different codec still fits.
const AUDIO_PACKETS_PER_SECOND: f64 = 100.0;
/// Headroom over the estimate, so the ring is bounded by `length` and not by capacity.
const CAPACITY_HEADROOM: f64 = 1.25;
/// Extra packets on top of the headroom, for very short buffers.
const CAPACITY_FLOOR: usize = 256;

/// What the replay buffer holds and how it encodes (ADR-0088 decision 3). All values
/// come from the user's saved settings.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ReplaySettings {
    /// How the video is encoded; usually the recording's (`Match the recording`).
    pub video: VideoSettings,
    /// How the audio is encoded, or `None` for a buffer without sound.
    pub audio: Option<AudioSettings>,
    /// The wanted length of the past.
    pub length: Duration,
    /// Most payload bytes the buffer may hold.
    pub memory_limit: usize,
}

impl ReplaySettings {
    /// Settings with the given encoders, length and memory limit.
    pub fn new(
        video: VideoSettings,
        audio: Option<AudioSettings>,
        length: Duration,
        memory_limit: usize,
    ) -> Self {
        Self {
            video,
            audio,
            length,
            memory_limit,
        }
    }

    /// The buffer as an output for the chain choice: its encoders at the canvas size
    /// (ADR-0102), on the main bus, never paused or held.
    fn as_output(&self) -> OutputSettings {
        let mut out = OutputSettings::packets(String::new());
        out.video = Some(self.video.clone());
        out.audio.clone_from(&self.audio);
        out
    }
}

/// Packets the ring reserves room for: `length` of video at `fps` and of audio, plus
/// headroom.
pub(crate) fn ring_capacity(fps: FrameRate, length: Duration, audio: bool) -> usize {
    let per_second = fps.per_second().as_f64() + if audio { AUDIO_PACKETS_PER_SECOND } else { 0.0 };
    let n = per_second * length.as_secs_f64() * CAPACITY_HEADROOM;
    // `as` saturates; a buffer this long would be refused by the memory limit first.
    (n as usize).saturating_add(CAPACITY_FLOOR)
}

/// The armed replay buffer.
pub(super) struct ReplayRun {
    /// The ring node.
    ring: Added,
    /// The nodes this arm added: the ring and any new chain's.
    added: Vec<Added>,
    /// The chain slots it takes packets from.
    video_slot: usize,
    audio_slot: Option<usize>,
    handle: Arc<ReplayHandle>,
    settings: ReplaySettings,
    video: Chosen,
    audio: Option<Chosen>,
    streams: Vec<StreamDescriptor>,
}

impl Studio {
    /// Arms the replay buffer: adds its ring node, sharing or opening its encoder
    /// chains, and applies. Fails with [`RecordError::ReplayArmed`] when it is armed
    /// already, `NoAdapter` or `NoEncoderSlot` before anything opens, and `Start`
    /// (everything removed again) if a node does not start. The studio and its
    /// outputs keep running either way.
    pub fn arm_replay(
        &mut self,
        adapters: &RecordAdapters,
        settings: &ReplaySettings,
    ) -> Result<(), RecordError> {
        if self.replay.is_some() {
            return Err(RecordError::ReplayArmed);
        }
        if settings.audio.is_some() && self.mixer.is_none() {
            return Err(RecordError::NotBound("mixer"));
        }
        let parts = self.settings.partitions;
        let pending: BTreeSet<PartitionId> = self
            .pending_takes
            .iter()
            .map(|(a, _)| a.partition)
            .collect();
        if pending.contains(&parts.replay.output) {
            return Err(RecordError::OutputFinishing);
        }

        // Adapters first: nothing is in the graph if none can serve. A running chain
        // with equal settings at the canvas size is shared (decision 2).
        let canvas = self.settings.canvas;
        let canvas_size = self.canvas_size(canvas)?;
        let out = settings.as_output();
        let tracks = match out.audio {
            Some(_) => self.track_slots(&out)?,
            None => Vec::new(),
        };
        let ChainPlans {
            video,
            audio,
            streams,
            ..
        } = ChainPlans::choose(
            adapters,
            &out,
            (canvas, canvas_size),
            self.fps,
            self.settings.audio_graph,
            &tracks,
            &self.encoders.chains,
            self.native_encode(),
            self.camera.as_ref().map(|c| &c.download),
            &self.no_share_for_replay(),
        )?;
        let chains = &self.encoders.chains;
        let video_chosen = match &video {
            VideoPlan::New { chosen, .. } => chosen.clone(),
            VideoPlan::Shared(i) => chains.video[*i]
                .as_ref()
                .map(|c| c.chosen.clone())
                .ok_or(RecordError::NotBound("shared video encoder"))?,
            VideoPlan::None => return Err(RecordError::NotBound("video encoder")),
        };
        let audio_chosen = audio.chosen(chains)?;
        let limits = ReplayLimits {
            length: settings.length,
            memory_limit: settings.memory_limit,
            capacity: ring_capacity(self.fps, settings.length, audio_chosen.is_some()),
        };
        let ring = ReplayRingNode::new(streams.len(), StreamIndex(0), limits);
        let handle = ring.handle();

        // The graph: the ring, then the chains' links into it.
        let mut graph = self.graph.clone();
        let ring_part = parts.replay.output;
        let ring_id = add_active(&mut graph, Node::<()>::descriptor(&ring), ring_part)?;
        let ring_added = Added {
            node: ring_id,
            partition: ring_part,
            gpu: false,
        };
        let (video_slot, new_video) =
            self.link_video(&mut graph, &video, self.compositor, ring_id, &pending)?;
        let video_slot = video_slot.ok_or(RecordError::NotBound("video encoder"))?;
        let mixer = self.mixer.as_ref().map(|m| m.node);
        let pending_audio = |i| pending.contains(&parts.audio_encoder_of(i));
        let (audio_slot, new_audio) = audio.add_to(
            &mut graph,
            mixer,
            &self.encoders.chains,
            &parts,
            pending_audio,
            ring_id,
            1,
        )?;
        let mut added: Vec<Added> = Vec::new();
        if let Some((e, v)) = new_video {
            added.extend([e, v]);
        }
        added.extend(new_audio.iter().flat_map(audio_chain::NewAudio::all));
        added.push(ring_added);

        // Instances last; one that is refused takes the adopted ones back.
        let video_shared = matches!(video, VideoPlan::Shared(_));
        let made = self.adopt_output(
            (video, new_video, video_shared),
            (audio, new_audio, audio_slot.is_some()),
            (Box::new(ring), ring_added),
            canvas,
            false,
        )?;

        // Committed: the graph, the chains and the buffer.
        self.graph = graph;
        if let Some(c) = made.video.0 {
            self.encoders.chains.video[video_slot] = Some(c);
        }
        if let (Some(c), Some(i)) = (made.audio.0, audio_slot) {
            self.encoders.chains.audio[i] = Some(c);
        }
        self.replay = Some(ReplayRun {
            ring: ring_added,
            added,
            video_slot,
            audio_slot,
            handle,
            settings: settings.clone(),
            video: video_chosen,
            audio: audio_chosen,
            streams,
        });

        // One apply schedules them (and opens sources only now scheduled).
        let failed = match self.reconcile(&adapters.sources, None, Strictness::Lenient) {
            Ok((failed, _)) => failed,
            Err(e) => {
                let _ = self.disarm_replay();
                return Err(e);
            }
        };
        let new_failed = self.replay.as_ref().is_some_and(|r| {
            r.added
                .iter()
                .any(|a| self.failed_nodes.contains_key(&a.node))
        });
        let engine_failed = failed
            .iter()
            .any(|f| f.node == "engine" || f.node.starts_with("link"));
        if new_failed || engine_failed {
            let mut fatal: Vec<StartFailure> =
                failed.into_iter().filter(|f| f.node != "source").collect();
            for e in self.disarm_replay_errors() {
                fatal.push(StartFailure {
                    node: "rollback".to_owned(),
                    reason: e,
                });
            }
            return Err(RecordError::Start(fatal));
        }
        self.find_chain_queues();
        Ok(())
    }

    /// Users of the video chain in `slot`: the outputs taking its packets and the
    /// replay buffer.
    pub(super) fn video_chain_users(&self, slot: usize) -> usize {
        let outputs = self
            .outputs
            .running
            .iter()
            .filter(|o| o.video == Some(slot))
            .count();
        outputs + usize::from(self.replay.as_ref().is_some_and(|r| r.video_slot == slot))
    }

    /// Users of the audio chain in `slot`, as for the video one.
    pub(super) fn audio_chain_users(&self, slot: usize) -> usize {
        let outputs = self
            .outputs
            .running
            .iter()
            .filter(|o| o.audio == Some(slot))
            .count();
        outputs
            + usize::from(
                self.replay
                    .as_ref()
                    .is_some_and(|r| r.audio_slot == Some(slot)),
            )
    }

    /// The chains a start must not share: for a stream that can be held, the replay
    /// buffer's.
    pub(super) fn no_share_for(&self, holdable: bool) -> NoShare {
        let mut no = NoShare::default();
        if holdable && let Some(r) = &self.replay {
            no.video[r.video_slot] = true;
            if let Some(a) = r.audio_slot {
                no.audio[a] = true;
            }
        }
        no
    }

    /// The chains the replay buffer must not share: those of streams that can be held.
    fn no_share_for_replay(&self) -> NoShare {
        let mut no = NoShare::default();
        for o in self.outputs.running.iter().filter(|o| o.hold.holdable()) {
            if let Some(v) = o.video {
                no.video[v] = true;
            }
            if let Some(a) = o.audio {
                no.audio[a] = true;
            }
        }
        no
    }

    /// Takes the chains in `video` and `audio` out of the studio when nobody uses them
    /// any more, adding their nodes to `nodes` for removal.
    pub(super) fn retire_unused_chains(
        &mut self,
        video: Option<usize>,
        audio: Option<usize>,
        nodes: &mut Vec<Added>,
    ) {
        if let Some(v) = video
            && self.video_chain_users(v) == 0
            && let Some(c) = self.encoders.chains.video[v].take()
        {
            nodes.push(c.export);
            nodes.push(c.encoder);
            if let Some(owners) = c.owners {
                self.encoders.retiring_owners.push(RetiringOwners {
                    owners,
                    nodes: [c.export.node, c.encoder.node],
                    settled: 0,
                });
            }
        }
        if let Some(a) = audio
            && self.audio_chain_users(a) == 0
            && let Some(c) = self.encoders.chains.audio[a].take()
        {
            nodes.extend(c.encoders());
        }
    }

    /// True while the replay buffer is armed.
    pub fn replay_armed(&self) -> bool {
        self.replay.is_some()
    }

    /// What the replay buffer chose, while armed.
    pub fn replay_settings(&self) -> Option<&ReplaySettings> {
        self.replay.as_ref().map(|r| &r.settings)
    }

    /// The adapters the armed buffer's encoders use: video, then audio.
    pub fn replay_adapters(&self) -> Option<(&Chosen, Option<&Chosen>)> {
        self.replay.as_ref().map(|r| (&r.video, r.audio.as_ref()))
    }

    /// The buffer's streams (video, then audio), the descriptors
    /// [`write_clip`](crate::write_clip) needs; `None` while disarmed.
    pub fn replay_streams(&self) -> Option<&[StreamDescriptor]> {
        self.replay.as_ref().map(|r| r.streams.as_slice())
    }

    /// What the buffer holds now (usable past, bytes, packets, whether memory is the
    /// limit), while armed.
    pub fn replay_status(&self) -> Option<ReplayStatus> {
        self.replay.as_ref().map(|r| r.handle.status())
    }

    /// Asks the buffer to cut a clip of the last `seconds` (the whole buffer for
    /// `None`) on its next tick; fetch it with [`Studio::take_replay_clip`]. `None`
    /// while disarmed.
    pub fn request_replay_clip(
        &self,
        seconds: Option<Duration>,
    ) -> Option<Result<(), RequestError>> {
        self.replay.as_ref().map(|r| r.handle.request_clip(seconds))
    }

    /// The clip cut for the last request, once the buffer's next tick made it. The
    /// packets are shared with the buffer, not copied; write them with
    /// [`Clip::rebased`]. `None` while disarmed or not ready.
    pub fn take_replay_clip(&self) -> Option<Result<Clip, ClipError>> {
        self.replay.as_ref().and_then(|r| r.handle.take_clip())
    }

    /// Disarms the buffer: removes its ring, and the chains no output shares, in one
    /// apply, frees the buffered past and ends the reaper thread. A chain an output
    /// shares keeps running for it. False when it was not armed.
    pub fn disarm_replay(&mut self) -> bool {
        let armed = self.replay.is_some();
        let _ = self.disarm_replay_errors();
        armed
    }

    /// [`Studio::disarm_replay`], returning the engine's errors of the removal.
    fn disarm_replay_errors(&mut self) -> Vec<String> {
        let Some(run) = self.replay.take() else {
            return Vec::new();
        };
        let mut nodes = vec![run.ring];
        self.retire_unused_chains(Some(run.video_slot), run.audio_slot, &mut nodes);
        for n in &nodes {
            let _ = self.graph.set_state(n.node, Lifecycle::Standby);
            let _ = self.graph.remove_node(n.node);
        }
        let errors = match self.send_graph(None, false) {
            Ok(a) => a.errors.iter().map(ToString::to_string).collect(),
            Err(e) => vec![e.to_string()],
        };
        for n in nodes {
            if !take(&mut self.engine, n) {
                self.pending_takes.push((n, None));
            }
        }
        // The plan without the buffer may leave sources unscheduled (no preview); the
        // layer hints follow the new plan, as after an output stops.
        let plan = self.graph.plan();
        let scheduled: BTreeSet<NodeId> = plan.order.iter().copied().collect();
        for e in &mut self.entries {
            e.scheduled = super::in_plan(&self.binder, e, &scheduled);
        }
        // Filter scheduling, input offsets and mapping switches follow too.
        self.apply_input_offsets(&scheduled);
        let (runs, groups) = (&self.scroll_runs, &self.group_runs);
        let list = |b: &BoundCompositor| super::group_scroll::node_list(b, &plan, runs, groups);
        self.layers.send_list(list(&self.bound), &self.gpu);
        if let Some(sp) = &mut self.scene_preview {
            sp.layers.send_list(list(&sp.bound), &self.gpu);
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_scales_with_length_and_audio() {
        let fps = FrameRate::FPS_60;
        let two_min = ring_capacity(fps, Duration::from_secs(120), true);
        assert_eq!(two_min, ((160.0_f64 * 120.0 * 1.25) as usize) + 256);
        assert!(ring_capacity(fps, Duration::from_secs(120), false) < two_min);
        assert_eq!(ring_capacity(fps, Duration::ZERO, true), 256);
    }
}
