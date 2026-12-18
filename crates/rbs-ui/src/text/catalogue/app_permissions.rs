//! Sentences of the permission notes.

messages! {
    /// Pt restart.
    app_pt_restart = "app-permissions.restart": " If you just allowed it, quit RBS and open it again.";
    /// Pt blocked.
    app_pt_blocked = "app-permissions.blocked": "Blocked. Allow RBS in the system's privacy settings.{restart}", restart: Detail;
    /// Pt not asked prompt.
    app_pt_not_asked_prompt = "app-permissions.not-asked-prompt": "Not asked yet. The system asks once when you press Allow.{restart}", restart: Detail;
    /// Pt not asked start allow.
    app_pt_not_asked_start_allow = "app-permissions.not-asked-start-allow": "Not asked yet. Start RBS from RBS.app to be asked, or allow {app}.{restart}", app: Name, restart: Detail;
    /// Pt not asked start.
    app_pt_not_asked_start = "app-permissions.not-asked-start": "Not asked yet. Start RBS from RBS.app to be asked.{restart}", restart: Detail;
    /// Pt not asked.
    app_pt_not_asked = "app-permissions.not-asked": "Not asked yet.{restart}", restart: Detail;
    /// Pt cannot see until.
    app_pt_cannot_see_until = "app-permissions.cannot-see-until": "RBS can't see {what} until Input monitoring is allowed.", what: Detail;
    /// Pt cannot see managed.
    app_pt_cannot_see_managed = "app-permissions.cannot-see-managed": "RBS can't see {what}: your organization manages Input monitoring.", what: Detail;
    /// Pt cannot see blocked.
    app_pt_cannot_see_blocked = "app-permissions.cannot-see-blocked": "RBS can't see {what}: Input monitoring is blocked.{restart}", what: Detail, restart: Detail;
    /// Pt what clicks.
    app_pt_what_clicks = "app-permissions.what-clicks": "clicks";
    /// Pt what keys.
    app_pt_what_keys = "app-permissions.what-keys": "keys";
    /// Pt started from.
    app_pt_started_from = "app-permissions.started-from": "RBS was started from {app}, so macOS most likely gives these permissions to {app}, not to RBS.", app: Name;
    /// Pt label camera.
    app_pt_label_camera = "app-permissions.label-camera": "Camera";
    /// Pt label microphone.
    app_pt_label_microphone = "app-permissions.label-microphone": "Microphone";
    /// Pt label screen.
    app_pt_label_screen = "app-permissions.label-screen": "Screen and windows";
    /// Pt label system sound.
    app_pt_label_system_sound = "app-permissions.label-system-sound": "System and app sound";
    /// Pt label input.
    app_pt_label_input = "app-permissions.label-input": "Input monitoring";
    /// Pt label local network.
    app_pt_label_local_network = "app-permissions.label-local-network": "Local network";
    /// Pt waiting answer.
    app_pt_waiting_answer = "app-permissions.waiting-answer": "Waiting for your answer to the system's question.";
    /// Pt value waiting.
    app_pt_value_waiting = "app-permissions.value-waiting": "Waiting";
    /// Pt value allowed.
    app_pt_value_allowed = "app-permissions.value-allowed": "Allowed";
    /// Pt not needed.
    app_pt_not_needed = "app-permissions.not-needed": "No permission needed on this computer.";
    /// Pt value not needed.
    app_pt_value_not_needed = "app-permissions.value-not-needed": "Not needed";
    /// Pt asked each.
    app_pt_asked_each = "app-permissions.asked-each": "The system asks each time you choose a screen or window.";
    /// Pt value asked each.
    app_pt_value_asked_each = "app-permissions.value-asked-each": "Asked each time";
    /// Pt managed.
    app_pt_managed = "app-permissions.managed": "Managed by your organization. Only an administrator can change it.";
    /// Pt value managed.
    app_pt_value_managed = "app-permissions.value-managed": "Managed";
    /// Pt value blocked.
    app_pt_value_blocked = "app-permissions.value-blocked": "Blocked";
    /// Pt value not asked.
    app_pt_value_not_asked = "app-permissions.value-not-asked": "Not asked yet";
    /// Pt asked first.
    app_pt_asked_first = "app-permissions.asked-first": "The system asks the first time it is used.";
    /// Pt value asked first.
    app_pt_value_asked_first = "app-permissions.value-asked-first": "Asked on first use";
    /// Pt holder dev.
    app_pt_holder_dev = "app-permissions.holder-dev": "This build is signed for this computer only, so macOS may ask again after a rebuild. Another copy of RBS is a different app to macOS.";
    /// Pt holder copy.
    app_pt_holder_copy = "app-permissions.holder-copy": "macOS gives these permissions to this copy of RBS.";
    /// Pt holder plain value.
    app_pt_holder_plain_value = "app-permissions.holder-plain-value": "Plain program";
    /// Pt holder plain note.
    app_pt_holder_plain_note = "app-permissions.holder-plain-note": "RBS runs as a plain program, so macOS gives permissions to the app that started it.";
    /// Pt holder windows value.
    app_pt_holder_windows_value = "app-permissions.holder-windows-value": "All desktop apps";
    /// Pt holder windows note.
    app_pt_holder_windows_note = "app-permissions.holder-windows-note": "The Windows camera and microphone switches apply to all desktop apps.";
    /// Pt holder other note.
    app_pt_holder_other_note = "app-permissions.holder-other-note": "Screens and windows are chosen in the system's dialog each time.";
}
