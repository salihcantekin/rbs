//! Sentences of small app parts (remote certificate, theme notes, encoder form, samples, projector, screenshots).

messages! {
    /// Na cert unusable.
    app_na_cert_unusable = "app-misc.na-cert-unusable": "your certificate cannot be used: {why}", why: Detail;
    /// Na key missing.
    app_na_key_missing = "app-misc.na-key-missing": "the key RBS made for access from other computers is missing from {path}. Make a new key; every app on another computer must then check the new key pin", path: Path;
    /// Na stored unusable.
    app_na_stored_unusable = "app-misc.na-stored-unusable": "the stored key and certificate cannot be used ({why}). Make a new key; every app on another computer must then check the new key pin", why: Detail;
    /// Na key not saved.
    app_na_key_not_saved = "app-misc.na-key-not-saved": "the key and certificate could not be saved: {e}", e: Detail;
    /// Na settings not saved.
    app_na_settings_not_saved = "app-misc.na-settings-not-saved": "the remote control settings could not be saved: {e}", e: Detail;
    /// Lk appearance unread.
    app_lk_appearance_unread = "app-misc.lk-appearance-unread": "The appearance settings cannot be read: {e}", e: Detail;
    /// Lk theme unused.
    app_lk_theme_unused = "app-misc.lk-theme-unused": "The theme \"{name}\" is not used: {problems}.", name: Name, problems: Detail;
    /// Lk theme unread.
    app_lk_theme_unread = "app-misc.lk-theme-unread": "The theme \"{name}\" cannot be read: {e}.", name: Name, e: Detail;
    /// Lk built in instead.
    app_lk_built_in_instead = "app-misc.lk-built-in-instead": "{why} The built-in {base} theme is used instead.", why: Detail, base: Detail;
    /// Ef auto peak.
    app_ef_auto_peak = "app-misc.ef-auto-peak": "Automatic ({kbps} kbit/s, 1.5 x the target bitrate)", kbps: Int;
    /// Ef b frames.
    app_ef_b_frames = "app-misc.ef-b-frames": "{n} (this encoder uses {most})", n: Int, most: Int;
    /// Bg note format.
    app_bg_note_format = "app-misc.bg-note-format": "{path}: format version {version} is not supported", path: Path, version: Int;
    /// Sh screenshot saved.
    app_sh_screenshot_saved = "app-misc.sh-screenshot-saved": "Screenshot saved: {name}", name: Name;
    /// Sh cursor started.
    app_sh_cursor_started = "app-misc.sh-cursor-started": "Making the cursor layer of {file}", file: Name;
    /// Sh cursor saved.
    app_sh_cursor_saved = "app-misc.sh-cursor-saved": "Cursor layer saved: {name}", name: Name;
    /// Si there.
    app_si_there = "app-misc.si-there": " {n} was already there." / " {n} were already there.", n: Count;
    /// Si added.
    app_si_added = "app-misc.si-added": "Added {ok} sample scenes and profiles.{there}", ok: Int, there: Detail;
    /// Si added failed.
    app_si_added_failed = "app-misc.si-added-failed": "Added {ok} sample scenes and profiles; {failed} could not be added.", ok: Int, failed: Int;
    /// Pj program.
    app_pj_program = "app-misc.pj-program": "{prefix} – Program", prefix: Detail;
    /// Pj vertical.
    app_pj_vertical = "app-misc.pj-vertical": "{prefix} – Vertical", prefix: Detail;
    /// Pj host view.
    app_pj_host_view = "app-misc.pj-host-view": "Host view – RBS";
}
