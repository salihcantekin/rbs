//! Source rows of `source.list`: latency fields and live counters.

use super::*;

#[path = "schema.rs"]
pub(super) mod schema;

#[test]
fn source_list_schemas_match_serialized_rows_and_statuses() {
    let schemas = rbs_api::schema::builtin_schemas().unwrap();
    for status in [
        SourceStatus::Running,
        SourceStatus::Idle,
        SourceStatus::Failed {
            reason: "failed".into(),
        },
        SourceStatus::Unavailable {
            fault: SourceFault::Busy,
            detail: "busy".into(),
        },
    ] {
        let row = SourceInfo { status, ..source() };
        let result = Response::Sources(Snapshot {
            seq: Default::default(),
            data: vec![row.clone()],
        });
        let value = serde_json::to_value(result).unwrap();
        assert!(jsonschema::is_valid(
            &schemas["source.list"].output_schema,
            &value
        ));
        let value = serde_json::to_value(Response::GlobalSources(GlobalSourceList {
            sources: vec![row],
        }))
        .unwrap();
        assert!(jsonschema::is_valid(
            &schemas["global.list"].output_schema,
            &value
        ));
    }
}

#[test]
fn filter_latency_fields_are_optional_and_round_trip() {
    // Protocol 1.77 (ADR-0130 decision 9): a source without latent filters, offset or
    // running input looks as it did before.
    let plain = serde_json::to_value(SourceInfo {
        filter_latency_ms: 0.0,
        effective_offset_ms: 0.0,
        uncompensated_ms: 0.0,
        input_late_frames: None,
        input_resyncs: None,
        ..source()
    })
    .unwrap();
    for key in [
        "filter_latency_ms",
        "effective_offset_ms",
        "uncompensated_ms",
        "input_late_frames",
        "input_resyncs",
        "warm_up_ms",
    ] {
        assert!(plain.get(key).is_none(), "{key}");
    }
    let row = serde_json::to_value(SourceInfo {
        uncompensated_ms: 4.0,
        warm_up_ms: Some(640),
        ..source()
    })
    .unwrap();
    assert_eq!(row["filter_latency_ms"], json!(10.0));
    assert_eq!(row["effective_offset_ms"], json!(-30.0));
    assert_eq!(row["uncompensated_ms"], json!(4.0));
    assert_eq!(row["input_late_frames"], json!(96));
    assert_eq!(row["input_resyncs"], json!(1));
    // Protocol 1.98 (ADR-0152 decision 10): the last warm-up.
    assert_eq!(row["warm_up_ms"], json!(640));
    let back: SourceInfo = serde_json::from_value(row).unwrap();
    assert_eq!(back.uncompensated_ms, 4.0);
    assert_eq!(back.warm_up_ms, Some(640));
    // An older server's row reads with zero latency and no counters.
    let older: SourceInfo = serde_json::from_value(json!({
        "id": 1, "name": "Mic", "kind": "audio_input", "status": {"state": "running"}, "volume": 1.0
    }))
    .unwrap();
    assert_eq!(older.filter_latency_ms, 0.0);
    assert_eq!(older.input_resyncs, None);
    assert_eq!(older.warm_up_ms, None);
    // An older server's filter type has no latency.
    let ty: FilterTypeInfo = serde_json::from_value(
        json!({"type": "org.rbs.filter.blur", "name": "Blur", "fields": []}),
    )
    .unwrap();
    assert_eq!(ty.latency_ms, None);
}

#[test]
fn a_source_row_names_its_group_only_when_it_has_one() {
    let plain = serde_json::to_value(SourceInfo {
        group: None,
        ..source()
    })
    .unwrap();
    assert!(plain.get("group").is_none());
    let row = serde_json::to_value(SourceInfo {
        group: Some(3),
        ..source()
    })
    .unwrap();
    assert_eq!(row["group"], json!(3));
    let back: SourceInfo = serde_json::from_value(row).unwrap();
    assert_eq!(back.group, Some(3));
    // An older server's row has no group.
    let older: SourceInfo = serde_json::from_value(json!({
        "id": 1, "name": "Mic", "kind": "audio_input", "status": {"state": "running"}, "volume": 1.0
    }))
    .unwrap();
    assert_eq!(older.group, None);
}

