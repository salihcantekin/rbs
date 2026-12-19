//! Sentences of studio notes (silence, AI tools, remote control, recording).

messages! {
    /// Sn master muted.
    app_sn_master_muted = "app-studio-notes.master-muted": "The master is muted.";
    /// Sn no sound source.
    app_sn_no_sound_source = "app-studio-notes.no-sound-source": "No sound source is in this scene.";
    /// Sn are muted.
    app_sn_are_muted = "app-studio-notes.are-muted": "{names} are muted.", names: Detail;
    /// Sn none heard.
    app_sn_none_heard = "app-studio-notes.none-heard": "None of the {n} sound sources in this scene is heard.", n: Int;
    /// Sn deactivated.
    app_sn_deactivated = "app-studio-notes.deactivated": "{name} is deactivated.", name: Name;
    /// Sn unavailable.
    app_sn_unavailable = "app-studio-notes.unavailable": "{name}: {why}.", name: Name, why: Detail;
    /// Sn hidden.
    app_sn_hidden = "app-studio-notes.hidden": "{name} is hidden in this scene.", name: Name;
    /// Sn muted.
    app_sn_muted = "app-studio-notes.muted": "{name} is muted.", name: Name;
    /// Sn not running.
    app_sn_not_running = "app-studio-notes.not-running": "{name} is not running.", name: Name;
    /// Sn ai not started.
    app_sn_ai_not_started = "app-studio-notes.ai-not-started": "AI tools did not start: {why}", why: Detail;
    /// Sn ai renamed.
    app_sn_ai_renamed = "app-studio-notes.ai-renamed": "Your access token named \"AI tools\" is now named \"{name}\". Its app reconnects by itself.", name: Name;
    /// Sn ai other kind.
    app_sn_ai_other_kind = "app-studio-notes.ai-other-kind": "The token file held a remote control token. RBS put an AI tools token there instead; the remote control token still works.";
    /// Sn ai settings unusable.
    app_sn_ai_settings_unusable = "app-studio-notes.ai-settings-unusable": "The AI tools settings cannot be used: {why}", why: Detail;
    /// Sn ai settings not saved.
    app_sn_ai_settings_not_saved = "app-studio-notes.ai-settings-not-saved": "The AI tools settings could not be saved: {e}", e: Detail;
    /// Sn ai none connected.
    app_sn_ai_none_connected = "app-studio-notes.ai-none-connected": "Started. No AI tool is connected yet.";
    /// Sn ai connected.
    app_sn_ai_connected = "app-studio-notes.ai-connected": "Started. {n} AI tool connected." / "Started. {n} AI tools connected.", n: Count;
    /// Sn ai no self.
    app_sn_ai_no_self = "app-studio-notes.ai-no-self": "RBS cannot find itself ({e}).", e: Detail;
    /// Sn cert own.
    app_sn_cert_own = "app-studio-notes.cert-own": "Your own certificate, {path}.", path: Path;
    /// Sn cert new.
    app_sn_cert_new = "app-studio-notes.cert-new": "Made by RBS just now.";
    /// Sn cert renewed.
    app_sn_cert_renewed = "app-studio-notes.cert-renewed": "Made by RBS. The certificate was renewed, so its fingerprint changed; the key pin did not.";
    /// Sn cert made.
    app_sn_cert_made = "app-studio-notes.cert-made": "Made by RBS.";
    /// Sn cert note.
    app_sn_cert_note = "app-studio-notes.cert-note": "{note} For apps that can only compare the certificate itself: it changes when the certificate is renewed, so prefer the key pin.", note: Message;
    /// Sn files unused.
    app_sn_files_unused = "app-studio-notes.files-unused": "These files were not used: {why}. Pick other files, or use Made by RBS.", why: Detail;
    /// Sn no new key.
    app_sn_no_new_key = "app-studio-notes.no-new-key": "No new key was made: {why}. Try again.", why: Detail;
    /// Sn port unused.
    app_sn_port_unused = "app-studio-notes.port-unused": "Port \"{port}\" was not used. {why}", port: Detail, why: Detail;
    /// Sn token made not kept.
    app_sn_token_made_not_kept = "app-studio-notes.token-made-not-kept": "The access token was made, but it could not be kept in {place}: {e}.", place: Detail, e: Detail;
    /// Sn remote not saved.
    app_sn_remote_not_saved = "app-studio-notes.remote-not-saved": "The remote control settings could not be saved: {e}", e: Detail;
    /// Sn token back not kept.
    app_sn_token_back_not_kept = "app-studio-notes.token-back-not-kept": "The token is back, but it could not be kept for copying: {e}", e: Detail;
    /// Sn token on clipboard.
    app_sn_token_on_clipboard = "app-studio-notes.token-on-clipboard": "The access token of {name} is on the clipboard.", name: Name;
    /// Sn token not copyable.
    app_sn_token_not_copyable = "app-studio-notes.token-not-copyable": "{name} cannot be copied: it was made before copying existed, or by rbs-cli. Make a new token for the app.", name: Name;
    /// Sn token unreadable.
    app_sn_token_unreadable = "app-studio-notes.token-unreadable": "{name} could not be read from the credential store: {e}", name: Name, e: Detail;
    /// Sn studio stopped.
    app_sn_studio_stopped = "app-studio-notes.studio-stopped": "The studio stopped: {why}", why: Detail;
    /// Sn recording stopped.
    app_sn_recording_stopped = "app-studio-notes.recording-stopped": "The recording stopped: {why}. What was recorded is in {path}.", why: Message, path: Path;
    /// Sn stream stopped.
    app_sn_stream_stopped = "app-studio-notes.stream-stopped": "The stream stopped: {why}", why: Detail;
    /// Sn saved.
    app_sn_saved = "app-studio-notes.saved": "Saved {path}", path: Path;
    /// Sn saved dropped.
    app_sn_saved_dropped = "app-studio-notes.saved-dropped": "Saved {path} ({dropped} of {frames} frames dropped)", path: Path, dropped: Int, frames: Int;
    /// Sn camera placed again.
    app_sn_camera_placed_again = "app-studio-notes.camera-placed-again": "{name} already uses this camera, so it was added to the scene again.", name: Name;
}
