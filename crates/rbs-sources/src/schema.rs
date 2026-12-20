//! Source settings schemas (ADR-0213): every key a source type stores, described with
//! `rbs_params::doc` fields, so checks, option keys, the UI's lists and the control API
//! come from one place. Types are migrated step by step (ADR-0213 decision 10); a type
//! without a schema here is still checked by hand in `registry.rs`.
//!
//! Stored settings are sparse and keep the form they were written in (decision 4):
//! nothing here writes a document. Edits are checked key by key
//! ([`check_edit`]); documents are read leniently for running them ([`read`]).

use rbs_capture::TargetKind;
use rbs_graph::node::NodeTypeId;
use rbs_params::FieldKind;
use rbs_params::doc::{self, DocField, DocKind, DocValues, Raw};
use rbs_scene::model::{SettingValue, Settings};

use crate::registry::SourceError;
use crate::types::{SourceClass, keys};

/// The largest picture side a capture may ask for.
const MAX_SIDE: i64 = 16_384;
/// The highest frame rate a capture may ask for.
const MAX_FPS: i64 = 240;

const fn width() -> DocField {
    DocField::new(keys::WIDTH, "Width", DocKind::int(1, MAX_SIDE, 1920, "px"))
        .optional()
        .paired_with(keys::HEIGHT)
        .option()
        .with_help("The size asked of the device; absent asks for the canvas size or its own.")
}

const fn height() -> DocField {
    DocField::new(
        keys::HEIGHT,
        "Height",
        DocKind::int(1, MAX_SIDE, 1080, "px"),
    )
    .optional()
    .paired_with(keys::WIDTH)
    .option()
}

const fn fps() -> DocField {
    DocField::new(keys::FPS, "Frame rate", DocKind::int(1, MAX_FPS, 30, "fps"))
        .optional()
        .option()
        .with_help("Never faster than the canvas; absent runs at the canvas rate.")
}

const fn cursor() -> DocField {
    DocField::new(keys::CURSOR, "Show the cursor", DocKind::toggle(true)).option()
}

/// A camera's colour space choice (ADR-0175); absent is Automatic.
pub const COLOR_MATRICES: &[(&str, &str)] = &[("bt709", "Rec. 709"), ("bt601", "Rec. 601")];
/// A camera's colour range choice (ADR-0175); absent is Automatic.
pub const COLOR_RANGES: &[(&str, &str)] = &[("limited", "Limited"), ("full", "Full")];
/// The label of a colour choice left out.
pub const AUTOMATIC: &str = "Automatic";

