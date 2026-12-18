//! Sentences of the main window host (rbs-app main).

messages! {
    /// Setting not saved.
    app_setting_not_saved = "app-main.setting-not-saved": "The setting was not saved: {e}", e: Detail;
    /// What profile.
    app_what_profile = "app-main.what-profile": "output profile";
    /// What collection.
    app_what_collection = "app-main.what-collection": "scene collection";
    /// Entry new.
    app_entry_new = "app-main.entry-new": "New {what}", what: Message;
    /// Entry duplicate.
    app_entry_duplicate = "app-main.entry-duplicate": "Duplicate {what}", what: Message;
    /// Entry copy.
    app_entry_copy = "app-main.entry-copy": "{name} copy", name: Name;
    /// Entry rename.
    app_entry_rename = "app-main.entry-rename": "Rename {what}", what: Message;
    /// Entry delete.
    app_entry_delete = "app-main.entry-delete": "Delete {name}?", name: Name;
    /// Output not connected.
    app_output_not_connected = "app-main.output-not-connected": "{host} not connected", host: Name;
    /// Tray live.
    app_tray_live = "app-main.tray-live": "Live on {host}, {clock}", host: Name, clock: Detail;
    /// Tray recording audio.
    app_tray_recording_audio = "app-main.tray-recording-audio": "Recording audio, {clock}", clock: Detail;
    /// Tray recording.
    app_tray_recording = "app-main.tray-recording": "Recording, {clock}", clock: Detail;
    /// Tray not live.
    app_tray_not_live = "app-main.tray-not-live": "Not live";
    /// Tray problem.
    app_tray_problem = "app-main.tray-problem": " - a problem needs your attention";
    /// Tray tooltip.
    app_tray_tooltip = "app-main.tray-tooltip": "RBS: {status}", status: Detail;
    /// Crash unfinished.
    app_crash_unfinished = "app-main.crash-unfinished": "RBS did not finish closing last time. The last recording may be cut short; a Matroska recording stays playable up to that moment.";
    /// Crash unclean.
    app_crash_unclean = "app-main.crash-unclean": "RBS closed unexpectedly last time. Your scenes were kept as last saved, and a Matroska recording stays playable up to that moment.";
    /// Crash report.
    app_crash_report = "app-main.crash-report": "{notice} A report was saved at {path} (it may contain file names).", notice: Message, path: Path;
    /// Appearance not reset.
    app_appearance_not_reset = "app-main.appearance-not-reset": "The appearance could not be reset: {why}", why: Detail;
}
