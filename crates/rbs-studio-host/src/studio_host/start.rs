//! How the control thread starts: the studio, the browser tree and the host's state from its config (ADR-0159 decision 8).

use super::*;

/// Why the studio could not start. The window shows its text (`Update::Failed`) and
/// control API requests get it while the thread waits for the window to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostStartError {
    /// The GPU context could not be made: the root's reason.
    Gpu(String),
    /// The collection has no scene to show on its canvas.
    Scene(Refusal),
    /// The held Program scene (studio mode) could not be prepared.
    HeldScene,
    /// The studio refused to start, in the user's words.
    Studio(Message),
    /// The held Show cues could not be captured.
    HeldCues,
    /// The start panicked; the crash report has the details.
    Panicked,
}

impl std::fmt::Display for HostStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostStartError::Gpu(why) => f.write_str(why),
            HostStartError::Studio(why) => f.write_str(&why.english()),
            HostStartError::Scene(r) => r.fmt(f),
            HostStartError::HeldScene => {
                f.write_str("The held Program scene could not be prepared.")
            }
            HostStartError::HeldCues => f.write_str("The held Show cues could not be captured."),
            HostStartError::Panicked => f.write_str(rbs_crash::CAUGHT_TEXT),
        }
    }
}

impl std::error::Error for HostStartError {}

impl HostStartError {
    /// In the user's words (ADR-0215 decision 3); the `Display` text is the log's.
    pub fn message(&self) -> Message {
        match self {
            HostStartError::Gpu(why) => Message::studio_gpu_unavailable(why),
            HostStartError::Scene(r) => r.message().clone(),
            HostStartError::HeldScene => Message::studio_held_scene_failed(),
            HostStartError::Studio(why) => why.clone(),
            HostStartError::HeldCues => Message::studio_held_cues_failed(),
            HostStartError::Panicked => Message::studio_caught_panic(),
        }
    }
}

