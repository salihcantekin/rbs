//! The shell's menu text (ADR-0273 decision 7): disabled reasons, choice names and
//! the titles the menu bar gives a command in a state. Contexts are `menu.<slug>`.

messages! {
    /// Menu text: No source is selected.
    menu_no_source_is_selected = "menu.no-source-is-selected": "No source is selected.";
    /// Menu text: The source is not in this scene.
    menu_the_source_is_not_in_this = "menu.the-source-is-not-in-this": "The source is not in this scene.";
    /// Menu text: The scene is gone.
    menu_the_scene_is_gone = "menu.the-scene-is-gone": "The scene is gone.";
    /// Menu text: The studio is starting.
    menu_the_studio_is_starting = "menu.the-studio-is-starting": "The studio is starting.";
    /// Menu text: The studio stopped.
    menu_the_studio_stopped = "menu.the-studio-stopped": "The studio stopped.";
    /// Menu text: In studio mode the vertical canvas shows the scene on air.
    menu_in_studio_mode_the_vertical_canvas = "menu.in-studio-mode-the-vertical-canvas": "In studio mode the vertical canvas shows the scene on air.";
    /// Menu text: Name a canvas.
    menu_name_a_canvas = "menu.name-a-canvas": "Name a canvas.";
    /// Menu text: The projector is not open.
    menu_the_projector_is_not_open = "menu.the-projector-is-not-open": "The projector is not open.";
    /// Menu text: Add a vertical output first.
    menu_add_a_vertical_output_first = "menu.add-a-vertical-output-first": "Add a vertical output first.";
    /// Menu text: In another scene collection.
    menu_in_another_scene_collection = "menu.in-another-scene-collection": "In another scene collection.";
    /// Menu text: Left edge
    menu_left_edge = "menu.left-edge": "Left edge";
    /// Menu text: Right edge
    menu_right_edge = "menu.right-edge": "Right edge";
    /// Menu text: Top edge
    menu_top_edge = "menu.top-edge": "Top edge";
    /// Menu text: Bottom edge
    menu_bottom_edge = "menu.bottom-edge": "Bottom edge";
    /// Menu text: Next tab stack
    menu_next_tab_stack = "menu.next-tab-stack": "Next tab stack";
    /// The last choice of Browser panels (ADR-0278 decision 4).
    menu_add_browser_panel = "menu.add-browser-panel": "Add browser panel…";
    /// Why the browser panel entries are off on Linux (ADR-0278 decision 14).
    menu_browser_panels_need_macos_or_windows = "menu.browser-panels-need-macos-or-windows": "Browser panels need macOS or Windows.";
    /// Why a browser panel entry is off: its definition was removed.
    menu_the_browser_panel_is_gone = "menu.the-browser-panel-is-gone": "The browser panel was removed.";
    /// Why Forget sign-in is off for a panel that keeps none.
    menu_the_panel_keeps_no_sign_in = "menu.the-panel-keeps-no-sign-in": "The panel keeps no sign-in.";
    /// Why Reload is off while the page does not run.
    menu_the_page_is_not_running = "menu.the-page-is-not-running": "The page is not running.";
    /// Menu text: Monitor off
    menu_monitor_off = "menu.monitor-off": "Monitor off";
    /// Menu text: Monitor and output
    menu_monitor_and_output = "menu.monitor-and-output": "Monitor and output";
    /// Menu text: Monitor only
    menu_monitor_only = "menu.monitor-only": "Monitor only";
    /// Menu text: Automatic
    menu_automatic = "menu.automatic": "Automatic";
    /// Menu text: Rows
    menu_rows = "menu.rows": "Rows";
    /// Menu text: Columns
    menu_columns = "menu.columns": "Columns";
    /// Menu text: Simple
    menu_simple = "menu.simple": "Simple";
    /// Menu text: Standard
    menu_standard = "menu.standard": "Standard";
    /// Menu text: Pro
    menu_pro = "menu.pro": "Pro";
    /// Menu text: Regular
    menu_regular = "menu.regular": "Regular";
    /// Menu text: Compact
    menu_compact = "menu.compact": "Compact";
    /// Menu text: Roomy
    menu_roomy = "menu.roomy": "Roomy";
    /// Menu text: Main + vertical (vertical stream not set up)
    menu_main_vertical_vertical_stream_not_set = "menu.main-vertical-vertical-stream-not-set": "Main + vertical (vertical stream not set up)";
    /// Menu text: Main + vertical
    menu_main_vertical = "menu.main-vertical": "Main + vertical";
    /// Menu text: Main only
    menu_main_only = "menu.main-only": "Main only";
    /// Menu text: Fit each source
    menu_fit_each_source = "menu.fit-each-source": "Fit each source";
    /// Menu text: Fill with each source
    menu_fill_with_each_source = "menu.fill-with-each-source": "Fill with each source";
    /// Menu text: Stack top to bottom
    menu_stack_top_to_bottom = "menu.stack-top-to-bottom": "Stack top to bottom";
    /// Menu text: Align left
    menu_align_left = "menu.align-left": "Align left";
    /// Menu text: Align horizontal centres
    menu_align_horizontal_centres = "menu.align-horizontal-centres": "Align horizontal centres";
    /// Menu text: Align right
    menu_align_right = "menu.align-right": "Align right";
    /// Menu text: Align top
    menu_align_top = "menu.align-top": "Align top";
    /// Menu text: Align vertical centres
    menu_align_vertical_centres = "menu.align-vertical-centres": "Align vertical centres";
    /// Menu text: Align bottom
    menu_align_bottom = "menu.align-bottom": "Align bottom";
    /// Menu text: Distribute horizontally
    menu_distribute_horizontally = "menu.distribute-horizontally": "Distribute horizontally";
    /// Menu text: Distribute vertically
    menu_distribute_vertically = "menu.distribute-vertically": "Distribute vertically";
    /// Menu text: Rotate 90° clockwise
    menu_rotate_90_clockwise = "menu.rotate-90-clockwise": "Rotate 90° clockwise";
    /// Menu text: Rotate 90° counter-clockwise
    menu_rotate_90_counter_clockwise = "menu.rotate-90-counter-clockwise": "Rotate 90° counter-clockwise";
    /// Menu text: Fit to canvas
    menu_fit_to_canvas = "menu.fit-to-canvas": "Fit to canvas";
    /// Menu text: Fill canvas
    menu_fill_canvas = "menu.fill-canvas": "Fill canvas";
    /// Menu text: Stretch to canvas
    menu_stretch_to_canvas = "menu.stretch-to-canvas": "Stretch to canvas";
    /// Menu text: Center on canvas
    menu_center_on_canvas = "menu.center-on-canvas": "Center on canvas";
    /// Menu text: Center horizontally
    menu_center_horizontally = "menu.center-horizontally": "Center horizontally";
    /// Menu text: Center vertically
    menu_center_vertically = "menu.center-vertically": "Center vertically";
    /// Menu text: Existing source
    menu_existing_source = "menu.existing-source": "Existing source";
    /// Menu text: Network (Add source's submenu of NDI and SRT)
    menu_network_sources = "menu.network-sources": "Network";
    #[doc = "Add source submenu of screen, window and application capture"]
    menu_capture_sources = "menu.capture-sources": "Capture";
    #[doc = "Add source submenu of audio input, system audio and the like"]
    menu_audio_sources = "menu.audio-sources": "Audio";
    #[doc = "Add source submenu of media files, images, slide shows and shapes"]
    menu_media_sources = "menu.media-sources": "Media";
    /// Menu text: 3 × 3 grid
    menu_grid_3x3 = "menu.grid-3x3": "3 × 3 grid";
    /// Menu text: Stop audio recording
    menu_stop_audio_recording = "menu.stop-audio-recording": "Stop audio recording";
    /// Menu text: Record audio
    menu_record_audio = "menu.record-audio": "Record audio";
    /// Menu text: Resume stream
    menu_resume_stream = "menu.resume-stream": "Resume stream";
    /// Menu text: Resume recording
    menu_resume_recording = "menu.resume-recording": "Resume recording";
    /// Menu text: Program
    menu_program = "menu.program": "Program";
    /// Menu text: Vertical
    menu_vertical = "menu.vertical": "Vertical";
    /// Menu text: Host view
    menu_host_view = "menu.host-view": "Host view";
    /// Menu text: Unlock layout
    menu_unlock_layout = "menu.unlock-layout": "Unlock layout";
    /// Menu text: Lock layout
    menu_lock_layout = "menu.lock-layout": "Lock layout";
    /// Menu text: Expand
    menu_expand = "menu.expand": "Expand";
    /// Menu text: Collapse
    menu_collapse = "menu.collapse": "Collapse";
    /// Menu text: Dock back
    menu_dock_back = "menu.dock-back": "Dock back";
    /// Menu text: Float in its own window
    menu_float_in_its_own_window = "menu.float-in-its-own-window": "Float in its own window";
    /// Menu text: Restore layout
    menu_restore_layout = "menu.restore-layout": "Restore layout";
    /// Menu text: Flip horizontally
    menu_flip_horizontally = "menu.flip-horizontally": "Flip horizontally";
    /// Menu text: Flip vertically
    menu_flip_vertically = "menu.flip-vertically": "Flip vertically";
    /// Menu text: Vertical output settings...
    menu_vertical_output_settings = "menu.vertical-output-settings": "Vertical output settings...";
    /// Menu text: Stream settings...
    menu_stream_settings = "menu.stream-settings": "Stream settings...";
    /// Menu text: Set up vertical stream...
    menu_set_up_vertical_stream = "menu.set-up-vertical-stream": "Set up vertical stream...";
    /// Menu text: End vertical stream
    menu_end_vertical_stream = "menu.end-vertical-stream": "End vertical stream";
    /// Menu text: Stop vertical recording
    menu_stop_vertical_recording = "menu.stop-vertical-recording": "Stop vertical recording";
    /// Menu text: Show in preview
    menu_show_in_preview = "menu.show-in-preview": "Show in preview";
    /// Menu text: Put on air
    menu_put_on_air = "menu.put-on-air": "Put on air";
    /// Menu text: Rename
    menu_rename = "menu.rename": "Rename";
    /// Menu text: Remove
    menu_remove = "menu.remove": "Remove";
    /// Menu text: Reload
    menu_reload = "menu.reload": "Reload";
    /// Menu text: Delete everywhere
    menu_delete_everywhere = "menu.delete-everywhere": "Delete everywhere";
    /// Menu text: Remove from this scene
    menu_remove_from_this_scene = "menu.remove-from-this-scene": "Remove from this scene";
    /// Menu text: End stream
    menu_end_stream = "menu.end-stream": "End stream";
    /// Menu text: Stop recording
    menu_stop_recording = "menu.stop-recording": "Stop recording";
    /// Menu text: Stop virtual camera
    menu_stop_virtual_camera = "menu.stop-virtual-camera": "Stop virtual camera";
    /// Menu text: Disarm replay buffer
    menu_disarm_replay_buffer = "menu.disarm-replay-buffer": "Disarm replay buffer";
    /// Menu text: The source has no picture.
    menu_the_source_has_no_picture = "menu.the-source-has-no-picture": "The source has no picture.";
    /// Menu text: Unlock the source to change its transform.
    menu_unlock_the_source_to_change_its = "menu.unlock-the-source-to-change-its": "Unlock the source to change its transform.";
    /// Menu text: The source has no picture yet.
    menu_the_source_has_no_picture_yet = "menu.the-source-has-no-picture-yet": "The source has no picture yet.";
    /// Menu text: The rule is gone.
    menu_the_rule_is_gone = "menu.the-rule-is-gone": "The rule is gone.";
    /// Menu text: Automation is off. Turn it on in Settings › Automation.
    menu_automation_is_off_turn_it_on = "menu.automation-is-off-turn-it-on": "Automation is off. Turn it on in Settings › Automation.";
    /// Menu text: Automation is paused.
    menu_automation_is_paused = "menu.automation-is-paused": "Automation is paused.";
    /// Menu text: The rule is off.
    menu_the_rule_is_off = "menu.the-rule-is-off": "The rule is off.";
    /// Menu text: The rule cannot run; edit it to see why.
    menu_the_rule_cannot_run_edit_it = "menu.the-rule-cannot-run-edit-it": "The rule cannot run; edit it to see why.";
    /// Menu text: Not installed, plays as a Cut
    menu_not_installed_plays_as_a_cut = "menu.not-installed-plays-as-a-cut": "Not installed, plays as a Cut";
    /// Menu text: The group is not in this scene.
    menu_the_group_is_not_in_this = "menu.the-group-is-not-in-this": "The group is not in this scene.";
    /// Menu text: The panel is not open.
    menu_the_panel_is_not_open = "menu.the-panel-is-not-open": "The panel is not open.";
    /// Menu text: The layout is locked.
    menu_the_layout_is_locked = "menu.the-layout-is-locked": "The layout is locked.";
    /// Menu text: Preview and Program, and the last open stack of the centre, stay open.
    menu_preview_and_program_and_the_last = "menu.preview-and-program-and-the-last": "Preview and Program, and the last open stack of the centre, stay open.";
    /// Menu text: Only a panel in the left or right area can run the full height.
    menu_only_a_panel_in_the_left = "menu.only-a-panel-in-the-left": "Only a panel in the left or right area can run the full height.";
    /// Menu text: This window has one tab stack.
    menu_this_window_has_one_tab_stack = "menu.this-window-has-one-tab-stack": "This window has one tab stack.";
    /// Menu text: List
    menu_list = "menu.list": "List";
    /// Menu text: Grid
    menu_grid = "menu.grid": "Grid";
    /// Menu text: There are five tracks with Master, the most a canvas has.
    menu_there_are_five_tracks_with_master = "menu.there-are-five-tracks-with-master": "There are five tracks with Master, the most a canvas has.";
    /// Menu text: The source has no sound in the Mixer.
    menu_the_source_has_no_sound_in = "menu.the-source-has-no-sound-in": "The source has no sound in the Mixer.";
    /// Menu text: The track is gone.
    menu_the_track_is_gone = "menu.the-track-is-gone": "The track is gone.";
    /// Menu text: Safe areas
    menu_safe_areas = "menu.safe-areas": "Safe areas";
    /// Menu text: Centre lines
    menu_centre_lines = "menu.centre-lines": "Centre lines";
    /// Menu text: Align to other sources
    menu_align_to_other_sources = "menu.align-to-other-sources": "Align to other sources";
    /// Menu text: Fit
    menu_fit = "menu.fit": "Fit";
    /// Menu text: Window
    menu_window = "menu.window": "Window";
    /// Menu text: Exact pixels
    menu_exact_pixels = "menu.exact-pixels": "Exact pixels";
    /// Menu text: Canvas size
    menu_canvas_size = "menu.canvas-size": "Canvas size";
    /// Menu text: Fill screen
    menu_fill_screen = "menu.fill-screen": "Fill screen";
    /// Menu text: Nothing to undo.
    menu_nothing_to_undo = "menu.nothing-to-undo": "Nothing to undo.";
    /// Menu text: Nothing to redo.
    menu_nothing_to_redo = "menu.nothing-to-redo": "Nothing to redo.";
    /// Menu text: No other scene has a source to add.
    menu_no_other_scene_has_a_source = "menu.no-other-scene-has-a-source": "No other scene has a source to add.";
    /// Menu text: No source is named.
    menu_no_source_is_named = "menu.no-source-is-named": "No source is named.";
    /// Menu text: The scene uses the source's own level.
    menu_the_scene_uses_the_source_s = "menu.the-scene-uses-the-source-s": "The scene uses the source's own level.";
    /// Menu text: The last scene cannot be removed.
    menu_the_last_scene_cannot_be_removed = "menu.the-last-scene-cannot-be-removed": "The last scene cannot be removed.";
    /// Menu text: This scene is already the first.
    menu_this_scene_is_already_the_first = "menu.this-scene-is-already-the-first": "This scene is already the first.";
    /// Menu text: This scene is already the last.
    menu_this_scene_is_already_the_last = "menu.this-scene-is-already-the-last": "This scene is already the last.";
    /// Menu text: Choose which way to move the scene.
    menu_choose_which_way_to_move_the = "menu.choose-which-way-to-move-the": "Choose which way to move the scene.";
    /// Menu text: No scene is at this position.
    menu_no_scene_is_at_this_position = "menu.no-scene-is-at-this-position": "No scene is at this position.";
    /// Menu text: Copy a source's attributes first.
    menu_copy_a_source_s_attributes_first = "menu.copy-a-source-s-attributes-first": "Copy a source's attributes first.";
    /// Menu text: That filter type is not available for a track.
    menu_that_filter_type_is_not_available = "menu.that-filter-type-is-not-available": "That filter type is not available for a track.";
    /// Menu text: That filter type is not available for this source.
    menu_that_filter_type_is_not_available_2 = "menu.that-filter-type-is-not-available-2": "That filter type is not available for this source.";
    /// Menu text: This source has nothing to open again.
    menu_this_source_has_nothing_to_open = "menu.this-source-has-nothing-to-open": "This source has nothing to open again.";
    /// Menu text: This source has no settings window.
    menu_this_source_has_no_settings_window = "menu.this-source-has-no-settings-window": "This source has no settings window.";
    /// Menu text: Loudness is not shown.
    menu_loudness_is_not_shown = "menu.loudness-is-not-shown": "Loudness is not shown.";
    /// Menu text: Every source is hidden.
    menu_every_source_is_hidden = "menu.every-source-is-hidden": "Every source is hidden.";
    /// Menu text: No shown source is muted.
    menu_no_shown_source_is_muted = "menu.no-shown-source-is-muted": "No shown source is muted.";
    /// Menu text: No source is hidden.
    menu_no_source_is_hidden = "menu.no-source-is-hidden": "No source is hidden.";
    /// Menu text: Studio mode is off.
    menu_studio_mode_is_off = "menu.studio-mode-is-off": "Studio mode is off.";
    /// Menu text: This source has no layer.
    menu_this_source_has_no_layer = "menu.this-source-has-no-layer": "This source has no layer.";
    /// Menu text: Unlock the source to change its layer order.
    menu_unlock_the_source_to_change_its_2 = "menu.unlock-the-source-to-change-its-2": "Unlock the source to change its layer order.";
    /// Menu text: This source is already the top layer.
    menu_this_source_is_already_the_top = "menu.this-source-is-already-the-top": "This source is already the top layer.";
    /// Menu text: This source is already the bottom layer.
    menu_this_source_is_already_the_bottom = "menu.this-source-is-already-the-bottom": "This source is already the bottom layer.";
    /// Menu text: Say whether to move the source forward or back.
    menu_say_whether_to_move_the_source = "menu.say-whether-to-move-the-source": "Say whether to move the source forward or back.";
    /// Menu text: This source has no picture filters.
    menu_this_source_has_no_picture_filters = "menu.this-source-has-no-picture-filters": "This source has no picture filters.";
    /// Menu text: This source has no target to change.
    menu_this_source_has_no_target_to = "menu.this-source-has-no-target-to": "This source has no target to change.";
    /// Menu text: This source has no sound.
    menu_this_source_has_no_sound = "menu.this-source-has-no-sound": "This source has no sound.";
    /// Menu text: This source has no picture.
    menu_this_source_has_no_picture = "menu.this-source-has-no-picture": "This source has no picture.";
    /// Menu text: Say which Properties tab to open.
    menu_say_which_properties_tab_to_open = "menu.say-which-properties-tab-to-open": "Say which Properties tab to open.";
    /// Menu text: This area has no panels.
    menu_this_area_has_no_panels = "menu.this-area-has-no-panels": "This area has no panels.";
    /// Menu text: No area beside the centre has panels.
    menu_no_area_beside_the_centre_has = "menu.no-area-beside-the-centre-has": "No area beside the centre has panels.";
    /// Menu text: Unknown command.
    menu_unknown_command = "menu.unknown-command": "Unknown command.";
    /// Menu text: There is no layout change to undo.
    menu_there_is_no_layout_change_to = "menu.there-is-no-layout-change-to": "There is no layout change to undo.";
    /// Menu text: There is no layout change to redo.
    menu_there_is_no_layout_change_to_2 = "menu.there-is-no-layout-change-to-2": "There is no layout change to redo.";
    /// Menu text: The width is a whole number of pixels.
    menu_the_width_is_a_whole_number = "menu.the-width-is-a-whole-number": "The width is a whole number of pixels.";
    /// Menu text: Only a built-in workspace has a default layout.
    menu_only_a_built_in_workspace_has = "menu.only-a-built-in-workspace-has": "Only a built-in workspace has a default layout.";
    /// Menu text: The workspace already has its default layout.
    menu_the_workspace_already_has_its_default = "menu.the-workspace-already-has-its-default": "The workspace already has its default layout.";
    /// Menu text: The toolbar already has its default items.
    menu_the_toolbar_already_has_its_default = "menu.the-toolbar-already-has-its-default": "The toolbar already has its default items.";
    /// Menu text: Projectors need macOS or Windows.
    menu_projectors_need_macos_or_windows = "menu.projectors-need-macos-or-windows": "Projectors need macOS or Windows.";
    /// Menu text: Guests are turned off.
    menu_guests_are_turned_off = "menu.guests-are-turned-off": "Guests are turned off.";
    /// Menu text: The size a video call receives from this window.
    menu_the_size_a_video_call_receives = "menu.the-size-a-video-call-receives": "The size a video call receives from this window.";
    /// Menu text: The stream is ending.
    menu_the_stream_is_ending = "menu.the-stream-is-ending": "The stream is ending.";
    /// Menu text: Stop the recording to go live.
    menu_stop_the_recording_to_go_live = "menu.stop-the-recording-to-go-live": "Stop the recording to go live.";
    /// Menu text: The virtual camera is not available on this computer.
    menu_the_virtual_camera_is_not_available = "menu.the-virtual-camera-is-not-available": "The virtual camera is not available on this computer.";
    /// Menu text: Add the virtual camera in Settings, Virtual camera.
    menu_add_the_virtual_camera_in_settings = "menu.add-the-virtual-camera-in-settings": "Add the virtual camera in Settings, Virtual camera.";
    /// Menu text: Hold works while a stream is live.
    menu_hold_works_while_a_stream_is = "menu.hold-works-while-a-stream-is": "Hold works while a stream is live.";
    /// Menu text: Break works while a stream is live or a recording runs.
    menu_break_works_while_a_stream_is = "menu.break-works-while-a-stream-is": "Break works while a stream is live or a recording runs.";
    /// Menu text: Pause works while a recording runs.
    menu_pause_works_while_a_recording_runs = "menu.pause-works-while-a-recording-runs": "Pause works while a recording runs.";
    /// Menu text: Markers are added while a recording runs.
    menu_markers_are_added_while_a_recording = "menu.markers-are-added-while-a-recording": "Markers are added while a recording runs.";
    /// Menu text: Say the width and height in pixels.
    menu_say_the_width_and_height_in = "menu.say-the-width-and-height-in": "Say the width and height in pixels.";
    /// Menu text: Stop the vertical outputs first.
    menu_stop_the_vertical_outputs_first = "menu.stop-the-vertical-outputs-first": "Stop the vertical outputs first.";
    /// Menu text: A clip is being saved.
    menu_a_clip_is_being_saved = "menu.a-clip-is-being-saved": "A clip is being saved.";
    /// Menu text: Arm the replay buffer first.
    menu_arm_the_replay_buffer_first = "menu.arm-the-replay-buffer-first": "Arm the replay buffer first.";
    /// Menu text: The vertical stream is ending.
    menu_the_vertical_stream_is_ending = "menu.the-vertical-stream-is-ending": "The vertical stream is ending.";
    /// Menu text: The vertical recording is starting.
    menu_the_vertical_recording_is_starting = "menu.the-vertical-recording-is-starting": "The vertical recording is starting.";
    /// Menu text: The vertical recording is stopping.
    menu_the_vertical_recording_is_stopping = "menu.the-vertical-recording-is-stopping": "The vertical recording is stopping.";
    /// Menu text: The recording is starting.
    menu_the_recording_is_starting = "menu.the-recording-is-starting": "The recording is starting.";
    /// Menu text: The recording is stopping.
    menu_the_recording_is_stopping = "menu.the-recording-is-stopping": "The recording is stopping.";
    /// Menu text: End the stream to record.
    menu_end_the_stream_to_record = "menu.end-the-stream-to-record": "End the stream to record.";
    /// Menu text: This works while a delayed stream is live.
    menu_this_works_while_a_delayed_stream = "menu.this-works-while-a-delayed-stream": "This works while a delayed stream is live.";
    /// Menu text: The stream is already cut to safe.
    menu_the_stream_is_already_cut_to = "menu.the-stream-is-already-cut-to": "The stream is already cut to safe.";
    /// Menu text: Back to program follows Cut to safe with a still picture.
    menu_back_to_program_follows_cut_to = "menu.back-to-program-follows-cut-to": "Back to program follows Cut to safe with a still picture.";
    /// Menu text: Restore delay follows Cut to safe with the safe scene.
    menu_restore_delay_follows_cut_to_safe = "menu.restore-delay-follows-cut-to-safe": "Restore delay follows Cut to safe with the safe scene.";
    /// A projector's Open command, with its canvas.
    menu_open_projector_named = "menu.open-projector-named": "Open projector: {name}", name: Name;
    /// A projector's Close command, with its canvas.
    menu_close_projector_named = "menu.close-projector-named": "Close projector: {name}", name: Name;
    /// Maximize one panel.
    menu_maximize_named = "menu.maximize-named": "Maximize {name}", name: Name;
    /// Close one panel.
    menu_close_named = "menu.close-named": "Close {name}", name: Name;
    /// A projector size that fills one display.
    menu_full_screen_on = "menu.full-screen-on": "Full screen on {display}", display: Name;
    /// A projector's size row.
    menu_window_size_named = "menu.window-size-named": "{name} window size", name: Name;
    /// A transition that cuts (0 ms), with its name.
    menu_transition_cut = "menu.transition-cut": "{name} (0 ms: a cut)", name: Name;
    /// A transition with its duration in milliseconds.
    menu_transition_ms = "menu.transition-ms": "{name} ({ms} ms)", name: Name, ms: Int;
    /// A Stinger with no file, which cuts.
    menu_transition_no_file = "menu.transition-no-file": "{name} (no file: a cut)", name: Name;
    /// The studio rail has no place in this workspace.
    menu_no_studio_rail = "menu.no-studio-rail": "This workspace has no Preview and Program side by side in the centre.";
    /// A stack that cannot hide.
    menu_no_auto_hide = "menu.no-auto-hide": "Only a stack at the edge of the main window can hide, and not the only stack of the centre.";
}
