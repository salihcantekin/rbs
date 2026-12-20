//! Sentences of small studio window parts.

messages! {
    /// Sm use name.
    app_sm_use_name = "app-studio-misc.use-name": "Use {name}", name: Name;
    /// Sm use font.
    app_sm_use_font = "app-studio-misc.use-font": "Use this font";
    /// Sm add name.
    app_sm_add_name = "app-studio-misc.add-name": "Add {name}", name: Name;
    /// Sm add what.
    app_sm_add_what = "app-studio-misc.add-what": "Add {what}", what: Detail;
    /// Sm add source.
    app_sm_add_source = "app-studio-misc.add-source": "Add source";
    /// Sm left out.
    app_sm_left_out = "app-studio-misc.left-out": "Recording. {n} separate video file was left out: this computer cannot record that many at once. Test this computer in Settings › Recording measures what it can take." / "Recording. {n} separate video files were left out: this computer cannot record that many at once. Test this computer in Settings › Recording measures what it can take.", n: Count;
    /// Sm video encoder.
    app_sm_video_encoder = "app-studio-misc.video-encoder": "Video encoder: {name}", name: Detail;
    /// Sm recording not started.
    app_sm_recording_not_started = "app-studio-misc.recording-not-started": "The recording did not start: {why}", why: Message;
    /// Sm system default named.
    app_sm_system_default_named = "app-studio-misc.system-default-named": "System default ({name})", name: Name;
    /// Sm system default.
    app_sm_system_default = "app-studio-misc.system-default": "System default";
    /// Sm trying again.
    app_sm_trying_again = "app-studio-misc.trying-again": "{e} Trying again.", e: Detail;
    /// Sm playing.
    app_sm_playing = "app-studio-misc.playing": "Playing · {latency}", latency: Detail;
    /// Sm track n.
    app_sm_track_n = "app-studio-misc.track-n": "Track {n}", n: Int;
    /// Sm separate not saved.
    app_sm_separate_not_saved = "app-studio-misc.separate-not-saved": "The Separate files choice was not saved: {why}", why: Detail;
    /// Sm output not saved.
    app_sm_output_not_saved = "app-studio-misc.output-not-saved": "The output choice was not saved: {why}", why: Detail;
    /// Sm remote unused.
    app_sm_remote_unused = "app-studio-misc.remote-unused": "The saved remote control settings were not used, so remote control is off: {why}", why: Detail;
    /// Sm pictures.
    app_sm_pictures = "app-studio-misc.pictures": "{n} picture" / "{n} pictures", n: Count;
    /// Sm default named.
    app_sm_default_named = "app-studio-misc.default-named": "Default ({name})", name: Detail;
    /// A missing transition kind in words, as the transition Selects show it (their
    /// placeholder in `main_window.slint` says the same): no kind is chosen, and
    /// choosing any, Cut included, replaces the missing one (ADR-0221 decision 12).
    app_sm_missing_kind = "app-studio-misc.missing-kind": "Not installed, plays as a Cut";
    /// Sm choose font.
    app_sm_choose_font = "app-studio-misc.choose-font": "Choose a font";
    /// Sm warn kbps.
    app_sm_warn_kbps = "app-studio-misc.warn-kbps": "{service}: {kbps} kbit/s is above the {max} kbit/s {service} accepts.", service: Name, kbps: Int, max: Int;
    /// Sm warn keyframe.
    app_sm_warn_keyframe = "app-studio-misc.warn-keyframe": "{service}: a keyframe every {s} s is longer than the {max} s {service} accepts.", service: Name, s: Int, max: Int;
    /// Sm scenes unread.
    app_sm_scenes_unread = "app-studio-misc.scenes-unread": "the scenes could not be read: {e}", e: Detail;
    /// Sm import what.
    app_sm_import_what = "app-studio-misc.import-what": "Import {what}", what: Message;
    /// Sm export name.
    app_sm_export_name = "app-studio-misc.export-name": "Export {name}", name: Name;
    /// Sm import theme.
    app_sm_import_theme = "app-studio-misc.import-theme": "Import theme";
    /// Sm add family.
    app_sm_add_family = "app-studio-misc.add-family": "Add {family}", family: Name;
    /// Sm add font.
    app_sm_add_font = "app-studio-misc.add-font": "Add this font";
    /// Sm collection not deleted.
    app_sm_collection_not_deleted = "app-studio-misc.collection-not-deleted": "The scene collection was not deleted: {e}", e: Detail;
    /// Sm collection not named.
    app_sm_collection_not_named = "app-studio-misc.collection-not-named": "The new scene collection could not be named {name}: {e}", name: Name, e: Detail;
}
