//! The wire forms protocol 1.128 adds (ADR-0212): the `application` source kind and
//! the target row's `presence` and `display`. Each is additive: absent, a row reads
//! as before.

#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use rbs_api::types::{CaptureTarget, SourceKind, TargetPresence};
use serde_json::json;

#[test]
fn the_application_kind_is_application_on_the_wire() {
    assert_eq!(
        serde_json::to_value(SourceKind::Application).unwrap(),
        json!("application")
    );
    let kind: SourceKind = serde_json::from_value(json!("application")).unwrap();
    assert_eq!(kind, SourceKind::Application);
}

#[test]
fn a_row_names_presence_and_display_only_when_known() {
    let plain = CaptureTarget {
        name: "Chrome".into(),
        adapter: "org.rbs.capture.sck".into(),
        target: "app:com.google.Chrome@display:1".into(),
        ..CaptureTarget::default()
    };
    let wire = serde_json::to_value(&plain).unwrap();
    for absent in ["presence", "display"] {
        assert!(wire.get(absent).is_none(), "{absent} in {wire}");
    }
    for (presence, symbol) in [
        (TargetPresence::Shown, "shown"),
        (TargetPresence::FullScreen, "full_screen"),
        (TargetPresence::NotShown, "not_shown"),
    ] {
        let row = CaptureTarget {
            presence: Some(presence),
            display: Some("Display 1 (main)".into()),
            ..plain.clone()
        };
        let wire = serde_json::to_value(&row).unwrap();
        assert_eq!(wire["presence"], symbol);
        assert_eq!(wire["display"], "Display 1 (main)");
        assert_eq!(serde_json::from_value::<CaptureTarget>(wire).unwrap(), row);
    }
}
