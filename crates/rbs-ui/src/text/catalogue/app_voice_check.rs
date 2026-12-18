//! Sentences of the Voice check.

messages! {
    /// Vc up to.
    app_vc_up_to = "app-voice-check.up-to": "Up to {db} dB", db: Detail;
    /// Vc up to pauses.
    app_vc_up_to_pauses = "app-voice-check.up-to-pauses": "Up to {db} dB, quiet pauses", db: Detail;
    /// Vc low cut.
    app_vc_low_cut = "app-voice-check.low-cut": "Low cut {hz} Hz", hz: Detail;
    /// Vc ratio.
    app_vc_ratio = "app-voice-check.ratio": "{ratio}:1 above {threshold}", ratio: Detail, threshold: Detail;
    /// Vc ceiling.
    app_vc_ceiling = "app-voice-check.ceiling": "Ceiling {level}", level: Detail;
    /// Vc as card.
    app_vc_as_card = "app-voice-check.as-card": "As the Loudness card ({level})", level: Detail;
    /// Vc stay quiet.
    app_vc_stay_quiet = "app-voice-check.stay-quiet": "Stay quiet… {percent} %", percent: Int;
    /// Vc read aloud.
    app_vc_read_aloud = "app-voice-check.read-aloud": "Read the text aloud… {percent} %", percent: Int;
    /// Vc predicted.
    app_vc_predicted = "app-voice-check.predicted": "Your voice ends up at about {lufs}, its loudest peak at about {peak}. One step you can undo.", lufs: Detail, peak: Detail;
}
