//! `Studio` startup and initial engine reconciliation.

use super::*;

impl Studio {
    /// Binds `collection`, builds the canvas's compositor, its mixer and meter sink
    /// (`settings.audio`) and a preview (`settings.preview`), adds the partitions and
    /// applies. The partitions of `settings.partitions` and [`RENDER`] must be new to the
    /// engine; the encoder and output partitions get a worker only while a recording runs.
    ///
    /// A source that cannot be instantiated or does not start is reported in
    /// [`Studio::sources`] and the studio runs without it. The compositor, mixer, preview
    /// or sink not starting fails the call after the engine was shut down.
    pub fn start(
        engine: Engine,
        gpu: Arc<GpuContext>,
        collection: &SceneCollection,
        sources: &SourceTypes,
        settings: &StudioSettings,
    ) -> Result<Self, RecordError> {
        Self::start_with(
            engine,
            gpu,
            collection,
            sources,
            settings,
            Strictness::Lenient,
            None,
            None,
        )
    }

    /// [`Studio::start`] with a browser helper tree from the composition root (ADR-0109).
    pub fn start_with_tree(
        engine: Engine,
        gpu: Arc<GpuContext>,
        collection: &SceneCollection,
        sources: &SourceTypes,
        settings: &StudioSettings,
        browser_tree: Option<Arc<dyn BrowserTree>>,
    ) -> Result<Self, RecordError> {
        Self::start_with(
            engine,
            gpu,
            collection,
            sources,
            settings,
            Strictness::Lenient,
            None,
            browser_tree,
        )
    }

