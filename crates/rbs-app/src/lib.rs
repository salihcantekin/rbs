//! Library part of the RBS desktop app: the pieces the shell, its tests and its examples
//! share.
//!
//! - [`studio_host`]: the studio's control thread (ADR-0041 decision 7), from
//!   `rbs-studio-host` (ADR-0159) like the settings modules re-exported below.
//! - [`background`]: keeping RBS running after the main window closes (ADR-0056);
//!   `win` (Windows): its tray icon and second-launch event.
//! - [`edit_history`]: the undo history of scene edits (U4).
//! - [`platform`]: the platform's adapters (the composition root's list, P1).
//! - [`popups`]: the popups Slint draws inside a window, as rectangles.
//! - [`caption`]: the merged title bar's hit test on Windows (ADR-0071); `win` has its
//!   Win32 part.
//! - [`canvas_profile`]: the canvas size and frame rate (and `video.toml`, which older
//!   versions kept).
//! - [`record_profile`]: the recording's output settings (a section of the output
//!   profile; `recording.toml` from older versions).
//! - [`stream_profile`]: where Go live sends the program, and how; [`stream_key`]: the
//!   stream key in the system's credential store.
//! - [`encoder_form`]: the encoder settings' choices, from the encoders' capabilities.
//! - [`hotkeys`]: key presses as shortcut chords, and global shortcuts (ADR-0060).
//! - [`remote_control`]: the control API server while remote control is on.
//! - [`ui_thread`]: the UI thread's mark, the debug check for waits, and the stall
//!   watch (docs/architecture/threads.md).
//! - [`user_session`]: the output profile and scene collection in use, and their one
//!   writer thread (ADR-0051).
//! - [`keep_awake`]: the computer does not sleep while an output runs (ADR-0263).
//! - [`languages`]: which language the windows speak, and the user's choice (ADR-0273).
//! - [`latest`]: the latest-only frame hand-off to the UI thread (stability plan WP-J).
//! - [`recent_targets`]: the last targets picked per source type (`recent-targets.toml`, ADR-0077).
//! - [`replay_settings`]: Settings › Recording › Replay buffer and `replay.toml` (ADR-0088).
//! - [`translator`]: the UI language of every `@tr` (ADR-0273).
//! - [`shown_words`]: names and nouns built in Rust, in the language shown (ADR-0273).
//! - [`guest_feature`]: whether the guest feature is on (ADR-0209).
//! - [`guest_settings`]: Settings › Guests and `guest.toml` (ADR-0139).
//! - [`guest_view`]: the Share and Add guest window's pages and the control-API calls it
//!   makes (ADR-0139 phase 1d).
//! - [`vcam_settings`]: Settings › Virtual camera and `vcam.toml` (ADR-0066).
//! - `meter_layer::MeterBridgeLayer` (macOS): audio meters as Core Animation layers, so meter
//!   updates do not make the toolkit redraw the window (ADR-0035).

#![forbid(unsafe_code)]

pub mod add_on_text;
pub mod add_ons;
pub mod ai_tools;
pub mod background;
#[cfg(windows)]
mod browser_gpu;
pub mod ndi_tree;
pub use rbs_studio_host::browser_profiles;
pub mod browser_tree;
/// The title bar's pure hit test and double-click rules, now in the shell port
/// (ADR-0222 decision 1).
pub use rbs_shell::caption;
pub use rbs_studio_host::calibration_file;
pub use rbs_studio_host::canvas_profile;
pub mod chapters;
pub mod cli;
pub use rbs_studio_host::device_sync_file;
pub mod diag_log;
pub use rbs_studio_host::edit_history;
pub mod encoder_form;
pub mod host_text;
pub mod hotkeys;
pub mod i18n;
pub mod instance;
pub mod keep_awake;
pub mod languages;
pub mod latest;
pub mod retire_pace;
pub mod samples;
pub use rbs_studio_host::levels;
pub use rbs_studio_host::loudness_settings;
pub mod menu_layout;
pub mod meter_layer;
pub use rbs_studio_host::browser_panel_settings;
pub use rbs_studio_host::device_send_settings;
pub use rbs_studio_host::monitor_settings;
pub mod network_access;
pub mod option_lists;
pub use rbs_studio_host::obs_import;
#[cfg_attr(not(windows), allow(dead_code))] // Used by the Windows GPU page path.
mod page_grave;
pub mod permission_text;
pub mod platform;
pub mod popups;
pub use rbs_studio_host::recent_targets;
pub use rbs_studio_host::record_profile;
pub mod remote_control;
pub use rbs_studio_host::replay_settings;
pub mod segment;
pub mod segment_models;
pub mod setting_fields;
pub mod shell;
pub mod shown_words;
pub mod shutdown;
pub mod srt_card;
pub use rbs_studio_host::stream_destinations;
pub mod stream_key;
pub use rbs_studio_host::stream_profile;
pub mod status_bar_view;
pub mod stream_services;
pub use rbs_studio_host::studio_host;
pub mod system_probe;
pub use rbs_studio_host::text_timers;
pub mod theme_hints;
pub mod thumbnail;
pub mod translator;
pub use rbs_studio_host::ui_thread;
pub use rbs_studio_host::user_session;
pub mod automation_draft;
pub mod automation_panel;
pub mod guest_feature;
pub mod guest_settings;
pub mod guest_view;
pub mod guests_panel;
pub mod vcam_settings;
pub use rbs_studio_host::vertical_outputs;
pub mod window_events;
pub mod window_fit;