#[test]
fn group_requests_read_their_parameters_and_refuse_unknown_ones() {
    let made: Request = serde_json::from_value(json!({
        "method": "group.create", "params": {"scene": 1, "items": [2, 3]}
    }))
    .unwrap();
    assert_eq!(
        made,
        Request::Command(Command::GroupCreate(CreateGroup {
            scene: 1,
            items: vec![2, 3],
            name: None,
        }))
    );
    assert!(
        serde_json::from_value::<Request>(json!({
            "method": "group.remove", "params": {"scene": 1, "group": 1, "extra": 0}
        }))
        .is_err()
    );
    for method in ["group.create", "group.remove", "group.rename"] {
        assert_eq!(method_effect(method), Some(Effect::Edit), "{method}");
    }
    assert_eq!(method_effect("group.list"), Some(Effect::Read));
}

#[test]
fn group_answers_round_trip() {
    round_trip(&GroupCreated {
        group: 2,
        name: "Group 2".into(),
    });
    round_trip(&GroupList {
        scene: 1,
        groups: vec![GroupInfo {
            id: 2,
            name: "Group 2".into(),
            items: vec![5, 4],
        }],
    });
}

/// The `group.*` requests, covered by `every_request_round_trips_and_every_method_is_covered`.
pub(super) fn group_requests() -> Vec<Request> {
    [
        Command::GroupCreate(CreateGroup {
            scene: 2,
            items: vec![4, 5],
            name: Some("Webcam".into()),
        }),
        Command::GroupCreate(CreateGroup {
            scene: 2,
            items: vec![4, 5],
            name: None,
        }),
        Command::GroupRemove(GroupRef { scene: 2, group: 1 }),
        Command::GroupRename(RenameGroup {
            scene: 2,
            group: 1,
            name: "Cam".into(),
        }),
        Command::GroupList(SceneRef { scene: 2 }),
        Command::GroupGet(GetGroup {
            scene: 2,
            group: 1,
            canvas: OutputCanvas::Vertical,
        }),
        Command::GroupApply(ApplyGroup {
            scene: 2,
            group: 1,
            items: vec![4, 5],
            canvas: OutputCanvas::Main,
            operation: GroupOperation::Resize {
                x: 1.0,
                y: 2.0,
                width: 30.0,
                height: 40.0,
            },
            gesture: 7,
        }),
        Command::ItemAlignItems(AlignItems {
            items: vec![4, 5],
            edge: AlignEdge::Middle,
            to: AlignTo::Selection,
            canvas: OutputCanvas::Main,
            gesture: 0,
        }),
        Command::ItemAlignItems(AlignItems {
            items: vec![4],
            edge: AlignEdge::Left,
            to: AlignTo::Canvas,
            canvas: OutputCanvas::Vertical,
            gesture: 9,
        }),
        Command::ItemDistribute(DistributeItems {
            items: vec![4, 5, 6],
            axis: Axis::Horizontal,
            canvas: OutputCanvas::Main,
            gesture: 0,
        }),
        Command::ItemSetVisible(SetItemVisible {
            item: 7,
            visible: false,
            gesture: 0,
        }),
        Command::ItemSetLocked(SetItemLocked {
            item: 7,
            locked: true,
            gesture: 9,
        }),
        Command::ItemRemove(ItemRef {
            item: 7,
            gesture: 0,
        }),
    ]
    .into_iter()
    .map(Request::Command)
    .collect()
}

