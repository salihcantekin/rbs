//! The words of Settings › Permissions (ADR-0141 decisions 7 and 10): one row per
//! permission kind and the "who gets these permissions" lines. Pure: the caller passes
//! the statuses, the OS family and this process's identity.

use std::path::Path;

use rbs_sources::permissions::{PermissionInfo, PermissionKind, PermissionStatus};
use rbs_system_probe::app_identity::{AppIdentity, app_name};
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    crate::host_text::text(message)
}

/// The OS family whose words and panes the page uses. Only the composition root
/// knows it (P3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// macOS (TCC).
    Mac,
    /// Windows (privacy switches).
    Windows,
    /// Linux and others (desktop portal).
    Other,
}

impl Os {
    /// The OS this build runs on.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Other
        }
    }
}

/// What a row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// No button; the row shows its value.
    None,
    /// **Allow**: show the OS prompt.
    Allow,
    /// **Open system settings** at the kind's privacy pane.
    OpenSettings,
}

impl Action {
    /// The number the page uses (`PermissionRowData.action`).
    pub fn code(self) -> i32 {
        match self {
            Action::None => 0,
            Action::Allow => 1,
            Action::OpenSettings => 2,
        }
    }

    /// The action of a page number.
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Action::Allow,
            2 => Action::OpenSettings,
            _ => Action::None,
        }
    }
}

/// How a row's status reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Plain.
    Plain,
    /// Something to do.
    Warning,
    /// Refused.
    Problem,
}

/// One row's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The kind's name.
    pub label: String,
    /// The status line under it.
    pub status: String,
    /// How the status reads.
    pub tone: Tone,
    /// The value shown when there is no button.
    pub value: String,
    /// The button.
    pub action: Action,
}

/// The kind's name on the page.
pub fn label(kind: PermissionKind) -> String {
    t(&match kind {
        PermissionKind::Camera => Msg::app_pt_label_camera(),
        PermissionKind::Microphone => Msg::app_pt_label_microphone(),
        PermissionKind::Screen => Msg::app_pt_label_screen(),
        PermissionKind::SystemSound => Msg::app_pt_label_system_sound(),
        PermissionKind::InputMonitoring => Msg::app_pt_label_input(),
        PermissionKind::LocalNetwork => Msg::app_pt_label_local_network(),
    })
}

/// The number the page uses for a kind (`PermissionRowData.kind`).
pub fn kind_code(kind: PermissionKind) -> i32 {
    match kind {
        PermissionKind::Camera => 0,
        PermissionKind::Microphone => 1,
        PermissionKind::Screen => 2,
        PermissionKind::SystemSound => 3,
        PermissionKind::InputMonitoring => 4,
        PermissionKind::LocalNetwork => 5,
    }
}

/// The kind of a page number.
pub fn kind_of_code(code: i32) -> Option<PermissionKind> {
    PermissionKind::ALL
        .into_iter()
        .find(|k| kind_code(*k) == code)
}

