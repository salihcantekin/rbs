//! The browser panel methods (protocol 1.174, ADR-0278), listed with the automation
//! requests to keep `json.rs` short.

use super::*;

pub(super) fn browser_panel_requests() -> Vec<Request> {
    let r = |id: &str| BrowserPanelRef { id: id.into() };
    [
        BrowserPanelCommand::List,
        BrowserPanelCommand::Add(BrowserPanelAdd {
            name: "Chat".into(),
            url: "https://www.twitch.tv/popout/me/chat".into(),
            keep_signed_in: None,
        }),
        BrowserPanelCommand::Edit(BrowserPanelEdit {
            id: "abcdef012345".into(),
            name: Some("Alerts".into()),
            url: None,
            keep_signed_in: Some(false),
        }),
        BrowserPanelCommand::Remove(r("abcdef012345")),
        BrowserPanelCommand::ForgetSignIn(r("abcdef012345")),
        BrowserPanelCommand::Reload(r("abcdef012345")),
        BrowserPanelCommand::View(BrowserPanelView {
            id: "abcdef012345".into(),
            open: true,
            shown: true,
            width: 360,
            height: 640,
            scale: 2.0,
        }),
        BrowserPanelCommand::Input(BrowserPanelInput {
            id: "abcdef012345".into(),
            events: vec![BrowserInputEvent::Text { text: "hi".into() }],
        }),
    ]
    .into_iter()
    .map(|c| Request::Command(Command::BrowserPanel(c)))
    .collect()
}

#[test]
fn browser_panel_methods_have_their_wire_form_scope_and_checks() {
    let decoded = JsonCodec
        .decode(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "browser_panel.view",
            "params": {"id": "abcdef012345", "open": false}})
            .to_string(),
        )
        .unwrap()
        .request;
    assert_eq!(
        decoded,
        Request::Command(Command::BrowserPanel(BrowserPanelCommand::View(
            BrowserPanelView {
                id: "abcdef012345".into(),
                open: false,
                shown: false,
                width: 400,
                height: 600,
                scale: 1.0,
            }
        )))
    );
    let unknown = JsonCodec.decode(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "browser_panel.add",
            "params": {"name": "Chat", "url": "https://a.example", "css": "x"}})
        .to_string(),
    );
    assert!(unknown.is_err());
    for r in browser_panel_requests() {
        let Request::Command(c) = &r else {
            unreachable!()
        };
        let want = if r.method() == "browser_panel.list" {
            Scope::Read
        } else {
            Scope::Control
        };
        assert_eq!(r.scope(), Some(want), "{}", r.method());
        let local = matches!(r.method(), "browser_panel.view" | "browser_panel.input");
        let Command::BrowserPanel(b) = c else {
            unreachable!()
        };
        assert_eq!(b.local_only(), local, "{}", r.method());
        let network = matches!(
            r.method(),
            "browser_panel.add" | "browser_panel.view" | "browser_panel.input"
        );
        assert_eq!(c.reaches_network(), network, "{}", r.method());
    }
}

#[test]
fn a_browser_panel_list_round_trips_without_an_address() {
    let list = BrowserPanelList {
        max: 8,
        running_max: 1,
        panels: vec![BrowserPanelStatus {
            id: "abcdef012345".into(),
            name: "Chat".into(),
            host: "www.twitch.tv".into(),
            keep_signed_in: true,
            state: BrowserPanelState::Running,
        }],
        fields: Vec::new(),
    };
    round_trip(&list);
    let text = serde_json::to_string(&list).unwrap();
    assert!(!text.contains("url"));
    round_trip(&BrowserPanelAdded {
        id: "abcdef012345".into(),
    });
}
