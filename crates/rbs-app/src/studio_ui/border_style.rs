//! The Shape and border fields of Properties: one edit of an item's style, and the
//! colours of its border as the fields show them (ADR-0053, ADR-0214).

use rbs_app_ui::BorderLook;
use rbs_scene::limits::{NumRange, range};
use rbs_scene::model::{
    Background, Border, BorderGradient, GradientMotion, ItemStyle, MAX_GRADIENT_ANGLE, MotionKind,
    Shape,
};
use rbs_scene::model::{MAX_ROTATE_SPEED, MAX_SLIDE_SPEED, MIN_ROTATE_SPEED, MIN_SLIDE_SPEED};

use super::{StudioUi, color_text, ui_gesture};

/// One edit of an item's shape and border: the whole style. `colour2` is "" for a solid
/// border, "auto" for a gradient the host gives an end colour, else the end colour.
struct StyleEdit<'a> {
    shape: i32,
    radius: f32,
    border: bool,
    width: f32,
    colour: &'a str,
    colour2: &'a str,
    angle: f32,
    gesture: i32,
}

impl StudioUi {
    /// Shape and border of a video source's picture (the Properties fields), the whole
    /// style as one edit: `(shape, radius, border, width)`, `(colour, colour2, angle)`.
    /// `shape`: 0 rectangle, 1 circle, 2 ellipse, 3 triangle, 4 arrow. `colour2` is ""
    /// for a solid border, "auto" for a gradient whose end colour the host picks, else
    /// the end colour. A colour that is not `#rrggbb` or `#rrggbbaa` changes nothing.
    pub fn set_source_style(
        &mut self,
        id: i32,
        (shape, radius, border, width): (i32, f32, bool, f32),
        (colour, colour2, angle): (&str, &str, f32),
        gesture: i32,
    ) {
        // The fields clamp what is typed; a caller that does not (the API path through the
        // host) is held to the same declared ranges here.
        let held = |key: &str, v: f32| range(key).map_or(v, |r: NumRange| r.clamp(v));
        let e = StyleEdit {
            shape,
            radius: held("corner-radius", radius),
            border,
            width: held("border-width", width),
            colour,
            colour2,
            angle,
            gesture,
        };
        let Some(border) = edited_border(&e) else {
            return;
        };
        let shape = match e.shape {
            1 => Shape::Circle,
            2 => Shape::Ellipse,
            3 => Shape::Triangle,
            4 => Shape::Arrow,
            _ => Shape::Rectangle { radius: e.radius },
        };
        // The shadow is not in the panel yet; keep one an API client set.
        let old = self.rows_style(id);
        let shadow = old.and_then(|s| s.shadow);
        // An edit of the colours or the angle keeps a motion the gradient already has.
        let motion = old
            .and_then(|s| s.border)
            .and_then(|b| b.gradient)
            .and_then(|g| g.motion);
        let border = border.with_gradient(border.gradient.map(|g| g.with_motion(motion)));
        // The background has its own fields (ADR-0274); this edit keeps it.
        let background = old.and_then(|s| s.background);
        let style = ItemStyle::new(shape)
            .with_border(e.border.then_some(border))
            .with_shadow(shadow)
            .with_background(background);
        self.deleted.clear();
        self.send_style(id, &style, ui_gesture(e.gesture));
    }
}

/// The colour a new background starts from: the dark, see-through plate the text
/// background started from before ADR-0274.
const BACKGROUND: [u8; 4] = [0, 0, 0, 0xb3];

impl StudioUi {
    /// The box's background under the picture (the Background fields, ADR-0274): off, or
    /// on in `colour` ("" for the starting colour) with `colour2` "" for one colour,
    /// "auto" for a gradient whose end colour the host picks, else the end colour, at
    /// `angle`. An edit of the colours or the angle keeps a motion the gradient has. A
    /// colour that is not `#rrggbb` or `#rrggbbaa` changes nothing.
    pub fn set_source_background(
        &mut self,
        id: i32,
        on: bool,
        (colour, colour2, angle): (&str, &str, f32),
        gesture: i32,
    ) {
        let Some(mut style) = self.rows_style(id) else {
            return;
        };
        let background = if on {
            let Some(bg) = edited_background(colour, colour2, angle) else {
                return;
            };
            let motion = style
                .background
                .and_then(|b| b.gradient)
                .and_then(|g| g.motion);
            Some(bg.with_gradient(bg.gradient.map(|g| g.with_motion(motion))))
        } else {
            None
        };
        style.background = background;
        self.deleted.clear();
        self.send_style(id, &style, ui_gesture(gesture));
    }

