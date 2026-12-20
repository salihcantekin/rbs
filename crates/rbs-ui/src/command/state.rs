//! What the shell tells the registry about its commands.

use super::{CommandId, Disabled};

/// The shell's answers about commands, at the moment a menu, toolbar or palette is
/// built. Calls are cheap reads of state the shell already has (no polling, U5).
pub trait CommandState {
    /// `Ok(())` when the command can run now, else the reason shown as its tooltip.
    fn enabled(&self, id: &CommandId) -> Result<(), Disabled>;
    /// For checkable entries: is it on (a toggle running, an area shown)?
    fn checked(&self, id: &CommandId) -> bool;
    /// For pickers: the choices as `(title, value, is the current one)`, in order.
    fn choices(&self, id: &CommandId) -> Vec<(String, String, bool)>;
    /// For pickers: parameters that pin a choice to where it was made, added to the
    /// choice's id when it is bound to a shortcut (`scene.select`: the scene
    /// collection in use). A menu runs choices at once and leaves them out.
    fn context(&self, _id: &CommandId) -> Vec<(&'static str, String)> {
        Vec::new()
    }
    /// A title that depends on state, used instead of the entry's (`scene.select` of
    /// one scene reads "Put on air" or, in studio mode, "Show in preview").
    fn title(&self, _id: &CommandId) -> Option<String> {
        None
    }
    /// Whether the command makes sense for what its id names at all (Muted for a
    /// source without sound does not): a context menu leaves it out, where the menu
    /// bar shows it disabled.
    fn applies(&self, _id: &CommandId) -> bool {
        true
    }
    /// For a picker whose choices are rows of a menu itself (`*source.add`, the Add
    /// source menu): the submenu one choice (`value`) goes into, as `(title, icon)`.
    /// Choices of one title share one submenu, placed where the first of them would
    /// be; `None` keeps the choice a row of the menu (Add source's Network group of
    /// NDI and SRT, owner 2026-12-20).
    fn choice_group(&self, _id: &CommandId, _value: &str) -> Option<(String, &'static str)> {
        None
    }
}

/// The pickers whose choices [`CommandState::choice_group`] may group. Menus built
/// from a fixed shape (the macOS menu bar) nest groups only in these, so the others
/// cost no extra slots.
pub const GROUPED_PICKERS: [&str; 1] = ["source.add"];
