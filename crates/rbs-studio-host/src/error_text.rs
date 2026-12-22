//! The user's words for the typed errors of other crates (ADR-0215 decision 3).
//!
//! A crate's error keeps its English `Display` for the log and stays free of `rbs-ui`;
//! the host maps each variant to a catalogue message here, with a function and not a
//! `From` impl. Text that RBS does not own (an operating system or device error, a
//! driver's reason) goes into a message as a `Detail` argument, inside a sentence that
//! is translated.

use std::io;

use rbs_record::{ClipWriteError, IsoError, MediaNodeError, RecordError, SyncMeasureRefused};
use rbs_scene::SceneError;
use rbs_sources::SourceError;
use rbs_ui::text::Message;

/// A refused scene collection edit.
pub fn scene_error(e: &SceneError) -> Message {
    use rbs_scene::model::{MAX_BUSES, MAX_SYNC_OFFSET_MS};
    use rbs_scene::{MAX_CANVAS_SIDE, MAX_FRAME_RATE, MAX_GLIDE_MS, MAX_LAYERS, MAX_NESTING_DEPTH};
    match e {
        SceneError::UnknownCanvas(_) => Message::scene_error_unknown_canvas(),
        SceneError::UnknownSource(_) | SceneError::UnknownScene(_) | SceneError::UnknownItem(_) => {
            Message::item_source_scene_any_more()
        }
        SceneError::UnknownFilter(_) => Message::edit_filter_there_any_more(),
        SceneError::UnknownGroup(_) => Message::edit_group_there_any_more(),
        SceneError::UnknownBus(_) => Message::scene_error_unknown_bus(),
        SceneError::SameSource(_) => Message::scene_error_same_source(),
        SceneError::DuplicateName(name) => Message::scene_error_duplicate_name(name),
        SceneError::EmptyName => Message::scene_error_empty_name(),
        SceneError::BadTypeId(t) => Message::scene_error_bad_type_id(t.as_str()),
        SceneError::EmptyCanvas => Message::scene_error_empty_canvas(),
        SceneError::InvalidLayout => Message::item_position_size_must_numbers_size(),
        SceneError::InvalidSetting(key) => Message::scene_error_invalid_setting(key),
        SceneError::CropOnScene(_) => Message::scene_error_crop_on_scene(),
        SceneError::StyleOnScene(_) => Message::edit_shape_border_sources_scenes_placed(),
        SceneError::ScrollOnScene(_) => Message::edit_scroll_sources_scenes_placed_scene(),
        SceneError::NestingCycle(_) => Message::scene_error_nesting_cycle(),
        SceneError::NestingUnsupported => Message::scene_error_nesting_unsupported(),
        SceneError::ScopeViolation(_) => Message::scene_error_scope_violation(),
        SceneError::IndexOutOfRange(i) => Message::scene_error_index_out_of_range(i),
        SceneError::CanvasHasScenes(_) => Message::scene_error_canvas_has_scenes(),
        SceneError::InvalidFollow(_) => Message::scene_error_invalid_follow(),
        SceneError::GlobalScene(_) => Message::scene_error_global_scene(),
        SceneError::UndoConflict => Message::scene_error_undo_conflict(),
        SceneError::IdsExhausted => Message::scene_error_ids_exhausted(),
        SceneError::NestingTooDeep(_) => Message::scene_error_nesting_too_deep(MAX_NESTING_DEPTH),
        SceneError::TooManyLayers(_) => Message::scene_error_too_many_layers(MAX_LAYERS),
        SceneError::DuplicateFilter(_) => Message::scene_error_duplicate_filter(),
        SceneError::DuplicateId(id) => Message::scene_error_duplicate_id(id),
        SceneError::CanvasTooLarge => Message::scene_error_canvas_too_large(MAX_CANVAS_SIDE),
        SceneError::FrameRateTooHigh => Message::scene_error_frame_rate_too_high(MAX_FRAME_RATE),
        SceneError::InvalidVolume => Message::scene_error_invalid_volume(),
        SceneError::InvalidSyncOffset => {
            Message::scene_error_invalid_sync_offset(MAX_SYNC_OFFSET_MS)
        }
        SceneError::InvalidGlide => Message::scene_error_invalid_glide(MAX_GLIDE_MS),
        SceneError::InvalidActivity => {
            Message::scene_error_invalid_linger(rbs_scene::activity::MAX_LINGER_S)
        }
        SceneError::InvalidShowFor => {
            Message::scene_error_invalid_show_for(rbs_scene::MAX_SHOW_FOR_MS)
        }
        SceneError::InvalidShowStyle => Message::scene_error_invalid_show_style(MAX_GLIDE_MS),
        SceneError::InvalidTransition => Message::scene_error_invalid_transition(MAX_GLIDE_MS),
        SceneError::NoOtherActiveScene => Message::scene_error_no_other_active_scene(),
        SceneError::SceneInactive(_) => Message::scene_error_scene_inactive(),
        SceneError::ChromeNotDisplay => Message::item_only_display_source_hide_taskbar(),
        SceneError::SharedLevels(_) => Message::scene_error_shared_levels(),
        SceneError::StingerPlaced(_) => Message::edit_source_stinger_so_scene(),
        SceneError::GroupTooSmall(_) => Message::edit_group_needs_least_two_sources(),
        SceneError::GroupNotContiguous(_) => Message::edit_source_group_moved_away_from(),
        SceneError::GroupScope => Message::edit_sources_two_scenes_one_group(),
        SceneError::ItemAlreadyGrouped(_) => Message::scene_error_item_already_grouped(),
        SceneError::AmbiguousCompanion => Message::scene_error_ambiguous_companion(),
        SceneError::PictureNotPlaced(_) => Message::scene_error_picture_not_placed(),
        SceneError::CompanionExists(_) => Message::scene_error_companion_exists(),
        SceneError::TooManyBuses => Message::scene_error_too_many_buses(MAX_BUSES),
        other => Message::scene_error_other(other),
    }
}