/// The labels of an optional choice as a window lists them: [`AUTOMATIC`] first, then
/// each choice (ADR-0213 decision 6).
pub fn choice_labels(choices: &'static [(&'static str, &'static str)]) -> Vec<&'static str> {
    std::iter::once(AUTOMATIC)
        .chain(choices.iter().map(|(_, l)| *l))
        .collect()
}

/// The position of a stored `value` in [`choice_labels`]: 0 (Automatic) when it is
/// absent or not one of the choices.
pub fn choice_index(choices: &[(&str, &str)], value: Option<&str>) -> usize {
    value
        .and_then(|v| choices.iter().position(|(c, _)| *c == v))
        .map_or(0, |i| i + 1)
}

/// The stored value at position `index` of [`choice_labels`]: `None` for Automatic
/// (the key is removed) or a position out of range.
pub fn choice_at(choices: &[(&'static str, &str)], index: i32) -> Option<&'static str> {
    let i = usize::try_from(index).ok()?.checked_sub(1)?;
    choices.get(i).map(|(c, _)| *c)
}

/// A display or a window (ADR-0077).
pub const SCREEN: &[DocField] = &[cursor(), width(), height(), fps()];

/// An application (ADR-0212 decision 11).
pub const APPLICATION: &[DocField] = &[
    cursor(),
    width(),
    height(),
    fps(),
    DocField::new(keys::MENU_BAR, "Show the menu bar", DocKind::toggle(false)).option(),
    DocField::new(
        keys::WINDOW_SHADOWS,
        "Window shadows",
        DocKind::toggle(true),
    )
    .option(),
];

/// A camera (ADR-0077, ADR-0175): its size and rate suggested from its modes.
pub const CAMERA: &[DocField] = &[
    width().suggest(SUGGEST_CAMERA_MODES),
    height().suggest(SUGGEST_CAMERA_MODES),
    fps().suggest(SUGGEST_CAMERA_RATES),
    DocField::new(
        keys::COLOR_MATRIX,
        "Colour space",
        DocKind::choice(COLOR_MATRICES, "bt709"),
    )
    .optional()
    .option(),
    DocField::new(
        keys::COLOR_RANGE,
        "Colour range",
        DocKind::choice(COLOR_RANGES, "limited"),
    )
    .optional()
    .option(),
];

/// An audio device or app sound: nothing beyond its identity.
pub const AUDIO: &[DocField] = &[];

/// The computer's sound (ADR-0185): it can leave out RBS's own sound.
pub const AUDIO_LOOPBACK: &[DocField] = &[DocField::new(
    keys::EXCLUDE_OWN_PROCESS,
    "Leave out RBS's own sound",
    DocKind::toggle(false),
)
.option()];

/// The largest side of a colour picture.
const MAX_STILL_SIDE: i64 = crate::still::MAX_SIDE as i64;

/// An image (ADR-0171): only its file or sample, outside the schema.
pub const IMAGE: &[DocField] = &[];

/// A colour, gradient or Library shape (scene-sources spec).
pub const COLOR: &[DocField] = &[
    DocField::new(
        keys::COLOR,
        "Colour",
        DocKind::plain(FieldKind::Color {
            default: [0, 0, 0, 255],
        }),
    ),
    DocField::new(
        keys::COLOR2,
        "Second colour",
        DocKind::plain(FieldKind::Color {
            default: [255, 255, 255, 255],
        }),
    )
    .optional()
    .with_help("Present makes a gradient from the first colour."),
    DocField::new(keys::ANGLE, "Angle", DocKind::int(-360, 360, 0, "°")),
    DocField::new(keys::FILLED, "Filled", DocKind::toggle(true)),
    DocField::new(
        keys::WIDTH,
        "Width",
        DocKind::int(1, MAX_STILL_SIDE, 1920, "px"),
    )
    .optional()
    .paired_with(keys::HEIGHT),
    DocField::new(
        keys::HEIGHT,
        "Height",
        DocKind::int(1, MAX_STILL_SIDE, 1080, "px"),
    )
    .optional()
    .paired_with(keys::WIDTH),
    DocField::new(
        keys::BOX_WIDTH,
        "Box width",
        DocKind::int(1, MAX_SIDE, 1920, "px"),
    )
    .optional()
    .paired_with(keys::BOX_HEIGHT),
    DocField::new(
        keys::BOX_HEIGHT,
        "Box height",
        DocKind::int(1, MAX_SIDE, 1080, "px"),
    )
    .optional()
    .paired_with(keys::BOX_WIDTH),
];

/// The longest play range point of a media file: 100 hours in milliseconds.
const MAX_MEDIA_MS: i64 = 100 * 60 * 60 * 1000;

/// A media file (ADR-0108). `restart_when_shown` is the deprecated spelling of its
/// activity's return (ADR-0152 decision 10), kept so older documents still load.
pub const MEDIA: &[DocField] = &[
    DocField::new(keys::LOOP, "Loop", DocKind::toggle(true)).option(),
    DocField::new(
        keys::RESTART_WHEN_SHOWN,
        "Restart when shown",
        DocKind::toggle(true),
    )
    .optional(),
    DocField::new(
        keys::START_MS,
        "Start",
        DocKind::int(0, MAX_MEDIA_MS, 0, "ms"),
    )
    .optional()
    .option(),
    DocField::new(keys::END_MS, "End", DocKind::int(1, MAX_MEDIA_MS, 1, "ms"))
        .optional()
        .option()
        .with_help("Greater than the start; absent plays to the end."),
];

/// A sound file (ADR-0277 decision 1): the media fields without
/// `restart_when_shown`, which only the activity policy now says.
pub const AUDIO_FILE: &[DocField] = &[
    DocField::new(keys::LOOP, "Loop", DocKind::toggle(true)).option(),
    DocField::new(
        keys::START_MS,
        "Start",
        DocKind::int(0, MAX_MEDIA_MS, 0, "ms"),
    )
    .optional()
    .option(),
    DocField::new(keys::END_MS, "End", DocKind::int(1, MAX_MEDIA_MS, 1, "ms"))
        .optional()
        .option()
        .with_help("Greater than the start; absent plays to the end."),
];

/// The longest reload or script interval: a day in seconds.
const MAX_INTERVAL_S: i64 = crate::browser::MAX_INTERVAL_S as i64;
/// The largest side of a page.
const MAX_PAGE_SIDE: i64 = crate::browser::MAX_SIDE as i64;

/// A web page (ADR-0132, ADR-0149). Its address and kept-profile id are identity,
/// outside the schema.
pub const BROWSER: &[DocField] = &[
    DocField::new(
        keys::WIDTH,
        "Width",
        DocKind::int(2, MAX_PAGE_SIDE, 1920, "px"),
    )
    .optional()
    .paired_with(keys::HEIGHT)
    .option()
    .with_help("Even; the page is drawn at this size."),
    DocField::new(
        keys::HEIGHT,
        "Height",
        DocKind::int(2, MAX_PAGE_SIDE, 1080, "px"),
    )
    .optional()
    .paired_with(keys::WIDTH)
    .option(),
    DocField::new(keys::FPS, "Frame rate", DocKind::int(1, 60, 30, "fps"))
        .optional()
        .option(),
    DocField::new(keys::TRANSPARENT, "Transparent", DocKind::toggle(false)).option(),
    DocField::new(
        keys::CSS,
        "Custom CSS",
        DocKind::text(
            crate::browser::MAX_CSS_BYTES as u32,
            doc::TextHint::MultiLine,
            "",
        ),
    )
    .optional(),
    DocField::new(
        keys::RELOAD_ON_FILE_CHANGE,
        "Reload when the file changes",
        DocKind::toggle(false),
    ),
    DocField::new(
        keys::KEEP_SIGNED_IN,
        "Keep signed in",
        DocKind::toggle(false),
    ),
    DocField::new(
        keys::RELOAD_EVERY_S,
        "Reload every",
        DocKind::int(0, MAX_INTERVAL_S, 0, "s"),
    )
    .optional()
    .with_help("0 is off; otherwise at least 10 seconds."),
    DocField::new(
        keys::SCRIPT,
        "Script",
        DocKind::text(
            crate::browser::MAX_SCRIPT_BYTES as u32,
            doc::TextHint::MultiLine,
            "",
        ),
    )
    .optional(),
    DocField::new(
        keys::SCRIPT_ON_LOAD,
        "Run the script on load",
        DocKind::toggle(false),
    ),
    DocField::new(
        keys::SCRIPT_EVERY_S,
        "Run the script every",
        DocKind::int(0, MAX_INTERVAL_S, 0, "s"),
    )
    .optional(),
    DocField::new(
        keys::ZOOM_PERCENT,
        "Zoom",
        DocKind::int(
            *crate::browser::ZOOM_RANGE.start() as i64,
            *crate::browser::ZOOM_RANGE.end() as i64,
            crate::browser::DEFAULT_ZOOM as i64,
            "%",
        ),
    )
    .optional(),
    DocField::new(keys::KEEP_RUNNING, "Keep running", DocKind::toggle(false)).optional(),
    DocField::new(
        keys::RETRY_ON_ERROR,
        "Try again after an error",
        DocKind::toggle(true),
    ),
];

/// Identity keys of a page: its address and the kept profile RBS made for it.
const BROWSER_IDENTITY: &[&str] = &[keys::URL, keys::PROFILE_ID];

/// Identity keys of device types, outside the schema (ADR-0213 decision 1): the
/// adapter and its target or endpoint id, chosen with the target picker.
const DEVICE_IDENTITY: &[&str] = &[keys::ADAPTER, keys::TARGET];
/// Identity keys of an image: its file or built-in sample.
const IMAGE_IDENTITY: &[&str] = &[keys::PATH, keys::SAMPLE];
/// Identity keys of a media file: its decoder and file.
const MEDIA_IDENTITY: &[&str] = &[keys::ADAPTER, keys::PATH];

/// A source type's settings description (ADR-0213 decisions 1 and 2): its fields,
/// the keys stored outside them, and the rules the fields cannot say.
#[derive(Debug, Clone, Copy)]
pub struct TypeSchema {
    /// Every key in the schema, in display order.
    pub fields: &'static [DocField],
    /// Keys stored as text outside the schema, set by `source.add` and the window.
    pub outside: &'static [&'static str],
    /// The rules the fields cannot say, one English sentence each (`source.types`).
    pub rules: &'static [&'static str],
    /// Checks those rules for the keys `touched` names.
    check: Option<RuleCheck>,
}

type RuleCheck = fn(&Settings, &dyn Fn(&str) -> bool) -> Result<(), SourceError>;

const fn plain(fields: &'static [DocField], outside: &'static [&'static str]) -> TypeSchema {
    TypeSchema {
        fields,
        outside,
        rules: &[],
        check: None,
    }
}

const SCREEN_TYPE: TypeSchema = plain(SCREEN, DEVICE_IDENTITY);
const APPLICATION_TYPE: TypeSchema = plain(APPLICATION, DEVICE_IDENTITY);
const CAMERA_TYPE: TypeSchema = plain(CAMERA, DEVICE_IDENTITY);
const AUDIO_TYPE: TypeSchema = plain(AUDIO, DEVICE_IDENTITY);
const AUDIO_LOOPBACK_TYPE: TypeSchema = plain(AUDIO_LOOPBACK, DEVICE_IDENTITY);
const IMAGE_TYPE: TypeSchema = plain(IMAGE, IMAGE_IDENTITY);
const COLOR_TYPE: TypeSchema = plain(COLOR, &[]);
const MEDIA_TYPE: TypeSchema = TypeSchema {
    fields: MEDIA,
    outside: MEDIA_IDENTITY,
    rules: &[
        "path is a local absolute path and must be set.",
        "end_ms is greater than start_ms.",
    ],
    check: Some(media_rules),
};
const AUDIO_FILE_TYPE: TypeSchema = TypeSchema {
    fields: AUDIO_FILE,
    ..MEDIA_TYPE
};
const BROWSER_TYPE: TypeSchema = TypeSchema {
    fields: BROWSER,
    outside: BROWSER_IDENTITY,
    rules: &[
        "url is an http, https or file address.",
        "width and height are even.",
        "reload_every_s is 0 or at least 10.",
        "css is at most 64 KiB and script at most 32 768 bytes.",
        "profile_id is set by RBS when keep_signed_in turns on.",
    ],
    check: Some(browser_rules),
};
const TEXT_TYPE: TypeSchema = TypeSchema {
    fields: crate::text::TEXT_SCHEMA,
    outside: &[],
    rules: &[
        "width times height is at most 8 388 608 pixels.",
        "target is a time of day, HH:mm or HH:mm:ss.",
    ],
    check: Some(crate::text::text_rules),
};
const SLIDESHOW_TYPE: TypeSchema = plain(crate::slideshow::SCHEMA, &[]);
const GUEST_TYPE: TypeSchema = plain(crate::guest::settings::SCHEMA, &[]);
/// SRT source settings (ADR-0275 decision 4; spec `srt-source.md`).
const SRT_TYPE: TypeSchema = TypeSchema {
    fields: crate::srt::settings::SCHEMA,
    outside: crate::srt::settings::OUTSIDE,
    rules: crate::srt::settings::RULES,
    check: Some(srt_rules),
};

/// NDI source settings (ADR-0229 decision 4; spec `ndi-source.md`).
pub const NDI: &[DocField] = &[
    DocField::new(
        keys::QUALITY,
        "Quality",
        DocKind::choice(crate::ndi::NDI_QUALITIES, "full"),
    )
    .option(),
    DocField::new(keys::SOUND, "Sound", DocKind::toggle(true)).option(),
    DocField::new(keys::ALPHA, "Alpha", DocKind::toggle(false)).option(),
];

const NDI_OUTSIDE: &[&str] = &[keys::NDI_NAME, keys::URL_ADDRESS, keys::LATENCY];

const NDI_TYPE: TypeSchema = TypeSchema {
    fields: NDI,
    outside: NDI_OUTSIDE,
    rules: &[
        "url_address is empty or a loopback, link-local or private-range IP address.",
        "latency is low, balanced, smooth, or an integer from 40 to 2000 ms.",
    ],
    check: Some(ndi_rules),
};

/// The settings description of a source type, from its registry record (ADR-0213
/// decision 2, ADR-0221); `None` for a type nobody registered.
pub fn type_schema(type_id: &NodeTypeId) -> Option<&'static TypeSchema> {
    crate::source_type(type_id).map(|t| t.schema)
}

/// The schema of a built-in type, for its registry record.
pub(crate) fn builtin_schema(type_id: &str, family: SourceClass) -> &'static TypeSchema {
    match family {
        SourceClass::Capture(TargetKind::Camera) => &CAMERA_TYPE,
        SourceClass::Capture(TargetKind::Application) => &APPLICATION_TYPE,
        SourceClass::Capture(_) => &SCREEN_TYPE,
        SourceClass::Audio(rbs_audio_io::EndpointKind::OutputLoopback) => &AUDIO_LOOPBACK_TYPE,
        SourceClass::Audio(_) => &AUDIO_TYPE,
        SourceClass::Still if type_id == crate::types::IMAGE_SOURCE => &IMAGE_TYPE,
        SourceClass::Still => &COLOR_TYPE,
        SourceClass::Media => &MEDIA_TYPE,
        SourceClass::AudioFile => &AUDIO_FILE_TYPE,
        SourceClass::Browser => &BROWSER_TYPE,
        SourceClass::Text => &TEXT_TYPE,
        SourceClass::Slideshow => &SLIDESHOW_TYPE,
        SourceClass::Guest => &GUEST_TYPE,
        SourceClass::Ndi => &NDI_TYPE,
        SourceClass::Srt => &SRT_TYPE,
    }
}

/// The schema of a source type, if it has one.
pub fn schema(type_id: &NodeTypeId) -> Option<&'static [DocField]> {
    type_schema(type_id).map(|t| t.fields)
}

