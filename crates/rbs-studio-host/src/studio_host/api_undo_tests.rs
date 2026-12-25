//! A client's `item.set_box` is one undo step of its own, and `edit.undo` undoes it
//! first (2026-12-16 device check: an earlier step was undone instead).

#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use rbs_api::request::SetItemBox;
use rbs_api::types::OutputCanvas;

use super::*;

fn call(host: &mut Host, command: rbs_api::Command) -> Result<Response, ApiError> {
    let quiet = |_: Update| {};
    let mut events = std::mem::take(&mut host.events);
    let result = ApiTarget {
        host: &mut *host,
        notify: &quiet,
        window: false,
    }
    .handle_as(&rbs_api::Caller::local(), command, &mut events);
    host.events = events;
    result
}

fn layout_of(host: &Host, source: SourceId) -> Layout {
    let (_, item) = host.item_of(source).unwrap();
    host.shown_layout(item)
}

fn sources(host: &Host) -> Vec<SourceId> {
    host.collection
        .scene(host.scene)
        .unwrap()
        .items
        .iter()
        .filter_map(|i| match i.content {
            ItemContent::Source(id) => Some(id),
            _ => None,
        })
        .collect()
}

#[test]
fn a_client_box_is_the_step_edit_undo_takes_back() {
    let Some(mut host) = publish_cost::host(4) else {
        return;
    };
    let all = sources(&host);
    let (colour, other) = (all[1], all[3]);
    // An earlier step: another source dragged in the window.
    let moved = layout_of(&host, other);
    let drag = WINDOW_GESTURE | 1;
    host.set_source_box(other, None, [40.0, 50.0], moved.size, drag)
        .unwrap();
    host.set_source_box(other, None, [50.0, 50.0], moved.size, drag)
        .unwrap();
    let before = layout_of(&host, colour);
    let placed = call(
        &mut host,
        rbs_api::Command::ItemSetBox(SetItemBox {
            source: colour.get(),
            item: None,
            scene: None,
            position: [100.0, 40.0],
            size: [320.0, 180.0],
            // The window's drag number from a client is masked: never the same step.
            gesture: drag,
            seq: 0,
            canvas: OutputCanvas::Main,
        }),
    );
    assert!(placed.is_ok(), "{placed:?}");
    assert_eq!(layout_of(&host, colour).position, [100.0, 40.0]);
    assert_eq!(
        host.edits.history.next_undo().map(|s| s.kind),
        Some(EditKind::Place)
    );
    call(&mut host, rbs_api::Command::EditUndo).unwrap();
    assert_eq!(
        layout_of(&host, colour),
        before,
        "the client's box is undone"
    );
    assert_eq!(
        layout_of(&host, other).position,
        [50.0, 50.0],
        "the earlier step stays"
    );
}
