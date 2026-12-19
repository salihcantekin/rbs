//! Integration tests of rbs-app in one binary, so the app and its UI crates link once
//! instead of once per file (docs/specs/testing-strategy.md, "Test binaries"). One
//! module per test file. Run one file's tests with
//! `cargo test -p rbs-app --test all <module>::`. The screenshot tools run by hand are
//! the `shots` binary.

#![deny(unsafe_code)] // Not forbid: inline slint! code carries allow(unsafe_code).

mod add_ons_language_link;
mod ai_tools;
mod command_line;
mod command_registry;
mod effects_render;
mod entry_points;
mod filter_toggle;
mod gate_bar_hidden;
mod group_rows;
mod i18n;
mod language_switch;
mod menus;
mod meter_layer_macos;
mod mixer_clip_strip;
mod overlays;
mod pinned_sections;
mod popup_covers;
mod problem_strip;
mod properties_search;
mod remote_control;
mod settings_index;
mod source_settings_area;
mod status_bar_items;
mod status_chips;
mod theme_tokens_render;
mod toasts;
mod toolbar_still;
mod translator;
mod ui_patterns;
mod window_fit;
mod winit_delegate;