pub(super) fn start(
    config: HostConfig,
    adapters: impl FnOnce() -> (RecordAdapters, Vec<String>),
    gpu: impl FnOnce() -> Result<Arc<GpuContext>, String> + Send,
    engine: impl Fn() -> Engine + 'static,
    levels: Arc<crate::levels::LevelFeed>,
) -> Result<(Host, Update), HostStartError> {
    let keys = srt_secrets::share_store(&config);
    #[cfg(feature = "fault-injection")]
    let (config_fault, config_trace) = (config.fault, config.api_trace.clone());
    let voice = voice_check::VoiceHost::of(&config);
    let guests = guest_host::GuestHost::of(&config);
    let began = std::time::Instant::now();
    let ((adapters, mut notes), gpu, took) = adapters_and_gpu(adapters, gpu);
    let can_monitor = adapters.sources.can_monitor();
    let gpu = gpu.map_err(HostStartError::Gpu)?;
    notes.push(format!("gpu: {}", gpu.adapter_name()));
    let loaded = config.collection.as_ref().map(|c| (0, c.generation()));
    let mut collection = config.collection.unwrap_or_default();
    let (canvas, scene) =
        shown_scene(&mut collection, config.size, config.fps).map_err(HostStartError::Scene)?;
    // The collection's canvas; `config.size` only chose the preview's aspect ratio.
    let (run_size, run_fps) = collection
        .canvas(canvas)
        .map_or((config.size, config.fps), |c| (c.size, c.frame_rate));
    // The runner ships with the app; its engine is an add-on, resolved only for a
    // browser source (ADR-0145 d6). Signed-in profiles sit beside the add-ons.
    let profiles = profiles_dir(config.browser_profiles_dir.clone(), config.add_ons.as_ref());
    let add_ons = add_ons::AddOnsHost::new(config.add_ons);
    add_ons.finish_updates();
    let engine_slot = engine_slot(&collection, &add_ons);
    let browser = seams::browser_tree(
        config.browser.as_ref(),
        Arc::clone(&engine_slot),
        profiles.clone(),
        &gpu,
    );
    let browser_tree: Option<Arc<dyn BrowserTree>> = Some(Arc::clone(&browser) as _);
    let mut settings = studio_settings(
        config.preview,
        config.media_pause_release,
        canvas,
        run_fps,
        &collection,
    );
    let mut held = held_copy(&collection, canvas, None);
    let run = held.as_ref().and_then(|h| run_copy(&collection, canvas, h));
    if held.is_some() && run.is_none() {
        return Err(HostStartError::HeldScene);
    }
    // The held copy shares its original's group runs from the first frame.
    settings.scene_origins = scene_origins(held.as_ref());
    let first = engine();
    let clock = first.clock();
    let studio = Studio::start_with_tree(
        first,
        Arc::clone(&gpu),
        run.as_ref().unwrap_or(&collection),
        &adapters.sources,
        &settings,
        browser_tree.clone(),
    )
    .map_err(|e| HostStartError::Studio(crate::error_text::record_error(&e)))?;
    if let Some(held) = &mut held {
        held.cues = Some(studio.capture_held_cues(&held.cue_items));
    }
    // Launch timing for the startup trace (perf audit M8): a life-cycle step, once.
    rbs_core::info!(
        rbs_core::log::Area::Studio,
        "studio started in {} ms (adapters {} ms, GPU {} ms, in parallel)",
        began.elapsed().as_millis(),
        took.adapters.as_millis(),
        took.gpu.as_millis()
    );
    let display = seams::probe_display(config.main_display, &adapters.sources);
    let root = (config.chapters, config.thread_policy);
    let (kinds, installed) = installed_kinds(&adapters.sources);
    // Video and audio encoders are probed on first use (ADR-0154's neighbour, F-08):
    // output settings about to open, or a recording or stream about to start.
    let (encoders, cannot_record) = (Vec::new(), None);
    let update = Update::Started {
        preview: studio.preview(),
        kinds: Vec::clone(&kinds),
        notes,
        encoders: encoders.clone(),
        cannot_record: cannot_record.clone(),
        size: run_size,
        fps: run_fps,
        display,
    };
    let saved = SavedFiles::load(config.config_dir.as_deref());
    let mut host = Host {
        studio,
        adapters,
        collection,
        collection_epoch: 0,
        list_stamp: None,
        cues_sent: Vec::new(),
        delay_sent: [None, None],
        group_events: Default::default(),
        canvas,
        scene,
        rows: Vec::new(),
        heard: Vec::new(),
        globals_shown: Vec::new(),
        program: held::ProgramState::new(held),
        scene_preview_sent: None,
        verticals: outputs::VerticalHost::default(),
        projectors: Vec::new(),
        interacts: Vec::new(),
        scenes_shown: None,
        scene_answer: scene_cache::SceneAnswerCache::default(),
        recording: recording::RecordingState::new(encoders, cannot_record),
        master_sent: None,
        sizes: BTreeMap::new(),
        camera_watch: items::CameraWatch::default(),
        attribute_clipboard: None,
        edits: history::EditHistory::new(),
        bus_events: buses::BusEvents::default(),
        waiting: false,
        texts: text_live::TextState::new(saved.text_timers),
        outs: [CanvasOutputs::default(), CanvasOutputs::default()],
        stats_due: None,
        clock,
        vcam: outputs::CameraState::new(config.virtual_camera.map(|f| f.0)),
        monitor: monitor::MonitorHost::new(config.monitor, can_monitor),
        device_sends: device_send::DeviceSendHost::new(config.device_sends),
        browser_panels: browser_panel::BrowserPanelHost::new(config.browser_panels),
        loudness_state: loudness::LoudnessState::new(config.loudness),
        replay: replay::ReplayHost::new(),
        screenshot: Default::default(),
        cursor_layers: Default::default(),
        scene_grabs: Default::default(),
        guests,
        protection: protection::ProtectionHost::new(config.system_probe),
        streaming: stream::StreamState::new(keys, config.key_account),
        engine: Box::new(engine),
        gpu,
        browser_tree,
        browser,
        engine_slot,
        profiles_dir: profiles,
        preview_surfaces: settings.preview.map(|p| p.surfaces),
        dead: None,
        restarting: false,
        canvas_told: 0,
        caught: false,
        unanswered: None,
        #[cfg(feature = "fault-injection")]
        fault: config_fault,
        #[cfg(feature = "fault-injection")]
        api_trace: config_trace,
        autosave: config.autosave,
        recent: saved.recent,
        device_sync: saved.device_sync,
        offered: None,
        measure: sync_measure::MeasureHost::default(),
        voice,
        config_dir: config.config_dir,
        calibration: config.calibration,
        calibration_run: calibration::CalibrationHost::new(config.calibration_setup),
        disk_probe: config
            .read_free_space
            .map(|r| rbs_record::estimate::DiskProbe::new(r.0)),
        swap_after_transition: config.swap_after_transition,
        media_pause_release: config.media_pause_release,
        media_sent: media_events::MediaSent::default(),
        slides_follow: 0,
        pickers: pickers::Pickers::default(),
        // A collection that had to be completed is saved at the first publish.
        saved: loaded,
        events: EventPublisher::new(),
        automation: automation::Automation::new(config.foreground.clone()),
        meters_ui: false,
        meters_applied: true,
        audio_rest_at: None,
        pictures: Default::default(),
        api: None,
        group_ids: settings.group_ids.clone(),
        kinds,
        installed,
        library: None,
        switch_pending: None,
        switch_seq: 0,
        inbox: Weak::new(),
        seams: seams::HostSeams::new(root, config.os_version, config.system),
        stinger: stinger::StingerFile::default(),
        add_ons,
        levels,
    };
    let cues = host
        .begin_held_cues()
        .map_err(|_| HostStartError::HeldCues)?;
    host.finish_held_cues(cues, true);
    // A vertical canvas saved with the collection runs again (ADR-0093 decision 9).
    host.restore_vertical();
    host.restore_loudness(); // Show loudness is saved: the meter runs from the start.
    host.preview_told();
    host.start_srt_sources(); // SRT on air listens now, not at the first scene change.
    Ok((host, update))
}

