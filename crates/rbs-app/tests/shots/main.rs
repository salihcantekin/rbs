//! Screenshot tools of rbs-app, run by hand for the owner's review of a visual change
//! (CLAUDE.md rule 16), in one binary so the app and its UI crates link once
//! (docs/specs/testing-strategy.md, "Test binaries"). One module per tool; every test
//! is ignored and writes into `RBS_SHOTS_DIR`:
//! `RBS_SHOTS_DIR=... cargo test -p rbs-app --test shots <module>:: -- --ignored`.

mod activity_shots;
mod adaptive_bitrate_shots;
mod add_ons_shots;
mod advanced_shots;
mod ai_tools_shots;
mod app_capture_shots;
mod automation_shots;
mod border_gradient_shots;
mod browser_props_shots;
mod camera_colour_shots;
mod connection_line_shots;
mod cursor_track_shots;
mod destinations_shots;
mod drag_feedback_shots;
mod group_look_shots;
mod guest_props_shots;
mod guest_shots;
mod guests_panel_shots;
mod guests_settings_shots;
mod interact_shots;
mod item_background_shots;
mod label_look_shots;
mod language_shots;
mod leaving_label_shots;
mod media_range_shots;
mod mixer_layout_shots;
mod modernize_shots;
mod ndi_shots;
mod notice_shots;
mod opacity_shots;
mod permissions_shots;
mod picker_shots;
mod pointer_zoom_shots;
mod properties_redesign_shots;
mod quit_prompt_shots;
mod readme_shots;
mod region_zoom_shots;
mod remote_token_shots;
mod replay_shots;
mod restart_studio_shots;
mod scroll_shots;
mod setting_rows_shots;
mod shared_levels_shots;
mod shortcut_filter_shots;
mod show_hide_shots;
mod silent_shots;
mod slideshow_shots;
mod sound_nest_shots;
mod source_targets_shots;
mod status_overflow_shots;
mod stream_delay_shots;
mod text_props_shots;
mod theme_editor_shots;
mod toast_shots;
mod toolbar_room_shots;
mod toolbar_search_shots;
mod toolbar_shift_shots;
mod tracks_shots;
mod voice_check_shots;
mod whats_new_shots;
mod window_fit_shots;
mod zoom_row_shots;
