//! An item style as the JSON tests send it, the border gradient (protocol 1.133,
//! ADR-0214) and the item background (protocol 1.171, ADR-0274).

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
        background: None,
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

#[test]
fn an_item_background_round_trips_and_an_unset_one_writes_no_key() {
    let plain = serde_json::to_value(style()).unwrap();
    assert!(plain.get("background").is_none());
    let mut filled = style();
    filled.background = Some(StyleBackground {
        color: "#000000b3".into(),
        color2: Some("#1e3c78ff".into()),
        angle: Some(90.0),
        anim: Some("slide".into()),
        anim_speed: Some(0.5),
    });
    round_trip(&filled);
    let value = serde_json::to_value(&filled).unwrap();
    assert_eq!(value["background"]["color"], "#000000b3");
    assert_eq!(value["background"]["anim"], "slide");
    // A 1.170 client's style (no background key) still reads.
    let old: ItemStyle = serde_json::from_value(plain).unwrap();
    assert_eq!(old, style());
}

/// `source.add`'s answer, with and without the placed item (protocol 1.171).
#[test]
fn source_added_names_the_placed_item_only_when_there_is_one() {
    let none = SourceAdded {
        source: 9,
        item: None,
    };
    round_trip(&none);
    assert!(serde_json::to_value(none).unwrap().get("item").is_none());
    round_trip(&SourceAdded {
        source: 9,
        item: Some(4),
    });
}