    /// [`Studio::start`] with a strictness and, for [`Recording`](crate::Recording), a
    /// recording added to the graph before anything is instantiated: with `Strict`, every
    /// source the recording schedules is instantiated before the first apply opens any
    /// device.
    // Internal start path shared by the public constructors; each argument is distinct.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_with(
        mut engine: Engine,
        gpu: Arc<GpuContext>,
        collection: &SceneCollection,
        sources: &SourceTypes,
        settings: &StudioSettings,
        strictness: Strictness,
        recording: Option<Prepared>,
        browser_tree: Option<Arc<dyn BrowserTree>>,
    ) -> Result<Self, RecordError> {
        let canvas_id = settings.canvas;
        let mut last_follow = BTreeMap::new();
        let followed = with_followers(collection, &mut last_follow);
        let collection = &followed;
        let canvas = collection
            .canvas(canvas_id)
            .ok_or(RecordError::UnknownCanvas(canvas_id))?;
        let program = canvas.program.ok_or(RecordError::NoProgram(canvas_id))?;
        let (width, height) = (canvas.size.width, canvas.size.height);
        let fps = canvas.frame_rate;
        let parts = settings.partitions;
        check_extra_canvases(collection, settings, fps)?;
        let mut graph = GraphDescription::new();
        let mut binder = linger::binder(sources, &engine, settings.scroll_runs.as_ref())
            .with_span_limits(group_scroll::span_limits(&gpu));
        if settings.audio {
            binder = binder.with_audio(parts.audio);
        }
        binder.set_resting_filter_types(settings.resting_filter_types.clone());
        let (held_cues, items, report) =
            cues::initial_bind(&mut binder, &mut graph, collection, settings, &engine)?;
        if strictness == Strictness::Strict {
            check_fatal(
                collection,
                (canvas_id, program),
                &items,
                &report,
                settings.audio,
            )?;
        }
        let compositor_id = binder
            .compositor(canvas_id, Role::Program)
            .ok_or(RecordError::NotBound("program compositor"))?;
        let bound = report
            .compositors
            .get(&(canvas_id, Role::Program))
            .cloned()
            .ok_or(RecordError::NotBound("program compositor"))?;
        let mut essential = BTreeMap::from([(compositor_id, "compositor")]);

        // Partitions: no worker until a schedule with nodes is applied (ADR-0013).
        add_partitions(&mut engine, &gpu, settings, fps)?;

        let (compositor, layers) = CompositorPort::of_new(CompositorNode::new(
            CanvasDesc { width, height },
            MAX_LAYERS as u32,
            Vec::new(),
        ));
        engine.adopt::<GpuRuntime>(RENDER, compositor_id, compositor.into_node())?;

        let preview = match settings.preview {
            Some(desc) => Some(start_preview(&mut engine, &mut graph, compositor_id, desc)?),
            None => None,
        };

        let extras = attach_extra_canvases(
            &mut engine,
            &mut graph,
            &report,
            collection,
            settings,
            &mut essential,
        )?;

        let mixer = if settings.audio {
            Some(start_mixer(
                &mut engine,
                &mut graph,
                &binder,
                collection,
                settings,
                &mut essential,
            )?)
        } else {
            None
        };

        let render_worker = engine.worker_stats(RENDER);
        let audio_worker = engine.worker_stats(parts.audio);
        // Runs of the studio this one replaces go on from where they were, moved to
        // this engine's clock (ADR-0150 decision 5).
        let (scroll_runs, group_runs) = scroll::handed_over(settings, engine.clock().now());
        let mut settings = settings.clone();
        settings.scroll_runs = None;
        settings.held_cues = None;
        let settings = &settings;
        let studio = Self {
            engine,
            settings: settings.clone(),
            size: (width, height),
            fps,
            binder,
            graph,
            collection: Cow::clone(collection).into_owned(),
            cues: ShowCues::new(),
            held_cues,
            compositor: compositor_id,
            layers,
            gpu: Arc::clone(&gpu),
            scroll_runs,
            group_runs,
            scroll_finished: Vec::new(),
            bound,
            mixer,
            bound_mixer: None,
            meters: BTreeMap::new(),
            listened: BTreeSet::new(),
            taps: BTreeMap::new(),
            preview,
            scene_preview: None,
            rehearsal: None,
            hold_scenes: BTreeMap::new(),
            hold_fell_back: false,
            control_extra: None,
            canvases: state::Canvases::new(extras, last_follow),
            shown_by: BTreeSet::new(),
            browser_background: BTreeSet::new(),
            on_air_levels: BTreeSet::new(),
            glide: None,
            motions: std::collections::BTreeMap::new(),
            exit_lists: std::collections::BTreeMap::new(),
            same_picture: false,
            transitions: BTreeMap::new(),
            transition_done: false,
            transition_once: None,
            manual_take: false,
            transition_events: Vec::new(),
            transition_ends: Vec::new(),
            stinger_facts: None,
            stinger_arm: None,
            stinger_armed: None,
            stinger_late_cuts: 0,
            entries: Vec::new(),
            problems: Vec::new(),
            essential,
            failure: None,
            outputs: state::Outputs::default(),
            replay: None,
            encoders: state::Encoders::new(native_encode_of(&gpu)),
            failed_nodes: BTreeMap::new(),
            render_worker,
            audio_worker,
            pending_takes: Vec::new(),
            strips: Vec::new(),
            meters_on: true,
            audio_awake: settings.audio_awake,
            picture_awake: settings.picture_awake,
            picture_failure: None,
            mix: mix_of(collection, canvas_id),
            buses: MixBuses::of(collection, canvas_id, settings.audio_graph.format.channels),
            filters: Vec::new(),
            filter_problems: Vec::new(),
            source_adjusted: Vec::new(),
            camera: None,
            monitor: None,
            device_sends: Default::default(),
            loudness: None,
            sync_measure: None,
            sync_measure_next_id: 0,
            voice_check: None,
            voice_check_next_id: 0,
            iso_audio: None,
            iso_video: None,
            cursor: None,
            cursor_override: None,
            iso_ended: Vec::new(),
            solo: BTreeSet::new(),
            browser_budget: BrowserBudget::shared(),
            browser_tree,
            browser_controls: BTreeMap::new(),
            ndi_controls: BTreeMap::new(),
            guests: guest::Guests::default(),
            media_controls: BTreeMap::new(),
            held_media: BTreeSet::new(),
            text: None,
            slideshows: rbs_sources::slideshow::SlideshowHub::new(),
            text_io: (Arc::new(RealFileProbe), None),
            text_problems: BTreeMap::new(),
            text_watched: BTreeSet::new(),
            text_attached: BTreeSet::new(),
            text_live: LiveInputs::default(),
            text_on_air: BTreeSet::new(),
            text_entering: Vec::new(),
            text_wait: None,
            text_late: 0,
            keys: keys::KeysFeed::default(),
        };
        studio.finish_start(sources, report, strictness, recording)
    }

    /// The last steps of [`Studio::start`]: the recording it starts with, if any, then
    /// the first reconcile. Shuts the engine down on a failure.
    fn finish_start(
        self,
        sources: &SourceTypes,
        report: BindReport,
        strictness: Strictness,
        recording: Option<Prepared>,
    ) -> Result<Self, RecordError> {
        let mut studio = self;
        if let Some(p) = recording
            && let Err(e) = studio.add_output(p)
        {
            let _ = studio.engine.shutdown();
            return Err(e);
        }
        match studio.reconcile(sources, Some(report), strictness) {
            Ok((failed, _)) => {
                let fatal: Vec<StartFailure> =
                    failed.into_iter().filter(|f| f.node != "source").collect();
                if !fatal.is_empty() {
                    return Err(studio.fail(fatal));
                }
                let (sources, problems) = (studio.sources(), studio.problems.clone());
                for r in &mut studio.outputs.running {
                    r.report.sources.clone_from(&sources);
                    r.report.problems.clone_from(&problems);
                }
                Ok(studio)
            }
            Err(e) => {
                let _ = studio.engine.shutdown();
                Err(e)
            }
        }
    }

    /// Shuts the engine down and turns `failed` into [`RecordError::Start`].
    fn fail(mut self, mut failed: Vec<StartFailure>) -> RecordError {
        for e in self.engine.shutdown().errors {
            failed.push(StartFailure {
                node: "shutdown".to_owned(),
                reason: e.to_string(),
            });
        }
        RecordError::Start(failed)
    }
}

/// A strict start's check: fails with the bind problems that leave a source shown in
/// `program` on `canvas_id` out of the graph ([`is_fatal`]).
fn check_fatal(
    collection: &SceneCollection,
    (canvas_id, program): (CanvasId, SceneId),
    items: &BTreeSet<ItemId>,
    report: &BindReport,
    audio: bool,
) -> Result<(), RecordError> {
    let shown = collection
        .visible_sources_cued(canvas_id, program, items)
        .map_err(|_| RecordError::NoProgram(canvas_id))?;
    let fatal: Vec<BindProblem> = report
        .problems
        .iter()
        .filter(|p| is_fatal(collection, &shown, audio, p))
        .cloned()
        .collect();
    if fatal.is_empty() {
        Ok(())
    } else {
        Err(RecordError::Problems(fatal))
    }
}