/// The range of a numeric setting of a source type: `(min, max)` of the whole-number or
/// number field `key` in the type's schema. The UI reads its limits here, so a field
/// holds a typed value to the range the schema checks. `None` for an unknown type, an
/// unknown key or a field that is not a number.
pub fn field_range(type_id: &str, key: &str) -> Option<(f32, f32)> {
    let fields = schema(&NodeTypeId::new(type_id))?;
    let field = fields.iter().find(|f| f.key == key)?;
    match &field.kind {
        DocKind::Int { min, max, .. } => Some((*min as f32, *max as f32)),
        DocKind::Plain {
            kind: FieldKind::Number { min, max, .. },
            ..
        } => Some((*min, *max)),
        _ => None,
    }
}

/// `source.field_options` list: the sizes a camera offers.
pub const SUGGEST_CAMERA_MODES: &str = "camera_modes";
/// `source.field_options` list: the frame rates a camera offers.
pub const SUGGEST_CAMERA_RATES: &str = "camera_rates";
/// `source.field_options` list: the font families.
pub const SUGGEST_FONTS: &str = "fonts";

/// The frame rates a screen, a window or a camera mode is offered, lowest first.
pub const STANDARD_RATES: [u32; 12] = [5, 10, 15, 20, 24, 25, 30, 48, 50, 60, 90, 120];

