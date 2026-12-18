//! The status bar's items (ADR-0254): their words, the "+N" popover's names and
//! values, tooltips and accessible names.

messages! {
    /// Automation rules do not run (ADR-0200 phase 2).
    status_automation_paused = "status.automation-paused": "Automation paused";
    /// The automation chip's accessible name.
    status_automation_paused_spoken = "status.automation-paused-spoken": "Automation paused. Open the Automation panel";
    /// The automation row's tooltip in the popover.
    status_automation_tip = "status.automation-tip": "Resume the rules in the Automation panel";
    /// The popover's name of the automation item.
    status_automation_name = "status.automation-name": "Automation";
    /// The popover's value of the automation item.
    status_paused = "status.paused": "Paused";
    /// The guest chip's accessible name.
    status_guests_spoken = "status.guests-spoken": "{words}. Open the guest settings", words: Detail;
    /// The guest row's tooltip in the popover.
    status_guests_tip = "status.guests-tip": "Open the guest settings";
    /// The popover's name of the guest item.
    status_guests_name = "status.guests-name": "Guests";
    /// About how long the disk lasts for the recording, in hours (ADR-0226).
    status_disk_hours = "status.disk-hours": "≈ {hours} h left", hours: Int;
    /// About how long the disk lasts for the recording, in minutes (ADR-0226).
    status_disk_minutes = "status.disk-minutes": "≈ {minutes} min left", minutes: Int;
    /// The popover's name of the disk item.
    status_disk_name = "status.disk-name": "Disk";
    /// The markers chip's accessible name (ADR-0089 decision 10).
    status_markers_spoken = "status.markers-spoken": "Add marker. {n} markers so far", n: Int;
    /// The markers row's tooltip in the popover.
    status_markers_tip = "status.markers-tip": "Add a marker to the recording";
    /// The popover's name of the markers item.
    status_markers_name = "status.markers-name": "Markers";
    /// The popover's name of the recording note.
    status_recording_name = "status.recording-name": "Recording";
    /// The saved-file chip's accessible name.
    status_saved_spoken = "status.saved-spoken": "{note}. Show it in its folder", note: Detail;
    /// The popover's name of the stream item.
    status_stream_name = "status.stream-name": "Stream";
    /// The popover's name of the virtual camera item.
    status_vcam_name = "status.vcam-name": "Virtual camera";
    /// The popover's value of the virtual camera while it sends.
    status_on = "status.on": "On";
    /// The cursor layer being made after a recording, in whole percent (ADR-0247
    /// decision 9).
    status_cursor_layer = "status.cursor-layer": "Cursor layer {percent} %", percent: Int;
    /// The cursor layer waits while a recording, a stream or the replay buffer is live.
    status_cursor_layer_waiting = "status.cursor-layer-waiting": "Cursor layer waits while live · {percent} %", percent: Int;
    /// The popover's name of the cursor layer item.
    status_cursor_layer_name = "status.cursor-layer-name": "Cursor layer";
    /// Cursor layers whose data is still there but that were never made.
    status_cursor_owed = "status.cursor-owed": "{n} cursor layer not made" / "{n} cursor layers not made", n: Count;
    /// The popover's name of the owed cursor layers item.
    status_cursor_owed_name = "status.cursor-owed-name": "Cursor layers";
    /// The owed cursor layers row's tooltip in the popover.
    status_cursor_owed_tip = "status.cursor-owed-tip": "Make the owed cursor layers";
    /// The owed cursor layers chip's accessible name.
    status_cursor_owed_spoken = "status.cursor-owed-spoken": "{words}. Make them", words: Detail;
}
