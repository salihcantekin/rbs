//! Audio.

messages! {
    #[doc = "The loudness meter is off; turn it on first."]
    audio_loudness_meter_off_turn_first = "audio.loudness-meter-off-turn-first": "The loudness meter is off; turn it on first.";
    #[doc = "The monitor volume must be between 0 and 1."]
    audio_monitor_volume_must_between_0 = "audio.monitor-volume-must-between-0": "The monitor volume must be between 0 and 1.";
    #[doc = "There is no playback device {d}."]
    audio_there_playback_device = "audio.there-playback-device": "There is no playback device {d}.", d: Detail;
    #[doc = "There is no source {id}."]
    audio_there_source = "audio.there-source": "There is no source {id}.", id: Detail;
    #[doc = "Cannot measure loudness: {e}"]
    audio_measure_loudness = "audio.measure-loudness": "Cannot measure loudness: {e}", e: Detail;
    #[doc = "The loudness settings were not saved: {e}"]
    audio_loudness_settings_were_saved = "audio.loudness-settings-were-saved": "The loudness settings were not saved: {e}", e: Detail;
    #[doc = "The monitor settings were not saved: {e}"]
    audio_monitor_settings_were_saved = "audio.monitor-settings-were-saved": "The monitor settings were not saved: {e}", e: Detail;
    #[doc = "The target must be from {min} to {max} LUFS."]
    audio_loudness_target_range = "audio.loudness-target-range": "The target must be from {min} to {max} LUFS.", min: Detail, max: Detail;
    #[doc = "The true-peak limit must be from {min} to {max} dBTP."]
    audio_true_peak_limit_range = "audio.true-peak-limit-range": "The true-peak limit must be from {min} to {max} dBTP.", min: Detail, max: Detail;
    #[doc = "The bus {bus} is in use ({uses}), so this step cannot remove it."]
    audio_bus_in_use_by_step = "audio.bus-in-use-by-step": "The bus {bus} is in use ({uses}), so this step cannot remove it.", bus: Name, uses: Detail;
    #[doc = "The recording settings name both {old} and {new}, so this step cannot rename the bus."]
    audio_bus_rename_repeats_track = "audio.bus-rename-repeats-track": "The recording settings name both {old} and {new}, so this step cannot rename the bus.", old: Name, new: Name;
    #[doc = "A voice check runs already."]
    audio_voice_check_runs_already = "audio.voice-check-runs-already": "A voice check runs already.";
    #[doc = "No voice check {check} runs or is kept."]
    audio_voice_check_missing = "audio.voice-check-missing": "No voice check {check} runs or is kept.", check: Detail;
    #[doc = "{name} is not a sound source with its own filters."]
    audio_voice_check_not_sound = "audio.voice-check-not-sound": "{name} is not a sound source with its own filters.", name: Name;
    #[doc = "{name} is turned off."]
    audio_voice_check_source_off = "audio.voice-check-source-off": "{name} is turned off.", name: Name;
    #[doc = "The voice check is still recording."]
    audio_voice_check_still_recording = "audio.voice-check-still-recording": "The voice check is still recording.";
    #[doc = "The suggestion is still being worked out."]
    audio_voice_check_computing = "audio.voice-check-computing": "The suggestion is still being worked out.";
    #[doc = "The source's filters changed after the suggestion was made. Check again."]
    audio_voice_check_stale = "audio.voice-check-stale": "The source's filters changed after the suggestion was made. Check again.";
}
