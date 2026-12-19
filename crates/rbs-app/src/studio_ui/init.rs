//! Initial settings loading and `StudioUi::new` construction.

use super::*;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

pub(super) struct LibraryUi {
    pub(super) looks: Rc<VecModel<LookData>>,
    pub(super) samples: Rc<VecModel<SampleData>>,
    /// The physical pixel height the sample thumbnails were made for.
    pub(super) thumb_height: u32,
}

impl LibraryUi {
    pub(super) fn new() -> Self {
        Self {
            looks: Rc::new(VecModel::from(library_looks())),
            samples: Rc::new(VecModel::default()),
            thumb_height: 0,
        }
    }
}

struct InitialSettings {
    profile: RecordProfile,
    profile_note: String,
    separate_files: SeparateFiles,
    stream: StreamProfile,
    stream_note: String,
    canvas: CanvasProfile,
    remote: RemoteProfile,
    remote_port_text: String,
    remote_note: String,
    ai: AiToolsSettings,
}

fn load_initial_settings(
    config: &Path,
    keys: &dyn KeyStore,
    user: &UserSession,
    canvas: (rbs_core::media::Size, rbs_core::timing::FrameRate),
) -> InitialSettings {
    let (profile, why) = section(user, RECORDING, RecordProfile::new, RecordProfile::problem);
    let separate_files =
        SeparateFiles::from_section(user.section::<SeparateFiles>(SEPARATE_FILES_SECTION));
    let (mut stream, stream_why) =
        section(user, STREAM, StreamProfile::new, StreamProfile::problem);
    // A key kept only in memory is gone after a restart.
    stream.key_saved &= keys.persistent();
    let canvas = target_calls::initial_canvas(canvas);
    // Without the lock: `rbs-cli` replaces the file in one rename, so this reads either whole.
    let (remote, remote_why) = remote_profile::load(config);
    let remote_port_text = remote.port.to_string();
    let ai = ai_settings::read(config).unwrap_or_else(|why| {
        rbs_core::warn!(Area::Remote, "AI tools settings not used: {why}");
        AiToolsSettings::default()
    });
    InitialSettings {
        profile,
        profile_note: why
            .map(|w| t(&Msg::app_saved_recording_unused(w.to_string())))
            .unwrap_or_default(),
        separate_files,
        stream,
        stream_note: stream_why
            .map(|w| t(&Msg::app_saved_stream_unused(w.to_string())))
            .unwrap_or_default(),
        canvas,
        remote,
        remote_port_text,
        remote_note: remote_why
            .map(|w| t(&Msg::app_sm_remote_unused(w.to_string())))
            .unwrap_or_default(),
        ai,
    }
}

