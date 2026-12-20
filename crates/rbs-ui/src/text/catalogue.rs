//! The table of every message, one module per area (ADR-0215 decision 2).
//!
//! Each line of a `messages!` block declares one message:
//!
//! ```text
//! /// When it is shown.
//! scene_not_found = "scene.not-found": "There is no scene {id}.", id: Int;
//! items_removed = "item.removed": "{n} item removed." / "{n} items removed.", n: Count;
//! ```
//!
//! and generates the constructor `Message::scene_not_found(id)`. The id is stable
//! (decision 4): reword the template freely, but give a message whose meaning changes a
//! new id, and never reuse one. The argument kinds are those of [`super::Kind`].

/// Declares an area's messages: a static [`super::Entry`] for each, the typed
/// constructor on [`super::Message`], and the area's `ENTRIES` list.
macro_rules! messages {
    ($(
        $(#[$doc:meta])*
        $name:ident = $id:literal : $template:literal $(/ $plural:literal)?
            $(, $arg:ident : $kind:ident)* ;
    )*) => {
        /// The entries themselves, for a registry or a table that points at one
        /// (`command::Entry`), so a missing message is a compile error.
        #[allow(non_upper_case_globals)]
        pub mod entry {
            $(
                #[doc = "The entry of the message of the same name."]
                pub static $name: $crate::text::Entry = $crate::text::Entry {
                    id: $id,
                    template: $template,
                    plural: messages!(@plural $($plural)?),
                    args: &[$((stringify!($arg), $crate::text::Kind::$kind)),*],
                };
            )*
        }

        /// This area's entries, in table order.
        pub static ENTRIES: &[&$crate::text::Entry] = &[$(&entry::$name),*];

        impl $crate::text::Message {
            $(
                $(#[$doc])*
                #[must_use]
                #[allow(clippy::too_many_arguments)]
                pub fn $name($($arg: impl Into<$crate::text::param::$kind>),*) -> Self {
                    Self::new(
                        &entry::$name,
                        vec![$($crate::text::Arg::from($arg.into())),*],
                    )
                }
            )*
        }
    };
    (@plural) => { None };
    (@plural $plural:literal) => { Some($plural) };
}

// One module per area, in `catalogue/`.
pub mod app_add_ons;
pub mod app_automation;
pub mod app_destinations;
pub mod app_device_send;
pub mod app_filters;
pub mod app_guest_view;
pub mod app_guests;
pub mod app_language;
pub mod app_language_pack;
pub mod app_main;
pub mod app_misc;
pub mod app_pages;
pub mod app_permissions;
pub mod app_replay;
pub mod app_srt;
pub mod app_studio;
pub mod app_studio_misc;
pub mod app_studio_notes;
pub mod app_test_computer;
pub mod app_vcam;
pub mod app_voice_check;
pub mod app_words;
pub mod attribute;
pub mod audio;
pub mod automation;
pub mod browser;
pub mod canvas;
pub mod collection;
pub mod command;
pub mod edit;
pub mod filter;
pub mod group;
pub mod guest;
pub mod import;
pub mod item;
pub mod key;
pub mod menu;
pub mod output;
pub mod output_error;
pub mod panel;
pub mod picker;
pub mod projector;
pub mod recording;
pub mod replay;
pub mod scene;
pub mod scene_error;
pub mod screenshot;
pub mod session;
pub mod setting;
pub mod setting_error;
pub mod source;
pub mod source_error;
pub mod status;
pub mod stream;
pub mod studio;
pub mod sync;
pub mod text;
pub mod workspace;

/// Messages that belong to no one area.
pub mod general {
    messages! {
        /// The text of another crate's error, shown as it is: library and operating
        /// system words (ADR-0215 decision 5, `Detail`), and errors whose mapping
        /// function (decision 3) has not landed yet.
        error_detail = "general.error-detail": "{detail}", detail: Detail;
        /// Two sentences shown one after the other ([`Message::joined`](crate::text::Message::joined)).
        pair = "general.pair": "{first} {then}", first: Message, then: Message;
    }
}

/// Every area's entries.
#[cfg(not(test))]
pub static AREAS: &[&[&super::Entry]] = &[
    general::ENTRIES,
    app_add_ons::ENTRIES,
    app_automation::ENTRIES,
    app_destinations::ENTRIES,
    app_device_send::ENTRIES,
    app_filters::ENTRIES,
    app_guest_view::ENTRIES,
    app_guests::ENTRIES,
    app_language::ENTRIES,
    app_language_pack::ENTRIES,
    app_main::ENTRIES,
    app_misc::ENTRIES,
    app_pages::ENTRIES,
    app_permissions::ENTRIES,
    app_replay::ENTRIES,
    app_srt::ENTRIES,
    app_studio::ENTRIES,
    app_studio_misc::ENTRIES,
    app_studio_notes::ENTRIES,
    app_test_computer::ENTRIES,
    app_vcam::ENTRIES,
    app_voice_check::ENTRIES,
    app_words::ENTRIES,
    attribute::ENTRIES,
    audio::ENTRIES,
    automation::ENTRIES,
    browser::ENTRIES,
    canvas::ENTRIES,
    collection::ENTRIES,
    command::ENTRIES,
    edit::ENTRIES,
    filter::ENTRIES,
    group::ENTRIES,
    guest::ENTRIES,
    import::ENTRIES,
    item::ENTRIES,
    key::ENTRIES,
    menu::ENTRIES,
    output::ENTRIES,
    output_error::ENTRIES,
    panel::ENTRIES,
    picker::ENTRIES,
    projector::ENTRIES,
    recording::ENTRIES,
    replay::ENTRIES,
    scene::ENTRIES,
    scene_error::ENTRIES,
    screenshot::ENTRIES,
    session::ENTRIES,
    setting::ENTRIES,
    setting_error::ENTRIES,
    source::ENTRIES,
    source_error::ENTRIES,
    status::ENTRIES,
    stream::ENTRIES,
    studio::ENTRIES,
    sync::ENTRIES,
    text::ENTRIES,
    workspace::ENTRIES,
];

/// Every area's entries.
#[cfg(test)]
pub static AREAS: &[&[&super::Entry]] = &[
    general::ENTRIES,
    app_add_ons::ENTRIES,
    app_automation::ENTRIES,
    app_destinations::ENTRIES,
    app_device_send::ENTRIES,
    app_filters::ENTRIES,
    app_guest_view::ENTRIES,
    app_guests::ENTRIES,
    app_language::ENTRIES,
    app_language_pack::ENTRIES,
    app_main::ENTRIES,
    app_misc::ENTRIES,
    app_pages::ENTRIES,
    app_permissions::ENTRIES,
    app_replay::ENTRIES,
    app_srt::ENTRIES,
    app_studio::ENTRIES,
    app_studio_misc::ENTRIES,
    app_studio_notes::ENTRIES,
    app_test_computer::ENTRIES,
    app_vcam::ENTRIES,
    app_voice_check::ENTRIES,
    app_words::ENTRIES,
    attribute::ENTRIES,
    audio::ENTRIES,
    automation::ENTRIES,
    browser::ENTRIES,
    canvas::ENTRIES,
    collection::ENTRIES,
    command::ENTRIES,
    edit::ENTRIES,
    filter::ENTRIES,
    group::ENTRIES,
    guest::ENTRIES,
    import::ENTRIES,
    item::ENTRIES,
    key::ENTRIES,
    menu::ENTRIES,
    output::ENTRIES,
    output_error::ENTRIES,
    panel::ENTRIES,
    picker::ENTRIES,
    projector::ENTRIES,
    recording::ENTRIES,
    replay::ENTRIES,
    scene::ENTRIES,
    scene_error::ENTRIES,
    screenshot::ENTRIES,
    session::ENTRIES,
    setting::ENTRIES,
    setting_error::ENTRIES,
    source::ENTRIES,
    source_error::ENTRIES,
    status::ENTRIES,
    stream::ENTRIES,
    studio::ENTRIES,
    sync::ENTRIES,
    text::ENTRIES,
    sample::ENTRIES,
];

/// Messages that exercise every argument kind, for the module's tests only.
#[cfg(test)]
pub mod sample {
    messages! {
        /// A name.
        sample_name = "sample.name": "There is no source named {name}.", name: Name;
        /// A count with a plural.
        sample_count = "sample.count": "{n} item was removed." / "{n} items were removed.", n: Count;
        /// The other kinds.
        sample_all = "sample.all": "{i} {x} {d} {b} {k} {p} {e} ({m}) {{braces}}",
            i: Int, x: Number, d: Duration, b: Bytes, k: Shortcut, p: Path, e: Detail, m: Message;
    }
}
