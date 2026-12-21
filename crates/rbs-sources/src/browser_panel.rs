//! A browser panel's settings as an `rbs-params` document schema (ADR-0278 decision
//! 4): the form the host lists in `browser_panel.list` and the window's Add and Edit
//! dialog draws with the shared field renderer. Kept here, beside the source schemas,
//! so the English of its labels and help is not built in the studio host.

use rbs_params::doc::{DocField, DocKind, TextHint};

/// The type id of a browser panel, for a panel registry once there is one
/// (ADR-0162 decision 4).
pub const BROWSER_PANEL_TYPE: &str = "org.rbs.panel.browser";

/// The longest panel name, in characters.
pub const MAX_NAME_CHARS: u32 = 64;

/// The longest address, in bytes.
pub const MAX_URL_BYTES: u32 = 2048;

/// Settings keys of the schema.
pub mod keys {
    /// Text: the panel's title.
    pub const NAME: &str = "name";
    /// Text: the page's address.
    pub const URL: &str = "url";
    /// Toggle.
    pub const KEEP_SIGNED_IN: &str = "keep_signed_in";
}

/// A panel's settings, in display order.
pub static FIELDS: [DocField; 3] = [
    DocField::new(
        keys::NAME,
        "Name",
        DocKind::text(MAX_NAME_CHARS, TextHint::SingleLine, ""),
    )
    .required()
    .with_help("The panel's title, such as Chat."),
    DocField::new(
        keys::URL,
        "Address",
        DocKind::text(MAX_URL_BYTES, TextHint::Url, ""),
    )
    .required()
    .with_help("The page to show, such as your stream's pop-out chat. It is never shown on air."),
    DocField::new(
        keys::KEEP_SIGNED_IN,
        "Keep me signed in",
        DocKind::toggle(true),
    )
    .with_help("Keeps the page's sign-in and cookies on this computer between runs."),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_passes_the_document_check() {
        rbs_params::doc::check_doc_fields(&FIELDS).unwrap();
        let keys: Vec<_> = FIELDS.iter().map(|f| f.key).collect();
        assert_eq!(keys, ["name", "url", "keep_signed_in"]);
    }
}