fn outside(type_id: &NodeTypeId) -> &'static [&'static str] {
    type_schema(type_id).map_or(&[], |t| t.outside)
}

fn media_rules(settings: &Settings, touched: &dyn Fn(&str) -> bool) -> Result<(), SourceError> {
    if touched(keys::PATH) {
        crate::media_settings::check_media_path(settings)?;
    }
    if touched(keys::START_MS) || touched(keys::END_MS) {
        crate::media_settings::media_range(settings)?;
    }
    Ok(())
}

fn browser_rules(settings: &Settings, touched: &dyn Fn(&str) -> bool) -> Result<(), SourceError> {
    crate::browser::browser_rules(settings, touched)
        .map_err(|(key, expected)| SourceError::InvalidSetting { key, expected })
}

fn ndi_rules(settings: &Settings, touched: &dyn Fn(&str) -> bool) -> Result<(), SourceError> {
    crate::ndi::ndi_rules(settings, touched)
        .map_err(|(key, expected)| SourceError::InvalidSetting { key, expected })
}

fn srt_rules(settings: &Settings, touched: &dyn Fn(&str) -> bool) -> Result<(), SourceError> {
    crate::srt::settings::srt_rules(settings, touched)
        .map_err(|(key, expected)| SourceError::InvalidSetting { key, expected })
}

