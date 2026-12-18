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
    /// Vc reason noise audible.
    app_vc_reason_noise_audible = "app-voice-check.reason-noise-audible": "The background noise can be heard behind your voice.";
    /// Vc reason noise requested.
    app_vc_reason_noise_requested = "app-voice-check.reason-noise-requested": "You asked for noise removal.";
    /// Vc reason quiet room.
    app_vc_reason_quiet_room = "app-voice-check.reason-quiet-room": "The room is quiet enough without it.";
    /// Vc reason noise off.
    app_vc_reason_noise_off = "app-voice-check.reason-noise-off": "You turned noise removal off.";
    /// Vc reason rate.
    app_vc_reason_rate = "app-voice-check.reason-rate": "It works only at 48 kHz.";
    /// Vc reason low cut.
    app_vc_reason_low_cut = "app-voice-check.reason-low-cut": "Cuts rumble below the voice.";
    /// Vc reason rumble.
    app_vc_reason_rumble = "app-voice-check.reason-rumble": "Low rumble was heard, so it cuts a little higher.";
    /// Vc reason to target.
    app_vc_reason_to_target = "app-voice-check.reason-to-target": "Brings your voice to the loudness goal.";
    /// Vc reason compress natural.
    app_vc_reason_compress_natural = "app-voice-check.reason-compress-natural": "Evens out the loudest words, gently.";
    /// Vc reason compress even.
    app_vc_reason_compress_even = "app-voice-check.reason-compress-even": "Keeps quiet and loud words close together.";
    /// Vc reason key cleared.
    app_vc_reason_key_cleared = "app-voice-check.reason-key-cleared": "Its sidechain is cleared: it follows your voice.";
    /// Vc reason peak limit.
    app_vc_reason_peak_limit = "app-voice-check.reason-peak-limit": "Keeps peaks under the true-peak limit.";
    /// Vc fail no sound.
    app_vc_fail_no_sound = "app-voice-check.fail-no-sound": "No sound came from the microphone. Check that it is plugged in and allowed.";
    /// Vc fail no speech.
    app_vc_fail_no_speech = "app-voice-check.fail-no-speech": "No voice was heard above the room. Speak closer to the microphone and check again.";
    /// Vc fail source changed.
    app_vc_fail_source_changed = "app-voice-check.fail-source-changed": "The microphone changed during the check.";
    /// Vc fail restarted.
    app_vc_fail_restarted = "app-voice-check.fail-restarted": "The studio restarted during the check.";
    /// Vc fail other.
    app_vc_fail_other = "app-voice-check.fail-other": "The check could not be finished.";
    /// Vc opening.
    app_vc_opening = "app-voice-check.opening": "Opening the microphone…";
    /// Vc analysing.
    app_vc_analysing = "app-voice-check.analysing": "Working out the suggestion…";
    /// Vc noise heard.
    app_vc_noise_heard = "app-voice-check.noise-heard": "Heard behind your voice.";
    /// Vc noise silence.
    app_vc_noise_silence = "app-voice-check.noise-silence": "The microphone sent silence: it may gate itself.";
    /// Vc noise quiet.
    app_vc_noise_quiet = "app-voice-check.noise-quiet": "Too quiet to hear.";
    /// Vc label voice.
    app_vc_label_voice = "app-voice-check.label-voice": "Your voice";
    /// Vc detail voice.
    app_vc_detail_voice = "app-voice-check.detail-voice": "Its loudness while you read, before any filter.";
    /// Vc label noise.
    app_vc_label_noise = "app-voice-check.label-noise": "Room noise";
    /// Vc value silent.
    app_vc_value_silent = "app-voice-check.value-silent": "Silent";
    /// Vc label peak.
    app_vc_label_peak = "app-voice-check.label-peak": "Loudest peak";
    /// Vc label clipped.
    app_vc_label_clipped = "app-voice-check.label-clipped": "Clipped samples";
    /// Vc detail clipped.
    app_vc_detail_clipped = "app-voice-check.detail-clipped": "The microphone's input was too high at times.";
    /// Vc value off.
    app_vc_value_off = "app-voice-check.value-off": "Turned off";
    /// Vc advice raise.
    app_vc_advice_raise = "app-voice-check.advice-raise": "Your microphone is very quiet. Raise its input level in the system or on the interface, then check again.";
    /// Vc advice lower.
    app_vc_advice_lower = "app-voice-check.advice-lower": "Your microphone clipped. Lower its input level in the system or on the interface, then check again.";
    /// Vc advice fader.
    app_vc_advice_fader = "app-voice-check.advice-fader": "The microphone's fader is not at 0 dB, so the program will be quieter than predicted.";
    /// Vc applied.
    app_vc_applied = "app-voice-check.applied": "Applied as one step. Undo brings the old filters back.";
}