/// One row. `waiting`: the OS prompt for this kind is showing now. `pane`: the OS
/// privacy pane for this kind can be opened. `starter`: the app macOS most likely
/// gives the permissions to when it is not RBS.
pub fn row(
    kind: PermissionKind,
    info: PermissionInfo,
    waiting: bool,
    pane: bool,
    os: Os,
    starter: Option<&str>,
) -> Row {
    use PermissionStatus as S;
    let open = if pane {
        Action::OpenSettings
    } else {
        Action::None
    };
    let restart = if info.restart {
        t(&Msg::app_pt_restart())
    } else {
        String::new()
    };
    let (status, tone, value, action) = if waiting {
        (
            t(&Msg::app_pt_waiting_answer()),
            Tone::Warning,
            t(&Msg::app_pt_value_waiting()),
            Action::None,
        )
    } else {
        match info.status {
            S::Allowed => (
                String::new(),
                Tone::Plain,
                t(&Msg::app_pt_value_allowed()),
                Action::None,
            ),
            S::NotNeeded => (
                t(&Msg::app_pt_not_needed()),
                Tone::Plain,
                t(&Msg::app_pt_value_not_needed()),
                Action::None,
            ),
            S::AskedEachTime => (
                t(&Msg::app_pt_asked_each()),
                Tone::Plain,
                t(&Msg::app_pt_value_asked_each()),
                Action::None,
            ),
            S::Managed => (
                t(&Msg::app_pt_managed()),
                Tone::Problem,
                t(&Msg::app_pt_value_managed()),
                Action::None,
            ),
            S::Blocked => (
                t(&Msg::app_pt_blocked(restart.as_str())),
                Tone::Problem,
                t(&Msg::app_pt_value_blocked()),
                open,
            ),
            S::NotAsked if info.can_prompt => (
                t(&Msg::app_pt_not_asked_prompt(restart.as_str())),
                Tone::Warning,
                t(&Msg::app_pt_value_not_asked()),
                Action::Allow,
            ),
            S::NotAsked => {
                let how = match (os, starter) {
                    (Os::Mac, Some(app)) => {
                        Msg::app_pt_not_asked_start_allow(app, restart.as_str())
                    }
                    (Os::Mac, None) => Msg::app_pt_not_asked_start(restart.as_str()),
                    _ => Msg::app_pt_not_asked(restart.as_str()),
                };
                (
                    t(&how),
                    Tone::Warning,
                    t(&Msg::app_pt_value_not_asked()),
                    open,
                )
            }
            S::Unknown => (
                t(&Msg::app_pt_asked_first()),
                Tone::Plain,
                t(&Msg::app_pt_value_asked_first()),
                open,
            ),
            S::Unavailable => (String::new(), Tone::Plain, String::new(), Action::None),
        }
    };
    Row {
        label: label(kind),
        status,
        tone,
        value,
        action,
    }
}

/// The fix action of a source that was refused access (ADR-0141 decision 8), in
/// Properties' Source tab, never in the Sources list: `0` none (the prompt is showing),
/// `1` **Allow** (not asked yet and a prompt can show), `2` **Fix permission** (opens
/// Settings › Permissions). `info` is `None` before the statuses were read.
pub fn source_action(info: Option<PermissionInfo>, waiting: bool) -> i32 {
    match info {
        _ if waiting => 0,
        Some(i) if i.status == PermissionStatus::NotAsked && i.can_prompt => 1,
        _ => 2,
    }
}

/// The note of a pointer filter (Click rings, Pointer halo) while RBS may not see
/// the mouse (ADR-0165 decision 7): the text under the filter's title and its action
/// as in [`source_action`]. `None` when nothing stops the filter: Input monitoring is
/// allowed or not needed, there is no input monitor, or the status was not read yet.
pub fn pointer_note(info: Option<PermissionInfo>, waiting: bool) -> Option<(String, i32)> {
    input_note(info, waiting, &t(&Msg::app_pt_what_clicks()))
}

/// The same note for a text source that shows pressed keys (ADR-0266 decision 7).
pub fn keys_note(info: Option<PermissionInfo>, waiting: bool) -> Option<(String, i32)> {
    input_note(info, waiting, &t(&Msg::app_pt_what_keys()))
}

/// The note of something that needs Input monitoring to see `what`.
fn input_note(info: Option<PermissionInfo>, waiting: bool, what: &str) -> Option<(String, i32)> {
    use PermissionStatus as S;
    let i = info?;
    let restart = if i.restart {
        t(&Msg::app_pt_restart())
    } else {
        String::new()
    };
    let text = match i.status {
        S::Allowed | S::NotNeeded | S::AskedEachTime | S::Unavailable => return None,
        _ if waiting => t(&Msg::app_pt_waiting_answer()),
        S::NotAsked => t(&Msg::app_pt_cannot_see_until(what)),
        S::Managed => t(&Msg::app_pt_cannot_see_managed(what)),
        S::Blocked | S::Unknown => t(&Msg::app_pt_cannot_see_blocked(what, restart.as_str())),
    };
    let action = if i.status == S::Managed {
        0
    } else {
        source_action(info, waiting)
    };
    Some((text, action))
}

