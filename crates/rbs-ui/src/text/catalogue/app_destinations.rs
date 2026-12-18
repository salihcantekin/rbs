//! Sentences of the stream destinations card.

messages! {
    /// Dest stream.
    app_dest_stream = "app-destinations.stream": "Stream";
    /// Dest numbered.
    app_dest_numbered = "app-destinations.numbered": "Destination {id}", id: Int;
    /// Dest key saved.
    app_dest_key_saved = "app-destinations.key-saved": "Key saved";
    /// Dest no key.
    app_dest_no_key = "app-destinations.no-key": "No key yet";
    /// Dest same.
    app_dest_same = "app-destinations.same": "Same as the stream";
    /// Dest own.
    app_dest_own = "app-destinations.own": "Own settings: {video}", video: Detail;
    /// Dest how shared all.
    app_dest_how_shared_all = "app-destinations.how-shared-all": "one encode shared by all";
    /// Dest how own.
    app_dest_how_own = "app-destinations.how-own": "{n} encodes", n: Int;
    /// Dest how one own.
    app_dest_how_one_own = "app-destinations.how-one-own": "one encode shared, one of its own";
    /// Dest how some own.
    app_dest_how_some_own = "app-destinations.how-some-own": "one encode shared, {n} of their own", n: Int;
    /// Dest upload.
    app_dest_upload = "app-destinations.upload": "Upload needed: about {mbps} Mbit/s for {n} destinations ({how}).", mbps: Int, n: Int, how: Message;
    /// Dest count.
    app_dest_count = "app-destinations.count": "{n} of {max}", n: Int, max: Int;
    /// Dest all at once.
    app_dest_all_at_once = "app-destinations.all-at-once": "Go live sends to all {n} at the same time.", n: Int;
    /// Dest add.
    app_dest_add = "app-destinations.add": "Add destination";
    /// Dest edit.
    app_dest_edit = "app-destinations.edit": "Edit {name}", name: Name;
    /// Dest dropped.
    app_dest_dropped = "app-destinations.dropped": " · {n} dropped", n: Int;
    /// Dest connecting.
    app_dest_connecting = "app-destinations.connecting": "Connecting";
    /// Dest live.
    app_dest_live = "app-destinations.live": "Live";
    /// Dest reconnecting.
    app_dest_reconnecting = "app-destinations.reconnecting": "Reconnecting, try {n}", n: Int;
    /// Dest failed.
    app_dest_failed = "app-destinations.failed": "Failed";
    /// Dest stopped.
    app_dest_stopped = "app-destinations.stopped": "Stopped";
}