/// A source that could not be made or set.
pub fn source_error(e: &SourceError) -> Message {
    match e {
        SourceError::UnknownType(t) => Message::source_error_unknown_type(t.as_str()),
        SourceError::NoAdapter(_) => Message::source_error_no_adapter(),
        SourceError::AdapterUnavailable(a) => Message::source_error_adapter_unavailable(a),
        SourceError::NoTarget(_) => Message::source_error_no_target(),
        SourceError::InvalidSetting { expected, .. }
            if *expected == rbs_record::MEDIA_NEEDS_PICTURE =>
        {
            Message::source_error_no_picture()
        }
        SourceError::InvalidSetting { expected, .. }
            if *expected == rbs_record::MEDIA_NEEDS_SOUND =>
        {
            Message::source_error_no_sound()
        }
        SourceError::InvalidSetting { expected, .. }
            if *expected == rbs_record::MEDIA_NEEDS_DECODER =>
        {
            Message::source_error_no_decoder()
        }
        SourceError::InvalidSetting { key, expected } => {
            Message::source_error_invalid_setting(*key, *expected)
        }
        SourceError::Capture(e) => Message::source_error_capture(e),
        SourceError::Audio(e) => Message::source_error_audio(e),
        SourceError::Image(why) => Message::source_error_image(why),
        SourceError::Media(why) => Message::source_error_media(why),
        other => Message::source_error_other(other),
    }
}

