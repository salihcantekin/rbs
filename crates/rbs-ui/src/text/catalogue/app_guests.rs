//! Sentences of the guest pages and panel.

messages! {
    /// G sending.
    app_g_sending = "app-guests.sending": "Sending {connection}", connection: Detail;
    /// G host asks.
    app_g_host_asks = "app-guests.host-asks": " · host asks at most {w}×{h}, {fps} fps", w: Int, h: Int, fps: Int;
    /// G live.
    app_g_live = "app-guests.live": "Live";
    /// G live size.
    app_g_live_size = "app-guests.live-size": "Live · {w}×{h}", w: Int, h: Int;
    /// G in no scene.
    app_g_in_no_scene = "app-guests.in-no-scene": "In no scene";
    /// A guest slot that is on air would be replaced.
    app_g_replace_on_air = "app-guests.replace-on-air": "{name} is on air. Replace it with this guest now?", name: Name;
    /// G in scenes.
    app_g_in_scenes = "app-guests.in-scenes": "In {n} scene" / "In {n} scenes", n: Count;
    /// G not connected reason.
    app_g_not_connected_reason = "app-guests.not-connected-reason": "Not connected: {reason} Connect it in Properties or Settings › Guests.", reason: Message;
    /// G not connected.
    app_g_not_connected = "app-guests.not-connected": "Not connected. Connect it in Properties or Settings › Guests.";
    /// G one guest.
    app_g_one_guest = "app-guests.one-guest": "1 guest";
    /// G n guests.
    app_g_n_guests = "app-guests.n-guests": "{n} guests", n: Int;
    /// G sharing to.
    app_g_sharing_to = "app-guests.sharing-to": "Sharing to {who} · {w}×{h} · {mbps} Mbit/s", who: Message, w: Int, h: Int, mbps: Detail;
    /// G share line.
    app_g_share_line = "app-guests.share-line": "Share {share}{canvas} · {picture}", share: Int, canvas: Detail, picture: Detail;
    /// G vertical canvas.
    app_g_vertical_canvas = "app-guests.vertical-canvas": " (vertical canvas)";
    /// G guest n.
    app_g_guest_n = "app-guests.guest-n": "Guest {n}", n: Int;
    /// G sending program.
    app_g_sending_program = "app-guests.sending-program": "Sending your program to {n} guest" / "Sending your program to {n} guests", n: Count;
    /// G count.
    app_g_count = "app-guests.count": "{n} of {max} guests", n: Int, max: Int;
    /// G one minute.
    app_g_one_minute = "app-guests.one-minute": "1 minute";
    /// G minutes.
    app_g_minutes = "app-guests.minutes": "{m} minutes", m: Int;
    /// G note format.
    app_g_note_format = "app-guests.note-format": "{path}: format version {version} is not supported", path: Path, version: Int;
    /// G note invite.
    app_g_note_invite = "app-guests.note-invite": "{path}: an invite of {m} minutes is not offered", path: Path, m: Int;
    /// G note send at most.
    app_g_note_send_at_most = "app-guests.note-send-at-most": "{path}: Send at most {n} is not offered", path: Path, n: Int;
    /// G relay ready.
    app_g_relay_ready = "app-guests.relay-ready": "The relay answered the last pairing.";
    /// G relay not reached.
    app_g_relay_not_reached = "app-guests.relay-not-reached": "The last pairing could not use the relay: {reason}.", reason: Detail;
    /// G relay no answer.
    app_g_relay_no_answer = "app-guests.relay-no-answer": "no answer";
    /// G relay saved.
    app_g_relay_saved = "app-guests.relay-saved": "Saved. The next pairing over the internet tries it.";
    /// G password not saved.
    app_g_password_not_saved = "app-guests.password-not-saved": "The password could not be saved: {e}.", e: Detail;
    /// G password not removed.
    app_g_password_not_removed = "app-guests.password-not-removed": "The password could not be removed: {e}.", e: Detail;
}
