//! Sentences the desktop app builds for its studio window (rbs-app `studio_ui`).

messages! {
    /// A vertical canvas output could not start.
    app_vertical_why = "app-studio.vertical-why": "Vertical canvas: {why}", why: Detail;
    /// Remote control: other computers are refused.
    app_network_failure = "app-studio.network-failure": "Other computers cannot connect: {why}.", why: Detail;
    /// Remote control: where other computers connect.
    app_network_connect = "app-studio.network-connect": "Other computers connect at wss://{name}:{port}, or at this computer's address. They must check the key pin below.", name: Detail, port: Int;
    /// Remote control is not running (local only).
    app_remote_failed = "app-studio.remote-failed": "Remote control is not running: {why}. Choose another port, or turn remote control off.", why: Detail;
    /// Remote control is not running (network access on).
    app_remote_failed_network = "app-studio.remote-failed-network": "Remote control is not running: {why}. Choose another port, or turn remote control off (or turn off access from other computers).", why: Detail;
    /// Remote control cannot run because the studio did not start.
    app_remote_no_studio = "app-studio.remote-no-studio": "Remote control is not running because the studio did not start.";
    /// Remote control waits for the studio.
    app_remote_waits = "app-studio.remote-waits": "Remote control starts with the studio.";
    /// Remote control is on and no token exists.
    app_remote_on_no_tokens = "app-studio.remote-on-no-tokens": "On. Apps on this computer connect at {address}. Create an access token below for each app.", address: Detail;
    /// Remote control is on, network access on.
    app_remote_on = "app-studio.remote-on": "On. Apps on this computer connect at {address}.", address: Detail;
    /// Remote control is on, local only.
    app_remote_on_local = "app-studio.remote-on-local": "On. Apps on this computer connect at {address}. Other computers cannot connect.", address: Detail;
    /// A marker placed while recording.
    app_marker_note = "app-studio.marker-note": "{label} at {time}", label: Name, time: Detail;
    /// A typed output long side is odd.
    app_long_side_odd = "app-studio.long-side-odd": "Long side {long} must be even, from 2 to 7680.", long: Int;
    /// A typed output long side does not fit the canvas.
    app_long_side_fit = "app-studio.long-side-fit": "Long side {long} does not fit this canvas: both sides must be from 2 to 7680.", long: Int;
    /// Saving the vertical stream settings failed.
    app_vertical_stream_not_saved = "app-studio.vertical-stream-not-saved": "The vertical stream settings could not be saved: {e}", e: Detail;
    /// Saving the vertical recording settings failed.
    app_vertical_rec_not_saved = "app-studio.vertical-rec-not-saved": "The vertical recording settings could not be saved: {e}", e: Detail;
    /// Saving the stream destinations failed.
    app_destinations_not_saved = "app-studio.destinations-not-saved": "The stream destinations could not be saved: {e}", e: Detail;
    /// Saving the stream settings failed.
    app_stream_not_saved = "app-studio.stream-not-saved": "The stream settings could not be saved: {e}", e: Detail;
    /// Saving the recording settings failed.
    app_recording_not_saved = "app-studio.recording-not-saved": "The recording settings could not be saved: {e}", e: Detail;
    /// The stream is connecting.
    app_stream_connecting = "app-studio.stream-connecting": "Connecting to {host}…", host: Name;
    /// The stream is live.
    app_stream_live = "app-studio.stream-live": "Live on {host}", host: Name;
    /// The stream lost its connection and retries.
    app_stream_retrying = "app-studio.stream-retrying": "Not connected to {host}, trying again (attempt {attempt})", host: Name, attempt: Int;
    /// The stream is ending.
    app_stream_ending = "app-studio.stream-ending": "Ending the stream…";
    /// The default SRT latency choice.
    app_latency_default = "app-studio.latency-default": "Default ({ms} ms)", ms: Int;
    /// An SRT latency choice.
    app_latency = "app-studio.latency": "{ms} ms", ms: Int;
    /// An audio bit rate.
    app_audio_kbps = "app-studio.audio-kbps": "{kbps} kbit/s", kbps: Int;
    /// A bit rate in megabits.
    app_mbps = "app-studio.mbps": "{rate} Mbit/s", rate: Detail;
    /// No stream server is set.
    app_no_server = "app-studio.no-server": "No server yet";
    /// A one-line summary of the stream's server and encoding.
    app_stream_summary = "app-studio.stream-summary": "{protocol} · {server} · {encoder} · {video} · audio {kbps} kbit/s", protocol: Detail, server: Detail, encoder: Detail, video: Detail, kbps: Int;
    /// The stream did not start.
    app_stream_not_started = "app-studio.stream-not-started": "The stream did not start: {why}", why: Message;
    /// The stream ended before it reached the server.
    app_stream_ended_before = "app-studio.stream-ended-before": "The stream ended before it reached the server.";
    /// The stream ended without ever reaching the server.
    app_stream_ended_never = "app-studio.stream-ended-never": "The stream ended without ever reaching the server.";
    /// The stream ended after a time.
    app_stream_ended_after = "app-studio.stream-ended-after": "The stream ended after {time}.", time: Detail;
    /// The stream ended after a time and frames were dropped.
    app_stream_ended_dropped = "app-studio.stream-ended-dropped": "The stream ended after {time}. {n} frame or packet was dropped." / "The stream ended after {time}. {n} frames or packets were dropped.", time: Detail, n: Count;
    /// The stream failed before connecting.
    app_stream_never_reached = "app-studio.stream-never-reached": "The stream never reached the server: {why}", why: Message;
    /// The stream failed after a time.
    app_stream_stopped_after = "app-studio.stream-stopped-after": "The stream stopped after {time}: {why}", time: Detail, why: Message;
    /// A canvas size tile: the size of the display, with its percentage.
    app_tile_display_percent = "app-studio.tile-display-percent": "{width} × {height} · this display, {percent}%", width: Int, height: Int, percent: Int;
    /// A canvas size tile: the size of the display.
    app_tile_display = "app-studio.tile-display": "{width} × {height} · this display", width: Int, height: Int;
    /// A canvas size tile: a size.
    app_tile_size = "app-studio.tile-size": "{width} × {height}", width: Int, height: Int;
    /// A canvas size tile: a size with a percentage.
    app_tile_size_percent = "app-studio.tile-size-percent": "{width} × {height} · {percent}%", width: Int, height: Int, percent: Int;
    /// A source name in the scene list that shows which scenes use it.
    app_in_scenes = "app-studio.in-scenes": "{name} (in scenes)", name: Name;
    /// The title of an Interact window.
    app_interact_title = "app-studio.interact-title": "Interact – {name}", name: Name;
    /// Doing something is refused while recording.
    app_stop_recording_before = "app-studio.stop-recording-before": "Stop the recording before {doing}.", doing: Message;
    /// Doing something is refused while streaming.
    app_end_stream_before = "app-studio.end-stream-before": "End the stream before {doing}.", doing: Message;
    /// Doing something is refused while recording vertically.
    app_stop_vertical_recording_before = "app-studio.stop-vertical-recording-before": "Stop the vertical recording before {doing}.", doing: Message;
    /// Doing something is refused while streaming vertically.
    app_end_vertical_stream_before = "app-studio.end-vertical-stream-before": "End the vertical stream before {doing}.", doing: Message;
    /// What a refused action would have done: switching collections.
    app_doing_switch_collections = "app-studio.doing-switch-collections": "switching scene collections";
    /// What a refused action would have done: switching profiles.
    app_doing_switch_profiles = "app-studio.doing-switch-profiles": "switching output profiles";
    /// What a refused action would have done: deleting the profile in use.
    app_doing_delete_profile = "app-studio.doing-delete-profile": "deleting the output profile in use";
    /// Destination notes get a closing full stop.
    app_note_stop = "app-studio.note-stop": "{note}.", note: Detail;
    /// Saved recording settings were refused at load.
    app_saved_recording_unused = "app-studio.saved-recording-unused": "The saved recording settings were not used: {why}", why: Detail;
    /// Saved stream settings were refused at load.
    app_saved_stream_unused = "app-studio.saved-stream-unused": "The saved stream settings were not used: {why}", why: Detail;
    /// A recording started without a heard microphone.
    app_recording_silent = "app-studio.recording-silent": "Recording without sound: {why}", why: Detail;
    /// A stream started without a heard microphone.
    app_live_silent = "app-studio.live-silent": "Live without sound: {why}", why: Detail;
    /// The encoder line when RBS picks the encoder.
    app_best_encoder = "app-studio.best-encoder": "best encoder";
    /// The video line of a constant bit rate.
    app_video_cbr = "app-studio.video-cbr": "video {kbps} kbit/s", kbps: Int;
    /// The video line of a constant bit rate with padding.
    app_video_cbr_padded = "app-studio.video-cbr-padded": "video {kbps} kbit/s padded", kbps: Int;
    /// The video line of a variable bit rate.
    app_video_vbr = "app-studio.video-vbr": "video VBR {kbps} kbit/s, up to {peak}", kbps: Int, peak: Int;
    /// The video line of constant quality.
    app_video_quality = "app-studio.video-quality": "video quality {quality}", quality: Int;
    /// A recording's one-line summary: container, encoder, video, audio, folder.
    app_record_summary = "app-studio.record-summary": "{format} · {encoder} · {video} · audio {kbps} kbit/s · {folder}", format: Detail, encoder: Detail, video: Detail, kbps: Int, folder: Detail;
    /// An audio-only recording's one-line summary.
    app_record_summary_audio = "app-studio.record-summary-audio": "{format} · audio only · {audio} · {folder}", format: Detail, audio: Detail, folder: Detail;
    /// An audio-only recording's container line.
    app_format_audio_only = "app-studio.format-audio-only": "{format} · audio only", format: Detail;
    /// A WAV or FLAC sample width.
    app_bits = "app-studio.bits": "{bits}-bit", bits: Int;
    /// 32-bit floating point samples.
    app_bits_float = "app-studio.bits-float": "32-bit float";
    /// A PCM sample width.
    app_pcm_bits = "app-studio.pcm-bits": "PCM {bits}-bit", bits: Int;
    /// PCM 32-bit floating point.
    app_pcm_float = "app-studio.pcm-float": "PCM 32-bit float";
}