/// A media source's settings or file refused by its node.
pub fn media_node_error(e: &MediaNodeError) -> Message {
    match e {
        // A sound file added as a media file, or a file with no sound added as a sound
        // file: say which source plays it (ADR-0277 decision 6).
        MediaNodeError::Invalid(why) if *why == rbs_record::MEDIA_NEEDS_PICTURE => {
            Message::source_error_no_picture()
        }
        MediaNodeError::Invalid(why) if *why == rbs_record::MEDIA_NEEDS_SOUND => {
            Message::source_error_no_sound()
        }
        // A codec this build cannot play (ADR-0280 decision 3).
        MediaNodeError::Invalid(why) if *why == rbs_record::MEDIA_NEEDS_DECODER => {
            Message::source_error_no_decoder()
        }
        MediaNodeError::Invalid(why) => Message::source_error_media_settings(*why),
        MediaNodeError::Failed(why) => Message::source_error_media(why),
    }
}

/// A setting value a schema refused.
pub fn param_error(e: &rbs_params::ParamError) -> Message {
    use rbs_params::ParamError as P;
    match e {
        P::UnknownKey(key) => Message::setting_error_unknown_key(key),
        P::WrongKind(key) => Message::setting_error_wrong_kind(key.as_ref()),
        P::OutOfRange(key) => Message::setting_error_out_of_range(key.as_ref()),
        P::UnknownChoice(key) => Message::setting_error_unknown_choice(key.as_ref()),
        P::Unsupported(why) => Message::setting_error_unsupported(*why),
        other => Message::setting_error_other(other),
    }
}

/// An output (recording, stream, camera, replay) that could not start.
pub fn record_error(e: &RecordError) -> Message {
    use rbs_record::{MAX_CHAINS, MAX_CHAINS_PER_CANVAS, MAX_OUTPUTS, MAX_OUTPUTS_PER_CANVAS};
    match e {
        RecordError::UnknownCanvas(_) => Message::output_error_unknown_canvas(),
        RecordError::NoProgram(_) => Message::output_error_no_program(),
        RecordError::CanvasRate(_) => Message::output_error_canvas_rate(),
        RecordError::TooManyCanvases => Message::output_error_too_many_canvases(),
        RecordError::DuplicateCanvas(_) => Message::output_error_duplicate_canvas(),
        RecordError::CanvasBusy(_) => Message::output_error_canvas_busy(),
        // The address can hold a stream key: never in the text.
        RecordError::InvalidUrl(_) => Message::output_error_invalid_url(),
        RecordError::Bind(e) => Message::output_error_bind(e),
        RecordError::Problems(_) => Message::output_error_problems(),
        RecordError::NotBound(_) => Message::output_error_not_ready(),
        RecordError::Source { name, error } => {
            Message::output_error_source(name, source_error(error))
        }
        RecordError::UnsupportedSource(name) => Message::output_error_unsupported_source(name),
        RecordError::NoAdapter { port, tried } => {
            let tried: Vec<String> = tried
                .iter()
                .map(|(id, why)| format!("{id}: {why}"))
                .collect();
            Message::output_error_no_adapter(port, tried.join("; "))
        }
        RecordError::Graph(e) => Message::output_error_graph(e),
        RecordError::Engine(e) => Message::output_error_engine(e),
        RecordError::Start(nodes) => {
            let nodes: Vec<String> = nodes
                .iter()
                .map(|n| format!("{}: {}", n.node, n.reason))
                .collect();
            Message::output_error_start(nodes.join("; "))
        }
        RecordError::TooManyOutputs => {
            Message::output_error_too_many_outputs(MAX_OUTPUTS_PER_CANVAS, MAX_OUTPUTS)
        }
        RecordError::NoEncoderSlot => {
            Message::output_error_no_encoder_slot(MAX_CHAINS_PER_CANVAS, MAX_CHAINS)
        }
        RecordError::OutputFinishing => Message::output_error_output_finishing(),
        RecordError::ReplayArmed => Message::output_error_replay_armed(),
        RecordError::MonitorPlaying => Message::output_error_monitor_playing(),
        RecordError::DeviceSendPlaying => Message::output_error_device_send_playing(),
        RecordError::OutputSize { width, height } => {
            Message::output_error_output_size(width, height)
        }
        RecordError::UnknownBus(name) => Message::output_error_unknown_bus(name),
        RecordError::RepeatedTrack(name) => Message::output_error_repeated_track(name),
        RecordError::TracksUnsupported { allowed } => {
            Message::output_error_tracks_unsupported(allowed)
        }
        RecordError::EmptyOutput => Message::output_error_empty_output(),
        RecordError::DelayNeedsKeyframes => Message::output_error_delay_needs_keyframes(),
        RecordError::IsoRunning => Message::output_error_iso_running(),
        RecordError::Iso(e) => iso_error(e),
        RecordError::SyncMeasure(e) => sync_measure_refused(e),
        other => Message::output_error_other(other),
    }
}