    /// The motion of a gradient background, as [`StudioUi::set_border_motion`] for the
    /// border. Nothing changes without a gradient background.
    pub fn set_background_motion(&mut self, id: i32, kind: i32, speed: f32, gesture: i32) {
        let Some(mut style) = self.rows_style(id) else {
            return;
        };
        let Some(mut background) = style.background else {
            return;
        };
        let Some(gradient) = background.gradient else {
            return;
        };
        let speed = if kind == 1 { speed / 60.0 } else { speed };
        background.gradient = Some(gradient.with_motion(motion_of(gradient.motion, kind, speed)));
        style.background = Some(background);
        self.deleted.clear();
        self.send_style(id, &style, ui_gesture(gesture));
    }
}

/// The background an edit asks for, `None` when a colour is not valid.
fn edited_background(colour: &str, colour2: &str, angle: f32) -> Option<Background> {
    let colour = colour.trim();
    let color = if colour.is_empty() {
        BACKGROUND
    } else {
        rbs_api::types::parse_color(colour)?
    };
    let background = Background::new(color);
    let end = colour2.trim();
    if end.is_empty() {
        return Some(background);
    }
    let color2 = if end == "auto" {
        contrasting(color)
    } else {
        rbs_api::types::parse_color(end)?
    };
    let angle = angle.clamp(-MAX_GRADIENT_ANGLE, MAX_GRADIENT_ANGLE);
    Some(background.with_gradient(Some(BorderGradient::new(color2, angle))))
}

impl StudioUi {
    /// The motion of a gradient border (the Motion and Speed fields): `kind` 0 off, 1
    /// slide (`speed` in cycles per minute), 2 rotate (degrees per second). A speed of 0, or a new kind, uses the kind's default; a speed
    /// outside its range is clamped. Nothing changes without a gradient border.
    pub fn set_border_motion(&mut self, id: i32, kind: i32, speed: f32, gesture: i32) {
        let Some(mut style) = self.rows_style(id) else {
            return;
        };
        let Some(mut border) = style.border else {
            return;
        };
        let Some(gradient) = border.gradient else {
            return;
        };
        // The Speed field counts slide cycles per minute, so a whole number is enough.
        let speed = if kind == 1 { speed / 60.0 } else { speed };
        let motion = motion_of(gradient.motion, kind, speed);
        border.gradient = Some(gradient.with_motion(motion));
        style.border = Some(border);
        self.deleted.clear();
        self.send_style(id, &style, ui_gesture(gesture));
    }
}

/// The motion after an edit: `kind` 0 off, 1 slide, 2 rotate; a changed kind or a speed
/// of 0 takes the kind's default, else the speed is clamped to the kind's range.
fn motion_of(old: Option<GradientMotion>, kind: i32, speed: f32) -> Option<GradientMotion> {
    let kind = match kind {
        1 => MotionKind::Slide,
        2 => MotionKind::Rotate,
        _ => return None,
    };
    let (lo, hi) = match kind {
        MotionKind::Slide => (MIN_SLIDE_SPEED, MAX_SLIDE_SPEED),
        MotionKind::Rotate => (MIN_ROTATE_SPEED, MAX_ROTATE_SPEED),
    };
    let changed = old.is_none_or(|m| m.kind != kind);
    let speed = if changed || speed <= 0.0 || !speed.is_finite() {
        GradientMotion::default_speed(kind)
    } else {
        speed.clamp(lo, hi)
    };
    Some(GradientMotion::new(kind, speed))
}

/// The border an edit asks for, `None` when a colour is not valid.
fn edited_border(e: &StyleEdit<'_>) -> Option<Border> {
    let color = rbs_api::types::parse_color(e.colour.trim())?;
    let border = Border::new(e.width, color);
    let end = e.colour2.trim();
    if end.is_empty() {
        return Some(border);
    }
    let color2 = if end == "auto" {
        contrasting(color)
    } else {
        rbs_api::types::parse_color(end)?
    };
    let angle = e.angle.clamp(-MAX_GRADIENT_ANGLE, MAX_GRADIENT_ANGLE);
    Some(border.with_gradient(Some(BorderGradient::new(color2, angle))))
}

/// An opaque black or white that stands out from `c`: the end colour a new gradient
/// starts with.
fn contrasting(c: [u8; 4]) -> [u8; 4] {
    let luma = 0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2]);
    if luma > 127.0 {
        [0, 0, 0, 255]
    } else {
        [255, 255, 255, 255]
    }
}

