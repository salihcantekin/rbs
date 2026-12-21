//! Protocol 1.174 (ADR-0278 decision 13): `browser_panel.view` and
//! `browser_panel.input` start a page the user may be signed in to, or type into it,
//! so only the local user sends them; `add`, `edit` with an address, `view` and
//! `input` need the network permission.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_api::request::{
    BrowserInputEvent, BrowserPanelAdd, BrowserPanelCommand, BrowserPanelInput, BrowserPanelRef,
    BrowserPanelView,
};
use rbs_api::ui::authorize_engine;
use rbs_api::{AutomationOrigin, Caller, Command, ErrorKind};

fn view() -> Command {
    Command::BrowserPanel(BrowserPanelCommand::View(BrowserPanelView {
        id: "abcdef012345".into(),
        open: true,
        shown: true,
        width: 400,
        height: 600,
        scale: 1.0,
    }))
}

fn input() -> Command {
    Command::BrowserPanel(BrowserPanelCommand::Input(BrowserPanelInput {
        id: "abcdef012345".into(),
        events: vec![BrowserInputEvent::Text { text: "hi".into() }],
    }))
}

fn reason(caller: &Caller, command: &Command) -> Option<String> {
    authorize_engine(caller, command).err().map(|e| {
        assert_eq!(e.kind, ErrorKind::NotPermitted);
        e.data.unwrap()["reason"].as_str().unwrap().to_owned()
    })
}

#[test]
fn view_and_input_are_for_the_local_user_only() {
    let local = Caller::local();
    let mut token = Caller::local();
    token.token = Some("agent".into());
    let mut remote = Caller::local();
    remote.remote = true;
    let mut rule = Caller::local();
    rule.automation = Some(AutomationOrigin { rule: 1, depth: 0 });
    for command in [view(), input()] {
        assert_eq!(reason(&local, &command), None);
        for caller in [&token, &remote, &rule] {
            assert_eq!(reason(caller, &command).as_deref(), Some("local_only"));
        }
    }
    // The other calls are ordinary: a token with the permission may send them.
    let list = Command::BrowserPanel(BrowserPanelCommand::List);
    let reload = Command::BrowserPanel(BrowserPanelCommand::Reload(BrowserPanelRef {
        id: "abcdef012345".into(),
    }));
    assert_eq!(reason(&token, &list), None);
    assert_eq!(reason(&token, &reload), None);
}

#[test]
fn an_address_needs_the_network_permission() {
    let mut token = Caller::local();
    token.token = Some("agent".into());
    token.irreversible = false;
    let add = Command::BrowserPanel(BrowserPanelCommand::Add(BrowserPanelAdd {
        name: "Chat".into(),
        url: "https://chat.example".into(),
        keep_signed_in: None,
    }));
    assert_eq!(reason(&token, &add).as_deref(), Some("network"));
    // Removing deletes a profile: it cannot be undone.
    let remove = Command::BrowserPanel(BrowserPanelCommand::Remove(BrowserPanelRef {
        id: "abcdef012345".into(),
    }));
    assert_eq!(reason(&token, &remove).as_deref(), Some("irreversible"));
}