/// A sync offset measurement that could not start.
pub fn sync_measure_refused(e: &SyncMeasureRefused) -> Message {
    match e {
        SyncMeasureRefused::Busy => Message::output_error_sync_busy(),
        SyncMeasureRefused::NotHeard => Message::output_error_sync_not_heard(),
        SyncMeasureRefused::NoPicture => Message::output_error_sync_no_picture(),
        SyncMeasureRefused::NoAudio => Message::output_error_sync_no_audio(),
        other => Message::output_error_other(other),
    }
}

/// A plan of separate files that could not be made.
pub fn iso_error(e: &IsoError) -> Message {
    use rbs_record::{MAX_ISO_AUDIO, MAX_ISO_IMAGES, MAX_ISO_VIDEO};
    match e {
        IsoError::TooManyImages { count } => {
            Message::output_error_iso_too_many_images(count, MAX_ISO_IMAGES)
        }
        IsoError::TooManyVideo { count } => {
            Message::output_error_iso_too_many_video(count, MAX_ISO_VIDEO)
        }
        IsoError::TooManyAudio { count } => {
            Message::output_error_iso_too_many_audio(count, MAX_ISO_AUDIO)
        }
        IsoError::VideoOnAudioOnly { name, .. } => {
            Message::output_error_iso_video_on_audio_only(name)
        }
        IsoError::AudioOnPictureOnly { name, .. } => {
            Message::output_error_iso_audio_on_picture_only(name)
        }
        IsoError::MasterName => Message::output_error_iso_master_name(),
        IsoError::Clock => Message::output_error_iso_clock(),
        IsoError::NotHeard { name, .. } => Message::output_error_iso_not_heard(name),
        IsoError::ImageOnMovingSource { name, .. } => {
            Message::output_error_iso_image_on_moving_source(name)
        }
        IsoError::Manifest => Message::output_error_iso_manifest(),
        IsoError::ImageFolder => Message::output_error_iso_image_folder(),
        IsoError::NoPicture { name, .. } => Message::output_error_iso_no_picture(name),
        other => Message::output_error_iso_other(other),
    }
}

/// A replay clip that could not be written.
pub fn clip_write_error(e: &ClipWriteError) -> Message {
    match e {
        ClipWriteError::Adapter(e) => record_error(e),
        ClipWriteError::Media(e) => Message::output_error_clip_media(e),
        ClipWriteError::Mux(e) => Message::output_error_clip_mux(e),
        ClipWriteError::Transport(e) => Message::output_error_clip_transport(e),
        other => Message::output_error_clip_mux(other),
    }
}

/// An editor project that could not be written.
pub fn project_error(e: &rbs_project::ProjectError) -> Message {
    use rbs_project::ProjectError as P;
    match e {
        P::Incomplete => Message::output_error_project_incomplete(),
        P::MissingTiming(name) => Message::output_error_project_missing_timing(name),
        P::NoMaster => Message::output_error_project_no_master(),
        P::MissingMaster => Message::output_error_project_missing_master(),
        P::NoPicture => Message::output_error_project_no_picture(),
        P::UnknownRole(role) => Message::output_error_project_unknown_role(role),
        P::UnsupportedRate(rate) => Message::output_error_project_unsupported_rate(rate),
        P::NotAbsolute => Message::output_error_project_not_absolute(),
        P::MissingFile(name) => Message::output_error_project_missing_file(name),
        P::Manifest(e) => Message::output_error_project_manifest(e),
        P::Io(kind) => Message::output_error_project_io(kind),
        other => Message::output_error_project_other(other),
    }
}