/// The type's rules ([`TypeSchema::rules`]) for the keys `touched` names.
fn rules(
    type_id: &NodeTypeId,
    settings: &Settings,
    touched: &dyn Fn(&str) -> bool,
) -> Result<(), SourceError> {
    match type_schema(type_id).and_then(|t| t.check) {
        Some(check) => check(settings, touched),
        None => Ok(()),
    }
}

/// Every key a type with a schema stores: the schema's and the identity keys outside.
pub fn keys_of(type_id: &NodeTypeId) -> Option<Vec<&'static str>> {
    let fields = schema(type_id)?;
    Some(
        outside(type_id)
            .iter()
            .copied()
            .chain(fields.iter().map(|f| f.key))
            .collect(),
    )
}

/// Whether the type's schema has the *Show the cursor* field (`cursor`), so the
/// cursor track's override applies to it (ADR-0249 decision 1). A plugin type with
/// that key in its schema answers `true` the same way.
pub fn has_cursor(type_id: &NodeTypeId) -> bool {
    schema(type_id).is_some_and(|fields| fields.iter().any(|f| f.key == keys::CURSOR))
}

/// The option keys of a type with a schema (ADR-0133): its fields flagged `option`.
pub fn option_keys_of(type_id: &NodeTypeId) -> Option<Vec<&'static str>> {
    Some(
        schema(type_id)?
            .iter()
            .filter(|f| f.option)
            .map(|f| f.key)
            .collect(),
    )
}