#[test]
fn studio_mode_is_a_minor_addition() {
    // A 1.6 scene list and 1.6 requests still read, meaning the program scene.
    let old: SceneList = serde_json::from_value(json!({
        "scenes": [{"id": 0, "name": "Talk"}], "program": 0, "sources": []
    }))
    .unwrap();
    assert_eq!(old.preview, None);
    let add: AddItem = serde_json::from_value(json!({"source": 3})).unwrap();
    assert_eq!(add.scene, None);
    let off: Request =
        serde_json::from_value(json!({"method": "canvas.set_preview", "params": {"scene": null}}))
            .unwrap();
    assert_eq!(
        off,
        Request::Command(Command::CanvasSetPreview(SetPreview { scene: None }))
    );
    assert_eq!(off.scope(), Some(Scope::Control));
    let cut: Request =
        serde_json::from_value(json!({"method": "canvas.transition", "params": {}})).unwrap();
    assert_eq!(
        cut,
        Request::Command(Command::CanvasTransition(TransitionOnce::default()))
    );
    // Protocol 1.81 (ADR-0128): a one-off kind and duration; old requests still parse.
    let fade: Request = serde_json::from_value(json!({
        "method": "canvas.transition",
        "params": {"kind": "fade", "duration_ms": 1000}
    }))
    .unwrap();
    assert_eq!(
        fade,
        Request::Command(Command::CanvasTransition(TransitionOnce {
            kind_id: None,
            kind: Some(TransitionKind::Fade),
            duration_ms: Some(1000),
        }))
    );
    let switch: Request =
        serde_json::from_value(json!({"method": "scene.switch", "params": {"scene": 4}})).unwrap();
    assert_eq!(
        switch,
        Request::Command(Command::SceneSwitch(SwitchScene {
            kind_id: None,
            scene: 4,
            kind: None,
            duration_ms: None,
        }))
    );
    let set: Request = serde_json::from_value(json!({
        "method": "collection.set_transition",
        "params": {"kind": "fade"}
    }))
    .unwrap();
    assert_eq!(set.scope(), Some(Scope::Control));
    // The kind outside studio mode (protocol 1.97, ADR-0153).
    let direct: Request = serde_json::from_value(json!({
        "method": "collection.set_transition",
        "params": {"direct_kind": "cut"}
    }))
    .unwrap();
    assert_eq!(
        direct,
        Request::Command(Command::CollectionSetTransition(SetCollectionTransition {
            direct_kind: Some(TransitionKind::Cut),
            ..Default::default()
        }))
    );
    let mut cut = scenes();
    cut.transition.direct_kind = TransitionKind::Cut;
    let wire = serde_json::to_value(&cut).unwrap();
    assert_eq!(wire["transition"]["direct_kind"], "cut");
    round_trip(&cut);
    // Move, the default, is left out.
    assert!(
        serde_json::to_value(scenes()).unwrap()["transition"]
            .get("direct_kind")
            .is_none()
    );
    assert!(
        serde_json::from_value::<Request>(json!({
            "method": "canvas.transition",
            "params": {"kind": "wipe"}
        }))
        .is_err()
    );
    // A default transition is left out of the scene list.
    let mut plain = scenes();
    plain.transition = Transition::default();
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("transition")
            .is_none()
    );
    let sources: Request =
        serde_json::from_value(json!({"method": "scene.sources", "params": {"scene": 1}})).unwrap();
    assert_eq!(sources.scope(), Some(Scope::Read));
    assert!(serde_json::from_value::<SetPreview>(json!({"scene": 1, "x": 0})).is_err());
    round_trip(&SceneSourceList {
        scene: 2,
        sources: vec![source()],
    });
}

#[test]
fn a_status_with_missing_words_still_decodes() {
    let bare: SourceStatus = serde_json::from_value(json!({"state": "unavailable"})).unwrap();
    assert_eq!(
        bare,
        SourceStatus::Unavailable {
            fault: SourceFault::Other,
            detail: String::new()
        }
    );
    let held: SourceStatus =
        serde_json::from_value(json!({"state": "paused", "detail": "held"})).unwrap();
    assert_eq!(
        held,
        SourceStatus::Failed {
            reason: "held".into()
        }
    );
}

