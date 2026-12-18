//! The folding Settings cards (ADR-0078), split out of `main.rs` for its size.

/// Every folding Settings card (ADR-0078), for "Collapse all"; a test checks it with `ui/*.slint`.
pub(crate) const SETTINGS_SECTIONS: [&str; 53] = [
    "settings.add-ons.list",
    "settings.advanced.logging",
    "settings.advanced.ndi",
    "settings.advanced.second-copy",
    "settings.advanced.report",
    "settings.ai-tools.access",
    "settings.ai-tools.actions",
    "settings.ai-tools.connect",
    "settings.ai-tools.status",
    "settings.automation.rules",
    "settings.appearance.theme-in-use",
    "settings.audio.monitor",
    "settings.audio.silence",
    "settings.audio.loudness",
    "settings.audio.voice-check",
    "settings.audio.device-send",
    "settings.appearance.themes",
    "settings.general.toolbar",
    "settings.general.capture",
    "settings.general.experience",
    "settings.general.closing",
    "settings.general.glide",
    "settings.general.import",
    "settings.general.problems",
    "settings.general.studio",
    "settings.permissions.devices",
    "settings.permissions.holder",
    "settings.recording.files",
    "settings.recording.separate",
    "settings.recording.markers",
    "settings.recording.encoding",
    "settings.recording.replay",
    "settings.recording.cursor",
    "settings.recording.test",
    "settings.remote.access-tokens",
    "settings.guests.add",
    "settings.guests.host-sound",
    "settings.guests.pairing",
    "settings.guests.share",
    "settings.remote.other-computers",
    "settings.remote.this-computer",
    "settings.sources.add-global",
    "settings.sources.global-sources",
    "settings.stream.connection",
    "settings.stream.delay",
    "settings.stream.destinations",
    "settings.stream.encoding",
    "settings.stream.while-live",
    "settings.vcam.camera",
    "settings.vcam.picture",
    "settings.vcam.removal",
    "settings.vcam.sending",
    "settings.video.canvas",
];

#[cfg(test)]
mod tests {
    use super::SETTINGS_SECTIONS;

    /// "Collapse all" works from a Rust list: it names every Settings card (ADR-0078).
    #[test]
    fn settings_sections_list_matches_the_cards_in_the_ui_files() {
        let mut found = Vec::new();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("ui dir: {e}")) {
            let path = entry.unwrap_or_else(|e| panic!("ui entry: {e}")).path();
            if path.extension().is_none_or(|e| e != "slint") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            for line in text.lines() {
                if let Some(id) = line.trim().strip_prefix("id: \"settings.") {
                    found.push(format!("settings.{}", id.trim_end_matches("\";")));
                }
            }
        }
        found.sort();
        let mut listed: Vec<String> = SETTINGS_SECTIONS.iter().map(|s| (*s).to_owned()).collect();
        listed.sort();
        assert_eq!(found, listed);
    }
}
