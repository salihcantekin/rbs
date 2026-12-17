//! `ui.settings.open` (spec `settings-search.md`): which Settings section, setting or
//! Shortcuts row an id opens. Split out of `menu_bar.rs` for its size.

use rbs_ui::command::CommandId;

use super::Run;

/// What `ui.settings.open` runs (spec `settings-search.md`): Settings at the id's
/// section, if it names one, and at its `setting` (a settings index key shown in that
/// section; without a section, the key's first one) or its `command` (a registry id
/// without parameters, in Shortcuts; implies that section). An unknown section, key or
/// command, a key the section does not show, both `setting` and `command`, or
/// `command` with another section, runs nothing.
pub(super) fn open_settings(id: &CommandId) -> Option<Run> {
    let section = id.param("section");
    match (id.param("setting"), id.param("command")) {
        (None, None) => {
            let shown = match section {
                Some(name) => Some(settings_section(name)?),
                None => None,
            };
            Some(Run::OpenSettings(shown, None))
        }
        (Some(key), None) => {
            let place = rbs_ui::settings_index::place(key, section)?;
            Some(Run::OpenSettings(
                Some(settings_section(place.section)?),
                Some(SettingsTarget::Setting(key.to_owned())),
            ))
        }
        (None, Some(command)) => {
            if section.is_some_and(|s| s != "shortcuts") {
                return None;
            }
            let parsed = CommandId::parse(command).ok()?;
            if parsed.to_string() != parsed.base() {
                return None;
            }
            rbs_ui::command::entry(parsed.base())?;
            Some(Run::OpenSettings(
                Some(settings_section("shortcuts")?),
                Some(SettingsTarget::Command(command.to_owned())),
            ))
        }
        (Some(_), Some(_)) => None,
    }
}

/// What `ui.settings.open` shows inside its section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsTarget {
    /// A settings index key (a card id or a row key).
    Setting(String),
    /// A registry command's row in Shortcuts.
    Command(String),
}

/// The `SettingsWindow.section` number of a `ui.settings.open` section name.
pub fn settings_section(name: &str) -> Option<i32> {
    Some(match name {
        "video" => 0,
        "recording" => 1,
        "stream" => 2,
        "remote_control" => 3,
        "general" => 4,
        "appearance" => 5,
        "shortcuts" => 6,
        "global_sources" => 7,
        "virtual_camera" => 8,
        "audio" => 9,
        "ai_tools" => 10,
        "permissions" => 11,
        "add_ons" => 12,
        "advanced" => 13,
        "guests" => 14,
        "automation" => 15,
        _ => return None,
    })
}
