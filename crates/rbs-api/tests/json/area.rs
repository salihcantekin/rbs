//! `area.get` and `area.set` (protocol 1.126, ADR-0204).

use super::*;
use rbs_api::request::{AreaPart, AreaScope, SetArea, Zoom};

fn decode(text: &str) -> Result<Command, rbs_api::ErrorKind> {
    match JsonCodec.decode(text).map(|m| m.request) {
        Ok(Request::Command(c)) => Ok(c),
        Ok(other) => panic!("not a command: {other:?}"),
        Err(e) => Err(e.error.kind),
    }
}

#[test]
fn area_set_tells_null_from_absent_and_reads_both_forms() {
    let clear = decode(
        r#"{"jsonrpc":"2.0","id":1,"method":"area.set","params":{"item":2,"scope":"source","insets":null}}"#,
    );
    assert_eq!(
        clear,
        Ok(Command::AreaSet(SetArea {
            item: 2,
            scope: Some(AreaScope::Source),
            insets: Some(None),
            ..Default::default()
        }))
    );
    let both = decode(
        r#"{"jsonrpc":"2.0","id":1,"method":"area.set","params":{"item":2,"source_part":{"insets":[1,2,3,4]},"scene_part":{"insets":null}}}"#,
    );
    assert_eq!(
        both,
        Ok(Command::AreaSet(SetArea {
            item: 2,
            source_part: Some(AreaPart {
                insets: Some(Some([1, 2, 3, 4])),
                preset: None,
                zoom: None
            }),
            scene_part: Some(AreaPart {
                insets: Some(None),
                preset: None,
                zoom: None
            }),
            ..Default::default()
        }))
    );
    // A zoom (protocol 1.145, ADR-0242).
    let zoom = decode(
        r#"{"jsonrpc":"2.0","id":1,"method":"area.set","params":{"item":2,"scope":"scene","zoom":{"factor":2.5,"centre":[0.25,0.75]}}}"#,
    );
    assert_eq!(
        zoom,
        Ok(Command::AreaSet(SetArea {
            item: 2,
            scope: Some(AreaScope::Scene),
            zoom: Some(Zoom {
                factor: 2.5,
                centre: [0.25, 0.75]
            }),
            ..Default::default()
        }))
    );
    // An unknown key is refused.
    assert!(
        decode(r#"{"jsonrpc":"2.0","id":1,"method":"area.set","params":{"item":2,"source":1}}"#)
            .is_err()
    );
}
