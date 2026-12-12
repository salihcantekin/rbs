//! Studio-wide refusals.

messages! {
    #[doc = "The held Show cue{target} could not be captured."]
    studio_held_show_cue_captured = "studio.held-show-cue-captured": "The held Show cue{target} could not be captured.", target: Detail;
    #[doc = "This system cannot capture applications."]
    studio_system_capture_applications = "studio.system-capture-applications": "This system cannot capture applications.";
    /// A preview action while studio mode is off.
    studio_mode_off = "studio.mode-off": "Studio mode is off: there is no preview scene.";
    /// A projector refused because of the projector count or memory limit.
    studio_too_many_projectors_open_close = "studio.too-many-projectors": "Too many projectors are open. Close one first.";
    #[doc = "The rehearsal could not end: {e}"]
    studio_rehearsal_end = "studio.rehearsal-end": "The rehearsal could not end: {e}", e: Detail;
    #[doc = "Test this computer is running."]
    studio_test_computer_running = "studio.test-computer-running": "Test this computer is running.";
    #[doc = "An output is running; stop it before testing this computer."]
    studio_test_computer_output_runs = "studio.test-computer-output-runs": "An output is running; stop it before testing this computer.";
    #[doc = "The test could not start."]
    studio_test_computer_not_started = "studio.test-computer-not-started": "The test could not start.";
    #[doc = "Something went wrong in RBS. The recording and the stream keep running; a report was saved in the crash-reports folder of the settings folder."]
    studio_caught_panic = "studio.caught-panic": "Something went wrong in RBS. The recording and the stream keep running; a report was saved in the crash-reports folder of the settings folder.";
    #[doc = "The graphics card could not be used: {detail}."]
    studio_gpu_unavailable = "studio.gpu-unavailable": "The graphics card could not be used: {detail}.", detail: Detail;
    #[doc = "The studio could not start. {why}"]
    studio_could_not_start = "studio.could-not-start": "The studio could not start. {why}", why: Message;
    #[doc = "The held Program scene could not be prepared."]
    studio_held_scene_failed = "studio.held-scene-failed": "The held Program scene could not be prepared.";
    #[doc = "The held Show cues could not be captured."]
    studio_held_cues_failed = "studio.held-cues-failed": "The held Show cues could not be captured.";
    #[doc = "{node} failed: {reason}."]
    studio_node_failed = "studio.node-failed": "{node} failed: {reason}.", node: Detail, reason: Detail;
}
