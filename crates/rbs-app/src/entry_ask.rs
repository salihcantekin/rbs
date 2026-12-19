//! The words of the name dialog for a profile or collection entry: title, confirm
//! button, the name it starts with, and whether the field is shown.

use rbs_app::host_text;
use rbs_ui::text::Message;

use crate::menu_bar::{EntryKind, EntryOp};

/// `(title, confirm, value, field)` of the dialog for `op` on an entry of `kind`.
pub(crate) fn words(
    kind: EntryKind,
    op: EntryOp,
    profile: &str,
    collection: &str,
) -> (String, String, String, bool) {
    let (what, current) = match kind {
        EntryKind::Profile => (Message::app_what_profile(), profile.to_owned()),
        EntryKind::Collection => (Message::app_what_collection(), collection.to_owned()),
    };
    let say = |m: Message| host_text::text(&m);
    match op {
        EntryOp::New => (
            say(Message::app_entry_new(what)),
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_create()),
            String::new(),
            true,
        ),
        EntryOp::Duplicate => (
            say(Message::app_entry_duplicate(what)),
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_duplicate()),
            say(Message::app_entry_copy(current.as_str())),
            true,
        ),
        EntryOp::Rename => (
            say(Message::app_entry_rename(what)),
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_rename()),
            current,
            true,
        ),
        _ => (
            say(Message::app_entry_delete(current.as_str())),
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_delete()),
            String::new(),
            false,
        ),
    }
}
