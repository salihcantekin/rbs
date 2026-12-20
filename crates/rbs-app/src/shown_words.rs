//! Words the window builds in Rust that are not messages of the `rbs_ui::text`
//! catalogue: names and nouns picked from tables (ADR-0273 decision 7). Each is a
//! labelled entry, `msgctxt` + English, shown with [`rbs_ui::text::label`] and listed
//! by [`label_entries`] for the translation template.

use rbs_params::labels::LabelEntry;
use rbs_studio_host::studio_host::SourceKind;

/// The name and first words of a new Text source ("Text").
pub fn new_text() -> String {
    rbs_ui::text::show(&rbs_ui::text::Message::app_w_new_text())
}

/// The label context of a picker word.
fn picker_context(english: &str) -> String {
    format!("picker.what.{}", english.replace(' ', "-").to_lowercase())
}

/// What a kind's targets are called in a sentence ("display", "window"), English.
fn what_word(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Screen => "display",
        SourceKind::Window => "window",
        SourceKind::Application => "application",
        SourceKind::Camera => "camera",
        SourceKind::AudioInput => "input",
        SourceKind::SystemAudio => "output",
        SourceKind::ApplicationAudio => "application",
        SourceKind::Ndi => "NDI source",
        _ => "source",
    }
}

/// What the Add source picker adds, as its title names it ("Add screen capture"),
/// English: the kind's name in lower case, or "existing source".
fn kind_word(kind: Option<SourceKind>) -> String {
    kind.map_or_else(
        || "existing source".to_owned(),
        |k| k.label().to_lowercase(),
    )
}

/// `what_word` in the language shown: the Add button's noun ("Add display").
#[must_use]
pub fn picker_what(kind: SourceKind) -> String {
    let w = what_word(kind);
    rbs_ui::text::label(&picker_context(w), w)
}

/// `kind_word` in the language shown: the Add source picker title's noun.
#[must_use]
pub fn picker_kind(kind: Option<SourceKind>) -> String {
    let w = kind_word(kind);
    rbs_ui::text::label(&picker_context(&w), &w)
}

/// A built-in look's name (`rbs_scene::look`, the Library's Style list) in the
/// language shown: context `look.<id>`.
#[must_use]
pub fn look_name(id: &str, english: &str) -> String {
    rbs_ui::text::label(&format!("look.{id}"), english)
}

/// An attribute group's title (Copy and Paste attributes) in the language shown:
/// context `attribute-group.<id>`.
#[must_use]
pub fn attribute_group(g: rbs_scene::AttributeGroup) -> String {
    rbs_ui::text::label(&format!("attribute-group.{}", g.id()), g.title())
}

/// The context of loudness target preset `i`.
fn loudness_context(i: usize) -> String {
    format!("loudness-preset.{i}")
}

/// A loudness target preset's name with its value ("Streaming (−14 LUFS)") in the
/// language shown.
#[must_use]
pub fn loudness_preset(i: usize, p: &rbs_studio_host::loudness_settings::Preset) -> String {
    rbs_ui::text::label(&loudness_context(i), p.label)
}

/// Every word of this module, for the translation template.
#[must_use]
pub fn label_entries() -> Vec<LabelEntry> {
    let mut out: Vec<LabelEntry> = SourceKind::every()
        .map(|k| what_word(k).to_owned())
        .chain(SourceKind::every().map(|k| kind_word(Some(k))))
        .chain([kind_word(None)])
        .filter(|w| !w.is_empty())
        .map(|w| LabelEntry::new(picker_context(&w), w))
        .collect();
    out.extend(
        rbs_scene::look::built_in()
            .into_iter()
            .map(|l| LabelEntry::new(format!("look.{}", l.id), l.name)),
    );
    out.extend(
        rbs_studio_host::loudness_settings::PRESETS
            .iter()
            .enumerate()
            .map(|(i, p)| LabelEntry::new(loudness_context(i), p.label)),
    );
    out.extend(
        rbs_studio_host::stream_key::PLACES
            .iter()
            .map(|p| LabelEntry::new(rbs_studio_host::stream_key::place_context(p), *p)),
    );
    out.extend(
        rbs_studio_host::obs_import::NOTE_NAMES
            .iter()
            .map(|n| LabelEntry::new(rbs_studio_host::obs_import::note_context(n), *n)),
    );
    out.extend(
        rbs_scene::AttributeGroup::ALL
            .into_iter()
            .map(|g| LabelEntry::new(format!("attribute-group.{}", g.id()), g.title())),
    );
    out.extend(
        crate::diag_log::AREA_NAMES
            .iter()
            .map(|(a, name)| LabelEntry::new(crate::diag_log::area_context(*a), *name)),
    );
    rbs_params::labels::tidy(&mut out);
    out
}
