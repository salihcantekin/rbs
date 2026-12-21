//! Sentences of the SRT source in the window (ADR-0275, `srt-source.md` "Connection
//! life" and "Reasons"): its status line, the reasons and the password boxes.

messages! {
    /// SRT status: a caller connecting, or a source that has not started yet.
    app_srt_connecting = "app-srt.connecting": "Connecting…";
    /// SRT status: a listener waiting for its first caller.
    app_srt_listening = "app-srt.listening": "Waiting for a sender";
    /// SRT status: a sender is connected and the picture plays.
    app_srt_connected = "app-srt.connected": "Connected";
    /// SRT status: the sender left or the connection was lost (spec wording).
    app_srt_waiting = "app-srt.waiting": "Waiting for the sender";
    /// The address box of a listener left empty: it listens on every interface.
    app_srt_any_interface = "app-srt.any-interface": "All network interfaces (0.0.0.0)";
    /// SRT status: refused; the reason line says why.
    app_srt_refused = "app-srt.refused": "Not connected";
    /// SRT status line while connected: the connection's numbers (`IngestStats`).
    app_srt_stats = "app-srt.stats": "Round trip {rtt} ms, {loss} % lost, {rate} Mbit/s, latency {latency} ms", rtt: Detail, loss: Detail, rate: Detail, latency: Detail;
    /// Reason `srt_waiting`.
    app_srt_r_waiting = "app-srt.r-waiting": "No sender is connected. Point the sender at this computer's address and this port.";
    /// Reason `srt_unreachable`.
    app_srt_r_unreachable = "app-srt.r-unreachable": "The sender cannot be reached. Check the address and port, and that the sender is running.";
    /// Reason `srt_rejected_passphrase`.
    app_srt_r_rejected_passphrase = "app-srt.r-rejected-passphrase": "The passphrase does not match the sender's. Enter the one the sender uses.";
    /// Reason `srt_rejected_stream_id`.
    app_srt_r_rejected_stream_id = "app-srt.r-rejected-stream-id": "The sender refused the stream ID. Check it with the sender.";
    /// Reason `srt_busy`.
    app_srt_r_busy = "app-srt.r-busy": "Another sender is already connected, or the sender is busy.";
    /// Reason `srt_port_in_use`.
    app_srt_r_port_in_use = "app-srt.r-port-in-use": "Another app uses this port. Choose another port.";
    /// Reason `srt_passphrase_needed`.
    app_srt_r_passphrase_needed = "app-srt.r-passphrase-needed": "The passphrase or stream ID is not saved on this computer. Enter it again.";
    /// Reason `srt_waiting_keyframe`.
    app_srt_r_waiting_keyframe = "app-srt.r-waiting-keyframe": "Connected. Waiting for the first full picture from the sender.";
    /// Reason `srt_unsupported_content`, naming what is not supported.
    app_srt_r_unsupported = "app-srt.r-unsupported": "The stream cannot be shown: its {what} is not supported. Send H.264 video and AAC sound.", what: Detail;
    /// Reason `srt_unsupported_content` without a detail.
    app_srt_r_unsupported_plain = "app-srt.r-unsupported-plain": "The stream cannot be shown. Send H.264 video and AAC sound.";
    /// Reason `guest_decode_cap` on an SRT source.
    app_srt_r_decode_cap = "app-srt.r-decode-cap": "Too many live pictures are decoded at once. This one keeps its last picture until another one is hidden.";
    /// A listener without a passphrase (`srt-source.md`, "Connection life").
    app_srt_open_listener = "app-srt.open-listener": "Anyone who can reach this port can send a picture. Set a passphrase to stop that.";
    /// Show pressed on a saved secret, but this computer's store has none.
    app_srt_not_saved_here = "app-srt.not-saved-here": "{what} is not saved on this computer.", what: Name;
    /// Show pressed, and the store could not be read.
    app_srt_store_unreadable = "app-srt.store-unreadable": "The system's password store could not be read: {why}", why: Detail;
}