/// The "Who gets these permissions" card: the value, the path line and a note
/// (with whether the note is a warning).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// The app identity, short.
    pub value: String,
    /// Where this copy is.
    pub path: String,
    /// What follows from it.
    pub note: String,
    /// The note is a warning.
    pub warn: bool,
}

/// The holder card for `id` on `os`.
pub fn holder(id: &AppIdentity, os: Os) -> Holder {
    let shown = |p: &Path| p.display().to_string();
    match os {
        Os::Mac => {
            let starter = id.foreign_app().as_deref().and_then(app_name);
            match (&id.bundle, starter) {
                (Some(bundle), None) => {
                    let dev = bundle.components().any(|c| c.as_os_str() == "target");
                    Holder {
                        value: id.bundle_id().unwrap_or_else(|| "RBS".to_owned()),
                        path: shown(bundle),
                        note: if dev {
                            t(&Msg::app_pt_holder_dev())
                        } else {
                            t(&Msg::app_pt_holder_copy())
                        },
                        warn: dev,
                    }
                }
                (bundle, Some(app)) => Holder {
                    value: app.clone(),
                    path: shown(bundle.as_deref().unwrap_or(&id.exe)),
                    note: t(&Msg::app_pt_started_from(app.as_str())),
                    warn: true,
                },
                (None, None) => Holder {
                    value: t(&Msg::app_pt_holder_plain_value()),
                    path: shown(&id.exe),
                    note: t(&Msg::app_pt_holder_plain_note()),
                    warn: true,
                },
            }
        }
        Os::Windows => Holder {
            value: t(&Msg::app_pt_holder_windows_value()),
            path: shown(&id.exe),
            note: t(&Msg::app_pt_holder_windows_note()),
            warn: false,
        },
        Os::Other => Holder {
            value: "RBS".to_owned(),
            path: shown(&id.exe),
            note: t(&Msg::app_pt_holder_other_note()),
            warn: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn info(status: PermissionStatus, can_prompt: bool, restart: bool) -> PermissionInfo {
        PermissionInfo {
            status,
            can_prompt,
            restart,
        }
    }

    #[test]
    fn a_promptable_kind_offers_allow() {
        let r = row(
            PermissionKind::Camera,
            info(PermissionStatus::NotAsked, true, false),
            false,
            true,
            Os::Mac,
            None,
        );
        assert_eq!(r.action, Action::Allow);
        assert_eq!(r.tone, Tone::Warning);
    }

    #[test]
    fn a_terminal_started_build_points_to_the_app_bundle_and_the_starter() {
        let r = row(
            PermissionKind::Camera,
            info(PermissionStatus::NotAsked, false, false),
            false,
            true,
            Os::Mac,
            Some("Terminal"),
        );
        assert_eq!(r.action, Action::OpenSettings);
        assert!(r.status.contains("RBS.app") && r.status.contains("Terminal"));
    }

    #[test]
    fn blocked_opens_settings_only_where_a_pane_exists() {
        let blocked = info(PermissionStatus::Blocked, false, false);
        let with = row(
            PermissionKind::Camera,
            blocked,
            false,
            true,
            Os::Windows,
            None,
        );
        let without = row(
            PermissionKind::Camera,
            blocked,
            false,
            false,
            Os::Other,
            None,
        );
        assert_eq!(with.action, Action::OpenSettings);
        assert_eq!(without.action, Action::None);
        assert_eq!(with.tone, Tone::Problem);
    }

    #[test]
    fn restart_kinds_say_so() {
        let r = row(
            PermissionKind::Screen,
            info(PermissionStatus::Blocked, false, true),
            false,
            true,
            Os::Mac,
            None,
        );
        assert!(r.status.contains("open it again"));
    }

    #[test]
    fn managed_and_waiting_have_no_button() {
        for (status, waiting) in [
            (PermissionStatus::Managed, false),
            (PermissionStatus::NotAsked, true),
        ] {
            let r = row(
                PermissionKind::Microphone,
                info(status, true, false),
                waiting,
                true,
                Os::Mac,
                None,
            );
            assert_eq!(r.action, Action::None, "{status:?}");
        }
    }

    #[test]
    fn a_refused_source_offers_allow_only_when_a_prompt_can_show() {
        let not_asked = info(PermissionStatus::NotAsked, true, false);
        assert_eq!(source_action(Some(not_asked), false), 1);
        assert_eq!(source_action(Some(not_asked), true), 0);
        let blocked = info(PermissionStatus::Blocked, false, false);
        assert_eq!(source_action(Some(blocked), false), 2);
        assert_eq!(source_action(None, false), 2);
    }

    #[test]
    fn a_keys_text_says_why_it_cannot_see_keys() {
        use PermissionStatus as S;
        assert_eq!(keys_note(Some(info(S::Allowed, false, true)), false), None);
        let (text, action) = keys_note(Some(info(S::NotAsked, true, true)), false).unwrap();
        assert_eq!(action, 1, "Allow");
        assert_eq!(
            text,
            "RBS can't see keys until Input monitoring is allowed."
        );
    }

    #[test]
    fn a_pointer_filter_says_why_it_cannot_see_clicks() {
        use PermissionStatus as S;
        assert_eq!(pointer_note(None, false), None, "not read yet");
        for quiet in [S::Allowed, S::NotNeeded, S::Unavailable] {
            assert_eq!(pointer_note(Some(info(quiet, false, true)), false), None);
        }
        let (text, action) = pointer_note(Some(info(S::NotAsked, true, true)), false).unwrap();
        assert_eq!(action, 1, "Allow");
        assert!(text.starts_with("RBS can't see clicks until"), "{text}");
        let (text, action) = pointer_note(Some(info(S::Blocked, false, true)), false).unwrap();
        assert_eq!(action, 2, "Fix permission");
        assert!(text.ends_with("quit RBS and open it again."), "{text}");
        let (_, action) = pointer_note(Some(info(S::NotAsked, true, true)), true).unwrap();
        assert_eq!(action, 0, "the prompt is showing");
        let (_, action) = pointer_note(Some(info(S::Managed, false, false)), false).unwrap();
        assert_eq!(action, 0, "nothing the user can do");
    }

    #[test]
    fn codes_round_trip() {
        for k in PermissionKind::ALL {
            assert_eq!(kind_of_code(kind_code(k)), Some(k));
        }
        for a in [Action::None, Action::Allow, Action::OpenSettings] {
            assert_eq!(Action::from_code(a.code()), a);
        }
    }

    #[test]
    fn holder_names_the_starter_of_a_plain_program() {
        let id = AppIdentity {
            exe: PathBuf::from("/Users/a/rbs/target/release/rbs"),
            bundle: None,
            plist: None,
            ancestors: vec![
                PathBuf::from("/bin/zsh"),
                PathBuf::from("/Applications/iTerm.app/Contents/MacOS/iTerm2"),
            ],
        };
        let h = holder(&id, Os::Mac);
        assert_eq!(h.value, "iTerm");
        assert!(h.warn && h.note.contains("iTerm"));
    }

    #[test]
    fn holder_of_a_development_bundle_warns_about_rebuilds() {
        let id = AppIdentity {
            exe: PathBuf::from("/Users/a/rbs/target/release/RBS.app/Contents/MacOS/rbs"),
            bundle: Some(PathBuf::from("/Users/a/rbs/target/release/RBS.app")),
            plist: Some("<key>CFBundleIdentifier</key><string>app.rbs.RBS</string>".to_owned()),
            ancestors: vec![PathBuf::from("/sbin/launchd")],
        };
        let h = holder(&id, Os::Mac);
        assert_eq!(h.value, "app.rbs.RBS");
        assert!(h.warn && h.note.contains("rebuild"));
    }
}
