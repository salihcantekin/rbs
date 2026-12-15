//! The Scenes panel's view options (ADR-0251 decision 2): List or Grid, the grid's
//! tile size and whether a double-click on a tile puts its scene on air. Kept in
//! `panel_options."rbs.scenes"` like the Mixer's orientation (ADR-0083): only
//! non-default values are written, an invalid value means the default, unknown keys
//! are kept, and the workspace format does not change.

use super::Workspace;

const SCENES_PANEL: &str = "rbs.scenes";
const VIEW_KEY: &str = "view";
const TILE_KEY: &str = "tile";
const DOUBLE_CLICK_KEY: &str = "double_click_air";

/// Smallest tile width in logical pixels; equals the token `size.scene-tile.min`.
pub const SCENE_TILE_MIN: u32 = 112;
/// Largest tile width in logical pixels; equals the token `size.scene-tile.max`.
pub const SCENE_TILE_MAX: u32 = 400;
/// Tile width when none is saved; equals the token `size.scene-tile.default`.
pub const SCENE_TILE_DEFAULT: u32 = 168;

/// How the Scenes panel shows its scenes (ADR-0251 decision 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScenesView {
    /// One row per scene, no pictures (the default).
    #[default]
    List,
    /// One tile per scene with its remembered picture or layout sketch.
    Grid,
}

impl ScenesView {
    /// The name used in the workspace file and the control API.
    pub fn name(self) -> &'static str {
        match self {
            ScenesView::List => "list",
            ScenesView::Grid => "grid",
        }
    }

    /// The view named `name`; `None` for anything else.
    pub fn parse(name: &str) -> Option<ScenesView> {
        match name {
            "list" => Some(ScenesView::List),
            "grid" => Some(ScenesView::Grid),
            _ => None,
        }
    }
}

impl Workspace {
    fn scenes_option(&self, key: &str) -> Option<&toml::Value> {
        self.panel_options
            .get(SCENES_PANEL)
            .and_then(|o| o.get(key))
    }

    /// Writes `value` under `key`, or removes the key (and an emptied table) for `None`.
    fn set_scenes_option(&mut self, key: &str, value: Option<toml::Value>) {
        match value {
            Some(v) => {
                self.panel_options
                    .entry(SCENES_PANEL.to_owned())
                    .or_default()
                    .insert(key.to_owned(), v);
            }
            None => {
                if let Some(options) = self.panel_options.get_mut(SCENES_PANEL) {
                    options.remove(key);
                    if options.is_empty() {
                        self.panel_options.remove(SCENES_PANEL);
                    }
                }
            }
        }
    }

    /// The Scenes panel's view. A missing or invalid value is `List`.
    pub fn scenes_view(&self) -> ScenesView {
        self.scenes_option(VIEW_KEY)
            .and_then(toml::Value::as_str)
            .and_then(ScenesView::parse)
            .unwrap_or_default()
    }

    /// Set the Scenes panel's view; `List` removes the key.
    pub fn set_scenes_view(&mut self, view: ScenesView) {
        let value = (view != ScenesView::List).then(|| toml::Value::String(view.name().into()));
        self.set_scenes_option(VIEW_KEY, value);
    }

    /// The grid's tile width in logical pixels. A missing, invalid or out-of-range
    /// value is the default.
    pub fn scenes_tile(&self) -> u32 {
        self.scenes_option(TILE_KEY)
            .and_then(toml::Value::as_integer)
            .and_then(|t| u32::try_from(t).ok())
            .filter(|t| (SCENE_TILE_MIN..=SCENE_TILE_MAX).contains(t))
            .unwrap_or(SCENE_TILE_DEFAULT)
    }

    /// Set the grid's tile width, clamped to the tile bounds; the default removes the key.
    pub fn set_scenes_tile(&mut self, tile: u32) {
        let tile = tile.clamp(SCENE_TILE_MIN, SCENE_TILE_MAX);
        let value = (tile != SCENE_TILE_DEFAULT).then(|| toml::Value::Integer(i64::from(tile)));
        self.set_scenes_option(TILE_KEY, value);
    }

    /// A double-click on a tile puts its scene on air (ADR-0251 decision 8). Missing or
    /// invalid is off.
    pub fn scenes_double_click_air(&self) -> bool {
        self.scenes_option(DOUBLE_CLICK_KEY)
            .and_then(toml::Value::as_bool)
            .unwrap_or(false)
    }

    /// Set the double-click switch; off removes the key.
    pub fn set_scenes_double_click_air(&mut self, on: bool) {
        self.set_scenes_option(DOUBLE_CLICK_KEY, on.then_some(toml::Value::Boolean(true)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin;

    #[test]
    fn defaults_write_nothing_and_options_round_trip() {
        let mut w = builtin::edit();
        assert_eq!(w.scenes_view(), ScenesView::List);
        assert_eq!(w.scenes_tile(), SCENE_TILE_DEFAULT);
        assert!(!w.scenes_double_click_air());
        // The panel id is in the layout; no options table is written for it.
        assert!(!w.panel_options.contains_key(SCENES_PANEL));
        let fresh = Workspace::from_toml(&w.to_toml().unwrap()).unwrap();
        assert!(!fresh.panel_options.contains_key(SCENES_PANEL));
        w.set_scenes_view(ScenesView::Grid);
        w.set_scenes_tile(240);
        w.set_scenes_double_click_air(true);
        w.panel_options
            .get_mut(SCENES_PANEL)
            .unwrap()
            .insert("later".into(), toml::Value::Integer(1));
        let again = Workspace::from_toml(&w.to_toml().unwrap()).unwrap();
        assert_eq!(again.scenes_view(), ScenesView::Grid);
        assert_eq!(again.scenes_tile(), 240);
        assert!(again.scenes_double_click_air());
        assert_eq!(again.panel_options, w.panel_options);
        let mut back = again;
        back.set_scenes_view(ScenesView::List);
        back.set_scenes_tile(SCENE_TILE_DEFAULT);
        back.set_scenes_double_click_air(false);
        assert_eq!(
            back.panel_options[SCENES_PANEL].len(),
            1,
            "the unknown key stays"
        );
    }

    #[test]
    fn invalid_values_mean_the_defaults_and_sizes_clamp() {
        let mut w = builtin::edit();
        let options = w.panel_options.entry(SCENES_PANEL.into()).or_default();
        options.insert(VIEW_KEY.into(), toml::Value::String("mosaic".into()));
        options.insert(TILE_KEY.into(), toml::Value::Integer(9999));
        options.insert(DOUBLE_CLICK_KEY.into(), toml::Value::String("yes".into()));
        assert_eq!(w.scenes_view(), ScenesView::List);
        assert_eq!(w.scenes_tile(), SCENE_TILE_DEFAULT);
        assert!(!w.scenes_double_click_air());
        w.set_scenes_tile(1);
        assert_eq!(w.scenes_tile(), SCENE_TILE_MIN);
        w.set_scenes_tile(100_000);
        assert_eq!(w.scenes_tile(), SCENE_TILE_MAX);
    }

    #[test]
    fn tile_bounds_equal_their_tokens() {
        let t = crate::tokens::Tokens::built_in().unwrap();
        for (name, value) in [
            ("size.scene-tile.min", SCENE_TILE_MIN),
            ("size.scene-tile.max", SCENE_TILE_MAX),
            ("size.scene-tile.default", SCENE_TILE_DEFAULT),
        ] {
            assert_eq!(t.length[name], value as f32, "{name}");
        }
    }
}
