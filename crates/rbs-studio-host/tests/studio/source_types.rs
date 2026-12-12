//! `source.types` and `source.field_options` against a running studio (protocol 1.130,
//! ADR-0213 decision 8).

use serde_json::json;

use crate::filters::{ok, start};

#[test]
fn source_types_lists_each_installed_type_with_its_schema() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let kinds = ok(&c.call("studio.get", json!({})))["data"]["kinds"].clone();
    let answer = c.call("source.types", json!({}));
    let types = ok(&answer)["types"].as_array().unwrap().clone();
    let listed: Vec<_> = types
        .iter()
        .filter_map(|t| t.get("kind").cloned())
        .collect();
    // Every add-source kind, in its order; the guest type may follow.
    let kinds = kinds.as_array().unwrap();
    assert_eq!(&listed[..kinds.len()], kinds.as_slice(), "{answer}");
    let color = types
        .iter()
        .find(|t| t["type"] == "org.rbs.source.color")
        .expect("the colour type");
    let width = color["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "width")
        .unwrap();
    assert_eq!(width["pair"], "height", "{width}");
    // The text type has a font list; the reference adapters may leave it out.
    if let Some(text) = types.iter().find(|t| t["type"] == "org.rbs.source.text") {
        let fields = text["fields"].as_array().unwrap();
        let font = fields.iter().find(|f| f["key"] == "font").unwrap();
        assert_eq!(
            (&font["option"], &font["suggest"]),
            (&json!(true), &json!("fonts"))
        );
    }

    // A setting without a list, and a type the server does not have, are refused.
    for params in [
        json!({"type": "org.rbs.source.color", "key": "width"}),
        json!({"type": "org.example.nothing", "key": "x"}),
    ] {
        let answer = c.call("source.field_options", params);
        assert_eq!(
            answer["error"]["data"]["kind"], "invalid_params",
            "{answer}"
        );
    }
}
