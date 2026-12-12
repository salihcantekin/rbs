//! A border's gradient is part of the item style (ADR-0214).

use rbs_scene::model::{Border, BorderGradient, ItemStyle, Shape};

fn style(gradient: Option<BorderGradient>) -> ItemStyle {
    ItemStyle::new(Shape::Circle).with_border(Some(
        Border::new(4.0, [255, 0, 0, 255]).with_gradient(gradient),
    ))
}

#[test]
fn a_border_is_solid_until_it_gets_a_gradient() {
    assert_eq!(Border::new(4.0, [1, 2, 3, 4]).gradient, None);
    assert!(style(None).is_valid());
    assert!(style(Some(BorderGradient::new([0, 0, 255, 255], 135.0))).is_valid());
}

#[test]
fn the_angle_must_be_finite_and_within_360_degrees() {
    for angle in [360.0, -360.0, 0.0] {
        assert!(style(Some(BorderGradient::new([0; 4], angle))).is_valid());
    }
    for angle in [360.5, -400.0, f32::NAN, f32::INFINITY] {
        assert!(
            !style(Some(BorderGradient::new([0; 4], angle))).is_valid(),
            "{angle}"
        );
    }
}

#[test]
fn scaling_keeps_the_gradient() {
    let g = Some(BorderGradient::new([0, 0, 255, 255], 90.0));
    let scaled = style(g).scaled(2.0);
    let border = scaled.border.unwrap();
    assert_eq!(border.width, 8.0);
    assert_eq!(border.gradient, g);
}

#[test]
fn a_motion_is_valid_only_inside_its_speed_range() {
    use rbs_scene::model::{GradientMotion, MotionKind};
    let with = |kind, speed| {
        style(Some(
            BorderGradient::new([0, 0, 255, 255], 0.0)
                .with_motion(Some(GradientMotion::new(kind, speed))),
        ))
        .is_valid()
    };
    assert!(with(MotionKind::Slide, 0.25) && with(MotionKind::Rotate, 45.0));
    for bad in [0.0, 0.01, 5.0, f32::NAN, -1.0] {
        assert!(!with(MotionKind::Slide, bad), "{bad}");
    }
    for bad in [0.0, 1.0, 400.0, f32::INFINITY] {
        assert!(!with(MotionKind::Rotate, bad), "{bad}");
    }
}
