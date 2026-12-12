//! An item style as the JSON tests send it, and the border gradient (protocol 1.133,
//! ADR-0214).

use super::*;

pub fn style() -> ItemStyle {
    ItemStyle {
        shape: ShapeKind::Circle,
        radius: 0.0,
        border: Some(StyleBorder {
            width: 6.0,
            color: "#ffffffff".into(),
            color2: None,
            angle: None,
            anim: None,
            anim_speed: None,
        }),
        shadow: None,
    }
}

#[test]
fn a_border_gradient_round_trips_and_a_solid_border_writes_no_gradient_keys() {
    let solid = serde_json::to_value(style()).unwrap();
    assert_eq!(solid["border"], json!({"width": 6.0, "color": "#ffffffff"}));
    let mut graded = style();
    graded.border = graded.border.map(|b| StyleBorder {
        color2: Some("#b43cffff".into()),
        angle: Some(135.0),
        ..b
    });
    round_trip(&graded);
    let value = serde_json::to_value(&graded).unwrap();
    assert_eq!(value["border"]["color2"], "#b43cffff");
    assert_eq!(value["border"]["angle"], 135.0);
    let mut moving = graded.clone();
    moving.border = moving.border.map(|b| StyleBorder {
        anim: Some("rotate".into()),
        anim_speed: Some(90.0),
        ..b
    });
    round_trip(&moving);
    assert_eq!(
        serde_json::to_value(&moving).unwrap()["border"]["anim"],
        "rotate"
    );
    // A border written by a 1.132 client (no gradient keys) still reads.
    let old: ItemStyle = serde_json::from_value(solid).unwrap();
    assert_eq!(old, style());
}
