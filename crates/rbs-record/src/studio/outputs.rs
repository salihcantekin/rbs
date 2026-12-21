//! Outputs on the running studio (ADR-0047): start, attach, end, stop and abort,
//! their progress, and the slot, video link and node adoption steps of adding one.

use super::*;

/// A new video chain's export and encoder nodes, linked but not adopted yet.
pub(super) type NewVideo = (Added, Added);

/// What [`Studio::adopt_output`] made: each new chain (`None` when shared or absent)
/// and whether the output shares that kind's chain.
pub(super) struct AdoptedOutput {
    pub(super) video: (Option<VideoChain>, bool),
    pub(super) audio: (Option<AudioChain>, bool),
}

impl Studio {
    /// The first output slot not running and whose partition has no take pending
    /// (ADR-0047). With [`MAX_OUTPUTS`] outputs and at most one chain of each kind per
    /// output, a free one exists while fewer outputs run, once the pending takes are
    /// done; until then the start fails with `OutputFinishing`.
    pub(super) fn free_output_slot(
        &self,
        pending: &BTreeSet<PartitionId>,
    ) -> Result<usize, RecordError> {
        let parts = self.settings.partitions;
        (0..MAX_OUTPUTS)
            .find(|s| {
                !self.outputs.running.iter().any(|r| r.slot == *s)
                    && !pending.contains(&parts.output_of(*s))
            })
            .ok_or(RecordError::OutputFinishing)
    }

    /// Links an output's video into `graph`: a new export and encoder in a free chain
    /// slot, or the shared chain's encoder. Returns the chain slot (`None` for audio
    /// only) and the new export and encoder nodes.
    pub(super) fn link_video(
        &self,
        graph: &mut GraphDescription,
        video: &VideoPlan,
        compositor: NodeId,
        output_id: NodeId,
        pending: &BTreeSet<PartitionId>,
    ) -> Result<(Option<usize>, Option<NewVideo>), RecordError> {
        let parts = self.settings.partitions;
        match video {
            VideoPlan::None => Ok((None, None)),
            VideoPlan::Shared(i) => {
                let c = self.encoders.chains.video[*i]
                    .as_ref()
                    .ok_or(RecordError::NotBound("shared video encoder"))?;
                graph.connect(c.encoder.node, "packets", output_id, "s0")?;
                Ok((Some(*i), None))
            }
            VideoPlan::New {
                export, encoder, ..
            } => {
                let i = free_chain(&self.encoders.chains.video, |i| {
                    pending.contains(&parts.video_encoder_of(i))
                })?;
                let part = parts.video_encoder_of(i);
                let export_id =
                    add_active(graph, Node::<GpuRuntime>::descriptor(&**export), RENDER)?;
                let encoder_id = add_active(graph, Node::<()>::descriptor(&**encoder), part)?;
                graph.connect(compositor, "canvas", export_id, "canvas")?;
                graph.connect(export_id, "video", encoder_id, "video")?;
                graph.connect(encoder_id, "packets", output_id, "s0")?;
                let e = Added {
                    node: export_id,
                    partition: RENDER,
                    gpu: true,
                };
                let v = Added {
                    node: encoder_id,
                    partition: part,
                    gpu: false,
                };
                Ok((Some(i), Some((e, v))))
            }
        }
    }

    /// Hands an output's new nodes to the engine: the export and video encoder, the
    /// audio encoders, then the output node. One that is refused takes the adopted
    /// ones back and fails the call. `video` and `audio` are the plan, the new nodes
    /// linked for it and whether the output shares that chain so far.
    pub(super) fn adopt_output(
        &mut self,
        video: (VideoPlan, Option<NewVideo>, bool),
        audio: (AudioPlan, Option<audio_chain::NewAudio>, bool),
        output: (Box<dyn Node<()>>, Added),
        canvas: CanvasId,
        own: bool,
    ) -> Result<AdoptedOutput, RecordError> {
        let (video_plan, new_video, mut video_shared) = video;
        let (audio_plan, new_audio, mut audio_shared) = audio;
        let (output_node, output) = output;
        let mut adopted: Vec<Added> = Vec::new();
        let mut adopt =
            |engine: &mut Engine, a: Added, r: Result<(), rbs_engine::EngineError>| match r {
                Ok(()) => {
                    adopted.push(a);
                    Ok(())
                }
                Err(e) => {
                    for a in adopted.drain(..) {
                        take(engine, a);
                    }
                    Err(RecordError::from(e))
                }
            };
        let mut video_chain = None;
        if let (
            VideoPlan::New {
                export,
                encoder,
                keyframes,
                keyframe_capable,
                chain_pause,
                chain_hold,
                chosen,
                settings,
                size,
                share,
                owners,
                bitrate,
            },
            Some((e, v)),
        ) = (video_plan, new_video)
        {
            video_shared = false;
            let export_stats = export.stats();
            let end = export.end();
            let encoder_stats = encoder.stats();
            let share_packets = encoder.share_packets();
            let stream = encoder.stream().clone();
            let r = self.engine.adopt::<GpuRuntime>(RENDER, e.node, export);
            adopt(&mut self.engine, e, r)?;
            let r = self.engine.adopt::<()>(v.partition, v.node, encoder);
            adopt(&mut self.engine, v, r)?;
            video_chain = Some(VideoChain {
                canvas,
                settings,
                size,
                chosen,
                stream,
                export: e,
                encoder: v,
                export_stats,
                end,
                encoder_stats,
                queue: None,
                pause: chain_pause,
                keyframes,
                keyframe_capable,
                hold: chain_hold,
                share,
                share_packets,
                filtered_users: 0,
                owners,
                exclusive: own,
                bitrate,
            });
        }
        let mut audio_chain = None;
        if let Some((new, chain)) = new_audio.and_then(|a| audio_plan.into_chain(a)) {
            audio_shared = false;
            for (a, node) in new {
                let r = self.engine.adopt::<()>(a.partition, a.node, node);
                adopt(&mut self.engine, a, r)?;
            }
            audio_chain = Some(chain);
        }
        let r = self
            .engine
            .adopt::<()>(output.partition, output.node, output_node);
        adopt(&mut self.engine, output, r)?;
        Ok(AdoptedOutput {
            video: (video_chain, video_shared),
            audio: (audio_chain, audio_shared),
        })
    }

