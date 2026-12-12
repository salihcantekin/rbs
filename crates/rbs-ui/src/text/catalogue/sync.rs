//! Audio and video sync.

messages! {
    #[doc = "No measurement {measurement} runs."]
    sync_measurement_runs = "sync.measurement-runs": "No measurement {measurement} runs.", measurement: Detail;
    #[doc = "Name the picture source to clap in view of: there is no camera of this microphone and not exactly one camera in the program scene."]
    sync_name_picture_source_clap_view = "sync.name-picture-source-clap-view": "Name the picture source to clap in view of: there is no camera of this microphone and not exactly one camera in the program scene.";
    #[doc = "The program mix does not hear this source."]
    sync_program_mix_does_hear_source = "sync.program-mix-does-hear-source": "The program mix does not hear this source.";
    #[doc = "The reference shows no picture now."]
    sync_reference_shows_picture_now = "sync.reference-shows-picture-now": "The reference shows no picture now.";
    #[doc = "A sync measurement runs already."]
    sync_sync_measurement_runs_already = "sync.sync-measurement-runs-already": "A sync measurement runs already.";
    #[doc = "There is no source {source}."]
    sync_there_source = "sync.there-source": "There is no source {source}.", source: Int;
    #[doc = "There is no source {reference}."]
    sync_there_source_2 = "sync.there-source-2": "There is no source {reference}.", reference: Int;
    #[doc = "{name} is not an audio device source."]
    sync_audio_device_source = "sync.audio-device-source": "{name} is not an audio device source.", name: Name;
}