/// A stored value in the schema's raw form.
pub fn raw(v: &SettingValue) -> Raw {
    match v {
        SettingValue::Bool(b) => Raw::Bool(*b),
        SettingValue::Int(i) => Raw::Int(*i),
        SettingValue::Float(f) => Raw::Float(*f),
        SettingValue::Text(t) => Raw::Text(t.clone()),
        // A later form: no field takes it, so it reads as the wrong kind.
        _ => Raw::List(Vec::new()),
    }
}

/// The schema part of `settings` in raw form (keys outside the schema left out).
fn schema_part(type_id: &NodeTypeId, settings: &Settings) -> Vec<(String, Raw)> {
    let out = outside(type_id);
    settings
        .iter()
        .filter(|(k, _)| !out.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), raw(v)))
        .collect()
}

fn refusal(e: &doc::DocError, fields: &[DocField]) -> SourceError {
    // `SourceError::InvalidSetting` names a `'static` key: the field's, or
    // "settings" for a key the type does not use.
    let key = fields
        .iter()
        .find(|f| f.key == e.key)
        .map_or("settings", |f| f.key);
    let expected = if key == "settings" {
        "only keys this source type uses"
    } else {
        e.reason
    };
    SourceError::InvalidSetting { key, expected }
}

fn identity_text(type_id: &NodeTypeId, settings: &Settings) -> Result<(), SourceError> {
    for key in outside(type_id) {
        // NDI's latency is text or a number; a secret's marker is a flag (its rule
        // checks it).
        if *key == keys::LATENCY || crate::type_registry::is_secret_marker(key) {
            continue;
        }
        if settings
            .get(*key)
            .is_some_and(|v| !matches!(v, SettingValue::Text(_)))
        {
            return Err(SourceError::InvalidSetting {
                key,
                expected: "text",
            });
        }
    }
    Ok(())
}

/// Checks whole settings of a type with a schema strictly (a new source, an API
/// `source.add`): only its keys, each valid, a pair whole. `None` for a type without
/// a schema yet.
pub fn check_whole(type_id: &NodeTypeId, settings: &Settings) -> Option<Result<(), SourceError>> {
    let fields = schema(type_id)?;
    Some(identity_text(type_id, settings).and_then(|()| {
        doc::parse(fields, &schema_part(type_id, settings)).map_err(|e| refusal(&e, fields))?;
        rules(type_id, settings, &|_| true)
    }))
}

/// Checks an edit of a type with a schema (ADR-0213 decision 3 (v)): only the keys
/// `before` and `after` differ in, so a kept unknown key or an old out-of-range value
/// never blocks an edit of another key. `None` for a type without a schema yet.
pub fn check_edit(
    type_id: &NodeTypeId,
    before: &Settings,
    after: &Settings,
) -> Option<Result<(), SourceError>> {
    let fields = schema(type_id)?;
    let out = outside(type_id);
    let changed = |k: &String| before.get(k) != after.get(k);
    let set: Vec<(String, Raw)> = after
        .iter()
        .filter(|(k, _)| changed(k) && !out.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), raw(v)))
        .collect();
    let removed: Vec<String> = before
        .keys()
        .filter(|k| !after.contains_key(*k) && !out.contains(&k.as_str()))
        .cloned()
        .collect();
    let touched_outside: Settings = after
        .iter()
        .filter(|(k, _)| changed(k) && out.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Some(identity_text(type_id, &touched_outside).and_then(|()| {
        doc::check_patch(fields, &set, &removed, &schema_part(type_id, after))
            .map_err(|e| refusal(&e, fields))?;
        rules(type_id, after, &|k| before.get(k) != after.get(k))
    }))
}

/// Reads the schema part of saved settings for running the source, never refusing
/// (ADR-0213 decision 4): the values and the keys it adjusted. `None` for a type
/// without a schema yet.
pub fn read(type_id: &NodeTypeId, settings: &Settings) -> Option<(DocValues, Vec<String>)> {
    let fields = schema(type_id)?;
    Some(doc::parse_lenient(fields, &schema_part(type_id, settings)))
}