#[test]
fn item_edits_take_an_optional_gesture() {
    // Protocol 1.105: absent means 0, and 0 is not written.
    let plain: SetItemVisible =
        serde_json::from_value(json!({"item": 1, "visible": false})).unwrap();
    assert_eq!(plain.gesture, 0);
    assert!(
        serde_json::to_value(plain)
            .unwrap()
            .get("gesture")
            .is_none()
    );
    let locked: SetItemLocked =
        serde_json::from_value(json!({"item": 1, "locked": true, "gesture": 5})).unwrap();
    assert_eq!(locked.gesture, 5);
    let removed: ItemRef = serde_json::from_value(json!({"item": 1, "gesture": 6})).unwrap();
    assert_eq!(removed.gesture, 6);
}

#[test]
fn align_and_distribute_read_their_defaults() {
    let align: Request = serde_json::from_value(json!({
        "method": "item.align_items", "params": {"items": [1, 2], "edge": "left"}
    }))
    .unwrap();
    assert_eq!(
        align,
        Request::Command(Command::ItemAlignItems(AlignItems {
            items: vec![1, 2],
            edge: AlignEdge::Left,
            to: AlignTo::Selection,
            canvas: OutputCanvas::Main,
            gesture: 0,
        }))
    );
    let plain = serde_json::to_value(match align {
        Request::Command(Command::ItemAlignItems(a)) => a,
        _ => unreachable!(),
    })
    .unwrap();
    assert!(plain.get("to").is_none() && plain.get("canvas").is_none());
    assert!(
        serde_json::from_value::<Request>(json!({
            "method": "item.distribute", "params": {"items": [1, 2, 3], "axis": "diagonal"}
        }))
        .is_err()
    );
}

/// Protocol 1.137 (ADR-0221): a row carries its type id, and `type_missing` only
/// when set; a row from an older server, without either, still reads.
#[test]
fn source_rows_carry_their_type_id_and_read_without_it() {
    let row = SourceInfo {
        kind: None,
        type_id: "com.example.plugin.source".into(),
        type_missing: true,
        ..source()
    };
    let value = serde_json::to_value(&row).unwrap();
    assert_eq!(value["type_id"], "com.example.plugin.source");
    assert_eq!(value["type_missing"], true);
    assert!(value["kind"].is_null());
    let installed = serde_json::to_value(SourceInfo {
        type_missing: false,
        ..row.clone()
    })
    .unwrap();
    assert!(installed.get("type_missing").is_none());
    let mut older = value;
    let object = older.as_object_mut().unwrap();
    object.remove("type_id");
    object.remove("type_missing");
    let back: SourceInfo = serde_json::from_value(older).unwrap();
    assert_eq!(back.type_id, "");
    assert!(!back.type_missing);
}

/// `source.add` and `source.targets` take `kind`, `type_id` or both (protocol 1.137);
/// a request without `type_id` is what older clients send.
#[test]
fn source_requests_take_a_kind_or_a_type_id() {
    let by_kind: rbs_api::request::AddSource =
        serde_json::from_value(serde_json::json!({"kind": "text"})).unwrap();
    assert_eq!(by_kind.kind, Some(SourceKind::Text));
    assert_eq!(by_kind.type_id, None);
    let by_id: rbs_api::request::AddSource =
        serde_json::from_value(serde_json::json!({"type_id": "org.rbs.source.text"})).unwrap();
    assert_eq!(by_id.kind, None);
    assert_eq!(
        rbs_api::types::NamedType::of(by_id.kind, by_id.type_id.as_deref()),
        Ok(rbs_api::types::NamedType::Kind(SourceKind::Text))
    );
    let targets: rbs_api::request::TargetsParams =
        serde_json::from_value(serde_json::json!({"kind": "camera"})).unwrap();
    assert_eq!(
        targets,
        rbs_api::request::TargetsParams::of_kind(SourceKind::Camera)
    );
    assert_eq!(
        serde_json::to_value(&targets).unwrap(),
        serde_json::json!({"kind": "camera"})
    );
}

