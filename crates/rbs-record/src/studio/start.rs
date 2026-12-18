//! Steps of [`Studio::start`] that need no studio yet: the further canvases checked,
//! the partitions added, the further canvases attached and the mixer started.

use super::*;

/// The further canvases of `settings` are few enough, distinct, known, showing a
/// program scene and at the main canvas's rate `fps` (ADR-0093).
pub(super) fn check_extra_canvases(
    collection: &SceneCollection,
    settings: &StudioSettings,
    fps: FrameRate,
) -> Result<(), RecordError> {
    let canvas_id = settings.canvas;
    if settings.extra_canvases.len() + 1 > MAX_CANVASES {
        return Err(RecordError::TooManyCanvases);
    }
    for (i, extra) in settings.extra_canvases.iter().enumerate() {
        if extra.canvas == canvas_id
            || settings.extra_canvases[..i]
                .iter()
                .any(|e| e.canvas == extra.canvas)
        {
            return Err(RecordError::DuplicateCanvas(extra.canvas));
        }
        let other = collection
            .canvas(extra.canvas)
            .ok_or(RecordError::UnknownCanvas(extra.canvas))?;
        if other.program.is_none() {
            return Err(RecordError::NoProgram(extra.canvas));
        }
        if other.frame_rate != fps {
            return Err(RecordError::CanvasRate(extra.canvas));
        }
    }
    Ok(())
}

/// The studio's partitions on `engine`: render, video encoders, outputs and, with
/// audio, the audio graph and its encoders. None has a worker until a schedule with
/// nodes is applied (ADR-0013).
pub(super) fn add_partitions(
    engine: &mut Engine,
    gpu: &Arc<GpuContext>,
    settings: &StudioSettings,
    fps: FrameRate,
) -> Result<(), RecordError> {
    let parts = settings.partitions;
    let frames = Cadence::frames(Timestamp::ZERO, fps);
    let clock = engine.clock();
    engine.add_partition::<GpuRuntime>(
        RENDER,
        Arc::clone(gpu),
        RenderLocal::default(),
        Pacing::cadence(frames),
    )?;
    for p in (0..MAX_CHAINS)
        .map(|chain| parts.video_encoder_of(chain))
        .chain([parts.replay.video_encoder])
    {
        engine.add_partition::<()>(
            p,
            Arc::new(()),
            (),
            Pacing::cadence_after(frames, fps.frame_duration() / 4),
        )?;
    }
    for p in (0..MAX_OUTPUTS)
        .map(|slot| parts.output_of(slot))
        .chain([parts.replay.output])
    {
        engine.add_partition::<()>(p, Arc::new(()), (), Pacing::output())?;
    }
    if settings.audio {
        // Audio queues feed audio encoders (960- or 1024-frame frames): a ring per two
        // blocks wakes them about once per frame instead of per block (A-12).
        engine.set_audio_ring_frames(2 * settings.audio_graph.block_frames);
        engine.add_partition::<()>(
            parts.audio,
            Arc::new(()),
            (),
            Pacing::stream(settings.audio_graph.cadence(clock.now()), AUDIO_CATCH_UP),
        )?;
        for p in (0..MAX_CHAINS)
            .map(|chain| parts.audio_encoder_of(chain))
            .chain([parts.replay.audio_encoder])
        {
            engine.add_partition::<()>(
                p,
                Arc::new(()),
                (),
                Pacing::doorbell(DEFAULT_DOORBELL_TIMER),
            )?;
        }
    }
    Ok(())
}

/// The further canvases' compositors and pictures, attached at start (ADR-0093).
pub(super) fn attach_extra_canvases(
    engine: &mut Engine,
    graph: &mut GraphDescription,
    report: &BindReport,
    collection: &SceneCollection,
    settings: &StudioSettings,
    essential: &mut BTreeMap<NodeId, &'static str>,
) -> Result<Vec<ExtraRun>, RecordError> {
    let mut extras = Vec::new();
    for extra in &settings.extra_canvases {
        let bound = report
            .compositors
            .get(&(extra.canvas, Role::Program))
            .cloned()
            .ok_or(RecordError::NotBound("program compositor"))?;
        let size = collection
            .canvas(extra.canvas)
            .map(|c| (c.size.width, c.size.height))
            .ok_or(RecordError::UnknownCanvas(extra.canvas))?;
        let view = attach_compositor(engine, graph, bound, size, extra.preview)?;
        essential.insert(view.compositor, "compositor of a further canvas");
        if let Some((picture, _)) = &view.picture {
            essential.insert(*picture, "preview of a further canvas");
        }
        extras.push(ExtraRun {
            canvas: extra.canvas,
            size,
            view,
        });
    }
    Ok(extras)
}

/// The main canvas's mixer and its meter sink, both essential.
pub(super) fn start_mixer(
    engine: &mut Engine,
    graph: &mut GraphDescription,
    binder: &SceneBinder,
    collection: &SceneCollection,
    settings: &StudioSettings,
    essential: &mut BTreeMap<NodeId, &'static str>,
) -> Result<Mixer, RecordError> {
    let (canvas_id, parts) = (settings.canvas, settings.partitions);
    let mixer_id = binder
        .mixer(canvas_id)
        .ok_or(RecordError::NotBound("mixer"))?;
    essential.insert(mixer_id, "mixer");
    let master = Arc::new(LevelMeter::new(
        settings.audio_graph.format.channels.channels(),
    ));
    let (node, params, stats) = MixerNode::new(
        settings.audio_graph,
        MAX_LAYERS,
        MixerParams::new(Vec::new())
            .with_master(master_of(collection, canvas_id).gain())
            .with_master_meter(Arc::clone(&master)),
    );
    engine.adopt::<()>(parts.audio, mixer_id, Box::new(node))?;
    // Every mix ends in a bus out that its readers link (recording spec, "Bus filter
    // chains"); an unread one is not scheduled.
    let outs =
        bus_chains::Outs::start(engine, graph, mixer_id, parts.audio, &settings.audio_graph)?;
    essential.insert(outs.main(), "main bus out");
    let sink_id = meters::add_sink(engine, graph, outs.main(), parts.audio)?;
    essential.insert(sink_id, "meter sink");
    Ok(Mixer {
        node: mixer_id,
        outs,
        sinks: meters::Sinks::new(sink_id),
        params: MixSender::new(params, Arc::clone(&stats)),
        stats,
        master,
    })
}

/// The main canvas's picture for a UI (ADR-0041): a preview node on the program
/// compositor. Not essential (ADR-0223 decision 5): a picture that does not start is
/// recorded and the studio runs on.
pub(super) fn start_preview(
    engine: &mut Engine,
    graph: &mut GraphDescription,
    compositor_id: NodeId,
    desc: PreviewDesc,
) -> Result<(NodeId, Arc<PreviewNodeStats>), RecordError> {
    let node = PreviewNode::new(desc);
    let stats = node.stats();
    let id = add_active(graph, Node::<GpuRuntime>::descriptor(&node), RENDER)?;
    graph.connect(compositor_id, "canvas", id, "canvas")?;
    engine.adopt::<GpuRuntime>(RENDER, id, Box::new(node))?;
    Ok((id, stats))
}
