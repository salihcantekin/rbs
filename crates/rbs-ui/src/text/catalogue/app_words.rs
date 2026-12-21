//! Short words and sentences the window builds in Rust (rbs-app) that had no message
//! yet: labels, buttons, list entries and notes (ADR-0273 decision 7).

messages! {
    /// A source picker's first entry: no source.
    app_none = "app-words.none": "None";
    /// A noise gate's live bar.
    app_bar_level = "app-words.bar-level": "Level";
    /// A ducker's live bar: the key source's level.
    app_bar_key_level = "app-words.bar-key-level": "Key level";
    /// Add filter's first audio entry: four filters in one step (ADR-0130 decision 10).
    app_voice_chain = "app-words.voice-chain": "Voice chain (4 filters)";
    /// Shown by the window as it is.
    app_w_save_logs = "app-words.save-logs": "Save logs";
    /// Shown by the window as it is.
    app_w_saving_the_logs = "app-words.saving-the-logs": "Saving the logs…";
    /// Shown by the window as it is.
    app_w_this_system_has_no_logs_folder = "app-words.this-system-has-no-logs-folder": "This system has no logs folder.";
    /// Shown by the window as it is.
    app_w_zip_archive = "app-words.zip-archive": "Zip archive";
    /// Shown by the window as it is.
    app_w_it_asked_for_more_than_this_token_holds = "app-words.it-asked-for-more-than-this-token-holds": "It asked for more than this token holds.";
    /// Shown by the window as it is.
    app_w_it_cannot_be_undone_and_allow_actions = "app-words.it-cannot-be-undone-and-allow-actions": "It cannot be undone, and Allow actions that cannot be undone is off.";
    /// Shown by the window as it is.
    app_w_it_could_reach_another_computer = "app-words.it-could-reach-another-computer": "It could reach another computer.";
    /// Shown by the window as it is.
    app_w_it_would_change_what_is_on_air = "app-words.it-would-change-what-is-on-air": "It would change what is on air.";
    /// Shown by the window as it is.
    app_w_other = "app-words.other": "Other";
    /// Shown by the window as it is.
    app_w_paste_into_claude_desktop_config_json = "app-words.paste-into-claude-desktop-config-json": "Paste into claude_desktop_config.json";
    /// Shown by the window as it is.
    app_w_paste_into_mcp_json_vs_code_user = "app-words.paste-into-mcp-json-vs-code-user": "Paste into mcp.json (VS Code user settings, or .vscode in a project)";
    /// Shown by the window as it is.
    app_w_paste_into_mcp_json_in_cursor = "app-words.paste-into-mcp-json-in-cursor": "Paste into mcp.json (in .cursor)";
    /// Shown by the window as it is.
    app_w_run_in_powershell = "app-words.run-in-powershell": "Run in PowerShell";
    /// Shown by the window as it is.
    app_w_run_in_a_terminal = "app-words.run-in-a-terminal": "Run in a terminal";
    /// Shown by the window as it is.
    app_w_the_command_that_starts_the_mcp_server_stdio = "app-words.the-command-that-starts-the-mcp-server-stdio": "The command that starts the MCP server (stdio)";
    /// Shown by the window as it is.
    app_w_effects = "app-words.effects": "Effects";
    /// Shown by the window as it is.
    app_w_its_hue_is_close_to_the_live = "app-words.its-hue-is-close-to-the-live": "Its hue is close to the Live colour. Pick a different hue.";
    /// Shown by the window as it is.
    app_w_looks_like_the_live_colour_so_it = "app-words.looks-like-the-live-colour-so-it": "Looks like the Live colour, so it may be taken for live. Pick a different colour.";
    /// Shown by the window as it is.
    app_w_this_build_s_token_file_has_no_effects = "app-words.this-build-s-token-file-has-no-effects": "This build's token file has no effects.";
    /// Shown by the window as it is.
    app_w_colours = "app-words.colours": "Colours";
    /// Shown by the window as it is.
    app_w_font = "app-words.font": "Font";
    /// Shown by the window as it is.
    app_w_motion = "app-words.motion": "Motion";
    /// Shown by the window as it is.
    app_w_no_font_on_this_computer_has_that = "app-words.no-font-on-this-computer-has-that": "No font on this computer has that in its name.";
    /// Shown by the window as it is.
    app_w_nothing_matches = "app-words.nothing-matches": "Nothing matches";
    /// Shown by the window as it is.
    app_w_shapes = "app-words.shapes": "Shapes";
    /// Shown by the window as it is.
    app_w_spacing_and_size = "app-words.spacing-and-size": "Spacing and size";
    /// Shown by the window as it is.
    app_w_text = "app-words.text": "Text";
    /// Shown by the window as it is.
    app_w_themes_are_not_available_the_token_file = "app-words.themes-are-not-available-the-token-file": "Themes are not available: the token file cannot be read.";
    /// Shown by the window as it is.
    app_w_add_an_action = "app-words.add-an-action": "Add an action.";
    /// Shown by the window as it is.
    app_w_an_action_has_no_command = "app-words.an-action-has-no-command": "An action has no command.";
    /// Shown by the window as it is.
    app_w_any_command = "app-words.any-command": "Any command";
    /// Shown by the window as it is.
    app_w_end_stream = "app-words.end-stream": "End stream";
    /// Shown by the window as it is.
    app_w_give_the_rule_a_name = "app-words.give-the-rule-a-name": "Give the rule a name.";
    /// Shown by the window as it is.
    app_w_go_live = "app-words.go-live": "Go live";
    /// Shown by the window as it is.
    app_w_hide_source = "app-words.hide-source": "Hide source";
    /// Shown by the window as it is.
    app_w_mute_source = "app-words.mute-source": "Mute source";
    /// Shown by the window as it is.
    app_w_save_replay = "app-words.save-replay": "Save replay";
    /// Shown by the window as it is.
    app_w_scene = "app-words.scene": "Scene";
    /// Shown by the window as it is.
    app_w_show_source = "app-words.show-source": "Show source";
    /// Shown by the window as it is.
    app_w_source = "app-words.source": "Source";
    /// Shown by the window as it is.
    app_w_start_recording = "app-words.start-recording": "Start recording";
    /// Shown by the window as it is.
    app_w_stop_recording = "app-words.stop-recording": "Stop recording";
    /// Shown by the window as it is.
    app_w_switch_scene = "app-words.switch-scene": "Switch scene";
    /// Shown by the window as it is.
    app_w_unmute_source = "app-words.unmute-source": "Unmute source";
    /// Shown by the window as it is.
    app_w_it_stops_running_and_cannot_be_brought_back = "app-words.it-stops-running-and-cannot-be-brought-back": "It stops running and cannot be brought back.";
    /// Shown by the window as it is.
    app_w_keep = "app-words.keep": "Keep";
    /// Shown by the window as it is.
    app_w_remove = "app-words.remove": "Remove";
    /// Shown by the window as it is.
    app_w_edit_rule = "app-words.edit-rule": "Edit rule";
    /// Shown by the window as it is.
    app_w_new_rule = "app-words.new-rule": "New rule";
    /// Shown by the window as it is.
    app_w_the_rule_window_cannot_be_opened = "app-words.the-rule-window-cannot-be-opened": "The Rule window cannot be opened.";
    /// Shown by the window as it is.
    app_w_automatic = "app-words.automatic": "Automatic";
    /// Shown by the window as it is.
    app_w_target_bitrate = "app-words.target-bitrate": "Target bitrate";
    /// Shown by the window as it is.
    app_w_this_encoder_makes_no_b_frames = "app-words.this-encoder-makes-no-b-frames": "This encoder makes no B-frames.";
    /// Shown by the window as it is.
    app_w_video_bitrate = "app-words.video-bitrate": "Video bitrate";
    /// Shown by the window as it is.
    app_w_create = "app-words.create": "Create";
    /// Shown by the window as it is.
    app_w_delete = "app-words.delete": "Delete";
    /// Shown by the window as it is.
    app_w_duplicate = "app-words.duplicate": "Duplicate";
    /// Shown by the window as it is.
    app_w_rename = "app-words.rename": "Rename";
    /// Shown by the window as it is.
    app_w_choose_a_folder_of_pictures = "app-words.choose-a-folder-of-pictures": "Choose a folder of pictures";
    /// Shown by the window as it is.
    app_w_choose_a_media_file = "app-words.choose-a-media-file": "Choose a media file";
    /// Shown by the window as it is.
    app_w_choose_a_sound_file = "app-words.choose-a-sound-file": "Choose a sound file";
    /// Shown by the window as it is.
    app_w_sound_files = "app-words.sound-files": "Sound files";
    /// Shown by the window as it is.
    app_w_all_files = "app-words.all-files": "All files";
    /// Shown by the window as it is.
    app_w_image = "app-words.image": "Image";
    /// Shown by the window as it is.
    app_w_import_and_export_need_a_file_dialog = "app-words.import-and-export-need-a-file-dialog": "Import and export need a file dialog, which RBS does not have on this system yet. Copy the files in the profiles or scenes folder of the settings folder instead.";
    /// Shown by the window as it is.
    app_w_media = "app-words.media": "Media";
    /// Shown by the window as it is.
    app_w_web_page = "app-words.web-page": "Web page";
    /// Shown by the window as it is.
    app_w_choose_a_png_image = "app-words.choose-a-png-image": "Choose a PNG image";
    /// Shown by the window as it is.
    app_w_choose_a_page_file = "app-words.choose-a-page-file": "Choose a page file";
    /// Shown by the window as it is.
    app_w_choose_a_text_file = "app-words.choose-a-text-file": "Choose a text file";
    /// Shown by the window as it is.
    app_w_choose_the_stinger_video = "app-words.choose-the-stinger-video": "Choose the stinger video";
    /// Shown by the window as it is.
    app_w_compare_the_phrase = "app-words.compare-the-phrase": "Compare the phrase";
    /// Shown by the window as it is.
    app_w_connecting = "app-words.connecting": "Connecting…";
    /// Shown by the window as it is.
    app_w_live = "app-words.live": "Live";
    /// Shown by the window as it is.
    app_w_not_connected = "app-words.not-connected": "Not connected";
    /// Shown by the window as it is.
    app_w_preparing = "app-words.preparing": "Preparing…";
    /// Shown by the window as it is.
    app_w_sharing_waiting_for_a_guest = "app-words.sharing-waiting-for-a-guest": "Sharing: waiting for a guest";
    /// Shown by the window as it is.
    app_w_the_guest_window_cannot_be_opened = "app-words.the-guest-window-cannot-be-opened": "The guest window cannot be opened.";
    /// Shown by the window as it is.
    app_w_the_host_is_live = "app-words.the-host-is-live": "The host is live.";
    /// Shown by the window as it is.
    app_w_the_host_is_recording = "app-words.the-host-is-recording": "The host is recording.";
    /// Shown by the window as it is.
    app_w_the_studio_is_not_running = "app-words.the-studio-is-not-running": "The studio is not running.";
    /// Shown by the window as it is.
    app_w_disconnecting = "app-words.disconnecting": "Disconnecting…";
    /// Shown by the window as it is.
    app_w_this_slot = "app-words.this-slot": "This slot";
    /// Shown by the window as it is.
    app_w_enter_the_relay_s_password = "app-words.enter-the-relay-s-password": "Enter the relay's password.";
    /// Shown by the window as it is.
    app_w_the_credential_store_is_not_ready_yet = "app-words.the-credential-store-is-not-ready-yet": "The credential store is not ready yet.";
    /// Shown by the window as it is.
    app_w_write_the_relay_as_turn_host_or = "app-words.write-the-relay-as-turn-host-or": "Write the relay as turn:host or turn:host:port (UDP, no IPv6 address) with a user name and password of up to 256 characters.";
    /// Shown by the window as it is.
    app_w_all_encoders_are_in_use = "app-words.all-encoders-are-in-use": "All encoders are in use.";
    /// Shown by the window as it is.
    app_w_four_guests_already_get_a_return_sound = "app-words.four-guests-already-get-a-return-sound": "Four guests already get a return sound.";
    /// Shown by the window as it is.
    app_w_system_default = "app-words.system-default": "System default";
    /// Shown by the window as it is.
    app_w_the_check_was_skipped_so_nothing_is_sent = "app-words.the-check-was-skipped-so-nothing-is-sent": "The check was skipped, so nothing is sent.";
    /// Shown by the window as it is.
    app_w_the_choice_could_not_be_saved = "app-words.the-choice-could-not-be-saved": "The choice could not be saved.";
    /// Shown by the window as it is.
    app_w_the_sound_could_not_be_sent = "app-words.the-sound-could-not-be-sent": "The sound could not be sent.";
    /// Shown by the window as it is.
    app_w_this_guest_has_not_said_whether_they = "app-words.this-guest-has-not-said-whether-they": "This guest has not said whether they use headphones.";
    /// Shown by the window as it is.
    app_w_this_guest_is_not_connected_yet = "app-words.this-guest-is-not-connected-yet": "This guest is not connected yet.";
    /// Shown by the window as it is.
    app_w_this_guest_s_rbs_cannot_receive_a = "app-words.this-guest-s-rbs-cannot-receive-a": "This guest's RBS cannot receive a return sound.";
    /// Shown by the window as it is.
    app_w_your_microphones_already_cancel_echo = "app-words.your-microphones-already-cancel-echo": "Your microphones already cancel echo.";
    /// Shown by the window as it is.
    app_w_echo_cancellation_was_added_to_1_microphone = "app-words.echo-cancellation-was-added-to-1-microphone": "Echo cancellation was added to 1 microphone. Remove it from the microphone's Filters if you do not want it.";
    /// Shown by the window as it is.
    app_w_host_s_limit = "app-words.host-s-limit": "Host's limit";
    /// Shown by the window as it is.
    app_w_not_started = "app-words.not-started": "Not started";
    /// Shown by the window as it is.
    app_w_pair_again = "app-words.pair-again": "Pair again";
    /// Shown by the window as it is.
    app_w_pick_the_canvas_to_send = "app-words.pick-the-canvas-to-send": "Pick the canvas to send.";
    /// Shown by the window as it is.
    app_w_share_program = "app-words.share-program": "Share program";
    /// Shown by the window as it is.
    app_w_disconnected = "app-words.disconnected": "Disconnected";
    /// Shown by the window as it is.
    app_w_another_app_uses_this_shortcut = "app-words.another-app-uses-this-shortcut": "Another app uses this shortcut.";
    /// Shown by the window as it is.
    app_w_global_shortcuts_are_not_available_on_this = "app-words.global-shortcuts-are-not-available-on-this": "Global shortcuts are not available on this system yet";
    /// Shown by the window as it is.
    app_w_this_key_cannot_be_a_global_shortcut_here = "app-words.this-key-cannot-be-a-global-shortcut-here": "This key cannot be a global shortcut here.";
    /// Shown by the window as it is.
    app_w_this_key_cannot_be_used_in_a_shortcut = "app-words.this-key-cannot-be-used-in-a-shortcut": "This key cannot be used in a shortcut";
    /// Shown by the window as it is.
    app_w_give_it_a_name = "app-words.give-it-a-name": "Give it a name.";
    /// Shown by the window as it is.
    app_w_dark = "app-words.dark": "Dark";
    /// Shown by the window as it is.
    app_w_light = "app-words.light": "Light";
    /// Shown by the window as it is.
    app_w_save = "app-words.save": "Save";
    /// Shown by the window as it is.
    app_w_save_as_new_workspace = "app-words.save-as-new-workspace": "Save as new workspace";
    /// Shown by the window as it is.
    app_w_the_settings_window_cannot_be_opened = "app-words.the-settings-window-cannot-be-opened": "The settings window cannot be opened.";
    /// Shown by the window as it is.
    app_w_width_and_height_must_be_even_numbers = "app-words.width-and-height-must-be-even-numbers": "Width and height must be even numbers from 64 to 8192.";
    /// Shown by the window as it is.
    app_w_choose_an_obs_scene_collection = "app-words.choose-an-obs-scene-collection": "Choose an OBS scene collection";
    /// Shown by the window as it is.
    app_w_choose_at_least_one_scene = "app-words.choose-at-least-one-scene": "Choose at least one scene.";
    /// Shown by the window as it is.
    app_w_no_obs_settings_were_found_on_this = "app-words.no-obs-settings-were-found-on-this": "No OBS settings were found on this computer. Choose a scene collection file: in OBS, Scene Collection › Export.";
    /// Shown by the window as it is.
    app_w_no_profile = "app-words.no-profile": "No profile";
    /// Shown by the window as it is.
    app_w_the_import_from_obs_window_cannot_be_opened = "app-words.the-import-from-obs-window-cannot-be-opened": "The Import from OBS window cannot be opened.";
    /// Shown by the window as it is.
    app_w_the_file_is_not_an_obs_scene = "app-words.the-file-is-not-an-obs-scene": "The file is not an OBS scene collection, or it has no scenes.";
    /// Shown by the window as it is.
    app_w_allow = "app-words.allow": "Allow";
    /// Shown by the window as it is.
    app_w_open_system_settings = "app-words.open-system-settings": "Open system settings";
    /// Shown by the window as it is.
    app_w_add_its_microphone_too = "app-words.add-its-microphone-too": "Add its microphone too";
    /// Shown by the window as it is.
    app_w_adds_the_sound_that_goes_with_the = "app-words.adds-the-sound-that-goes-with-the": "Adds the sound that goes with the picture as its own audio source: a display's system sound without RBS's own sound, a window's application sound. Capturing the system sound and another app's sound can play the same audio twice.";
    /// Shown by the window as it is.
    app_w_capture_audio_too = "app-words.capture-audio-too": "Capture audio too";
    /// Shown by the window as it is.
    app_w_connect_the_device_or_open_what_you = "app-words.connect-the-device-or-open-what-you": "Connect the device or open what you want to capture, then look again.";
    /// Shown by the window as it is.
    app_w_looking_for_devices = "app-words.looking-for-devices": "Looking for devices...";
    /// Shown by the window as it is.
    app_w_nothing_of_this_type_was_found = "app-words.nothing-of-this-type-was-found": "Nothing of this type was found";
    /// Shown by the window as it is.
    app_w_reading_the_fonts = "app-words.reading-the-fonts": "Reading the fonts...";
    /// Shown by the window as it is.
    app_w_try_another_word = "app-words.try-another-word": "Try another word.";
    /// Shown by the window as it is.
    app_w_not_available_on_linux_yet = "app-words.not-available-on-linux-yet": "Not available on Linux yet";
    /// Shown by the window as it is.
    app_w_not_available_on_macos_yet = "app-words.not-available-on-macos-yet": "Not available on macOS yet";
    /// Shown by the window as it is.
    app_w_host_view_closed_open_it_again_in = "app-words.host-view-closed-open-it-again-in": "Host view closed. Open it again in Settings › Guests.";
    /// Shown by the window as it is.
    app_w_all_sample_scenes_and_profiles_are_already = "app-words.all-sample-scenes-and-profiles-are-already": "All sample scenes and profiles are already added.";
    /// Shown by the window as it is.
    app_w_this_copy_of_rbs_came_without_sample_scenes = "app-words.this-copy-of-rbs-came-without-sample-scenes": "This copy of RBS came without sample scenes.";
    /// Shown by the window as it is.
    app_w_choose = "app-words.choose": "Choose";
    /// Shown by the window as it is.
    app_w_choose_a_running_app = "app-words.choose-a-running-app": "Choose a running app";
    /// Shown by the window as it is.
    app_w_choose_a_scene = "app-words.choose-a-scene": "Choose a scene";
    /// Shown by the window as it is.
    app_w_choose_a_source = "app-words.choose-a-source": "Choose a source";
    /// First entry of an optional scene list: no scene chosen (any scene).
    app_w_any_scene = "app-words.any-scene": "Any scene";
    /// First entry of an optional source list: no source chosen (any source).
    app_w_any_source = "app-words.any-source": "Any source";
    /// Shown by the window as it is.
    app_w_mon = "app-words.mon": "Mon";
    /// Shown by the window as it is.
    app_w_tue = "app-words.tue": "Tue";
    /// Shown by the window as it is.
    app_w_wed = "app-words.wed": "Wed";
    /// Shown by the window as it is.
    app_w_thu = "app-words.thu": "Thu";
    /// Shown by the window as it is.
    app_w_fri = "app-words.fri": "Fri";
    /// Shown by the window as it is.
    app_w_sat = "app-words.sat": "Sat";
    /// Shown by the window as it is.
    app_w_sun = "app-words.sun": "Sun";
    /// Shown by the window as it is.
    app_w_running_apps = "app-words.running-apps": "Running apps";
    /// Shown by the window as it is.
    app_w_suggestions = "app-words.suggestions": "Suggestions";
    /// Shown by the window as it is.
    app_w_keep_own_levels = "app-words.keep-own-levels": "Keep own levels";
    /// Shown by the window as it is.
    app_w_use_shared_levels = "app-words.use-shared-levels": "Use shared levels";
    /// Shown by the window as it is.
    app_w_all = "app-words.all": "All";
    /// Shown by the window as it is.
    app_w_command = "app-words.command": "Command";
    /// Shown by the window as it is.
    app_w_control = "app-words.control": "Control";
    /// Shown by the window as it is.
    app_w_option = "app-words.option": "Option";
    /// Shown by the window as it is.
    app_w_in_another_scene_collection_runs_nothing_until = "app-words.in-another-scene-collection-runs-nothing-until": "In another scene collection: runs nothing until it is in use.";
    /// Shown by the window as it is.
    app_w_its_global_shortcut_starts_or_ends_the = "app-words.its-global-shortcut-starts-or-ends-the": "Its global shortcut starts or ends the stream without asking.";
    /// Shown by the window as it is.
    app_w_its_global_shortcut_starts_or_stops_the = "app-words.its-global-shortcut-starts-or-stops-the": "Its global shortcut starts or stops the recording without asking.";
    /// Shown by the window as it is.
    app_w_not_available_no_command_has_this_id = "app-words.not-available-no-command-has-this-id": "Not available: no command has this id in this version.";
    /// Shown by the window as it is.
    app_w_not_found_this_choice_does_not_exist_now = "app-words.not-found-this-choice-does-not-exist-now": "Not found: this choice does not exist now.";
    /// Shown by the window as it is.
    app_w_shortcuts_run_commands_while_an_rbs_window = "app-words.shortcuts-run-commands-while-an-rbs-window": "Shortcuts run commands while an RBS window is in front. Global shortcuts also work while another app is in front, or RBS has no window open; they start and stop outputs without asking.";
    /// Shown by the window as it is.
    app_w_streaming_is_off = "app-words.streaming-is-off": "Streaming is off";
    /// Shown by the window as it is.
    app_w_the_second_copy_of_rbs_is_already_running = "app-words.the-second-copy-of-rbs-is-already-running": "The second copy of RBS is already running.";
    /// Shown by the window as it is.
    app_w_automatic_best_available = "app-words.automatic-best-available": "Automatic (best available)";
    /// Shown by the window as it is.
    app_w_canvas_height_must_be_a_whole_number = "app-words.canvas-height-must-be-a-whole-number": "Canvas height must be a whole number of pixels.";
    /// Shown by the window as it is.
    app_w_canvas_width_must_be_a_whole_number = "app-words.canvas-width-must-be-a-whole-number": "Canvas width must be a whole number of pixels.";
    /// Shown by the window as it is.
    app_w_custom = "app-words.custom": "Custom";
    /// Shown by the window as it is.
    app_w_end_the_stream_before_changing_the_canvas = "app-words.end-the-stream-before-changing-the-canvas": "End the stream before changing the canvas.";
    /// Shown by the window as it is.
    app_w_long_side_must_be_a_whole_number_of_pixels = "app-words.long-side-must-be-a-whole-number-of-pixels": "Long side must be a whole number of pixels.";
    /// Shown by the window as it is.
    app_w_no_server_yet = "app-words.no-server-yet": "No server yet";
    /// Shown by the window as it is.
    app_w_not_running = "app-words.not-running": "Not running";
    /// Shown by the window as it is.
    app_w_scene_collections_can_be_switched_once_the = "app-words.scene-collections-can-be-switched-once-the": "Scene collections can be switched once the studio runs.";
    /// Shown by the window as it is.
    app_w_set_up_the_vertical_stream_in_settings = "app-words.set-up-the-vertical-stream-in-settings": "Set up the vertical stream in Settings, Stream.";
    /// Shown by the window as it is.
    app_w_stop_the_recording_before_changing_the_canvas = "app-words.stop-the-recording-before-changing-the-canvas": "Stop the recording before changing the canvas.";
    /// Shown by the window as it is.
    app_w_the_canvas_can_be_changed_once_the = "app-words.the-canvas-can-be-changed-once-the": "The canvas can be changed once the studio runs.";
    /// Shown by the window as it is.
    app_w_the_folder_must_be_a_full_path = "app-words.the-folder-must-be-a-full-path": "The folder must be a full path, for example C:\\Videos.";
    /// Shown by the window as it is.
    app_w_the_only_output_profile_cannot_be_deleted = "app-words.the-only-output-profile-cannot-be-deleted": "The only output profile cannot be deleted. Make another first.";
    /// Shown by the window as it is.
    app_w_the_stream_did_not_start_no_stream = "app-words.the-stream-did-not-start-no-stream": "The stream did not start: no stream key is saved. Enter it in Settings, Stream.";
    /// Shown by the window as it is.
    app_w_the_studio_is_still_restarting = "app-words.the-studio-is-still-restarting": "The studio is still restarting.";
    /// Shown by the window as it is.
    app_w_this_canvas_has_no_other_prepared_size = "app-words.this-canvas-has-no-other-prepared-size": "This canvas has no other prepared size.";
    /// Shown by the window as it is.
    app_w_this_display = "app-words.this-display": "This display";
    /// Shown by the window as it is.
    app_w_all_fonts = "app-words.all-fonts": "All fonts";
    /// Shown by the window as it is.
    app_w_choose_the_ndi_source_on_your_local_network = "app-words.choose-the-ndi-source-on-your-local-network": "Choose the NDI source on your local network.";
    /// Shown by the window as it is.
    app_w_choose_the_application_to_capture_all_its = "app-words.choose-the-application-to-capture-all-its": "Choose the application to capture: all its windows, menus and pop-ups. For a single window, Window capture is lighter.";
    /// Shown by the window as it is.
    app_w_choose_the_application_to_hear = "app-words.choose-the-application-to-hear": "Choose the application to hear.";
    /// Shown by the window as it is.
    app_w_choose_the_camera_to_add = "app-words.choose-the-camera-to-add": "Choose the camera to add.";
    /// Shown by the window as it is.
    app_w_choose_the_microphone_or_input_to_add = "app-words.choose-the-microphone-or-input-to-add": "Choose the microphone or input to add.";
    /// Shown by the window as it is.
    app_w_choose_the_screen_to_capture = "app-words.choose-the-screen-to-capture": "Choose the screen to capture.";
    /// Shown by the window as it is.
    app_w_choose_the_sound_output_to_capture = "app-words.choose-the-sound-output-to-capture": "Choose the sound output to capture.";
    /// Shown by the window as it is.
    app_w_choose_the_window_to_capture = "app-words.choose-the-window-to-capture": "Choose the window to capture.";
    /// Shown by the window as it is.
    app_w_choose_what_to_add = "app-words.choose-what-to-add": "Choose what to add.";
    /// Shown by the window as it is.
    app_w_current = "app-words.current": "Current";
    /// Shown by the window as it is.
    app_w_default = "app-words.default": "Default";
    /// Shown by the window as it is.
    app_w_full_screen = "app-words.full-screen": "Full screen";
    /// Shown by the window as it is.
    app_w_has_a_microphone = "app-words.has-a-microphone": "Has a microphone";
    /// Shown by the window as it is.
    app_w_main = "app-words.main": "Main";
    /// Shown by the window as it is.
    app_w_mic = "app-words.mic": "Mic";
    /// Shown by the window as it is.
    app_w_not_shown = "app-words.not-shown": "Not shown";
    /// Shown by the window as it is.
    app_w_opens_the_system_s_picker = "app-words.opens-the-system-s-picker": "Opens the system's picker";
    /// Shown by the window as it is.
    app_w_other_windows = "app-words.other-windows": "Other windows";
    /// Shown by the window as it is.
    app_w_place_a_source_that_other_scenes_already_use = "app-words.place-a-source-that-other-scenes-already-use": "Place a source that other scenes already use.";
    /// Shown by the window as it is.
    app_w_system_font = "app-words.system-font": "System font";
    /// Shown by the window as it is.
    app_w_the_text_is_drawn_in_the_font_you_pick = "app-words.the-text-is-drawn-in-the-font-you-pick": "The text is drawn in the font you pick.";
    /// Shown by the window as it is.
    app_w_used_recently = "app-words.used-recently": "Used recently";
    /// Shown by the window as it is.
    app_w_another_program_rbs_cli_is_changing_the = "app-words.another-program-rbs-cli-is-changing-the": "Another program (rbs-cli) is changing the settings. Try again.";
    /// Shown by the window as it is.
    app_w_stopped_ai_tools_cannot_use_rbs_stopping = "app-words.stopped-ai-tools-cannot-use-rbs-stopping": "Stopped. AI tools cannot use RBS. Stopping is not a lock against other programs of your user account.";
    /// Shown by the window as it is.
    app_w_the_ai_tools_token_was_revoked_press = "app-words.the-ai-tools-token-was-revoked-press": "The AI tools token was revoked. Press New token to connect AI tools again.";
    /// Shown by the window as it is.
    app_w_none_of_the_checked_sources_takes_this = "app-words.none-of-the-checked-sources-takes-this": "None of the checked sources takes this.";
    /// Shown by the window as it is.
    app_w_not_undone_by_undo = "app-words.not-undone-by-undo": "Not undone by Undo.";
    /// Shown by the window as it is.
    app_w_not_undone_by_undo_in_a_scene = "app-words.not-undone-by-undo-in-a-scene": "Not undone by Undo. In a scene with its own levels, the scene's level is heard.";
    /// Shown by the window as it is.
    app_w_the_source_opens_again_with_these_options = "app-words.the-source-opens-again-with-these-options": "The source opens again with these options.";
    /// Shown by the window as it is.
    app_w_this_source_has_none = "app-words.this-source-has-none": "This source has none.";
    /// Shown by the window as it is.
    app_w_enter_the_server_first = "app-words.enter-the-server-first": "Enter the server first.";
    /// Shown by the window as it is.
    app_w_that_destination_is_no_longer_there = "app-words.that-destination-is-no-longer-there": "That destination is no longer there.";
    /// Shown by the window as it is.
    app_w_wait_until_the_last_change_is_saved = "app-words.wait-until-the-last-change-is-saved": "Wait until the last change is saved.";
    /// Shown by the window as it is.
    app_w_connection = "app-words.connection": "Connection";
    /// Shown by the window as it is.
    app_w_dropped_while_the_connection_was_slow_or = "app-words.dropped-while-the-connection-was-slow-or": "Dropped while the connection was slow or down";
    /// Shown by the window as it is.
    app_w_engine = "app-words.engine": "Engine";
    /// Shown by the window as it is.
    app_w_frames_dropped = "app-words.frames-dropped": "Frames dropped";
    /// Shown by the window as it is.
    app_w_frames_encoded = "app-words.frames-encoded": "Frames encoded";
    /// Shown by the window as it is.
    app_w_late_audio_ticks = "app-words.late-audio-ticks": "Late audio ticks";
    /// Shown by the window as it is.
    app_w_late_render_ticks = "app-words.late-render-ticks": "Late render ticks";
    /// Shown by the window as it is.
    app_w_packets_written = "app-words.packets-written": "Packets written";
    /// Shown by the window as it is.
    app_w_recent = "app-words.recent": "Recent";
    /// Shown by the window as it is.
    app_w_reconnect_attempts = "app-words.reconnect-attempts": "Reconnect attempts";
    /// Shown by the window as it is.
    app_w_recording = "app-words.recording": "Recording";
    /// Shown by the window as it is.
    app_w_stream = "app-words.stream": "Stream";
    /// Shown by the window as it is.
    app_w_the_hold_scene_could_not_open_showing = "app-words.the-hold-scene-could-not-open-showing": "The hold scene could not open: showing the last frame";
    /// Shown by the window as it is.
    app_w_the_hold_scene_s_sound_failed_sending = "app-words.the-hold-scene-s-sound-failed-sending": "The hold scene's sound failed: sending silence";
    /// Shown by the window as it is.
    app_w_the_output_profile_is_still_loading = "app-words.the-output-profile-is-still-loading": "The output profile is still loading.";
    /// Shown by the window as it is.
    app_w_no_playback_device_can_be_used_on = "app-words.no-playback-device-can-be-used-on": "No playback device can be used on this computer.";
    /// Shown by the window as it is.
    app_w_not_in_use_turn_on_the_monitor = "app-words.not-in-use-turn-on-the-monitor": "Not in use. Turn on the monitor of a source in the Mixer to hear it here.";
    /// Shown by the window as it is.
    app_w_opening_the_device = "app-words.opening-the-device": "Opening the device…";
    /// Shown by the window as it is.
    app_w_saved_device = "app-words.saved-device": "Saved device";
    /// Shown by the window as it is.
    app_w_saved_device_not_connected = "app-words.saved-device-not-connected": "Saved device (not connected)";
    /// Shown by the window as it is.
    app_w_leave_out = "app-words.leave-out": "Leave out";
    /// Shown by the window as it is.
    app_w_select_three_or_more_sources_with_a = "app-words.select-three-or-more-sources-with-a": "Select three or more sources with a picture first (Ctrl or Cmd+click).";
    /// Shown by the window as it is.
    app_w_select_two_or_more_sources_with_a = "app-words.select-two-or-more-sources-with-a": "Select two or more sources with a picture first (Ctrl or Cmd+click).";
    /// Shown by the window as it is.
    app_w_global_sources_cannot_be_grouped = "app-words.global-sources-cannot-be-grouped": "Global sources cannot be grouped.";
    /// Shown by the window as it is.
    app_w_select_two_or_more_sources_first_ctrl = "app-words.select-two-or-more-sources-first-ctrl": "Select two or more sources first (Ctrl or Cmd+click).";
    /// Shown by the window as it is.
    app_w_the_selected_source_is_not_in_a_group = "app-words.the-selected-source-is-not-in-a-group": "The selected source is not in a group.";
    /// Shown by the window as it is.
    app_w_these_sources_are_a_group_already = "app-words.these-sources-are-a-group-already": "These sources are a group already.";
    /// Shown by the window as it is.
    app_w_another_program_rbs_cli_is_changing_the_2 = "app-words.another-program-rbs-cli-is-changing-the-2": "Another program (rbs-cli) is changing the remote control settings. Try again.";
    /// Shown by the window as it is.
    app_w_no_png_or_jpeg_pictures_in_this_folder = "app-words.no-png-or-jpeg-pictures-in-this-folder": "No PNG or JPEG pictures in this folder.";
    /// Shown by the window as it is.
    app_w_the_folder_cannot_be_read = "app-words.the-folder-cannot-be-read": "The folder cannot be read.";
    /// Shown by the window as it is.
    app_w_the_pictures_are_listed_when_the_slide = "app-words.the-pictures-are-listed-when-the-slide": "The pictures are listed when the slide show is shown.";
    /// Shown by the window as it is.
    app_w_access_denied = "app-words.access-denied": "Access denied";
    /// Shown by the window as it is.
    app_w_application_not_running = "app-words.application-not-running": "Application not running";
    /// Shown by the window as it is.
    app_w_audio_output_not_found = "app-words.audio-output-not-found": "Audio output not found";
    /// Shown by the window as it is.
    app_w_camera_access_denied = "app-words.camera-access-denied": "Camera access denied";
    /// Shown by the window as it is.
    app_w_camera_in_use_by_another_app = "app-words.camera-in-use-by-another-app": "Camera in use by another app";
    /// Shown by the window as it is.
    app_w_camera_unplugged = "app-words.camera-unplugged": "Camera unplugged";
    /// Shown by the window as it is.
    app_w_display_disconnected = "app-words.display-disconnected": "Display disconnected";
    /// Shown by the window as it is.
    app_w_in_use_by_another_app = "app-words.in-use-by-another-app": "In use by another app";
    /// Shown by the window as it is.
    app_w_microphone_access_denied = "app-words.microphone-access-denied": "Microphone access denied";
    /// Shown by the window as it is.
    app_w_microphone_not_found = "app-words.microphone-not-found": "Microphone not found";
    /// Shown by the window as it is.
    app_w_not_available = "app-words.not-available": "Not available";
    /// Shown by the window as it is.
    app_w_not_shown_closed = "app-words.not-shown-closed": "Not shown, closed";
    /// Shown by the window as it is.
    app_w_running = "app-words.running": "Running";
    /// Shown by the window as it is.
    app_w_source_not_found = "app-words.source-not-found": "Source not found";
    /// Shown by the window as it is.
    app_w_this_source_s_type_is_not_installed = "app-words.this-source-s-type-is-not-installed": "This source's type is not installed. Its settings are kept.";
    /// Shown by the window as it is.
    app_w_window_closed = "app-words.window-closed": "Window closed";
    /// Shown by the window as it is.
    app_w_unknown_type = "app-words.unknown-type": "Unknown type";
    /// Shown by the window as it is.
    app_w_this_system_does_not_let_apps_see = "app-words.this-system-does-not-let-apps-see": "This system does not let apps see the keys you press.";
    /// Shown by the window as it is.
    app_w_master_is_the_main_mix_choose_another_name = "app-words.master-is-the-main-mix-choose-another-name": "Master is the main mix: choose another name.";
    /// Shown by the window as it is.
    app_w_no_window_is_on_this_display = "app-words.no-window-is-on-this-display": "No window is on this display.";
    /// Shown by the window as it is.
    app_w_between_rows_of_fields = "app-words.between-rows-of-fields": "Between rows of fields";
    /// Shown by the window as it is.
    app_w_between_sections_of_the_studio_panels = "app-words.between-sections-of-the-studio-panels": "Between sections of the studio panels";
    /// Shown by the window as it is.
    app_w_buttons_with_text_at_most_half_the = "app-words.buttons-with-text-at-most-half-the": "Buttons with text; at most half the small control height";
    /// Shown by the window as it is.
    app_w_buttons_fields_drop_downs_list_rows = "app-words.buttons-fields-drop-downs-list-rows": "Buttons, fields, drop-downs, list rows";
    /// Shown by the window as it is.
    app_w_dense_buttons_icon_buttons_small_fields = "app-words.dense-buttons-icon-buttons-small-fields": "Dense buttons, icon buttons, small fields";
    /// Shown by the window as it is.
    app_w_fields_drop_downs_checkboxes_list_rows = "app-words.fields-drop-downs-checkboxes-list-rows": "Fields, drop-downs, checkboxes, list rows";
    /// Shown by the window as it is.
    app_w_gaps_around_groups_of_rows = "app-words.gaps-around-groups-of-rows": "Gaps around groups of rows";
    /// Shown by the window as it is.
    app_w_gaps_between_the_parts_of_a_control = "app-words.gaps-between-the-parts-of-a-control": "Gaps between the parts of a control";
    /// Shown by the window as it is.
    app_w_gaps_inside_controls_and_rows = "app-words.gaps-inside-controls-and-rows": "Gaps inside controls and rows";
    /// Shown by the window as it is.
    app_w_inside_docked_panels_and_settings_cards = "app-words.inside-docked-panels-and-settings-cards": "Inside docked panels and Settings cards";
    /// Shown by the window as it is.
    app_w_large_gaps_in_pages_and_popups = "app-words.large-gaps-in-pages-and-popups": "Large gaps in pages and popups";
    /// Shown by the window as it is.
    app_w_large_rows_and_buttons = "app-words.large-rows-and-buttons": "Large rows and buttons";
    /// Shown by the window as it is.
    app_w_outlines_of_fields_and_cards_and_dividers = "app-words.outlines-of-fields-and-cards-and-dividers": "Outlines of fields and cards, and dividers";
    /// Shown by the window as it is.
    app_w_settings_cards_and_dialog_cards = "app-words.settings-cards-and-dialog-cards": "Settings cards and dialog cards";
    /// Shown by the window as it is.
    app_w_switches_segmented_controls_tabs_menus_selected = "app-words.switches-segmented-controls-tabs-menus-selected": "Switches, segmented controls, tabs, menus, selected rows";
    /// Shown by the window as it is.
    app_w_the_plate_behind_a_button_s_icon = "app-words.the-plate-behind-a-button-s-icon": "The plate behind a button's icon";
    /// Shown by the window as it is.
    app_w_the_smallest_gaps_inside_controls = "app-words.the-smallest-gaps-inside-controls": "The smallest gaps inside controls";
    /// Shown by the window as it is.
    app_w_the_measure_sync_offset_window_cannot_be = "app-words.the-measure-sync-offset-window-cannot-be": "The Measure sync offset window cannot be opened.";
    /// Shown by the window as it is.
    app_w_the_source_settings_window_cannot_be_opened = "app-words.the-source-settings-window-cannot-be-opened": "The source settings window cannot be opened.";
    /// Shown by the window as it is.
    app_w_this_window_cannot_be_opened = "app-words.this-window-cannot-be-opened": "This window cannot be opened.";
    /// Shown by the window as it is.
    app_w_the_filters_window_cannot_be_opened = "app-words.the-filters-window-cannot-be-opened": "The Filters window cannot be opened.";
    /// Shown by the window as it is.
    app_w_add = "app-words.add": "Add";
    /// Shown by the window as it is.
    app_w_add_track = "app-words.add-track": "Add track";
    /// Shown by the window as it is.
    app_w_rename_track = "app-words.rename-track": "Rename track";
    /// Shown by the window as it is.
    app_w_add_the_virtual_camera_in_settings_virtual = "app-words.add-the-virtual-camera-in-settings-virtual": "Add the virtual camera in Settings, Virtual camera.";
    /// Shown by the window as it is.
    app_w_another_copy_of_rbs_is_already_using = "app-words.another-copy-of-rbs-is-already-using": "Another copy of RBS is already using the virtual camera.";
    /// Shown by the window as it is.
    app_w_starting_the_virtual_camera = "app-words.starting-the-virtual-camera": "Starting the virtual camera…";
    /// Shown by the window as it is.
    app_w_the_camera_is_not_added = "app-words.the-camera-is-not-added": "The camera is not added.";
    /// Shown by the window as it is.
    app_w_add_the_camera_first = "app-words.add-the-camera-first": "Add the camera first.";
    /// Shown by the window as it is.
    app_w_added_apps_on_this_computer_can_list = "app-words.added-apps-on-this-computer-can-list": "Added: apps on this computer can list RBS Virtual Camera.";
    /// Shown by the window as it is.
    app_w_adding_the_camera_windows_may_ask_for = "app-words.adding-the-camera-windows-may-ask-for": "Adding the camera… Windows may ask for administrator approval.";
    /// Shown by the window as it is.
    app_w_applies_when_the_app_using_the_camera_closes = "app-words.applies-when-the-app-using-the-camera-closes": "Applies when the app using the camera closes.";
    /// Shown by the window as it is.
    app_w_checking_the_camera = "app-words.checking-the-camera": "Checking the camera…";
    /// Shown by the window as it is.
    app_w_not_added = "app-words.not-added": "Not added";
    /// Shown by the window as it is.
    app_w_not_sending_apps_show_a_still_picture = "app-words.not-sending-apps-show-a-still-picture": "Not sending: apps show a still picture.";
    /// Shown by the window as it is.
    app_w_removing_the_camera_from_windows_windows_asks = "app-words.removing-the-camera-from-windows-windows-asks": "Removing the camera from Windows… Windows asks for administrator approval.";
    /// Shown by the window as it is.
    app_w_removing_the_camera = "app-words.removing-the-camera": "Removing the camera…";
    /// Shown by the window as it is.
    app_w_starting = "app-words.starting": "Starting…";
    /// Shown by the window as it is.
    app_w_stop_sending_to_change_the_picture = "app-words.stop-sending-to-change-the-picture": "Stop sending to change the picture.";
    /// Shown by the window as it is.
    app_w_what_apps_get_rbs_scales_the_program = "app-words.what-apps-get-rbs-scales-the-program": "What apps get: RBS scales the program to this size.";
    /// Shown by the window as it is.
    app_w_the_voice_check_window_cannot_be_opened = "app-words.the-voice-check-window-cannot-be-opened": "The Voice check window cannot be opened.";
    /// Shown by the window as it is.
    app_w_remove_rule = "app-words.remove-rule": "Remove the rule {name}?", name: Name;
    /// Shown by the window as it is.
    app_w_setting_not_saved = "app-words.setting-not-saved": "The setting was not saved: {why}", why: Detail;
    /// Shown by the window as it is.
    app_w_params_not_object = "app-words.params-not-object": "The parameters of {method} are not a JSON object.", method: Name;
    /// Shown by the window as it is.
    app_w_echo_added = "app-words.echo-added": "Echo cancellation was added to {n} microphone. Remove it from the microphone's Filters if you do not want it." / "Echo cancellation was added to {n} microphones. Remove it from a microphone's Filters if you do not want it.", n: Count;
    /// Shown by the window as it is.
    app_w_shortcut_refused = "app-words.shortcut-refused": "The system refused this shortcut: {why}.", why: Detail;
    /// Shown by the window as it is.
    app_w_stop_own_levels = "app-words.stop-own-levels": "Stop using own levels in {name}?", name: Name;
    /// Shown by the window as it is.
    app_w_studio_starting = "app-words.studio-starting": "The studio is starting.";
    /// Shown by the window as it is.
    app_w_no_answer = "app-words.no-answer": "RBS is already running but did not respond. Try again in a moment.";
    /// Shown by the window as it is.
    app_w_mac_shortcut_note = "app-words.mac-shortcut-note": "System shortcuts win over RBS, and global shortcuts pause while another app asks for a password. Letters of global shortcuts are the keys of a US keyboard.";
    /// Shown by the window as it is.
    app_w_linux_shortcut_note = "app-words.linux-shortcut-note": "Global shortcuts are not available on Linux yet.";
    /// Shown by the window as it is.
    app_w_ai_start_once_studio = "app-words.ai-start-once-studio": "AI tools start once the studio runs. Try again in a moment.";
    /// Shown by the window as it is.
    app_w_ai_did_not_start = "app-words.ai-did-not-start": "AI tools did not start.";
    /// Shown by the window as it is.
    app_w_ai_stopped_with_studio = "app-words.ai-stopped-with-studio": "AI tools stopped because the studio stopped.";
    /// Shown by the window as it is.
    app_w_remote_settings_busy = "app-words.remote-settings-busy": "another program (rbs-cli) was changing the remote control settings. Turn access from other computers off and on again";
    /// Shown by the window as it is.
    app_w_vcam_work_failed = "app-words.vcam-work-failed": "RBS could not start the work on the camera.";
    /// Shown by the window as it is.
    app_w_left_out_help = "app-words.left-out-help": "Sources the send does not play, such as the call itself, so the people on it do not hear themselves.";
    /// Shown by the window as it is.
    app_w_token_file_unreadable = "app-words.token-file-unreadable": "The token file {file} cannot be read: {why}", file: Detail, why: Detail;
    /// Shown by the window as it is.
    app_w_token_file_unused = "app-words.token-file-unused": "The token file {file} is not used: {why}", file: Detail, why: Detail;
    /// Shown by the window as it is.
    app_w_same_application = "app-words.same-application": "Same application: {name}", name: Name;
    /// Shown by the window as it is.
    app_w_cursor_track_not_saved = "app-words.cursor-track-not-saved": "The Cursor as a separate track choice was not saved: {why}", why: Detail;
    /// Shown by the window as it is.
    app_w_remote_did_not_start = "app-words.remote-did-not-start": "Remote control did not start: {why}", why: Detail;
    /// Shown by the window as it is.
    app_w_not_running_why = "app-words.not-running-why": "Not running: {why}", why: Detail;
    /// Shown by the window as it is.
    app_w_on_display = "app-words.on-display": "On {display}", display: Name;
    /// Shown by the window as it is.
    app_w_main_canvas_size = "app-words.main-canvas-size": "Main ({width} x {height})", width: Detail, height: Detail;
    /// Shown by the window as it is.
    app_w_vertical_canvas_size = "app-words.vertical-canvas-size": "Vertical ({width} x {height})", width: Detail, height: Detail;
    /// Shown by the window as it is.
    app_w_scene_number = "app-words.scene-number": "Scene {id}", id: Detail;
    /// Shown by the window as it is.
    app_w_mic_found_hint = "app-words.mic-found-hint": "A microphone that belongs with a camera was found; the rows that have one show 'Mic'. Adds it as its own audio source with the camera.";
    /// Shown by the window as it is.
    app_w_track_name_taken = "app-words.track-name-taken": "A track has this name.";
    /// Shown by the window as it is.
    app_w_send_source_gone = "app-words.send-source-gone": "A source to send no longer exists.";
    /// Shown by the window as it is.
    app_w_own_levels_removed = "app-words.own-levels-removed": "The volumes and mutes set only for this scene are removed. Its sources play at their shared levels again. You can undo this.";
    /// A colour named in a theme warning: the Live badge.
    app_w_the_live_badge = "app-words.the-live-badge": "the Live badge";
    /// A colour named in a theme warning when it has no name.
    app_w_another_colour = "app-words.another-colour": "another colour";
    /// Encoder preset: best quality.
    app_w_preset_quality = "app-words.preset-quality": "Quality";
    /// Encoder preset: the default.
    app_w_preset_balanced = "app-words.preset-balanced": "Balanced";
    /// Encoder preset: least GPU use.
    app_w_preset_speed = "app-words.preset-speed": "Speed";
    /// Rate control: constant quality.
    app_w_constant_quality = "app-words.constant-quality": "Constant quality";
    /// Quality level 14.
    app_w_quality_best = "app-words.quality-best": "14 (best, largest files)";
    /// Quality level 23.
    app_w_quality_default = "app-words.quality-default": "23 (default)";
    /// Quality level 36.
    app_w_quality_smallest = "app-words.quality-smallest": "36 (smallest files)";
    /// A camera's frame rate: none stored, it follows the canvas.
    app_w_rate_same_as_canvas = "app-words.rate-same-as-canvas": "Same as canvas ({fps} fps)", fps: Int;
    /// Under a camera's frame rate, when it has no such rate: what it runs at instead.
    app_w_rate_runs_missing = "app-words.rate-runs-missing": "Runs at {fps} fps: the camera has no {asked} fps at this size.", fps: Int, asked: Int;
    /// Under a camera's frame rate above the canvas's: what it runs at instead.
    app_w_rate_runs_capped = "app-words.rate-runs-capped": "Runs at {fps} fps: a camera never runs faster than the canvas.", fps: Int;
    /// Keyframe interval 2 s.
    app_w_keyframe_default = "app-words.keyframe-default": "2 s (default)";
    /// An output size equal to the canvas.
    app_w_same_as_canvas = "app-words.same-as-canvas": "Same as canvas";
    /// An output size with fewer pixels than the canvas.
    app_w_downscale = "app-words.downscale": "downscale";
    /// An output size with more pixels than the canvas.
    app_w_upscale = "app-words.upscale": "upscale";
    /// Separate recording files of video.
    app_w_n_videos = "app-words.n-videos": "{n} video" / "{n} videos", n: Count;
    /// Separate recording files of pictures.
    app_w_n_images = "app-words.n-images": "{n} image" / "{n} images", n: Count;
    /// Separate recording files of sound.
    app_w_n_sounds = "app-words.n-sounds": "{n} sound" / "{n} sounds", n: Count;
    /// A meter's spoken level: nothing heard.
    app_w_meter_silent = "app-words.meter-silent": "silent";
    /// A meter's spoken level.
    app_w_meter_dbfs = "app-words.meter-dbfs": "{db} dBFS", db: Int;
    /// A meter's spoken level with the clip indicator lit.
    app_w_meter_clipped = "app-words.meter-clipped": "{level}, clipped", level: Message;
    /// A new scene's name.
    app_w_new_scene = "app-words.new-scene": "Scene";
    /// A new image source's name when its file has none.
    app_w_new_image = "app-words.new-image": "Image";
    /// A new browser source's name.
    app_w_new_page = "app-words.new-page": "Page";
    /// A new text source's name.
    app_w_new_text = "app-words.new-text": "Text";
    /// A new stinger's name when its file has none.
    app_w_new_stinger = "app-words.new-stinger": "Stinger";
    /// A new slide show's name when its folder has none.
    app_w_new_slideshow = "app-words.new-slideshow": "Slide show";
    /// A new guest source's name.
    app_w_new_guest = "app-words.new-guest": "Guest";
    /// A screen's companion sound source.
    app_w_new_system_sound = "app-words.new-system-sound": "System sound";
    /// A window's companion sound source.
    app_w_new_app_sound = "app-words.new-app-sound": "{name} sound", name: Name;
    /// A camera's companion microphone source.
    app_w_new_mic = "app-words.new-mic": "{name} mic", name: Name;
    /// A new group's name.
    app_w_new_group = "app-words.new-group": "Group {n}", n: Int;
    /// A new shape source: a circle.
    app_w_shape_circle = "app-words.shape-circle": "Circle";
    /// A new shape source: a square.
    app_w_shape_square = "app-words.shape-square": "Square";
    /// A new shape source: a rectangle.
    app_w_shape_rectangle = "app-words.shape-rectangle": "Rectangle";
    /// A new shape source: a rounded rectangle.
    app_w_shape_rounded = "app-words.shape-rounded": "Rounded rectangle";
    /// A new shape source: an ellipse.
    app_w_shape_ellipse = "app-words.shape-ellipse": "Ellipse";
    /// A new shape source: a triangle.
    app_w_shape_triangle = "app-words.shape-triangle": "Triangle";
    /// A new shape source: an arrow.
    app_w_shape_arrow = "app-words.shape-arrow": "Arrow";
    /// A file dialog's filter: RBS settings files.
    app_w_filter_rbs_settings = "app-words.filter-rbs-settings": "RBS settings";
    /// A file dialog's filter: OBS scene collections.
    app_w_filter_obs_collection = "app-words.filter-obs-collection": "OBS scene collection";
    /// The address part when this computer's network name is not known yet.
    app_w_this_computers_address = "app-words.this-computers-address": "<this computer's address>";
    /// A fader at the bottom: no sound.
    app_w_volume_silent = "app-words.volume-silent": "Silent";
    /// A projector shares its picture at this size.
    app_w_shared_at = "app-words.shared-at": "Shared at {w} × {h}", w: Int, h: Int;
    /// A projector shares half the canvas.
    app_w_shared_half = "app-words.shared-half": "{size} (half the canvas)", size: Message;
    /// A projector shares a third of the canvas.
    app_w_shared_third = "app-words.shared-third": "{size} (a third of the canvas)", size: Message;
    /// A projector shares 1/k of the canvas.
    app_w_shared_part = "app-words.shared-part": "{size} (1/{k} of the canvas)", size: Message, k: Int;
    /// A projector shares less than the canvas.
    app_w_shared_smaller = "app-words.shared-smaller": "{size}, smaller than the canvas", size: Message;
    /// The master mix, beside the tracks.
    app_w_master = "app-words.master": "Master";
    /// Asks before a browser panel is removed (ADR-0278 decision 4).
    app_w_remove_browser_panel = "app-words.remove-browser-panel": "Remove the browser panel {name}?", name: Name;
    /// What removing a browser panel deletes.
    app_w_its_sign_in_is_deleted_too = "app-words.its-sign-in-is-deleted-too": "The sign-in it keeps on this computer is deleted too.";
    /// Asks before a browser panel forgets its sign-in.
    app_w_forget_sign_in_of = "app-words.forget-sign-in-of": "Forget the sign-in of {name}?", name: Name;
    /// What Forget sign-in does to a browser panel's page.
    app_w_the_page_signs_out_and_starts_again = "app-words.the-page-signs-out-and-starts-again": "The page signs out of every site and starts again.";
    /// The confirm button of Forget sign-in.
    app_w_forget_sign_in = "app-words.forget-sign-in": "Forget sign-in";
    /// The Add browser panel window's title.
    app_w_add_browser_panel = "app-words.add-browser-panel": "Add browser panel";
    /// The Edit browser panel window's title.
    app_w_edit_browser_panel = "app-words.edit-browser-panel": "Edit browser panel";
    /// The browser panel window could not be made.
    app_w_the_browser_panel_window_cannot_be_opened = "app-words.the-browser-panel-window-cannot-be-opened": "The browser panel window cannot be opened.";
}