impl StudioUi {
    /// The studio's state for the settings in `config` (remote control), the output
    /// profile and collection of `user`, and the canvas the studio starts on
    /// (`canvas`, the collection's first).
    pub fn new(
        config: &Path,
        keys: &dyn KeyStore,
        user: UserSession,
        canvas: (rbs_core::media::Size, rbs_core::timing::FrameRate),
    ) -> Self {
        let init = load_initial_settings(config, keys, &user, canvas);
        let mut ui = Self {
            host: None,
            state: 0,
            failure: String::new(),
            rows: Vec::new(),
            sources: Rc::new(VecModel::default()),
            scene_list: None,
            filters: rbs_user_data::PanelFilters::default(),
            filters_for: None,
            scenes: Rc::new(VecModel::default()),
            scene_pictures: super::scene_pictures::ScenePictures::default(),
            existing: Vec::new(),
            add_picker: None,
            picker_dirty: false,
            library: LibraryUi::new(),
            filter_ui: filters::FilterUi::default(),
            nest: sound_nest::Open::default(),
            picked: multi_select::Picked::default(),
            props_target: properties_target::PropsTarget::default(),
            live: live_ticks::LiveTicks::default(),
            selected: -1,
            attributes_clipboard: None,
            permissions: (Vec::new(), None),
            permissions_serial: 0,
            add_ons: super::add_calls::no_add_ons(),
            open_add_on: None,
            adding: false,
            reveal_shape: false,
            focus_shape: None,
            focus_text: None,
            font: (String::new(), None),
            text_settings: std::collections::BTreeMap::new(),
            focus_browser: None,
            browser_rows: std::collections::BTreeMap::new(),
            browser_web: None,
            script_sent: None,
            edit: PreviewEdit::default(),
            mark_buf: Vec::with_capacity(MAX_MARKS),
            marks: Rc::new(VecModel::default()),
            vedit: PreviewEdit::default(),
            props_on: OutputCanvas::Main,
            scroll_kept: std::collections::HashMap::new(),
            vertical_shown: false,
            vmark_buf: Vec::with_capacity(MAX_MARKS),
            vertical_marks: Rc::new(VecModel::default()),
            kind_list: Vec::new(),
            kinds: Rc::new(VecModel::default()),
            source_targets: Rc::new(VecModel::default()),
            source_settings: Rc::new(VecModel::default()),
            source_settings_view: (None, None),
            sync_measure: Rc::new(VecModel::default()),
            attributes: Rc::new(VecModel::default()),
            attributes_dialog: None,
            attributes_remembered: None,
            source_target_list: Vec::new(),
            source_targets_for: None,
            source_pictures: std::collections::HashMap::new(),
            source_query: String::new(),
            slots: Vec::new(),
            strips: tracks::Strips::default(),
            heard: Vec::new(),
            heard_names: Vec::new(),
            mics: Vec::new(),
            warn_silent: true,
            silence_checked: [false; 2],
            monitor: monitor::MonitorUi::default(),
            loudness: loudness::LoudnessUi::default(),
            meters: Rc::new(VecModel::default()),
            meter_values: meter_values::MeterValues::default(),
            hidden_meters: Rc::new(VecModel::default()),
            stats: Rc::new(VecModel::default()),
            problems: ProblemState::default(),
            scale: Rc::new(VecModel::from(meter_values::scale_marks())),
            meter_start: Instant::now(),
            meter_pace: meter_pace::MeterPace::default(),
            preview_offered: false,
            preview_failed: false,
            preview_ready: false,
            studio_mode: false,
            tbar_resets: 0,
            glide: rbs_scene::CollectionGlide::default(),
            transition: rbs_scene::CollectionTransition::default(),
            stinger: StingerView::default(),
            scene_preview_ready: false,
            scene_preview_failed: false,
            vertical: None,
            vertical_known: false,
            vertical_preview_ready: false,
            vertical_preview_failed: false,
            vertical_picture_failed: false,
            deleted: String::new(),
            deleted_from_scene: false,
            levels_undo: Default::default(),
            global_kind: -1,
            global_targets: Vec::new(),
            global_existing: Vec::new(),
            global_option: -1,
            next_undo: None,
            next_redo: None,
            rec_state: rec_state::OFF,
            rec_file_audio: false,
            rec_separate: Vec::new(),
            rec_markers: 0,
            rec_markers_shown: false,
            rec_pause: [None, None],
            st_hold: [None, None],
            st_delay: [None, None],
            view: view_state::ViewState::default(),
            hold_scenes: [Vec::new(), Vec::new()],
            marker_note: String::new(),
            marker_undo: Vec::new(),
            marker_serial: 0,
            separate_names: String::new(),
            separate_counts: String::new(),
            separate_videos: 0,
            separate_files: init.separate_files,
            cursor_track: super::cursor_track::load(&user),
            rec_file: None,
            rec_note: String::new(),
            rec_note_bad: false,
            status: Default::default(),
            cannot_record: Some(t(&Msg::app_w_studio_starting())),
            encoders: Vec::new(),
            encoders_ready: false,
            profile: init.profile,
            config: config.to_owned(),
            user,
            profile_note: init.profile_note,
            folder_serial: 1,
            canvas: init.canvas,
            display: None,
            canvas_restarting: false,
            canvas_note: String::new(),
            remote_port_text: init.remote_port_text,
            remote: init.remote,
            remote_server: None,
            remote_failure: None,
            remote_note: init.remote_note,
            remote_port_serial: 1,
            new_token: None,
            revoked: None,
            tokens: Rc::new(VecModel::default()),
            network: None,
            network_failure: None,
            ai: init.ai,
            ai_started: false,
            ai_failure: None,
            ai_note: String::new(),
            ai_tool: Tool::ClaudeDesktop,
            slot_flags: Arc::default(),
            token_copy: Default::default(),
            ai_forward: AiForward::new(),
            network_note: String::new(),
            stream: init.stream,
            stream_note: init.stream_note,
            server_serial: 1,
            server_draft: None,
            key_serial: 0,
            key_hint: stream_key::hint(keys),
            st_state: st_state::OFF,
            vertical_rec: VerticalOut::Off,
            vertical_st: VerticalOut::Off,
            vertical_rec_since: None,
            vertical_st_since: None,
            vertical_st_connected: false,
            settings_canvas: OutputCanvas::Main,
            vertical_profile: None,
            vertical_stream: None,
            destinations: rbs_app::stream_destinations::Destinations::default(),
            destinations_note: String::new(),
            dest_editor: None,
            dest_pending: None,
            dest_serial: 0,
            live_dests: Vec::new(),
            vertical_flags: VerticalFlags::default(),
            no_stream: StreamProfile::new(),
            st_live: None,
            st_link: Link::default(),
            st_note: String::new(),
            st_bad: false,
            st_setup_note: false,
            keys_persistent: keys.persistent(),
            key_place: keys.place(),
            profile_rows: Rc::new(VecModel::default()),
            collection_rows: Rc::new(VecModel::default()),
            switch_seq: 0,
            switching: None,
            wait: SwitchWait::default(),
            global_models: target_calls::GlobalSourceModels::default(),
        };
        ui.first_refresh();
        ui
    }

    /// The loads every new window state runs once, after the struct is built.
    fn first_refresh(&mut self) {
        self.load_canvas_sections();
        self.note_destinations();
        self.refresh_tokens();
        self.refresh_library();
    }
}