    /// The running outputs, in start order.
    pub fn outputs(&self) -> Vec<OutputId> {
        self.outputs.running.iter().map(|r| r.id).collect()
    }

    pub(super) fn attached(&self, id: OutputId) -> Option<&Attached> {
        self.outputs.running.iter().find(|r| r.id == id)
    }

    /// What a running output chose and records or streams.
    pub fn output(&self, id: OutputId) -> Option<&StartReport> {
        self.attached(id).map(|r| &r.report)
    }

    /// Why a running output cannot go on: its output's first permanent failure, or one
    /// of its nodes (its own or an encoder it shares) failed for good. The composition
    /// root then stops it with [`Studio::stop_output`].
    pub fn output_failure(&self, id: OutputId) -> Option<String> {
        let r = self.attached(id)?;
        r.output_stats
            .failure
            .get()
            .cloned()
            .or_else(|| r.failure.clone())
    }

    /// The role of a node of an output or of an encoder chain.
    pub(super) fn output_role(&self, node: NodeId) -> Option<&'static str> {
        if self.outputs.running.iter().any(|r| r.output.node == node) {
            return Some("output");
        }
        for c in self.encoders.chains.video.iter().flatten() {
            if c.export.node == node {
                return Some("video export");
            }
            if c.encoder.node == node {
                return Some("video encoder");
            }
        }
        self.encoders
            .chains
            .audio
            .iter()
            .flatten()
            .any(|c| c.encoder.node == node)
            .then_some("audio encoder")
    }

    /// The outputs that use `node`: the output itself, or every output taking packets
    /// from the encoder chain it belongs to.
    pub(super) fn users(&self, node: NodeId) -> Vec<OutputId> {
        let video = self.encoders.chains.video.iter().position(|c| {
            c.as_ref()
                .is_some_and(|c| c.export.node == node || c.encoder.node == node)
        });
        let audio = self
            .encoders
            .chains
            .audio
            .iter()
            .position(|c| c.as_ref().is_some_and(|c| c.encoder.node == node));
        self.outputs
            .running
            .iter()
            .filter(|r| {
                r.output.node == node
                    || (video.is_some() && video == r.video)
                    || (audio.is_some() && audio == r.audio)
            })
            .map(|r| r.id)
            .collect()
    }

    /// Starts an output (a recording or a live stream) of the canvas to `out` while the
    /// studio runs. Adapters are chosen first (`NoAdapter` before anything opens), and a
    /// running encoder is shared when `out`'s video settings and resolved output size
    /// equal its own (ADR-0047, ADR-0102); then a video export and video encoder, an
    /// audio encoder (with `out.audio`), each unless shared, and an output are added
    /// and applied. The size is the one this call resolves; changing it later does not
    /// restart the studio or move scene items. An explicit size that is odd or outside
    /// 2..=7680 is [`RecordError::OutputSize`] before any adapter is chosen. Sources
    /// only now scheduled (without a preview) are opened. If one of the new nodes does not start, they are all
    /// removed again and the call fails with `Start`; the studio and the other output
    /// keep running. The output may have created the destination.
    /// `TooManyOutputs` while the canvas feeds [`MAX_OUTPUTS_PER_CANVAS`] outputs or
    /// [`MAX_OUTPUTS`] run in all (an output that has ended but is not stopped counts).
    pub fn start_output(
        &mut self,
        adapters: &RecordAdapters,
        out: &OutputSettings,
    ) -> Result<OutputId, RecordError> {
        let canvas = out.canvas.unwrap_or(self.settings.canvas);
        let reserved = match out.reserved {
            Some(id) => Some(self.take_reservation(id, canvas)?),
            None => None,
        };
        let started = self
            .prepare(adapters, out)
            .and_then(|prepared| self.attach(prepared, &adapters.sources, Strictness::Lenient));
        if let (Err(_), Some(entry)) = (&started, reserved) {
            self.restore_reservation(entry);
        }
        started
    }

    /// The native memory kind and device for a new chain: none once a native chain
    /// failed for good (ADR-0147 decision 9).
    pub(super) fn native_encode(&self) -> Option<(MemoryKind, GpuDeviceId)> {
        if self.encoders.native_off {
            None
        } else {
            self.encoders.native_pref
        }
    }

    /// Drops the lease owners of removed native chains whose nodes are taken back,
    /// one service after that (the retired queue endpoints are gone by then), on this
    /// control thread (ADR-0147 decision 8).
    pub(super) fn settle_owners(&mut self) {
        if self.encoders.retiring_owners.is_empty() {
            return;
        }
        let pending: Vec<NodeId> = self.pending_takes.iter().map(|(a, _)| a.node).collect();
        self.encoders.retiring_owners.retain_mut(|r| {
            if r.nodes.iter().any(|n| pending.contains(n)) {
                return true;
            }
            r.settled = r.settled.saturating_add(1);
            if r.settled < 2 {
                return true;
            }
            drop(r.owners.take_all());
            false
        });
    }

    /// Checks the limits and chooses `out`'s adapters, sharing running chains.
    pub(super) fn prepare(
        &self,
        adapters: &RecordAdapters,
        out: &OutputSettings,
    ) -> Result<Prepared, RecordError> {
        let canvas = out.canvas.unwrap_or(self.settings.canvas);
        self.output_slot(canvas)?;
        if out.audio.is_some() && self.mixer.is_none() {
            return Err(RecordError::NotBound("mixer"));
        }
        let size = self.canvas_size(canvas)?;
        let tracks = match out.audio {
            Some(_) => self.track_slots(out)?,
            None => Vec::new(),
        };
        Prepared::choose(
            adapters,
            out,
            canvas,
            size,
            self.fps,
            self.settings.audio_graph,
            &tracks,
            &self.encoders.chains,
            self.native_encode(),
            self.camera.as_ref().map(|c| &c.download),
            &self.no_share_for(out.holdable),
        )
    }

    /// Starts several outputs in one graph apply (ADR-0127 decision 3), so outputs that
    /// share an encoder start on its same first keyframe. Each is checked and prepared
    /// as by [`Studio::start_output`], in order, so a later one shares a chain an
    /// earlier one of the same call opens. Returns one result per entry of `outs`, in
    /// order: an output that is refused, or whose nodes (or the chain it uses) do not
    /// start, is removed and fails alone; every other output keeps running. Only an
    /// engine or link failure of the apply fails every new output. Running outputs are
    /// never touched.
    pub fn start_outputs(
        &mut self,
        adapters: &RecordAdapters,
        outs: &[OutputSettings],
    ) -> Vec<Result<OutputId, RecordError>> {
        let mut results: Vec<Result<OutputId, RecordError>> = Vec::with_capacity(outs.len());
        let mut new: Vec<OutputId> = Vec::new();
        for out in outs {
            let added = self.prepare(adapters, out).and_then(|p| self.add_output(p));
            results.push(added.map(|(id, _)| {
                new.push(id);
                id
            }));
        }
        if new.is_empty() {
            return results;
        }
        let failed = match self.reconcile(&adapters.sources, None, Strictness::Lenient) {
            Ok((failed, _)) => failed,
            Err(e) => {
                let reason = e.to_string();
                let _ = self.detach_all(&new, false);
                return fail_new(results, &new, |_| {
                    RecordError::Start(vec![StartFailure {
                        node: "engine".to_owned(),
                        reason: reason.clone(),
                    }])
                });
            }
        };
        let fatal: Vec<StartFailure> = failed
            .into_iter()
            .filter(|f| f.node == "engine" || f.node.starts_with("link"))
            .collect();
        if !fatal.is_empty() {
            let (_, errors) = self.detach_all(&new, false);
            let mut all = fatal;
            all.extend(errors.into_iter().map(|e| StartFailure {
                node: "rollback".to_owned(),
                reason: e,
            }));
            return fail_new(results, &new, |_| RecordError::Start(all.clone()));
        }
        // Each new output whose nodes, or the chain it takes packets from, failed.
        let mut why: BTreeMap<OutputId, Vec<StartFailure>> = BTreeMap::new();
        for (node, failure) in &self.failed_nodes {
            for id in self.users(*node) {
                if new.contains(&id) {
                    why.entry(id).or_default().push(failure.clone());
                }
            }
        }
        if !why.is_empty() {
            let gone: Vec<OutputId> = why.keys().copied().collect();
            let (_, errors) = self.detach_all(&gone, false);
            for f in why.values_mut() {
                f.extend(errors.iter().map(|e| StartFailure {
                    node: "rollback".to_owned(),
                    reason: e.clone(),
                }));
            }
            results = fail_new(results, &gone, |id| {
                RecordError::Start(why.remove(&id).unwrap_or_default())
            });
        }
        for id in new.iter().filter(|id| !why.contains_key(id)) {
            self.finish_attach(*id);
        }
        results
    }

    /// The compositor node of a canvas the studio runs.
    pub(super) fn compositor_of(&self, canvas: CanvasId) -> Result<NodeId, RecordError> {
        if canvas == self.settings.canvas {
            return Ok(self.compositor);
        }
        self.canvases
            .extras
            .iter()
            .find(|e| e.canvas == canvas)
            .map(|e| e.view.compositor)
            .ok_or(RecordError::UnknownCanvas(canvas))
    }

    /// The size of a canvas the studio runs.
    pub(super) fn canvas_size(&self, canvas: CanvasId) -> Result<(u32, u32), RecordError> {
        if canvas == self.settings.canvas {
            return Ok(self.size);
        }
        self.canvases
            .extras
            .iter()
            .find(|e| e.canvas == canvas)
            .map(|e| e.size)
            .ok_or(RecordError::UnknownCanvas(canvas))
    }

    /// Encoder counters of the chains in `video` and `audio` slots now.
    pub(super) fn base_of(&self, video: Option<usize>, audio: Option<usize>) -> Base {
        let mut b = Base::default();
        if let Some(c) = video.and_then(|i| self.encoders.chains.video[i].as_ref()) {
            b.frames_exported = c.export_stats.frames.load(Ordering::Relaxed);
            b.frames_joined = c.export_stats.joined.load(Ordering::Relaxed);
            b.export_drops = sum(&[&c.export_stats.busy, &c.export_stats.lost]);
            let e = &c.encoder_stats;
            b.frames_encoded = e.submitted.load(Ordering::Relaxed);
            b.encoder_drops = sum(&[&e.busy_drops, &e.refused, &e.overflow_drops]);
            b.encoder_skipped = c.queue.as_ref().map_or(0, |q| q.video_drops());
        }
        if let Some(c) = audio.and_then(|i| self.encoders.chains.audio[i].as_ref()) {
            b.audio_queue_drops = c.queue.as_ref().map_or(0, |q| q.overflows());
            b.audio_packet_drops = c.dropped.load(Ordering::Relaxed);
            b.audio_flushes = c.flushes.load(Ordering::Relaxed);
            b.audio_tail_lost = c.tail_lost.load(Ordering::Relaxed);
        }
        b
    }

    /// Adds a prepared output's nodes to the graph and adopts their instances; applies
    /// nothing. All or nothing: on an error the graph, the chains and the partitions are
    /// as before. Returns the output and the nodes it added.
    pub(super) fn add_output(
        &mut self,
        p: Prepared,
    ) -> Result<(OutputId, Vec<Added>), RecordError> {
        let parts = self.settings.partitions;
        let canvas = p.canvas;
        let compositor = self.compositor_of(canvas)?;
        // Partitions are taken by role, each the first free one whose earlier nodes
        // were all taken back (a take still pending means its swap or drain is in
        // flight, ADR-0047; `free_output_slot`).
        let pending: BTreeSet<PartitionId> = self
            .pending_takes
            .iter()
            .map(|(a, _)| a.partition)
            .collect();
        let slot = self.free_output_slot(&pending)?;
        let mut graph = self.graph.clone();
        let mut nodes: Vec<Added> = Vec::new();

        let output_stats = p.output.stats();
        let abandon = Arc::clone(&p.output.abandon);
        let formats = crate::media_span::formats(p.output.streams());
        let output_part = parts.output_of(slot);
        let output_id = add_active(&mut graph, p.output.descriptor(), output_part)?;
        let output = Added {
            node: output_id,
            partition: output_part,
            gpu: false,
        };

        // Video: a new chain in a free slot, or the shared one's encoder.
        // Audio only adds neither, and the audio encoder feeds `s0`.
        let (video_slot, new_video) =
            self.link_video(&mut graph, &p.video, compositor, output_id, &pending)?;
        if let Some((e, v)) = new_video {
            nodes.extend([e, v]);
        }

        let outs = self.mixer.as_ref().map(|m| &m.outs);
        let first_pin = usize::from(video_slot.is_some());
        let pending_audio = |i| pending.contains(&parts.audio_encoder_of(i));
        let (audio_slot, new_audio) = p.audio.add_to(
            &mut graph,
            outs,
            &self.encoders.chains,
            &parts,
            pending_audio,
            output_id,
            first_pin,
        )?;
        nodes.extend(new_audio.iter().flat_map(audio_chain::NewAudio::all));
        nodes.push(output);

        // Instances last; one that is refused takes the adopted ones back.
        let video_shared = matches!(p.video, VideoPlan::Shared(_));
        let made = self.adopt_output(
            (p.video, new_video, video_shared),
            (p.audio, new_audio, audio_slot.is_some()),
            (p.output.into_node(), output),
            canvas,
            p.own,
        )?;
        let (video_chain, video_shared) = made.video;
        let (audio_chain, audio_shared) = made.audio;

        // Committed: the graph, the chains and the output.
        self.graph = graph;
        let base = self.base_of(video_slot, audio_slot);
        if let (Some(c), Some(i)) = (video_chain, video_slot) {
            self.encoders.chains.video[i] = Some(c);
        }
        if let (Some(c), Some(i)) = (audio_chain, audio_slot) {
            self.encoders.chains.audio[i] = Some(c);
        }
        let (video_chosen, export, encoder, video_queue) = match video_slot {
            None => (None, None, None, None),
            Some(i) => match &self.encoders.chains.video[i] {
                Some(c) => (
                    Some(c.chosen.clone()),
                    Some(Arc::clone(&c.export_stats)),
                    Some(Arc::clone(&c.encoder_stats)),
                    c.queue.clone(),
                ),
                None => return Err(RecordError::NotBound("video encoder")),
            },
        };
        let audio = audio_slot.and_then(|i| self.encoders.chains.audio[i].as_ref());
        let audio_chosen = audio.map(|c| c.chosen.clone());
        let audio_dropped = audio.map(|c| Arc::clone(&c.dropped));
        let audio_tail = audio.map(|c| (Arc::clone(&c.flushes), Arc::clone(&c.tail_lost)));
        let audio_queue = audio.and_then(|c| c.queue.clone());
        let id = OutputId(self.outputs.next_id);
        self.outputs.next_id += 1;
        // A shared chain on hold holds the new output too (ADR-0127 decision 13).
        let held = video_slot
            .and_then(|v| self.encoders.chains.video[v].as_ref())
            .and_then(|c| c.hold.as_ref())
            .and_then(|(h, _)| h.switch().held())
            .or_else(|| {
                audio_slot
                    .and_then(|a| self.encoders.chains.audio[a].as_ref())
                    .and_then(|c| c.hold.as_ref())
                    .and_then(|h| h.held())
            });
        let now = self.engine.clock().now();
        let filtered_share = p.filtered_share && video_slot.is_some();
        if filtered_share
            && let Some(i) = video_slot
            && let Some(c) = self.encoders.chains.video[i].as_mut()
        {
            c.filtered_users = c.filtered_users.saturating_add(1);
            if c.filtered_users >= 2 {
                c.share_packets.store(true, Ordering::Release);
            }
        }
        self.outputs.running.push(Attached {
            id,
            canvas,
            slot,
            report: StartReport {
                video_encoder: video_chosen,
                audio_encoder: audio_chosen,
                muxer: p.muxer,
                transport: p.transport,
                sources: Vec::new(),
                problems: self.problems.clone(),
                video_shared,
                audio_shared,
                tracks: audio.map_or_else(Vec::new, AudioChain::track_reports),
            },
            output,
            output_stats,
            abandon,
            formats,
            video: video_slot,
            audio: audio_slot,
            failure: None,
            export,
            encoder,
            audio_dropped,
            audio_tail,
            ended: None,
            queues: Queues {
                video: video_queue,
                audio: audio_queue,
            },
            tracks: Vec::new(),
            base,
            started: self.engine.clock().now(),
            pause: p.pause,
            cut: p.cut,
            paused_at: pause::Targets::default(),
            hold: hold::Holds::joined(p.holdable, held, now),
            filtered_share,
            delay: p.delay,
            adaptive: p.adaptive,
        });
        // A joining output never takes a stream's lowered bitrate (ADR-0090 decision 5).
        if video_shared && let Some(i) = video_slot {
            self.restore_shared_bitrate(i);
        }
        Ok((id, nodes))
    }

    /// Adds a prepared output to the running graph and applies it. If one of its new
    /// nodes, the engine or a link fails, or (`Strict`) a source cannot be instantiated,
    /// the output is removed again and the call fails.
    pub(crate) fn attach(
        &mut self,
        p: Prepared,
        sources: &SourceTypes,
        strictness: Strictness,
    ) -> Result<OutputId, RecordError> {
        let (id, added) = self.add_output(p)?;
        // Sources scheduled only now (no preview) are opened; then one apply.
        let failed = match self.reconcile(sources, None, strictness) {
            Ok((failed, _)) => failed,
            Err(e) => {
                let _ = self.detach(id, false);
                return Err(e);
            }
        };
        let new_failed = added
            .iter()
            .any(|a| self.failed_nodes.contains_key(&a.node));
        let engine_failed = failed
            .iter()
            .any(|f| f.node == "engine" || f.node.starts_with("link"));
        if new_failed || engine_failed {
            let mut fatal: Vec<StartFailure> =
                failed.into_iter().filter(|f| f.node != "source").collect();
            if let Some((_, errors, _)) = self.detach(id, false) {
                for e in errors {
                    fatal.push(StartFailure {
                        node: "rollback".to_owned(),
                        reason: e,
                    });
                }
            }
            return Err(RecordError::Start(fatal));
        }
        self.finish_attach(id);
        Ok(id)
    }

    /// After the apply that scheduled an output: its sources in the report, and the
    /// queues into new encoder partitions (they exist from this apply on).
    pub(super) fn finish_attach(&mut self, id: OutputId) {
        let sources = self.sources();
        self.find_chain_queues();
        let video = self
            .outputs
            .running
            .iter()
            .find(|r| r.id == id)
            .map(|r| (r.video, r.audio));
        let Some((v, a)) = video else {
            return;
        };
        let video_queue = v
            .and_then(|i| self.encoders.chains.video[i].as_ref())
            .and_then(|c| c.queue.clone());
        let audio_chain = a.and_then(|i| self.encoders.chains.audio[i].as_ref());
        let audio_queue = audio_chain.and_then(|c| c.queue.clone());
        let tracks = audio_chain.map_or_else(Vec::new, AudioChain::track_counters);
        if let Some(r) = self.outputs.running.iter_mut().find(|r| r.id == id) {
            r.report.sources = sources;
            r.tracks = tracks;
            r.queues = Queues {
                video: video_queue,
                audio: audio_queue,
            };
        }
    }

    /// The queues into new encoder partitions, once the apply that scheduled them ran.
    pub(super) fn find_chain_queues(&mut self) {
        let queue_to = |engine: &Engine, node: NodeId| {
            engine
                .crossings()
                .iter()
                .find(|c| c.link.to.node == node)
                .map(|c| Arc::clone(&c.stats))
        };
        for c in self.encoders.chains.video.iter_mut().flatten() {
            if c.queue.is_none() {
                c.queue = queue_to(&self.engine, c.encoder.node);
            }
        }
        for c in self.encoders.chains.audio.iter_mut().flatten() {
            if c.queue.is_none() {
                c.queue = queue_to(&self.engine, c.encoder.node);
            }
            for t in c.more.iter_mut().filter(|t| t.queue.is_none()) {
                t.queue = queue_to(&self.engine, t.encoder.node);
            }
        }
    }

    /// Finishes the start of [`Recording`](crate::Recording)'s output.
    pub(crate) fn finish_first_attach(&mut self) -> Option<OutputId> {
        let id = self.outputs.running.first()?.id;
        self.finish_attach(id);
        Some(id)
    }

    /// Removes outputs' nodes, and the encoder chains no remaining output uses, from the
    /// graph in one apply, draining the partitions this empties when `drain`; takes their
    /// instances back. Returns each output with whether its video encoder was removed
    /// (drained, when `drain`), and the engine's errors.
    pub(super) fn detach_all(
        &mut self,
        ids: &[OutputId],
        drain: bool,
    ) -> (Vec<(Attached, bool)>, Vec<String>) {
        let (gone, kept): (Vec<Attached>, Vec<Attached>) =
            std::mem::take(&mut self.outputs.running)
                .into_iter()
                .partition(|r| ids.contains(&r.id));
        self.outputs.running = kept;
        if gone.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut nodes: Vec<Added> = gone.iter().map(|r| r.output).collect();
        let mut removed = Vec::new();
        for r in gone {
            if r.filtered_share
                && let Some(v) = r.video
                && self.video_chain_users(v) > 0
                && let Some(c) = self.encoders.chains.video[v].as_mut()
            {
                c.filtered_users = c.filtered_users.saturating_sub(1);
                if c.filtered_users < 2 {
                    c.share_packets.store(false, Ordering::Release);
                }
            }
            let video_alone = r.video.is_some_and(|v| self.video_chain_users(v) == 0);
            self.retire_unused_chains(r.video, r.audio, &mut nodes);
            removed.push((r, video_alone));
        }
        for n in &nodes {
            let _ = self.graph.set_state(n.node, Lifecycle::Standby);
            let _ = self.graph.remove_node(n.node);
        }
        let applied = self.send_graph(None, drain);
        let errors: Vec<String> = match applied {
            Ok(a) => a.errors.iter().map(ToString::to_string).collect(),
            Err(e) => vec![e.to_string()],
        };
        for n in nodes {
            if !take(&mut self.engine, n) {
                self.pending_takes.push((n, None));
            }
        }
        // The plan without the outputs may leave sources unscheduled (no preview);
        // the layer hints follow the new plan.
        let plan = self.graph.plan();
        let scheduled: BTreeSet<NodeId> = plan.order.iter().copied().collect();
        for e in &mut self.entries {
            e.scheduled = in_plan(&self.binder, e, &scheduled);
        }
        self.apply_input_offsets(&scheduled);
        self.send_program_layers(&plan);
        (removed, errors)
    }

    /// [`Studio::detach_all`] for one output.
    pub(super) fn detach(
        &mut self,
        id: OutputId,
        drain: bool,
    ) -> Option<(Attached, Vec<String>, bool)> {
        let (mut removed, errors) = self.detach_all(&[id], drain);
        let (r, video_alone) = removed.pop()?;
        Some((r, errors, video_alone))
    }

    /// The report of an output removed by [`Studio::detach_all`].
    pub(super) fn finish_report(
        &self,
        r: &Attached,
        errors: Vec<String>,
        drained_video: bool,
    ) -> FinishReport {
        let progress = self.progress_of(r);
        let failure = r
            .output_stats
            .failure
            .get()
            .cloned()
            .or_else(|| r.failure.clone());
        // A shared encoder that keeps running is not flushed: its held packets are the
        // other output's.
        let flush_lost = if drained_video {
            r.encoder
                .as_ref()
                .map_or(0, |e| e.flush_lost.load(Ordering::Relaxed))
        } else {
            0
        };
        let finish_lost = r.output_stats.finish_lost.load(Ordering::Relaxed);
        FinishReport {
            progress,
            failure,
            shutdown_errors: errors,
            flush_lost,
            finish_lost,
            media: crate::MediaSpan::of(&r.output_stats, r.formats),
        }
    }

    /// Ends a running output's video now, on the master clock (ADR-0045): call
    /// [`Studio::stop_output`] once [`Studio::output_tail_done`] is true, so the frames
    /// up to now reach it; until then it keeps running. When its video encoder is its
    /// alone, the export takes no later canvas and passes on what it still reads back;
    /// a shared export keeps running for the other output, and the tail is in once the
    /// encoder has taken a frame from now on. False when `id` does not run. A second
    /// call keeps the first end.
    pub fn end_output(&mut self, id: OutputId) -> bool {
        let now = self.engine.clock().now();
        let alone = self.attached(id).map(|r| {
            r.ended.map_or_else(
                || match r.video {
                    None => true,
                    // The replay buffer counts as a user (ADR-0088 decision 2).
                    Some(v) => self.video_chain_users(v) == 1,
                },
                |(_, alone)| alone,
            )
        });
        let Some(alone) = alone else {
            return false;
        };
        let Some(r) = self.outputs.running.iter_mut().find(|r| r.id == id) else {
            return false;
        };
        if r.ended.is_some() {
            return true;
        }
        if alone
            && let Some(v) = r.video
            && let Some(c) = &self.encoders.chains.video[v]
        {
            c.end.end_at(now);
        }
        if let Some(delay) = &r.delay {
            // The queue sends what it holds up to the end, then the tail is done
            // (ADR-0250 decision 6).
            delay.request_end(now);
        }
        r.ended = Some((now, alone));
        true
    }

    /// True when [`Studio::stop_output`] loses no video frame up to the end: after
    /// [`Studio::end_output`], once the frames up to the end have reached the video
    /// encoder (an export of its own: it passed on every canvas it took, and the
    /// encoder took the last of them), or once [`END_TAIL_LIMIT`] has passed on the
    /// master clock. True when `id` does not run; false while it runs and was not ended.
    pub fn output_tail_done(&self, id: OutputId) -> bool {
        let Some(r) = self.attached(id) else {
            return true;
        };
        let Some((at, alone)) = r.ended else {
            return false;
        };
        // A delayed stream's tail also waits for its queue, without a limit: the
        // countdown is the delay itself (ADR-0250 decision 6).
        if r.delay.as_ref().is_some_and(|d| !d.drained()) {
            return false;
        }
        let Some(slot) = r.video else {
            return true;
        };
        let (Some(encoder), Some(export)) = (&r.encoder, &r.export) else {
            return true;
        };
        let taken = encoder.last_frame.load(Ordering::Relaxed);
        let delivered = if alone {
            // End to end: the export passed on its last frame, and the encoder took it
            // (the queue between them keeps only the newest frame).
            self.encoders.chains.video[slot]
                .as_ref()
                .is_none_or(|c| c.end.ended())
                && taken >= export.last_frame.load(Ordering::Relaxed)
        } else {
            // A shared export keeps going: the encoder took a frame at or after the end.
            taken > at.as_nanos()
        };
        delivered || self.engine.clock().now() >= at + END_TAIL_LIMIT
    }

    /// Stops a running output: drains, in pipeline order, its output (which writes the
    /// container's trailer and finishes the transport) and the encoders no other output
    /// uses, and removes them, while the studio and the other output keep running.
    /// `None` when `id` does not run.
    pub fn stop_output(&mut self, id: OutputId) -> Option<FinishReport> {
        let (r, errors, drained_video) = self.detach(id, true)?;
        Some(self.finish_report(&r, errors, drained_video))
    }

    /// [`Studio::stop_output`] for several outputs in one draining apply (ADR-0127
    /// decision 7: End stream stops every destination of a stream at once, and a shared
    /// encoder that no output keeps is flushed once). Ids that do not run are skipped.
    /// Each report carries the apply's errors.
    pub fn stop_outputs(&mut self, ids: &[OutputId]) -> Vec<(OutputId, FinishReport)> {
        let (removed, errors) = self.detach_all(ids, true);
        removed
            .into_iter()
            .map(|(r, drained_video)| {
                let report = self.finish_report(&r, errors.clone(), drained_video);
                (r.id, report)
            })
            .collect()
    }

    /// Removes a running output without a drain (ADR-0127 decision 5): for an output
    /// that failed or stalls, so the control thread is not held by a drain that times
    /// out. Its queued packets are not delivered and its transport is dropped (the
    /// output-ports spec bounds that wait). Encoder chains other outputs use keep
    /// running and are not flushed; a chain only this output used is removed without a
    /// flush. `None` when `id` does not run.
    pub fn abort_output(&mut self, id: OutputId) -> Option<FinishReport> {
        self.attached(id)?.abandon.store(true, Ordering::Release);
        let (r, errors, _) = self.detach(id, false)?;
        Some(self.finish_report(&r, errors, false))
    }

    /// The separate files closed by [`Studio::stop_iso_audio`] and
    /// [`Studio::stop_iso_video`] since the last call, by file name, with what each
    /// holds (`None`: nothing was written), for the manifest's stop rewrite (ADR-0089
    /// decision 6). Image tracks are not files with a span and are not listed.
    pub fn take_iso_media(&mut self) -> Vec<(String, Option<crate::MediaSpan>)> {
        std::mem::take(&mut self.iso_ended)
            .into_iter()
            .map(|f| {
                let span = crate::MediaSpan::of(&f.stats, f.formats);
                (f.file_name, span)
            })
            .collect()
    }

    /// A running output's connection; `None` when `id` does not run.
    /// Cheap (a few atomic loads) and, unlike [`Studio::output_progress`], takes no
    /// meter peaks.
    pub fn link(&self, id: OutputId) -> Option<Link> {
        let o = &self.attached(id)?.output_stats;
        Some(Link {
            connected: o.connected.load(Ordering::Relaxed),
            connects: o.connects.load(Ordering::Relaxed),
            reconnect_attempts: o.reconnect_attempts.load(Ordering::Relaxed),
            transport_drops: o.transport_drops.load(Ordering::Relaxed),
        })
    }

    /// A running output's keyframe requests from its transport and the ones forwarded
    /// to its encoder (at most one a second); `None` when `id` does not run. Two
    /// atomic loads, for the guest share's minute line.
    pub fn keyframe_counts(&self, id: OutputId) -> Option<(u64, u64)> {
        let o = &self.attached(id)?.output_stats;
        Some((
            o.keyframe_requests.load(Ordering::Relaxed),
            o.keyframes_forwarded.load(Ordering::Relaxed),
        ))
    }

    /// Counters now of the sources and workers. Peak levels are those since the
    /// previous call (of this or [`Studio::output_progress`]).
    pub fn progress(&self) -> Progress {
        let sources = self
            .entries
            .iter()
            .filter(|e| e.scheduled)
            .filter_map(|e| e.instance.as_ref().map(|i| (e, i)))
            .map(|(e, i)| match &i.watch {
                Watch::Video(v) => SourceProgress {
                    name: e.state.name.clone(),
                    frames: v.frames.load(Ordering::Relaxed),
                    peak_db: None,
                    resyncs: 0,
                    errors: v.gpu_errors.load(Ordering::Relaxed),
                },
                Watch::Media(stats) => SourceProgress {
                    name: e.state.name.clone(),
                    frames: stats.uploaded.load(Ordering::Relaxed),
                    peak_db: None,
                    resyncs: 0,
                    errors: stats.dropped_video.load(Ordering::Relaxed),
                },
                Watch::Text(stats) => SourceProgress {
                    name: e.state.name.clone(),
                    frames: stats.frames.load(Ordering::Relaxed),
                    peak_db: None,
                    resyncs: 0,
                    errors: stats.gpu_errors.load(Ordering::Relaxed),
                },
                Watch::Sized { .. } => SourceProgress {
                    name: e.state.name.clone(),
                    frames: 0,
                    peak_db: None,
                    resyncs: 0,
                    errors: 0,
                },
                Watch::Sound(meter) => SourceProgress {
                    name: e.state.name.clone(),
                    frames: 0,
                    peak_db: Some(peak_db(meter)),
                    resyncs: 0,
                    errors: 0,
                },
                Watch::Audio(a, meter) => {
                    let c = a.read();
                    SourceProgress {
                        name: e.state.name.clone(),
                        frames: c.frames_in,
                        peak_db: Some(peak_db(meter)),
                        resyncs: c.resyncs,
                        errors: c.read_errors,
                    }
                }
            })
            .collect();
        Progress {
            sources,
            late_render_ticks: self.render_worker.as_ref().map_or(0, |w| w.late()),
            late_audio_ticks: self.audio_worker.as_ref().map_or(0, |w| w.late()),
            master_peak_db: self.mixer.as_ref().map(|m| peak_db(&m.master)),
            ..Progress::default()
        }
    }

    /// How long the render partition's ticks took to run since it first started
    /// (ADR-0086 decision 9, P15 measurements). `None` before it runs.
    pub fn render_tick_times(&self) -> Option<rbs_engine::TickTimes> {
        self.render_worker.as_ref().map(|w| w.tick_times())
    }

    /// [`Studio::progress`] plus a running output's counters, counted from its start
    /// (an output that joined a running encoder does not count what it encoded
    /// before). `None` when `id` does not run.
    pub fn output_progress(&self, id: OutputId) -> Option<Progress> {
        let r = self.attached(id)?;
        Some(self.with_hold_progress(r, self.with_pause_progress(r, self.progress_of(r))))
    }

    /// The render and audio workers' late ticks so far (0 for a worker not made):
    /// a cold read of their counters, for summary lines while no output runs.
    pub fn late_ticks(&self) -> (u64, u64) {
        (
            self.render_worker.as_ref().map_or(0, |w| w.late()),
            self.audio_worker.as_ref().map_or(0, |w| w.late()),
        )
    }

    /// A running output's counters, as in [`Studio::output_progress`], without the
    /// sources and without taking any meter's peak: for a statistics view read once a
    /// second next to level meters that must keep their peaks. The late tick counters
    /// of the workers are included. `None` when `id` does not run.
    pub fn output_counters(&self, id: OutputId) -> Option<Progress> {
        let r = self.attached(id)?;
        let workers = Progress {
            late_render_ticks: self.render_worker.as_ref().map_or(0, |w| w.late()),
            late_audio_ticks: self.audio_worker.as_ref().map_or(0, |w| w.late()),
            ..Progress::default()
        };
        Some(self.with_hold_progress(
            r,
            self.with_pause_progress(r, Self::counters_of(r, workers)),
        ))
    }

    pub(super) fn progress_of(&self, r: &Attached) -> Progress {
        Self::counters_of(r, self.progress())
    }

    /// `p` with `r`'s output counters filled in.
    pub(super) fn counters_of(r: &Attached, mut p: Progress) -> Progress {
        let b = &r.base;
        let since = |now: u64, base: u64| now.saturating_sub(base);
        if let (Some(export), Some(encoder)) = (&r.export, &r.encoder) {
            p.frames_exported = since(export.frames.load(Ordering::Relaxed), b.frames_exported);
            p.frames_joined = since(export.joined.load(Ordering::Relaxed), b.frames_joined);
            p.export_drops = since(sum(&[&export.busy, &export.lost]), b.export_drops);
            p.frames_encoded = since(encoder.submitted.load(Ordering::Relaxed), b.frames_encoded);
            p.encoder_drops = since(
                sum(&[
                    &encoder.busy_drops,
                    &encoder.refused,
                    &encoder.overflow_drops,
                ]),
                b.encoder_drops,
            );
        }
        p.encoder_skipped = since(
            r.queues.video.as_ref().map_or(0, |q| q.video_drops()),
            b.encoder_skipped,
        );
        p.audio_queue_drops = since(
            r.queues.audio.as_ref().map_or(0, |q| q.overflows()),
            b.audio_queue_drops,
        );
        p.audio_packet_drops = since(
            r.audio_dropped
                .as_ref()
                .map_or(0, |d| d.load(Ordering::Relaxed)),
            b.audio_packet_drops,
        );
        if let Some((flushes, lost)) = &r.audio_tail {
            p.audio_flushes = since(flushes.load(Ordering::Relaxed), b.audio_flushes);
            p.audio_tail_lost = since(lost.load(Ordering::Relaxed), b.audio_tail_lost);
        }
        let o = &r.output_stats;
        p.packets_taken = o.packets.load(Ordering::Relaxed);
        p.mux_drops = o.mux_drops.load(Ordering::Relaxed);
        p.start_drops = o.start_drops.load(Ordering::Relaxed);
        let first = usize::from(r.video.is_some());
        p.tracks = (r.tracks.iter().enumerate())
            .map(|(k, t)| t.progress(o.start_drops_of(first + k)))
            .collect();
        p.backlog_peak = o.backlog_peak.load(Ordering::Relaxed);
        p.transport_drops = o.transport_drops.load(Ordering::Relaxed);
        p.connects = o.connects.load(Ordering::Relaxed);
        p.reconnect_attempts = o.reconnect_attempts.load(Ordering::Relaxed);
        p.connected = o.connected.load(Ordering::Relaxed);
        p
    }

    /// Stops every output in one draining apply (a shared encoder is flushed for all
    /// of them), then the engine. Returns each output's report, in start order, and the
    /// shutdown's errors.
    pub fn shutdown(&mut self) -> (Vec<(OutputId, FinishReport)>, Vec<String>) {
        if let Some(mut worker) = self.text.take() {
            worker.stop();
        }
        self.stop_iso_audio();
        self.stop_cursor_track();
        self.stop_virtual_camera();
        self.stop_monitor();
        self.stop_loudness();
        self.end_sync_measure();
        self.end_voice_check();
        let ids = self.outputs();
        let (removed, errors) = self.detach_all(&ids, true);
        let reports = removed
            .iter()
            .map(|(r, drained)| (r.id, self.finish_report(r, errors.clone(), *drained)))
            .collect();
        let errors = self
            .engine
            .shutdown()
            .errors
            .iter()
            .map(ToString::to_string)
            .collect();
        (reports, errors)
    }
}
