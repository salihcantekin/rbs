//! The built-in panels' titles (glossary names), as tabs, edge tabs, the Panels menu
//! and the command list show them (`crate::panel::BUILT_IN_PANELS`).

messages! {
    /// The Scenes panel.
    panel_scenes = "panel.scenes": "Scenes";
    /// The Sources panel.
    panel_sources = "panel.sources": "Sources";
    /// The Preview panel.
    panel_preview = "panel.preview": "Preview";
    /// The Program panel.
    panel_program = "panel.program": "Program";
    /// The Properties panel.
    panel_properties = "panel.properties": "Properties";
    /// The Mixer panel.
    panel_mixer = "panel.mixer": "Mixer";
    /// The Live controls panel.
    panel_live_controls = "panel.live-controls": "Live controls";
    /// The Transition panel.
    panel_transition = "panel.transition": "Transition";
    /// The Library panel.
    panel_library = "panel.library": "Library";
    /// The Outputs panel.
    panel_outputs = "panel.outputs": "Outputs";
    /// The Stats panel.
    panel_stats = "panel.stats": "Stats";
    /// The Guests panel.
    panel_guests = "panel.guests": "Guests";
    /// The Automation panel.
    panel_automation = "panel.automation": "Automation";
    /// A browser panel (ADR-0278) whose definition is unknown here; a known one shows
    /// its own name.
    panel_browser = "panel.browser": "Browser panel";
    /// The status bar, as a panel.
    panel_status_bar = "panel.status-bar": "Status bar";
    /// The vertical canvas's picture panel (ADR-0093 decision 7).
    panel_vertical = "panel.vertical": "Vertical";
    /// A panel of one canvas: its title and the canvas.
    panel_of_canvas = "panel.of-canvas": "{panel} ({canvas})", panel: Detail, canvas: Name;
}
