//! Sentences of the virtual camera page.

messages! {
    /// Vc note format.
    app_vc_note_format = "app-vcam.note-format": "{path}: format version {version} is not supported", path: Path, version: Int;
    /// Vc note size.
    app_vc_note_size = "app-vcam.note-size": "{path}: {w} x {h} at {rate} fps is not offered", path: Path, w: Int, h: Int, rate: Int;
    /// Vc unavailable.
    app_vc_unavailable = "app-vcam.unavailable": "Not available on this computer: {why}", why: Detail;
    /// Vc update needed.
    app_vc_update_needed = "app-vcam.update-needed": "Update needed: {why}", why: Detail;
    /// Vc state note.
    app_vc_state_note = "app-vcam.state-note": "{state} {why}", state: Detail, why: Detail;
    /// Vc on.
    app_vc_on = "app-vcam.on": "Virtual camera on: {w} x {h} at {rate} fps.", w: Int, h: Int, rate: Int;
    /// Vc what.
    app_vc_what = "app-vcam.what": "{w} x {h} at {rate} fps", w: Int, h: Int, rate: Int;
    /// Vc sending frames.
    app_vc_sending_frames = "app-vcam.sending-frames": "Sending {what}: {n} frame delivered." / "Sending {what}: {n} frames delivered.", what: Detail, n: Count;
    /// Vc sending no app.
    app_vc_sending_no_app = "app-vcam.sending-no-app": "Sending {what}: no app has the camera open.", what: Detail;
    /// Vc sending.
    app_vc_sending = "app-vcam.sending": "Sending {what}.", what: Detail;
    /// Vc size.
    app_vc_size = "app-vcam.size": "{w} x {h}", w: Int, h: Int;
    /// Vc rate.
    app_vc_rate = "app-vcam.rate": "{rate} fps", rate: Int;
    /// Vc not saved.
    app_vc_not_saved = "app-vcam.not-saved": "The setting was not saved: {e}", e: Detail;
}