#[test]
fn ndi_source_row_and_kind_round_trip() {
    let row = SourceInfo {
        kind: Some(SourceKind::Ndi),
        type_id: "org.rbs.source.ndi".into(),
        ndi: Some(NdiStreamInfo {
            hx: true,
            fps: 59.94,
            bit_rate: 12_000_000,
            dropped: 2,
            reason: None,
        }),
        ..source()
    };
    let val = serde_json::to_value(&row).unwrap();
    assert_eq!(val["kind"], "ndi");
    assert_eq!(val["ndi"]["hx"], true);
    assert_eq!(val["ndi"]["dropped"], 2);
    let back: SourceInfo = serde_json::from_value(val).unwrap();
    assert_eq!(back, row);
}

/// An SRT source row carries its live status (protocol 1.172, ADR-0275 decision 10):
/// the reason by its stable id, counters only while known, and no field at all on
/// other sources or from a 1.171 server.
#[test]
fn srt_source_row_carries_its_state_and_reason() {
    use rbs_api::types::{SrtState, SrtStreamInfo};
    let waiting = SourceInfo {
        type_id: "org.rbs.source.srt".into(),
        srt: Some(SrtStreamInfo {
            state: SrtState::Listening,
            reason: Some("srt_waiting".into()),
            detail: None,
            rtt_ms: None,
            loss_permille: None,
            bit_rate: None,
            latency_ms: None,
            open_listener: true,
        }),
        ..source()
    };
    let val = serde_json::to_value(&waiting).unwrap();
    assert_eq!(
        val["srt"],
        serde_json::json!({"state": "listening", "reason": "srt_waiting", "open_listener": true})
    );
    assert_eq!(serde_json::from_value::<SourceInfo>(val).unwrap(), waiting);
    let schemas = rbs_api::schema::builtin_schemas().unwrap();
    let answer = serde_json::to_value(Response::Sources(Snapshot {
        seq: Default::default(),
        data: vec![waiting.clone()],
    }))
    .unwrap();
    assert!(jsonschema::is_valid(
        &schemas["source.list"].output_schema,
        &answer
    ));

    let connected = SrtStreamInfo {
        state: SrtState::Connected,
        reason: None,
        detail: None,
        rtt_ms: Some(3),
        loss_permille: Some(0),
        bit_rate: Some(8_000_000),
        latency_ms: Some(120),
        open_listener: false,
    };
    let val = serde_json::to_value(&connected).unwrap();
    assert_eq!(
        val,
        serde_json::json!({"state": "connected", "rtt_ms": 3, "loss_permille": 0,
            "bit_rate": 8_000_000, "latency_ms": 120})
    );
    assert_eq!(
        serde_json::from_value::<SrtStreamInfo>(val).unwrap(),
        connected
    );

    // A later server's state reads as `other`; a row without `srt` (a 1.171 server,
    // any other source) reads as none and is written without it.
    let later: SrtStreamInfo =
        serde_json::from_value(serde_json::json!({"state": "paused"})).unwrap();
    assert_eq!(later.state, SrtState::Other);
    assert_eq!(later.reason, None);
    let plain = serde_json::to_value(source()).unwrap();
    assert!(plain.get("srt").is_none());
    assert_eq!(
        serde_json::from_value::<SourceInfo>(plain).unwrap().srt,
        None
    );
}

