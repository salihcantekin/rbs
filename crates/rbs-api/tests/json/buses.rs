//! The audio bus methods, topic and source row field (protocol 1.115, ADR-0097
//! decision 13).

use super::*;

#[test]
fn bus_methods_have_their_wire_form_and_refuse_unknown_keys() {
    let decode = |v: Value| match JsonCodec.decode(&v.to_string()).map(|m| m.request) {
        Ok(Request::Command(c)) => Ok(c),
        Ok(other) => panic!("not a command: {other:?}"),
        Err(e) => Err(e.error.kind),
    };
    let list = decode(json!({"jsonrpc": "2.0", "id": 1, "method": "bus.list"})).unwrap();
    assert_eq!(list, Command::Bus(BusCommand::List));
    let add = decode(json!({"jsonrpc": "2.0", "id": 1, "method": "bus.add",
        "params": {"name": "Music"}}))
    .unwrap();
    assert_eq!(
        add,
        Command::Bus(BusCommand::Add(AddBus {
            name: "Music".into()
        }))
    );
    let set = decode(json!({"jsonrpc": "2.0", "id": 1, "method": "bus.set",
        "params": {"name": "Music", "volume": 0.5}}))
    .unwrap();
    assert_eq!(
        set,
        Command::Bus(BusCommand::Set(SetBus {
            name: "Music".into(),
            rename: None,
            volume: Some(0.5),
            muted: None,
        }))
    );
    let sends = decode(
        json!({"jsonrpc": "2.0", "id": 1, "method": "source.set_sends",
        "params": {"source": 3, "sends": [{"bus": "main", "level": 0.0}]}}),
    )
    .unwrap();
    assert_eq!(
        sends,
        Command::Bus(BusCommand::SetSends(SetSourceSends {
            source: 3,
            sends: vec![SendLevel {
                bus: "main".into(),
                level: 0.0
            }],
        }))
    );
    for bad in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "bus.remove", "params": {"name": "x", "y": 1}}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "bus.add", "params": {}}),
    ] {
        assert!(decode(bad.clone()).is_err(), "{bad}");
    }
    round_trip(&BusList {
        buses: vec![BusRow {
            name: "Music".into(),
            volume: 0.8,
            muted: true,
            chain: BusChain::default(),
        }],
        main: None,
    });
}

/// Protocol 1.162: bus filter chains. A row without filters looks as in 1.115; a
/// filter goes on a bus by name, never on a source and a bus at once.
#[test]
fn bus_rows_carry_their_chain_and_a_filter_names_its_bus() {
    let decode = |v: Value| match JsonCodec.decode(&v.to_string()).map(|m| m.request) {
        Ok(Request::Command(c)) => Ok(c),
        Ok(other) => panic!("not a command: {other:?}"),
        Err(e) => Err(e.error.kind),
    };
    let add = decode(json!({"jsonrpc": "2.0", "id": 1, "method": "filter.add",
        "params": {"bus": "main", "type": "org.rbs.audio-filter.limiter"}}))
    .unwrap();
    assert_eq!(
        add,
        Command::FilterAdd(AddFilter {
            source: None,
            bus: Some("main".into()),
            type_id: "org.rbs.audio-filter.limiter".into(),
            settings: None,
        })
    );

    let plain = BusList {
        buses: vec![BusRow {
            name: "Music".into(),
            volume: 1.0,
            muted: false,
            chain: BusChain::default(),
        }],
        main: None,
    };
    let v = serde_json::to_value(&plain).unwrap();
    assert_eq!(
        v,
        json!({"buses": [{"name": "Music", "volume": 1.0, "muted": false}]})
    );

    let chain = BusChain {
        filters: vec![FilterInfo {
            id: 4,
            type_id: "org.rbs.audio-filter.limiter".into(),
            enabled: true,
            settings: BTreeMap::from([("ceiling".to_owned(), json!(-1.0))]),
        }],
        latency_ms: Some(2.0),
    };
    let full = BusList {
        buses: vec![BusRow {
            chain: chain.clone(),
            ..plain.buses[0].clone()
        }],
        main: Some(chain),
    };
    let v = serde_json::to_value(&full).unwrap();
    assert_eq!(v["buses"][0]["latency_ms"], json!(2.0));
    assert_eq!(v["main"]["filters"][0]["id"], json!(4));
    round_trip(&full);
}

#[test]
fn a_source_row_lists_only_sends_that_differ_from_the_default() {
    let plain = serde_json::to_value(source()).unwrap();
    assert!(plain.get("sends").is_none(), "{plain}");
    let row = SourceInfo {
        sends: vec![SendLevel {
            bus: "Music".into(),
            level: 1.0,
        }],
        ..source()
    };
    let wire = serde_json::to_value(&row).unwrap();
    assert_eq!(wire["sends"], json!([{"bus": "Music", "level": 1.0}]));
    round_trip(&row);
    let event = EventPayload::BusChanged(BusList::default());
    assert_eq!(event.topic(), Topic::BusChanged);
    assert_eq!(Topic::BusChanged.name(), "bus.changed");
}

/// One request of each bus method, for the coverage and schema test.
pub(super) fn bus_requests() -> Vec<Request> {
    [
        Command::Bus(BusCommand::List),
        Command::Bus(BusCommand::Add(AddBus {
            name: "Music".into(),
        })),
        Command::Bus(BusCommand::Remove(BusName {
            name: "Music".into(),
        })),
        Command::Bus(BusCommand::Set(SetBus {
            name: "Music".into(),
            rename: Some("VOD safe".into()),
            volume: Some(0.5),
            muted: Some(false),
        })),
        Command::Bus(BusCommand::SetSends(SetSourceSends {
            source: 3,
            sends: vec![SendLevel {
                bus: "Music".into(),
                level: 1.0,
            }],
        })),
    ]
    .into_iter()
    .map(Request::Command)
    .chain(guest::guest_requests())
    .collect()
}

/// The guest methods (protocol 1.116), which join the bus methods in the coverage list.
#[path = "guest.rs"]
mod guest;
