//! The visible area of an item: `area.get` and `area.set` (protocol 1.126, ADR-0204).

use serde::{Deserialize, Serialize};

use super::{ShownRegion, is_main, is_zero_u64};
use crate::types::OutputCanvas;

/// `area.get` (protocol 1.126, ADR-0204): the stored region and crop of an item and
/// the part of its picture they leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AreaGet {
    /// The item's id (a source item).
    pub item: u32,
    /// The canvas whose layout is read: `"main"` (the default) or `"vertical"`.
    #[serde(default, skip_serializing_if = "is_main")]
    pub canvas: OutputCanvas,
}

/// A zoom of one scope's visible area (protocol 1.145, ADR-0242): the factor (1 to 8)
/// and the centre in 0..1 of the scope's base rectangle (the whole picture for the
/// source region, the region's rectangle for the item crop).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Zoom {
    /// 1 shows the whole base; up to 8.
    pub factor: f32,
    /// `[x, y]` of the centre of what is shown, in 0..1 of the base.
    pub centre: [f32; 2],
}

/// The answer of `area.get`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AreaInfo {
    /// The item's id.
    pub item: u32,
    /// The picture size the studio has seen, `[width, height]`; `null` before the
    /// source ran.
    pub picture_size: Option<[u32; 2]>,
    /// The source's region as stored (`[left, top, right, bottom]`), `null` when absent.
    pub region: Option<[u32; 4]>,
    /// The item's crop as stored (`[left, top, right, bottom]`).
    pub crop: [u32; 4],
    /// The part of the whole picture the item shows, `[x, y, width, height]`, clamped
    /// to the picture; `null` while `picture_size` is `null` or no pixel is left.
    pub visible: Option<[u32; 4]>,
    /// The zoom of the source region against the whole picture (protocol 1.145);
    /// `null` while `picture_size` is `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_zoom: Option<Zoom>,
    /// The zoom of the item crop against the region's rectangle (protocol 1.145);
    /// `null` while `picture_size` is `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_zoom: Option<Zoom>,
}

/// Which stored value an `area.set` shorthand writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AreaScope {
    /// The source's region, the same in every scene (`source.set_region`).
    Source,
    /// This item's crop (`item.set_crop`, `item.set_shown_region` with a `preset`).
    Scene,
}

/// One part of `area.set`: new insets (`null` clears), a preset or (source part only) a
/// zoom, exactly one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AreaPart {
    /// `[left, top, right, bottom]` in full-picture pixels, or `null` to clear.
    #[serde(
        default,
        deserialize_with = "crate::types::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schema", schemars(with = "Option<[u32; 4]>"))]
    pub insets: Option<Option<[u32; 4]>>,
    /// Show a part of the picture instead of insets (the Show buttons).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<ShownRegion>,
    /// Zoom the scope instead (protocol 1.145, ADR-0242).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<Zoom>,
}

/// `area.set` (protocol 1.126, ADR-0204). Two forms:
///
/// - the shorthand `{item, scope, insets | preset, keep_scale?, canvas?, gesture?}`,
///   one call of `source.set_region` or `item.set_crop` (`item.set_shown_region`);
/// - the both-scopes form `{item, source_part, scene_part, canvas?}`, written as one
///   undo step, all or nothing, region first and then the crop. A `preset` is not
///   accepted in `scene_part`.
///
/// The parts are named `source_part` and `scene_part` so the on-air check does not
/// read them as the ids `source` and `scene`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetArea {
    /// The item's id (a source item).
    pub item: u32,
    /// Shorthand: which stored value to write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<AreaScope>,
    /// Shorthand: new insets, or `null` to clear.
    #[serde(
        default,
        deserialize_with = "crate::types::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schema", schemars(with = "Option<[u32; 4]>"))]
    pub insets: Option<Option<[u32; 4]>>,
    /// Shorthand: a preset instead of insets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<ShownRegion>,
    /// Shorthand: zoom the scope instead (protocol 1.145, ADR-0242). It never changes the
    /// item's box (the scene scope is written with `keep_scale: false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<Zoom>,
    /// Scene scope: keep the size of a source pixel (default `true`, as `item.set_crop`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_scale: Option<bool>,
    /// Both-scopes form: the source region part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_part: Option<AreaPart>,
    /// Both-scopes form: the item crop part (insets only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_part: Option<AreaPart>,
    /// The canvas whose layout changes (scene scope): `"main"` (default) or `"vertical"`.
    #[serde(default, skip_serializing_if = "is_main")]
    pub canvas: OutputCanvas,
    /// Gesture id of a drag (scene scope), as on `item.set_crop`.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub gesture: u64,
}