/// Where signed-in browser profiles sit: beside the add-ons, in the local data
/// directory (`start`), unless the host names its own folder (a second copy, ADR-0230).
fn profiles_dir(
    own: Option<PathBuf>,
    setup: Option<&crate::add_ons::AddOnsSetup>,
) -> Option<PathBuf> {
    own.or_else(|| setup.and_then(|s| crate::browser_profiles::dir_beside(&s.root)))
}

/// The engine add-on slot, resolved now only when the collection has a browser source
/// (ADR-0145 decision 6; `start`).
pub(super) fn engine_slot(
    collection: &SceneCollection,
    add_ons: &add_ons::AddOnsHost,
) -> Arc<EngineSlot> {
    let engine_slot = Arc::new(EngineSlot::default());
    if collection
        .sources()
        .any(|s| s.type_id.as_str() == types::BROWSER_SOURCE)
    {
        engine_slot.set(add_ons.browser_engine());
    }
    engine_slot
}

/// The studio's start settings for `canvas` (`start`).
pub(super) fn studio_settings(
    preview: Option<PreviewDesc>,
    media_pause_release: Duration,
    canvas: CanvasId,
    run_fps: FrameRate,
    collection: &SceneCollection,
) -> StudioSettings {
    let mut settings = StudioSettings::new(canvas);
    // Width and height stay as configured. The ring follows the canvas that runs:
    // a saved collection can use another rate than the one the descriptor was built with.
    settings.preview = preview.map(|preview| PreviewDesc {
        surfaces: preview_surfaces(run_fps),
        ..preview
    });
    settings.scene_preview = SCENE_PICTURE;
    settings.audio_offsets = filters::audio_offsets(collection);
    settings.media_pause_release = media_pause_release;
    // The branch rests until the window or a client reads levels (ADR-0169 decision 8).
    settings.audio_awake = false;
    // No guest return plays before the host exists: echo cancellation rests (ADR-0207).
    settings.resting_filter_types = super::guest_return::resting_filter_types(false);
    settings
}

/// The source kinds whose adapters are installed: capture kinds in their order, then
/// the kinds RBS draws itself (`start`); and the installed type ids.
pub(super) fn installed_kinds(
    sources: &rbs_sources::SourceTypes,
) -> (Vec<SourceKind>, Vec<NodeTypeId>) {
    let installed = sources.installed();
    // A sound file is listed right after the audio kinds (ADR-0277 decision 1).
    let kinds = SourceKind::ALL
        .into_iter()
        .flat_map(|k| match k {
            SourceKind::ApplicationAudio => vec![k, SourceKind::AudioFile],
            k => vec![k],
        })
        .filter(|k| installed.contains(&k.type_id()))
        .chain(
            [
                SourceKind::Image,
                SourceKind::Slideshow,
                SourceKind::Color,
                SourceKind::Media,
                SourceKind::Browser,
                SourceKind::Text,
                SourceKind::Srt,
            ]
            .into_iter()
            .filter(|k| installed.contains(&k.type_id())),
        )
        .collect();
    (kinds, installed)
}

