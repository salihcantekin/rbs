//! Placement selectors (protocol 1.160, ADR-0189): the optional `item` on the six
//! requests whose placement part the window uses, its absence keeping the old form,
//! and `source.fit_chrome` refusing unknown fields now that it has its own type.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_api::request::{ApplyLook, FitChrome, ResetSource, SetItemBox, SourceInScene};
use rbs_api::{Codec, Command, JsonCodec, Request};
use serde_json::json;

fn decode(method: &str, params: serde_json::Value) -> Result<Command, String> {
    let text = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    match JsonCodec.decode(&text.to_string()) {
        Ok(d) => match d.request {
            Request::Command(c) => Ok(c),
            other => Err(format!("not a command: {other:?}")),
        },
        Err(e) => Err(format!("{e:?}")),
    }
}

#[test]
fn every_selector_decodes_with_and_without_item() {
    for (method, base) in [
        (
            "item.set_box",
            json!({"source": 3, "position": [0.0, 0.0], "size": [10.0, 10.0]}),
        ),
        ("look.apply", json!({"source": 3, "look": "builtin:warm"})),
        ("source.duplicate", json!({"source": 3})),
        ("source.copy_attributes", json!({"source": 3})),
        ("source.reset", json!({"source": 3})),
        ("source.fit_chrome", json!({"source": 3})),
    ] {
        let without = decode(method, base.clone()).unwrap();
        let mut with = base;
        with["item"] = json!(7);
        let with = decode(method, with).unwrap();
        assert_eq!(item_of(&without), None, "{method}");
        assert_eq!(item_of(&with), Some(7), "{method}");
    }
}

fn item_of(c: &Command) -> Option<u32> {
    match c {
        Command::ItemSetBox(SetItemBox { item, .. })
        | Command::LookApply(ApplyLook { item, .. })
        | Command::SourceDuplicate(SourceInScene { item, .. })
        | Command::SourceCopyAttributes(SourceInScene { item, .. })
        | Command::SourceReset(ResetSource { item, .. })
        | Command::SourceFitChrome(FitChrome { item, .. }) => *item,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn fit_chrome_refuses_unknown_fields() {
    assert!(decode("source.fit_chrome", json!({"source": 3, "nope": 1})).is_err());
}

#[test]
fn an_absent_item_is_not_written() {
    let c = Command::SourceFitChrome(FitChrome {
        source: 3,
        item: None,
    });
    let params = c.params_json();
    assert!(params.get("item").is_none(), "{params}");
}
