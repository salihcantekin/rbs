//! Sentences of Settings pages (shortcuts, appearance, AI tools, OBS import, advanced).

messages! {
    /// Sc refused.
    app_sc_refused = "app-pages.sc-refused": "{why}.", why: Detail;
    /// Sc unusable.
    app_sc_unusable = "app-pages.sc-unusable": "{why}. Pick the keys below instead.", why: Detail;
    /// Sc already.
    app_sc_already = "app-pages.sc-already": "{label} is already a shortcut of this command.", label: Detail;
    /// Sc used by.
    app_sc_used_by = "app-pages.sc-used-by": "{label} is used by {command}. Replace moves it here.", label: Detail, command: Detail;
    /// Sc file unread.
    app_sc_file_unread = "app-pages.sc-file-unread": "The shortcuts file could not be read ({e}); the default shortcuts are used until you change one.", e: Detail;
    /// Sc not saved.
    app_sc_not_saved = "app-pages.sc-not-saved": "The shortcuts could not be saved ({why}); they apply until RBS quits.", why: Detail;
    /// Sc title param.
    app_sc_title_param = "app-pages.sc-title-param": "{title}: {param}", title: Detail, param: Detail;
    /// Sc chord problem.
    app_sc_chord_problem = "app-pages.sc-chord-problem": "{chord}: {why}", chord: Detail, why: Detail;
    /// Ap imported.
    app_ap_imported = "app-pages.ap-imported": "Imported \"{name}\". It has {n} colour warning. Open it to see them." / "Imported \"{name}\". It has {n} colour warnings. Open it to see them.", name: Name, n: Count;
    /// Ap imported live.
    app_ap_imported_live = "app-pages.ap-imported-live": "Imported \"{name}\". It has {n} colour warning, {live} about the Live colour, which can hide whether you are live. Open it to see them." / "Imported \"{name}\". It has {n} colour warnings, {live} about the Live colour, which can hide whether you are live. Open it to see them.", name: Name, n: Count, live: Int;
    /// Ap copy n.
    app_ap_copy_n = "app-pages.ap-copy-n": "{name} copy {n}", name: Name, n: Int;
    /// Ap contrast.
    app_ap_contrast = "app-pages.ap-contrast": "contrast {ratio}, needs {need}", ratio: Detail, need: Detail;
    /// Ap live badge hard.
    app_ap_live_badge_hard = "app-pages.ap-live-badge-hard": "The Live badge is hard to see on this colour ({detail}). Pick a lighter or darker colour.", detail: Detail;
    /// Ap hard on.
    app_ap_hard_on = "app-pages.ap-hard-on": "Hard to read on {bg} ({detail}). Pick a lighter or darker colour.", bg: Detail, detail: Detail;
    /// Ap is hard on.
    app_ap_is_hard_on = "app-pages.ap-is-hard-on": "{fg} is hard to read on this colour ({detail}). Pick a lighter or darker colour.", fg: Detail, detail: Detail;
    /// Ap and more.
    app_ap_and_more = "app-pages.ap-and-more": "And {n} more.", n: Int;
    /// At sandboxed.
    app_at_sandboxed = "app-pages.at-sandboxed": "RBS runs as {kind}, so AI tools cannot start rbs-mcp from it. Install RBS from the download on GitHub to connect AI tools.", kind: Detail;
    /// At not built.
    app_at_not_built = "app-pages.at-not-built": "rbs-mcp is not built yet ({path}). In the RBS source folder run: cargo build -p rbs-mcp", path: Path;
    /// At not next.
    app_at_not_next = "app-pages.at-not-next": "rbs-mcp is not next to RBS ({path}). Reinstall RBS to connect AI tools.", path: Path;
    /// At merge.
    app_at_merge = "app-pages.at-merge": "If it lists other servers, add only \"rbs\" under {servers}. Copy again after moving RBS.", servers: Detail;
    /// At again.
    app_at_again = "app-pages.at-again": "Copy it again after moving RBS.";
    /// Oi key place.
    app_oi_key_place = "app-pages.oi-key-place": "Kept in {place}", place: Detail;
    /// Oi reason hint.
    app_oi_reason_hint = "app-pages.oi-reason-hint": "{reason} {hint}", reason: Detail, hint: Detail;
    /// Oi profile unread.
    app_oi_profile_unread = "app-pages.oi-profile-unread": "The profile {name} could not be read: {e}", name: Name, e: Detail;
    /// Oi all.
    app_oi_all = "app-pages.oi-all": "All {n}", n: Int;
    /// Oi some.
    app_oi_some = "app-pages.oi-some": "{on} of {n}", on: Int, n: Int;
    /// Oi nothing.
    app_oi_nothing = "app-pages.oi-nothing": "Nothing was imported: {e}", e: Detail;
    /// Oi done.
    app_oi_done = "app-pages.oi-done": "Done. {name} is a new scene collection. Switch to them in the Scene collection and Output profile menus.", name: Name;
    /// Oi done profile.
    app_oi_done_profile = "app-pages.oi-done-profile": "Done. {name} is a new scene collection and {profile} a new output profile. Switch to them in the Scene collection and Output profile menus.", name: Name, profile: Name;
    /// Oi hotkeys.
    app_oi_hotkeys = "app-pages.oi-hotkeys": " {n} hotkey was added." / " {n} hotkeys were added.", n: Count;
    /// Ad could not open.
    app_ad_could_not_open = "app-pages.ad-could-not-open": "RBS could not open {url}", url: Detail;
    /// Ad logs not saved.
    app_ad_logs_not_saved = "app-pages.ad-logs-not-saved": "The logs were not saved: {e}", e: Detail;
    /// Ad logs saved.
    app_ad_logs_saved = "app-pages.ad-logs-saved": "Saved {n} files in {path}.", n: Int, path: Path;
}