/// The files of the config directory that `start` reads; defaults without one.
#[derive(Default)]
pub(super) struct SavedFiles {
    pub(super) text_timers: Vec<crate::text_timers::Entry>,
    pub(super) recent: RecentTargets,
    pub(super) device_sync: crate::device_sync_file::DeviceSyncFile,
}

impl SavedFiles {
    pub(super) fn load(dir: Option<&Path>) -> Self {
        let Some(d) = dir else {
            return Self::default();
        };
        let (text_timers, note) = crate::text_timers::load(d);
        if let Some(why) = note {
            rbs_core::warn!(rbs_core::log::Area::App, "text timers were not read: {why}");
        }
        Self {
            text_timers,
            recent: crate::recent_targets::load(d).0,
            device_sync: crate::device_sync_file::load(d).0,
        }
    }
}

/// The vertical canvas a saved collection holds: the first canvas besides `main`
/// (a studio runs at most two, and only `canvas.add_vertical` adds the second).
pub(super) fn saved_vertical(
    collection: &SceneCollection,
    main: CanvasId,
) -> Option<VerticalState> {
    collection
        .canvases()
        .find(|c| c.id != main)
        .map(|c| VerticalState {
            canvas: c.id,
            size: c.size,
            follow: c.follow == Some(main),
        })
}

/// How long each half of [`adapters_and_gpu`] took.
struct StartTimes {
    adapters: std::time::Duration,
    gpu: std::time::Duration,
}

/// Makes and probes the adapters (sources, muxers, transports) on this thread while the
/// GPU device is created on another, so the first preview waits for the slower of the two,
/// not their sum (perf audit U-10). Encoders are probed on first use, not here.
fn adapters_and_gpu<G: Send>(
    adapters: impl FnOnce() -> (RecordAdapters, Vec<String>),
    gpu: impl FnOnce() -> Result<G, String> + Send,
) -> ((RecordAdapters, Vec<String>), Result<G, String>, StartTimes) {
    std::thread::scope(|s| {
        let device = std::thread::Builder::new()
            .name("rbs-gpu-open".into())
            .spawn_scoped(s, || {
                rbs_crash::report_panics_on_this_thread();
                let began = std::time::Instant::now();
                (gpu(), began.elapsed())
            });
        let began = std::time::Instant::now();
        let (mut made, notes) = adapters();
        made.probe_io();
        let adapters = began.elapsed();
        let (gpu, gpu_took) = match device {
            Ok(device) => device
                .join()
                .unwrap_or_else(|_| (Err(rbs_crash::CAUGHT_TEXT.to_owned()), Default::default())),
            // The closure went with the failed spawn; the start fails like a GPU error.
            Err(e) => (
                Err(format!("the GPU thread could not start: {e}")),
                Default::default(),
            ),
        };
        let took = StartTimes {
            adapters,
            gpu: gpu_took,
        };
        ((made, notes), gpu, took)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpu_opens_on_another_thread_while_adapters_are_made() {
        let here = std::thread::current().id();
        let (_, gpu, _) = adapters_and_gpu(
            || (RecordAdapters::new(), vec!["note".to_owned()]),
            || Ok::<_, String>(std::thread::current().id()),
        );
        assert_ne!(gpu, Ok(here));
    }

    #[test]
    fn adapters_are_made_here_and_their_notes_kept() {
        let here = std::thread::current().id();
        let ((_, notes), _, _) = adapters_and_gpu(
            || {
                assert_eq!(std::thread::current().id(), here);
                (RecordAdapters::new(), vec!["note".to_owned()])
            },
            || Ok::<_, String>(()),
        );
        assert_eq!(notes, ["note"]);
    }

    #[test]
    fn a_gpu_error_reaches_the_caller() {
        let (_, gpu, _) = adapters_and_gpu(
            || (RecordAdapters::new(), Vec::new()),
            || Err::<(), _>("no usable GPU".to_owned()),
        );
        assert_eq!(gpu, Err("no usable GPU".to_owned()));
    }

    #[test]
    fn a_gpu_panic_becomes_the_caught_text() {
        let (_, gpu, _) = adapters_and_gpu(
            || (RecordAdapters::new(), Vec::new()),
            || -> Result<(), String> { panic!("driver") },
        );
        assert_eq!(gpu, Err(rbs_crash::CAUGHT_TEXT.to_owned()));
    }
}