/// [`read`] for opening a source: what it adjusted is logged once as a warning in
/// `area`. Empty values for a type without a schema.
pub(crate) fn read_logged(
    type_id: &NodeTypeId,
    settings: &Settings,
    area: rbs_core::log::Area,
) -> DocValues {
    let (values, adjusted) = read(type_id, settings).unwrap_or_default();
    if !adjusted.is_empty() {
        rbs_core::warn!(
            area,
            "{}: settings read with defaults for {}",
            type_id.as_str(),
            adjusted.join(", ")
        );
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_range_reads_whole_number_and_number_fields() {
        use crate::types::{BROWSER_SOURCE, TEXT_SOURCE};
        assert_eq!(field_range(BROWSER_SOURCE, "fps"), Some((1.0, 60.0)));
        assert_eq!(field_range(BROWSER_SOURCE, "width").map(|r| r.0), Some(2.0));
        assert_eq!(field_range(TEXT_SOURCE, "size"), Some((1.0, 1024.0)));
        assert_eq!(
            field_range(TEXT_SOURCE, "file_lines"),
            Some((0.0, 100_000.0))
        );
        assert_eq!(field_range(TEXT_SOURCE, "text"), None, "not a number");
        assert_eq!(field_range(TEXT_SOURCE, "nothing"), None);
        assert_eq!(field_range("no.such.type", "size"), None);
    }
    use crate::types::{APPLICATION_SOURCE, CAMERA_SOURCE, DISPLAY_SOURCE, WINDOW_SOURCE};

    fn s(pairs: &[(&str, SettingValue)]) -> Settings {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    #[test]
    fn every_schema_is_valid() {
        for fields in [
            SCREEN,
            APPLICATION,
            CAMERA,
            AUDIO,
            AUDIO_LOOPBACK,
            IMAGE,
            COLOR,
            BROWSER,
            crate::text::TEXT_SCHEMA,
            MEDIA,
        ] {
            doc::check_doc_fields(fields).expect("valid");
        }
        for ty in [
            DISPLAY_SOURCE,
            WINDOW_SOURCE,
            APPLICATION_SOURCE,
            CAMERA_SOURCE,
            crate::types::AUDIO_INPUT_SOURCE,
            crate::types::IMAGE_SOURCE,
            crate::types::COLOR_SOURCE,
            crate::types::MEDIA_SOURCE,
            crate::types::BROWSER_SOURCE,
        ] {
            assert!(schema(&NodeTypeId::new(ty)).is_some(), "{ty}");
        }
    }

    #[test]
    fn an_edit_of_one_key_is_not_blocked_by_an_old_value() {
        let cam = NodeTypeId::new(CAMERA_SOURCE);
        // Saved by a newer version (unknown key) and with an old out-of-range rate.
        let before = s(&[
            ("fps", SettingValue::Int(500)),
            ("newer", SettingValue::Bool(true)),
        ]);
        let mut after = before.clone();
        after.insert("color_range".into(), SettingValue::Text("full".into()));
        check_edit(&cam, &before, &after).unwrap().expect("edit");
        after.insert("color_matrix".into(), SettingValue::Text("bt2020".into()));
        assert!(check_edit(&cam, &before, &after).unwrap().is_err());
        // The whole check still refuses both for a new source.
        assert!(check_whole(&cam, &before).unwrap().is_err());
    }

    #[test]
    fn a_saved_document_reads_without_refusing() {
        let cam = NodeTypeId::new(CAMERA_SOURCE);
        let saved = s(&[
            ("adapter", SettingValue::Text("mf".into())),
            ("width", SettingValue::Float(1280.0)),
            ("height", SettingValue::Int(720)),
            ("fps", SettingValue::Int(500)),
            ("color_matrix", SettingValue::Text("bt2020".into())),
        ]);
        let (v, adjusted) = read(&cam, &saved).unwrap();
        assert_eq!((v.int("width"), v.int("height")), (Some(1280), Some(720)));
        assert_eq!(v.int("fps"), Some(240), "clamped");
        assert_eq!(v.text("color_matrix"), None, "Automatic");
        assert_eq!(adjusted, ["fps", "color_matrix"]);
    }

    #[test]
    fn an_optional_choice_lists_automatic_first() {
        assert_eq!(
            choice_labels(COLOR_MATRICES),
            ["Automatic", "Rec. 709", "Rec. 601"]
        );
        assert_eq!(choice_index(COLOR_RANGES, Some("full")), 2);
        assert_eq!(choice_index(COLOR_RANGES, Some("odd")), 0);
        assert_eq!(choice_index(COLOR_RANGES, None), 0);
        assert_eq!(choice_at(COLOR_MATRICES, 2), Some("bt601"));
        assert_eq!(choice_at(COLOR_MATRICES, 0), None);
        assert_eq!(choice_at(COLOR_MATRICES, 3), None);
        assert_eq!(choice_at(COLOR_MATRICES, -1), None);
    }

    #[test]
    fn a_media_file_keeps_its_rules_on_edit_and_whole() {
        let media = NodeTypeId::new(crate::types::MEDIA_SOURCE);
        let path = ("path", SettingValue::Text("/films/a.mp4".into()));
        let ok = s(&[path.clone(), ("start_ms", SettingValue::Int(1000))]);
        assert!(check_whole(&media, &ok).unwrap().is_ok());
        assert!(
            check_whole(&media, &s(&[])).unwrap().is_err(),
            "path required"
        );
        let backwards = s(&[
            path.clone(),
            ("start_ms", SettingValue::Int(5000)),
            ("end_ms", SettingValue::Int(4000)),
        ]);
        assert!(check_whole(&media, &backwards).unwrap().is_err());
        // An old backwards range does not block an edit of `loop`.
        let mut looped = backwards.clone();
        looped.insert("loop".into(), SettingValue::Bool(false));
        assert!(check_edit(&media, &backwards, &looped).unwrap().is_ok());
        // Touching the range checks it.
        let mut later = backwards.clone();
        later.insert("end_ms".into(), SettingValue::Int(4500));
        assert!(check_edit(&media, &backwards, &later).unwrap().is_err());
        let remote = s(&[("path", SettingValue::Text("https://x/a.mp4".into()))]);
        assert!(check_edit(&media, &ok, &remote).unwrap().is_err());
    }

    #[test]
    fn a_colour_reads_leniently_and_checks_strictly() {
        let color = NodeTypeId::new(crate::types::COLOR_SOURCE);
        let bad = s(&[
            ("color", SettingValue::Text("red".into())),
            ("angle", SettingValue::Float(45.0)),
            ("width", SettingValue::Int(640)),
        ]);
        assert!(check_whole(&color, &bad).unwrap().is_err());
        let (v, adjusted) = read(&color, &bad).unwrap();
        assert_eq!(v.get("color"), Some(&doc::DocValue::Color([0, 0, 0, 255])));
        assert_eq!(v.int("width"), None, "a half pair is dropped");
        assert!(adjusted.iter().any(|k| k == "color"), "{adjusted:?}");
        let fine = s(&[("color", SettingValue::Text("#ff0080".into()))]);
        assert!(check_whole(&color, &fine).unwrap().is_ok());
        assert_eq!(option_keys_of(&color), Some(vec![]));
    }

    #[test]
    fn a_text_pastes_its_look_and_keeps_what_it_shows() {
        // Owner, 2026-12-03: Paste attributes and Reset source take the look, never
        // the content.
        let text = NodeTypeId::new(crate::types::TEXT_SOURCE);
        let options = option_keys_of(&text).unwrap();
        for look in ["font", "size", "color", "align", "outline_width", "width"] {
            assert!(options.contains(&look), "{look}");
        }
        for content in ["kind", "text", "file", "format", "target", "duration_ms"] {
            assert!(!options.contains(&content), "{content}");
        }
        // An old out-of-range size does not block a colour edit; a bad target edit
        // is refused.
        let before = s(&[
            ("width", SettingValue::Int(400)),
            ("height", SettingValue::Int(100)),
            ("size", SettingValue::Float(5000.0)),
        ]);
        let mut after = before.clone();
        after.insert("color".into(), SettingValue::Text("#ff0000".into()));
        assert!(check_edit(&text, &before, &after).unwrap().is_ok());
        after.insert("target".into(), SettingValue::Text("25:99".into()));
        assert!(check_edit(&text, &before, &after).unwrap().is_err());
        assert!(check_whole(&text, &before).unwrap().is_err());
    }

    #[test]
    fn a_slide_show_and_a_guest_keep_their_identity() {
        let show = NodeTypeId::new(crate::types::SLIDESHOW_SOURCE);
        let options = option_keys_of(&show).unwrap();
        assert_eq!(options.len(), crate::slideshow::FIELDS.len());
        assert!(!options.contains(&"folder") && !options.contains(&"width"));
        let before = s(&[
            ("folder", SettingValue::Text("/pictures".into())),
            ("width", SettingValue::Int(640)),
        ]);
        assert!(check_whole(&show, &before).unwrap().is_err(), "half a size");
        let mut after = before.clone();
        after.insert("interval_s".into(), SettingValue::Float(10.0));
        assert!(check_edit(&show, &before, &after).unwrap().is_ok());
        let guest = NodeTypeId::new(crate::types::GUEST_SOURCE);
        assert_eq!(
            option_keys_of(&guest).unwrap(),
            ["jitter_ms", "check_phrase", "local_only"]
        );
        let long = s(&[("name", SettingValue::Text("x".repeat(65)))]);
        assert!(check_whole(&guest, &long).unwrap().is_err());
        let (v, _) = read(&guest, &long).unwrap();
        assert_eq!(v.text("name").map(str::len), Some(64), "cut on load");
    }
}
