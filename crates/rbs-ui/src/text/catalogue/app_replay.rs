//! Sentences of the Replay page.

messages! {
    /// Rp armed start.
    app_rp_armed_start = "app-replay.armed-start": "Armed. Starting to keep the past.";
    /// Rp holds.
    app_rp_holds = "app-replay.holds": "Holds the last {time}", time: Detail;
    /// Rp holds memory.
    app_rp_holds_memory = "app-replay.holds-memory": "Holds the last {time}, limit: memory", time: Detail;
    /// Rp not armed.
    app_rp_not_armed = "app-replay.not-armed": "Not armed. Nothing is kept.";
    /// Rp starting.
    app_rp_starting = "app-replay.starting": "The studio is starting.";
    /// Rp estimate.
    app_rp_estimate = "app-replay.estimate": "About {size} for {length} at your recording's bit rate; the limit caps it.", size: Detail, length: Detail;
    /// Rp not saved.
    app_rp_not_saved = "app-replay.not-saved": "The settings were not saved: {e}", e: Detail;
    /// Rp clip saved.
    app_rp_clip_saved = "app-replay.clip-saved": "Clip saved: {name}", name: Name;
    /// Rp gib.
    app_rp_gib = "app-replay.gib": "{n} GiB", n: Detail;
    /// Rp mib.
    app_rp_mib = "app-replay.mib": "{n} MiB", n: Int;
}
