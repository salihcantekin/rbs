//! `scene_build` (ADR-0052 decision 7): one `edit.apply`, listed only when the
//! session may send it, refusals named by operation.

use super::*;

fn control_rig() -> (Rig, Calls) {
    let calls = Calls::default();
    let r = rig_with(
        vec![Some(api(&calls, &[Scope::Read, Scope::Control], false))],
        ToolSet::Lazy,
    );
    (r, calls)
}

fn sent(calls: &Calls, method: &str) -> Vec<Value> {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _)| m == method)
        .map(|(_, p)| p.clone())
        .collect()
}

#[test]
fn a_new_scene_is_built_with_one_edit_apply() {
    let (mut r, calls) = control_rig();
    let (result, _) = r.call(
        "scene_build",
        json!({"scene": "Interview", "sources": [
            {"type": "text", "name": "Title", "text": "Hi",
             "layout": {"position": [10, 20], "size": [300, 80]}},
            {"type": "org.rbs.source.color", "settings": {"color": "#000000"}},
        ]}),
    );
    assert_eq!(result["isError"], false, "{result}");
    assert_eq!(result["structuredContent"]["scene"], 5, "{result}");
    assert_eq!(
        result["structuredContent"]["sources"],
        json!([101, 103]),
        "{result}"
    );
    let applied = sent(&calls, "edit.apply");
    assert_eq!(applied.len(), 1, "exactly one edit.apply, so one undo step");
    let p = &applied[0];
    assert_eq!(p["label"], "Interview");
    let methods: Vec<&str> = p["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "scene.add",
            "source.add",
            "item.set_box",
            "source.add",
            "source.set_settings"
        ]
    );
    // Every operation is one `edit.apply` takes.
    for m in &methods {
        assert!(rbs_api::request::EDIT_APPLY_METHODS.contains(m), "{m}");
    }
    // No single edit was sent outside it.
    for m in [
        "scene.add",
        "source.add",
        "item.set_box",
        "source.set_settings",
    ] {
        assert!(sent(&calls, m).is_empty(), "{m}");
    }
}

#[test]
fn an_existing_scene_is_filled_without_adding_a_scene() {
    let (mut r, calls) = control_rig();
    let (result, _) = r.call(
        "scene_build",
        json!({"scene": "Main", "sources": [{"type": "text"}]}),
    );
    assert_eq!(result["structuredContent"]["scene"], 1, "{result}");
    let p = &sent(&calls, "edit.apply")[0];
    assert_eq!(p["operations"][0]["method"], "source.add");
    assert_eq!(p["operations"][0]["params"]["scene"], 1);
}

#[test]
fn a_refused_operation_is_a_tool_error_that_names_it() {
    let (mut r, _) = control_rig();
    let (result, _) = r.call(
        "scene_build",
        json!({"scene": "S", "sources": [
            {"type": "text", "layout": {"position": [0, 0], "size": [0, 10]}},
        ]}),
    );
    assert_eq!(result["isError"], true, "{result}");
    assert_eq!(
        result["structuredContent"]["error"]["kind"],
        "invalid_params"
    );
    assert_eq!(result["structuredContent"]["error"]["operation"], 2);
}

#[test]
fn bad_arguments_send_nothing() {
    let (mut r, calls) = control_rig();
    for args in [
        json!({"sources": []}),
        json!({"scene": " ", "sources": []}),
        json!({"scene": "S"}),
        json!({"scene": "S", "sources": [{"name": "no type"}]}),
        json!({"scene": "S", "canvas": "side", "sources": []}),
    ] {
        let (result, _) = r.call("scene_build", args.clone());
        assert_eq!(result["isError"], true, "{args}");
    }
    assert!(sent(&calls, "edit.apply").is_empty());
}

#[test]
fn it_is_listed_only_when_the_session_may_send_edit_apply() {
    let calls = Calls::default();
    let view = rig_with(vec![Some(api(&calls, &[Scope::Read], true))], ToolSet::Lazy);
    let mut view = view;
    assert!(!view.tools().contains(&"scene_build".to_owned()));
    // A 1.155 server has no `edit.apply`.
    let mut older = api(&calls, &[Scope::Read, Scope::Control], false);
    older.omitted_methods.push("edit.apply");
    let mut r = rig_with(vec![Some(older)], ToolSet::Lazy);
    assert!(!r.tools().contains(&"scene_build".to_owned()));
    let (result, _) = r.call("scene_build", json!({"scene": "S", "sources": []}));
    assert_eq!(result["isError"], true);
    // With `--tools all` it is listed beside the generated tools.
    let mut all = rig(vec![Some(api(
        &calls,
        &[Scope::Read, Scope::Control],
        false,
    ))]);
    let tools = all.tools();
    assert!(tools.contains(&"scene_build".to_owned()));
    assert!(tools.contains(&"edit_apply".to_owned()));
}

#[test]
fn a_server_method_named_like_the_tool_refuses_the_catalog() {
    let calls = Calls::default();
    let mut server = api(&calls, &[Scope::Read, Scope::Control], false);
    server
        .extra_methods
        .push(json!({"name": "scene.build", "scope": "control", "effect": "edit"}));
    let mut r = rig(vec![Some(server)]);
    assert!(!r.mcp.connected());
    assert_eq!(r.tools(), ["studio_summary"]);
}
