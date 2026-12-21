//! The UI types `rbs-app` uses, from the crates of the generated UI code (ADR-0138
//! decision 1), and the token setters generated from the design token file (rule U6).
//!
//! Normally the shared globals, structs and enums come from `rbs-app-ui-base` and the
//! windows from one crate per window group, so a change rebuilds only its group and the
//! groups compile in parallel. With the UI live preview (`live-preview` feature and
//! `SLINT_LIVE_PREVIEW`, `build.rs` sets `rbs_ui_live`) everything comes from
//! `rbs-app-ui-single` instead. The names are listed, not glob re-exported, so a name
//! exported twice fails to compile (decision 4).
#![allow(missing_docs, clippy::all, clippy::unwrap_used, clippy::expect_used)]

/// Re-exports the shared types and the windows from `$types` and the window crates.
macro_rules! reexport {
    ($types:ident, $main:ident, $settings:ident, $dialogs:ident) => {
        pub use $dialogs::{
            AttributesWindow, BrowserPanelWindow, GuestWindow, InteractWindow, ObsImportWindow,
            ProjectorWindow, RuleWindow, SourceSettingsWindow, SyncMeasureWindow, VoiceCheckWindow,
        };
        pub use $main::{BusFiltersWindow, FloatWindow, MainWindow};
        pub use $settings::SettingsWindow;
        pub use $types::{
            AddOnRowData, AiActionRow, AppMenuPicker, AppMenuRow, AppMenus, Appearance,
            AttributeGroupRow, AttributeTargetRow, AttributesData, Automation, AutomationRuleRow,
            BorderLook, BrowserData, BrowserPanelForm, BrowserPanels, ContextChoice, ContextItem,
            ContextMenus, Cover, DestinationRow, DeviceSendData, EdgeTabData, EncoderData,
            EntryRow, Experience, FilterData, FilterFieldData, FilterLevels, FocusReveal,
            GroupPropsData, GuestPanelChoice, GuestPanelRow, GuestReturnSourceData, GuestRowData,
            Guests, HandleData, IconName, Icons, KindData, LiveDestinationRow, LogAreaRow,
            LookData, LoudnessData, MarkData, MenuChoice, MenuGroup, MenuRow, Menus, MeterRow,
            Mixer, ModeData, ObsReportRow, ObsSceneChoice, Outputs, OverlayCover, Overlays,
            PanelEntry, PermissionRowData, PickerRow, RailData, ReplayBuffer, Rule, RuleActionData,
            RulePartData, SampleData, ScaleMark, SceneData, SceneSketchBox, Sections, SendLevelRow,
            SettingFieldData, SettingsFind, SettingsHit, SettingsScroll, Shell, ShortcutChip,
            ShortcutRow, Shortcuts, SizeBand, SourceData, SourceSettingsData, SourceTargetData,
            Sources, SrtCardData, StackData, StatRow, StatusBarItem, Studio, SyncMeasureData,
            TabData, TextData, Theme, ThemeOption, ThemeSlot, ThemeTokenRow, TokenRow, Tokens,
            ToolbarData, VirtualCamera, VoiceCheckData, VoiceLine, WindowAreaData, WorkspaceEntry,
        };
    };
}

/// Re-exports the test-only probe windows (`probes` feature, decision 1).
#[cfg(feature = "probes")]
macro_rules! reexport_probes {
    ($probes:ident) => {
        pub use $probes::{
            EffectsProbe, ExperienceProbe, FocusRevealProbe, MenuProbe, MixerProbe,
            NumberFieldProbe, OverlayProbe, PickerProbe, ProgramProbe, PropertiesProbe,
            ReplayProbe, SegmentProbe, SettingRowAlignProbe, SettingRowProbe, SourcesProbe,
        };
    };
}

#[cfg(not(rbs_ui_live))]
reexport!(
    rbs_app_ui_base,
    rbs_app_ui_main,
    rbs_app_ui_settings,
    rbs_app_ui_dialogs
);
#[cfg(all(not(rbs_ui_live), feature = "probes"))]
reexport_probes!(rbs_app_ui_probes);

#[cfg(rbs_ui_live)]
reexport!(
    rbs_app_ui_single,
    rbs_app_ui_single,
    rbs_app_ui_single,
    rbs_app_ui_single
);
#[cfg(all(rbs_ui_live, feature = "probes"))]
reexport_probes!(rbs_app_ui_single);

/// Copies a token file's values into a window's `Theme` and `Tokens` globals
/// (`rbs-app` `look`, themes spec "Applying").
pub mod tokens_apply {
    use super::{Theme, ThemeSlot, Tokens};

    include!(concat!(env!("OUT_DIR"), "/tokens_apply.rs"));
}
