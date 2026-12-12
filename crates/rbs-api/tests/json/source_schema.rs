//! `source.types` and `source.field_options` (protocol 1.130, ADR-0213 decision 8),
//! listed with the automation requests to keep `json.rs` short.

use super::*;

pub(super) fn source_schema_requests() -> Vec<Request> {
    [
        SourceSchemaCommand::Types,
        SourceSchemaCommand::FieldOptions(FieldOptionsParams {
            type_id: "org.rbs.source.camera".into(),
            key: "fps".into(),
            target: Some("cam0".into()),
            width: Some(1920),
            height: Some(1080),
        }),
    ]
    .into_iter()
    .map(|c| Request::Command(Command::SourceSchema(c)))
    .collect()
}

#[test]
fn source_schema_methods_have_their_wire_form_and_scope() {
    let decoded = JsonCodec
        .decode(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "source.field_options",
            "params": {"type": "org.rbs.source.text", "key": "font"}})
            .to_string(),
        )
        .unwrap()
        .request;
    assert_eq!(
        decoded,
        Request::Command(Command::SourceSchema(SourceSchemaCommand::FieldOptions(
            FieldOptionsParams {
                type_id: "org.rbs.source.text".into(),
                key: "font".into(),
                target: None,
                width: None,
                height: None,
            }
        )))
    );
    let scopes: Vec<_> = source_schema_requests()
        .iter()
        .map(Request::scope)
        .collect();
    assert_eq!(scopes, [Some(Scope::Read), Some(Scope::Control)]);
}

#[test]
fn a_source_type_round_trips_and_leaves_out_the_unset_source_members() {
    let field = |option: bool, pair: Option<&str>, suggest: Option<&str>| SettingField {
        key: "width".into(),
        label: "Width".into(),
        kind: "int".into(),
        help: String::new(),
        optional: true,
        required: false,
        default: None,
        min: Some(1.0),
        max: Some(8192.0),
        unit: String::new(),
        max_len: None,
        hint: None,
        options: Vec::new(),
        list: None,
        shown_when: None,
        option,
        pair: pair.map(str::to_owned),
        suggest: suggest.map(str::to_owned),
    };
    let plain = serde_json::to_value(field(false, None, None)).unwrap();
    for member in ["option", "pair", "suggest"] {
        assert!(plain.get(member).is_none(), "{member}");
    }
    let list = SourceTypeList {
        types: vec![SourceTypeInfo {
            type_id: "org.rbs.source.camera".into(),
            kind: Some(SourceKind::Camera),
            name: "Camera".into(),
            category: "camera".into(),
            fields: vec![field(true, Some("height"), Some("camera_modes"))],
            outside: vec!["adapter".into(), "target".into()],
            rules: Vec::new(),
        }],
    };
    round_trip(&list);
    let wire = serde_json::to_value(&list).unwrap();
    assert_eq!(wire["types"][0]["type"], "org.rbs.source.camera");
    assert_eq!(wire["types"][0]["fields"][0]["suggest"], "camera_modes");
    round_trip(&FieldOptionList {
        options: vec![SettingOption {
            key: "30".into(),
            label: "30 fps".into(),
        }],
    });
}