/// The colours of `background` as the Background fields show them; with none, the
/// colour turning it on starts from (ADR-0274).
pub(super) fn background_look(background: Option<&Background>) -> BorderLook {
    let bg = background.copied().unwrap_or(Background::new(BACKGROUND));
    look(&Border::new(1.0, bg.color).with_gradient(bg.gradient))
}

/// The colours of `border` as the Shape and border fields show them.
pub(super) fn look(border: &Border) -> BorderLook {
    let swatch = |[r, g, b, a]: [u8; 4]| slint::Color::from_argb_u8(a, r, g, b);
    let end = border.gradient.map(|g| g.color2).unwrap_or(border.color);
    BorderLook {
        color: color_text(border.color).into(),
        swatch: swatch(border.color),
        gradient: border.gradient.is_some(),
        color2: color_text(end).into(),
        swatch2: swatch(end),
        angle: border.gradient.map_or(0.0, |g| g.angle),
        motion: border
            .gradient
            .and_then(|g| g.motion)
            .map_or(0, |m| if m.kind == MotionKind::Slide { 1 } else { 2 }),
        speed: border
            .gradient
            .and_then(|g| g.motion)
            .map_or(0.0, |m| match m.kind {
                MotionKind::Slide => m.speed * 60.0,
                MotionKind::Rotate => m.speed,
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit<'a>(colour: &'a str, colour2: &'a str, angle: f32) -> StyleEdit<'a> {
        StyleEdit {
            shape: 0,
            radius: 0.0,
            border: true,
            width: 4.0,
            colour,
            colour2,
            angle,
            gesture: 0,
        }
    }

    #[test]
    fn a_motion_edit_picks_defaults_for_a_new_kind_and_clamps_a_speed() {
        let slide = |s| Some(GradientMotion::new(MotionKind::Slide, s));
        assert_eq!(motion_of(None, 0, 1.0), None);
        assert_eq!(motion_of(None, 1, 0.0), slide(0.25));
        assert_eq!(motion_of(slide(2.0), 2, 99.0).unwrap().speed, 45.0);
        assert_eq!(motion_of(slide(2.0), 1, 99.0), slide(4.0));
        assert_eq!(motion_of(slide(2.0), 1, 1.0), slide(1.0));
        assert_eq!(motion_of(slide(2.0), 1, f32::NAN), slide(0.25));
    }

    #[test]
    fn an_empty_end_colour_is_a_solid_border() {
        let b = edited_border(&edit("#ff0000", "", 90.0)).unwrap();
        assert_eq!(b, Border::new(4.0, [255, 0, 0, 255]));
    }

    #[test]
    fn an_end_colour_makes_a_gradient_and_auto_picks_a_contrasting_one() {
        let b = edited_border(&edit("#ff7a1a", "#b43cff", 135.0)).unwrap();
        assert_eq!(
            b.gradient,
            Some(BorderGradient::new([180, 60, 255, 255], 135.0))
        );
        let dark = edited_border(&edit("#102030", "auto", 0.0)).unwrap();
        assert_eq!(dark.gradient.unwrap().color2, [255, 255, 255, 255]);
        let light = edited_border(&edit("#ffffff", "auto", 0.0)).unwrap();
        assert_eq!(light.gradient.unwrap().color2, [0, 0, 0, 255]);
    }

    #[test]
    fn bad_colours_change_nothing_and_the_angle_is_clamped() {
        assert!(edited_border(&edit("red", "", 0.0)).is_none());
        assert!(edited_border(&edit("#ff0000", "blue", 0.0)).is_none());
        let b = edited_border(&edit("#ff0000", "#0000ff", 1000.0)).unwrap();
        assert_eq!(b.gradient.unwrap().angle, 360.0);
    }

    #[test]
    fn the_fields_show_the_gradient_and_fall_back_to_the_start_colour() {
        let solid = look(&Border::new(4.0, [255, 0, 0, 255]));
        assert!(!solid.gradient);
        assert_eq!(solid.color.as_str(), "#ff0000");
        assert_eq!(solid.color2.as_str(), "#ff0000");
        let graded = look(
            &Border::new(4.0, [255, 0, 0, 255])
                .with_gradient(Some(BorderGradient::new([0, 0, 255, 128], 45.0))),
        );
        assert!(graded.gradient);
        assert_eq!(graded.color2.as_str(), "#0000ff80");
        assert_eq!(graded.angle, 45.0);
    }
}