/// Transition kinds by short name or type id (protocol 1.137, ADR-0221 decision 11):
/// both forms must agree, an id no built-in has is refused, and the missing-kind
/// fields are left out when false so older answers keep their form.
#[test]
fn transitions_take_a_kind_or_a_type_id_and_show_a_missing_kind() {
    use rbs_api::types::TransitionKind as K;
    for k in K::ALL {
        assert_eq!(K::of_type_id(k.type_id()), Some(k));
    }
    assert_eq!(K::named(Some(K::Fade), None), Ok(Some(K::Fade)));
    assert_eq!(
        K::named(None, Some("org.rbs.transition.cut")),
        Ok(Some(K::Cut))
    );
    assert_eq!(
        K::named(Some(K::Cut), Some("org.rbs.transition.cut")),
        Ok(Some(K::Cut))
    );
    assert!(K::named(Some(K::Fade), Some("org.rbs.transition.cut")).is_err());
    assert!(K::named(None, Some("com.example.wipe")).is_err());

    let switch: rbs_api::request::SwitchScene = serde_json::from_value(
        serde_json::json!({"scene": 2, "kind_id": "org.rbs.transition.fade"}),
    )
    .unwrap();
    assert_eq!(switch.kind_id.as_deref(), Some("org.rbs.transition.fade"));
    let info: rbs_api::types::SceneInfo =
        serde_json::from_value(serde_json::json!({"id": 1, "name": "Intro"})).unwrap();
    assert!(!info.transition_in_missing);
    let value = serde_json::to_value(&info).unwrap();
    assert!(value.get("transition_in_missing").is_none(), "{value}");
    assert!(value.get("transition_in_kind_id").is_none(), "{value}");
}

#[test]
fn global_sources_and_item_remove_have_a_stable_wire_form() {
    // Protocol 1.10 (ADR-0065).
    let remove: Request =
        serde_json::from_value(json!({"method": "item.remove", "params": {"item": 4}})).unwrap();
    assert_eq!(
        remove,
        Request::Command(Command::ItemRemove(ItemRef {
            item: 4,
            gesture: 0
        }))
    );
    assert_eq!(remove.scope(), Some(Scope::Control));
    let list: Request =
        serde_json::from_value(json!({"method": "global.list", "params": {}})).unwrap();
    assert_eq!(list.scope(), Some(Scope::Read));
    let off: Request =
        serde_json::from_value(json!({"method": "global.remove", "params": {"source": 2}}))
            .unwrap();
    assert_eq!(
        off,
        Request::Command(Command::GlobalRemove(RemoveGlobal {
            source: 2,
            keep: false
        }))
    );
    assert!(serde_json::from_value::<AddGlobal>(json!({"source": 1, "x": 0})).is_err());
    // `global` is left out when false, so 1.9 answers keep their exact form; 1.137
    // adds `type_id`.
    let entry = SourceEntry {
        type_id: "org.rbs.source.audio-input".into(),
        type_missing: false,
        id: 1,
        name: "Mic".into(),
        kind: Some(SourceKind::AudioInput),
        global: false,
        glide: None,
    };
    assert_eq!(
        serde_json::to_value(&entry).unwrap(),
        json!({"id": 1, "name": "Mic", "kind": "audio_input", "type_id": "org.rbs.source.audio-input"})
    );
    round_trip(&ItemRemoved {
        source_deleted: true,
        removed_items: Vec::new(),
        deleted_sources: Vec::new(),
    });
    let removed = ItemRemoved {
        source_deleted: false,
        removed_items: vec![4, 5],
        deleted_sources: vec![2],
    };
    round_trip(&removed);
    assert_eq!(
        serde_json::to_value(&removed).unwrap(),
        json!({"source_deleted": false, "removed_items": [4, 5], "deleted_sources": [2]})
    );
    let old: ItemRemoved = serde_json::from_value(json!({"source_deleted": true})).unwrap();
    assert!(old.removed_items.is_empty() && old.deleted_sources.is_empty());
    round_trip(&GlobalSourceList {
        sources: vec![source()],
    });
}

/// `source.targets` answers name the type they list for (protocol 1.137).
#[test]
fn a_target_list_round_trips_with_its_type_id() {
    round_trip(&TargetList {
        type_id: "org.rbs.source.display".into(),
        kind: SourceKind::Screen,
        targets: vec![capture_target()],
    });
}
