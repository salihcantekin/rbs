//! `permissions.status` (protocol 1.158, ADR-0141 decision 13): the OS permissions as
//! Settings › Permissions shows them. Each kind calls the adapters' `permission` only
//! (fast, never prompts); nothing is cached or polled.

use rbs_api::types::{OsPermission, OsPermissionKind, OsPermissionStatus, PermissionsStatus};
use rbs_sources::SourceTypes;
use rbs_sources::permissions::{PermissionKind, PermissionStatus};

/// Every kind some installed adapter serves, in the page's order.
pub(super) fn permissions_status(sources: &SourceTypes) -> PermissionsStatus {
    let kinds = PermissionKind::ALL
        .iter()
        .filter_map(|&kind| {
            let info = sources.permission(kind);
            Some(OsPermission {
                kind: wire_kind(kind),
                status: wire_status(info.status)?,
                can_ask: info.can_prompt,
                restart: info.restart,
            })
        })
        .collect();
    PermissionsStatus { kinds }
}

fn wire_kind(kind: PermissionKind) -> OsPermissionKind {
    match kind {
        PermissionKind::Camera => OsPermissionKind::Camera,
        PermissionKind::Microphone => OsPermissionKind::Microphone,
        PermissionKind::Screen => OsPermissionKind::Screen,
        PermissionKind::SystemSound => OsPermissionKind::SystemSound,
        PermissionKind::InputMonitoring => OsPermissionKind::InputMonitoring,
        PermissionKind::LocalNetwork => OsPermissionKind::LocalNetwork,
    }
}

/// `None` for a kind no adapter serves: the page leaves its row out, and so does the
/// answer.
fn wire_status(status: PermissionStatus) -> Option<OsPermissionStatus> {
    Some(match status {
        PermissionStatus::Allowed => OsPermissionStatus::Allowed,
        PermissionStatus::NotAsked => OsPermissionStatus::NotAsked,
        PermissionStatus::Blocked => OsPermissionStatus::Blocked,
        PermissionStatus::Managed => OsPermissionStatus::Managed,
        PermissionStatus::Unknown => OsPermissionStatus::Unknown,
        PermissionStatus::AskedEachTime => OsPermissionStatus::AskedEachTime,
        PermissionStatus::NotNeeded => OsPermissionStatus::NotNeeded,
        PermissionStatus::Unavailable => return None,
    })
}