/// A file that could not be opened, read or written.
pub fn io_error(e: &io::Error) -> Message {
    match e.kind() {
        io::ErrorKind::NotFound => Message::output_error_file_not_found(),
        io::ErrorKind::PermissionDenied => Message::output_error_file_permission(),
        io::ErrorKind::StorageFull => Message::output_error_disk_full(),
        _ => Message::output_error_file(e),
    }
}

/// What recording protection says (ADR-0090), from its numbers; `text` is the
/// guard's English, used only for a kind this host does not know yet.
pub fn protection_alert(why: &rbs_record::protection::AlertWhy, text: &str) -> Message {
    use rbs_record::protection::AlertWhy as W;
    match *why {
        W::DiskUnreadable => Message::recording_protection_disk_unreadable(),
        W::DiskMinutesLeft { minutes } => Message::recording_protection_disk_minutes_left(minutes),
        W::DiskStopsIn { minutes } => Message::recording_protection_disk_stops_in(minutes),
        W::DiskFullIn { minutes } => Message::recording_protection_disk_full_in(minutes),
        W::DiskStopped { free_bytes } => Message::recording_protection_disk_stopped(free_bytes),
        W::DiskAlmostFull { free_bytes } => {
            Message::recording_protection_disk_almost_full(free_bytes)
        }
        W::StreamLosingFrames => Message::recording_protection_stream_losing_frames(),
        W::RecordingLosingFrames => Message::recording_protection_recording_losing_frames(),
        W::RenderLate => Message::recording_protection_render_late(),
        W::AudioLate => Message::recording_protection_audio_late(),
        W::MemoryLow { available_bytes } => {
            Message::recording_protection_memory_low(available_bytes)
        }
        _ => Message::recording_protection_other(text),
    }
}

/// User data (settings, profiles, collections) that could not be read or written.
pub fn data_error(e: &rbs_user_data::DataError) -> Message {
    use rbs_user_data::DataError as D;
    match e {
        D::Io(e) => io_error(e),
        D::Syntax(why) => Message::setting_error_file_syntax(why),
        D::NoVersion => Message::setting_error_file_no_version(),
        D::WrongKind { found, expected } => {
            Message::setting_error_file_wrong_kind(found, *expected)
        }
        D::Newer { found, supported } => Message::setting_error_file_newer(found, supported),
        D::Invalid(why) => Message::setting_error_file_invalid(why),
        D::BadName(name) => Message::setting_error_bad_name(name),
        D::NameTaken(name) => Message::setting_error_name_taken(name),
        D::NotFound(id) => Message::setting_error_not_found(id),
        other => Message::setting_error_file_other(other),
    }
}

/// A settings file that could not be used, so its defaults are: `why` says why.
pub fn file_note(path: &std::path::Path, why: Message) -> Message {
    Message::setting_error_file_defaults(&path.display(), why)
}

/// A settings file that could not be read.
pub fn file_note_io(path: &std::path::Path, e: &io::Error) -> Message {
    file_note(path, io_error(e))
}

/// A settings file that is not valid TOML.
pub fn file_note_syntax(path: &std::path::Path, e: &impl std::fmt::Display) -> Message {
    file_note(path, Message::setting_error_file_syntax(e))
}

/// The recording's manifest that could not be written.
pub fn manifest_write_error(e: &rbs_manifest::WriteError) -> Message {
    Message::output_error_manifest(e)
}

#[cfg(test)]
mod tests;
