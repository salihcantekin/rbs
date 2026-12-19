//! Shape, border, shadow and background of an item's picture (ADR-0053, ADR-0214,
//! ADR-0274), split out of
//! `types.rs`.

use serde::{Deserialize, Serialize};

/// The outline of a picture inside its box (ADR-0053).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    /// The box, with corners rounded by `radius`.
    #[default]
    Rectangle,
    /// The largest circle centred in the box.
    Circle,
    /// The ellipse that fills the box.
    Ellipse,
    /// An isosceles triangle, tip on the top edge of the box.
    Triangle,
    /// An arrow pointing toward the right edge of the box.
    Arrow,
}

/// Shape, border and shadow of a picture (ADR-0053). Lengths are in the item's box
/// units (canvas pixels for an item on the canvas); colours are `#rrggbb` or
/// `#rrggbbaa`, sRGB with straight alpha. `{}` is the plain picture.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ItemStyle {
    /// The outline.
    #[serde(default)]
    pub shape: ShapeKind,
    /// Corner radius; only for `rectangle`.
    #[serde(default)]
    pub radius: f32,
    /// A line inside the shape's edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<StyleBorder>,
    /// A shadow under the shape; saved, not drawn yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<StyleShadow>,
    /// A fill of the box under the picture, inside the shape (protocol 1.171,
    /// ADR-0274). `item.set_style` replaces the whole style, so leaving it out removes a
    /// background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<StyleBackground>,
}

/// A background (ADR-0274): a colour or, as a border's, a gradient that may move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StyleBackground {
    /// `#rrggbb` or `#rrggbbaa`. With `color2`, the colour the gradient starts with.
    pub color: String,
    /// The end colour of a linear gradient across the box. Absent: one colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color2: Option<String>,
    /// The gradient's direction in degrees, -360 to 360: 0 runs top to bottom, 90 left to
    /// right. Only with `color2`; absent means 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f32>,
    /// `"slide"` or `"rotate"`, as a border's. Only with `color2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anim: Option<String>,
    /// Slide: cycles per second, 0.05 to 4. Rotate: degrees per second, 5 to 360. Only
    /// with `anim`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anim_speed: Option<f32>,
}

/// A border (ADR-0053).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StyleBorder {
    /// Width, more than 0.
    pub width: f32,
    /// `#rrggbb` or `#rrggbbaa`. With `color2`, the colour the gradient starts with.
    pub color: String,
    /// The end colour of a linear gradient across the item's box (protocol 1.133,
    /// ADR-0214). Absent: a solid border. `item.set_style` replaces the whole style, so
    /// leaving it out removes a gradient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color2: Option<String>,
    /// The gradient's direction in degrees, -360 to 360: 0 runs top to bottom, 90 left to
    /// right. Only with `color2`; absent means 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f32>,
    /// How the gradient moves, `"slide"` (the colours run along the axis and back) or
    /// `"rotate"` (the angle turns); protocol 1.134, ADR-0214 phase 2. Only with
    /// `color2`. Absent: the gradient stands still.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anim: Option<String>,
    /// Slide: cycles per second, 0.05 to 4. Rotate: degrees per second, 5 to 360. Only
    /// with `anim`; absent means 0.25 for slide and 45 for rotate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anim_speed: Option<f32>,
}

/// A shadow (ADR-0053).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StyleShadow {
    /// Offset, x right and y down.
    #[serde(default)]
    pub offset: [f32; 2],
    /// Blur radius, not negative.
    #[serde(default)]
    pub blur: f32,
    /// `#rrggbb` or `#rrggbbaa`.
    pub color: String,
}
