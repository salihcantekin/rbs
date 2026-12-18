//! Sentences of the Device send status.

messages! {
    /// Ds off.
    app_ds_off = "app-device-send.off": "Off";
    /// Ds playing.
    app_ds_playing = "app-device-send.playing": "Playing";
    /// Ds playing ms.
    app_ds_playing_ms = "app-device-send.playing-ms": "Playing · {ms} ms", ms: Int;
    /// Ds playing stop.
    app_ds_playing_stop = "app-device-send.playing-stop": "Playing.";
    /// Ds playing ms stop.
    app_ds_playing_ms_stop = "app-device-send.playing-ms-stop": "Playing · {ms} ms.", ms: Int;
    /// Ds not playing.
    app_ds_not_playing = "app-device-send.not-playing": "Not playing: {e}. Trying again.", e: Detail;
    /// Ds starting.
    app_ds_starting = "app-device-send.starting": "Starting…";
    /// Ds left out.
    app_ds_left_out = "app-device-send.left-out": "Left out on its own, because it records this device: {names}.", names: Detail;
    /// Ds monitor too.
    app_ds_monitor_too = "app-device-send.monitor-too": "The monitor plays on this device too.";
    /// Ds source n.
    app_ds_source_n = "app-device-send.source-n": "Source {id}", id: Int;
    /// Ds send n.
    app_ds_send_n = "app-device-send.send-n": "Send {n}", n: Int;
}
