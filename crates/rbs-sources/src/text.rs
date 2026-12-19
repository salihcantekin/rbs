//! Text source settings (ADR-0129 decisions 3 and 11, spec `scene-sources.md`, "Text
//! source"): strict checks for edits, lenient reading for documents, and which text
//! sources are still.

use rbs_params::FieldKind;
use rbs_params::doc::{DocField, DocKind, TextHint};
use rbs_scene::model::{SettingValue, Settings};
use rbs_text::{
    Align, Fill, LETTER_SPACING_RANGE, LINE_SPACING_RANGE, MAX_CHARS, MAX_PADDING, MAX_PIXELS,
    MAX_SHADOW_OFFSET, MAX_SIDE, MAX_STROKE, Outline, Overflow, SIZE_RANGE, Shadow, TextBlock,
    VAlign, WEIGHT_RANGE,
};

use crate::registry::SourceError;
use crate::types::keys;

/// The box a text source gets when its settings name none (ADR-0129 decision 4).
pub const DEFAULT_BOX: [u32; 2] = [640, 160];

/// What a text source shows, stored name and label (ADR-0129 decision 11), in the
/// order the window lists them.
pub const KINDS: &[(&str, &str)] = &[
    ("text", "Text"),
    ("clock", "Clock"),
    ("countdown", "Countdown"),
    ("stopwatch", "Stopwatch"),
    ("recording_time", "Recording time"),
    ("stream_time", "Stream time"),
    ("keys", "Keys pressed"),
];
/// How long a shortcut stays shown after its key is released: default and range in
/// milliseconds (ADR-0266 decision 2).
pub const KEYS_HOLD_MS: (u32, u32, u32) = (1500, 300, 10_000);
/// Horizontal alignment, stored name and label.
pub const ALIGNS: &[(&str, &str)] = &[("left", "Left"), ("center", "Centre"), ("right", "Right")];
/// Vertical alignment, stored name and label.
pub const VALIGNS: &[(&str, &str)] = &[("top", "Top"), ("middle", "Middle"), ("bottom", "Bottom")];
/// What a text too big for its box does, stored name and label.
pub const OVERFLOWS: &[(&str, &str)] = &[
    ("fit", "Shrink to fit"),
    ("clip", "Cut off"),
    ("ellipsis", "End with …"),
];

const SIDE: i64 = MAX_SIDE as i64;
/// Most lines of a file a text source shows from its end.
const MAX_FILE_LINES: i64 = 100_000;
/// The longest countdown: a year in milliseconds.
const MAX_DURATION_MS: i64 = 365 * 24 * 60 * 60 * 1000;

const fn color(key: &'static str, label: &'static str, default: [u8; 4]) -> DocField {
    DocField::new(key, label, DocKind::plain(FieldKind::Color { default }))
}

const fn number(
    key: &'static str,
    label: &'static str,
    (min, max): (f32, f32),
    default: f32,
) -> DocField {
    DocField::new(key, label, DocKind::number(min, max, default, 1.0, "px"))
}

/// Every key a text source stores, as an `rbs-params` document schema (ADR-0213).
/// The look (font to padding, and the box) is the option part (ADR-0133); what it
/// shows (kind, text, file, fields and the clock and countdown keys) is its identity.
pub const TEXT_SCHEMA: &[DocField] = &[
    DocField::new(keys::KIND, "Shows", DocKind::choice(KINDS, "text")),
    DocField::new(
        keys::TEXT,
        "Text",
        DocKind::text(MAX_CHARS as u32, TextHint::MultiLine, ""),
    ),
    DocField::new(keys::FILE, "File", DocKind::text(4096, TextHint::Path, "")).optional(),
    DocField::new(
        keys::FILE_LINES,
        "Last lines of the file",
        DocKind::int(0, MAX_FILE_LINES, 0, ""),
    )
    .with_help("0 shows the whole file."),
    DocField::new(keys::FIELDS, "Fields like {time}", DocKind::toggle(false)),
    DocField::new(
        keys::FORMAT,
        "Format",
        DocKind::text(256, TextHint::SingleLine, ""),
    )
    .optional(),
    DocField::new(
        keys::TARGET,
        "Count down to",
        DocKind::text(8, TextHint::SingleLine, ""),
    )
    .optional()
    .with_help("A time of day, HH:mm or HH:mm:ss."),
    DocField::new(
        keys::DURATION_MS,
        "Count down for",
        DocKind::int(0, MAX_DURATION_MS, 0, "ms"),
    )
    .optional(),
    DocField::new(
        keys::END_TEXT,
        "Text at the end",
        DocKind::text(MAX_CHARS as u32, TextHint::MultiLine, ""),
    )
    .optional(),
    DocField::new(
        keys::KEYS_HOLD_MS,
        "Shows for",
        DocKind::int(
            KEYS_HOLD_MS.1 as i64,
            KEYS_HOLD_MS.2 as i64,
            KEYS_HOLD_MS.0 as i64,
            "ms",
        ),
    )
    .with_help("How long a shortcut stays after its key is released."),
    DocField::new(
        keys::FONT,
        "Font",
        DocKind::text(256, TextHint::SingleLine, ""),
    )
    .optional()
    .option()
    .suggest(crate::schema::SUGGEST_FONTS),
    number(keys::SIZE, "Size", SIZE_RANGE, 72.0).option(),
    DocField::new(
        keys::WEIGHT,
        "Weight",
        DocKind::int(WEIGHT_RANGE.0 as i64, WEIGHT_RANGE.1 as i64, 400, ""),
    )
    .option(),
    DocField::new(keys::ITALIC, "Italic", DocKind::toggle(false)).option(),
    color(keys::COLOR, "Colour", [255, 255, 255, 255]).option(),
    color(keys::COLOR2, "Second colour", [255, 255, 255, 255])
        .optional()
        .option(),
    DocField::new(
        keys::ANGLE,
        "Gradient angle",
        DocKind::int(-360, 360, 0, "°"),
    )
    .option(),
    DocField::new(
        keys::WIDTH,
        "Box width",
        DocKind::int(1, SIDE, DEFAULT_BOX[0] as i64, "px"),
    )
    .optional()
    .paired_with(keys::HEIGHT)
    .option(),
    DocField::new(
        keys::HEIGHT,
        "Box height",
        DocKind::int(1, SIDE, DEFAULT_BOX[1] as i64, "px"),
    )
    .optional()
    .paired_with(keys::WIDTH)
    .option(),
    DocField::new(keys::ALIGN, "Align", DocKind::choice(ALIGNS, "center")).option(),
    DocField::new(
        keys::VALIGN,
        "Vertical align",
        DocKind::choice(VALIGNS, "middle"),
    )
    .option(),
    DocField::new(keys::WRAP, "Wrap", DocKind::toggle(true)).option(),
    DocField::new(keys::SINGLE_LINE, "One line", DocKind::toggle(false)).option(),
    DocField::new(
        keys::OVERFLOW,
        "Too long",
        DocKind::choice(OVERFLOWS, "fit"),
    )
    .option(),
    DocField::new(
        keys::LINE_SPACING,
        "Line spacing",
        DocKind::number(LINE_SPACING_RANGE.0, LINE_SPACING_RANGE.1, 1.0, 0.1, "×"),
    )
    .option(),
    number(
        keys::LETTER_SPACING,
        "Letter spacing",
        LETTER_SPACING_RANGE,
        0.0,
    )
    .option(),
    number(keys::OUTLINE_WIDTH, "Outline", (0.0, MAX_STROKE), 0.0).option(),
    color(keys::OUTLINE_COLOR, "Outline colour", [0, 0, 0, 255]).option(),
    color(keys::SHADOW_COLOR, "Shadow colour", [0, 0, 0, 255])
        .optional()
        .option(),
    number(
        keys::SHADOW_X,
        "Shadow across",
        (-MAX_SHADOW_OFFSET, MAX_SHADOW_OFFSET),
        0.0,
    )
    .option(),
    number(
        keys::SHADOW_Y,
        "Shadow down",
        (-MAX_SHADOW_OFFSET, MAX_SHADOW_OFFSET),
        0.0,
    )
    .option(),
    number(keys::SHADOW_BLUR, "Shadow blur", (0.0, MAX_STROKE), 0.0).option(),
    number(keys::PADDING, "Padding", (0.0, MAX_PADDING), 0.0).option(),
];

/// What a text source shows (ADR-0129 decision 11).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// The `text` or `file` content.
    Text,
    /// Local time and date.
    Clock,
    /// Counts down to a time of day or for a duration.
    Countdown,
    /// Counts up while started.
    Stopwatch,
    /// How long the main recording has run.
    RecordingTime,
    /// How long the main stream has run.
    StreamTime,
    /// The shortcut last pressed on the keyboard (ADR-0266).
    Keys,
}

impl TextKind {
    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            TextKind::Text => "text",
            TextKind::Clock => "clock",
            TextKind::Countdown => "countdown",
            TextKind::Stopwatch => "stopwatch",
            TextKind::RecordingTime => "recording_time",
            TextKind::StreamTime => "stream_time",
            TextKind::Keys => "keys",
        }
    }

    /// The kind of a stored name; `None` for a name this build does not know.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "text" => TextKind::Text,
            "clock" => TextKind::Clock,
            "countdown" => TextKind::Countdown,
            "stopwatch" => TextKind::Stopwatch,
            "recording_time" => TextKind::RecordingTime,
            "stream_time" => TextKind::StreamTime,
            "keys" => TextKind::Keys,
            _ => return None,
        })
    }
}

/// A text source's settings, checked.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TextSettings {
    /// What it shows.
    pub kind: TextKind,
    /// The block to draw (its `text` is the `text` setting; files and live kinds
    /// replace it before drawing).
    pub block: TextBlock,
    /// A local file to show instead of `text`.
    pub file: Option<String>,
    /// 0 = the whole file, N = its last N lines.
    pub file_lines: u32,
    /// `{time}`, `{date}`, ... fields in `text`.
    pub fields: bool,
    /// The clock or timer pattern, if set.
    pub format: Option<String>,
    /// A countdown's time of day, if set.
    pub target: Option<String>,
    /// A countdown's length, if set.
    pub duration_ms: Option<u64>,
    /// Shown at the end of a countdown or while a recording or stream is stopped.
    pub end_text: Option<String>,
    /// One line, as wide as the text (ADR-0150 decision 10): line breaks become
    /// spaces, nothing wraps, and the picture's width follows the text up to the caps
    /// ([`single_line_block`]); `width` is not used.
    pub single_line: bool,
    /// How long a `keys` source shows a shortcut after its key is released, in
    /// milliseconds (ADR-0266 decision 2).
    pub keys_hold_ms: u32,
}

impl TextSettings {
    /// Whether the picture changes only when the settings or the file change.
    pub fn is_still(&self) -> bool {
        self.kind == TextKind::Text && !self.fields
    }
}

/// Whether the picture of a text source with `settings` changes only when its settings
/// or file change (ADR-0129 decision 1): kind `text` (or absent) with `fields` off. A
/// kind this build does not know is not still.
pub fn text_is_still(settings: &Settings) -> bool {
    let kind_is_text = match settings.get(keys::KIND) {
        None => true,
        Some(SettingValue::Text(k)) => k == "text",
        Some(_) => false,
    };
    let fields = matches!(settings.get(keys::FIELDS), Some(SettingValue::Bool(true)));
    kind_is_text && !fields
}

/// The text sources of the on-air set (ADR-0129 decision 7): every item, visible or
/// hidden, of each canvas's program, preview and globals scenes and of `scenes` (hold
/// scenes), nested scenes included, plus `sources` (separate picture tracks of a
/// running take, open settings windows) that are text sources.
pub fn text_on_air(
    collection: &rbs_scene::SceneCollection,
    scenes: impl IntoIterator<Item = rbs_scene::model::SceneId>,
    sources: impl IntoIterator<Item = rbs_scene::model::SourceId>,
) -> std::collections::BTreeSet<rbs_scene::model::SourceId> {
    use rbs_scene::model::ItemContent;
    let mut todo: Vec<rbs_scene::model::SceneId> = collection
        .canvases()
        .flat_map(|c| [c.program, c.preview, c.globals])
        .flatten()
        .chain(scenes)
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut out: std::collections::BTreeSet<_> = sources.into_iter().collect();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(scene) = collection.scene(id) else {
            continue;
        };
        for item in &scene.items {
            match item.content {
                ItemContent::Source(s) => {
                    out.insert(s);
                }
                ItemContent::Scene(inner) => todo.push(inner),
                _ => {}
            }
        }
    }
    out.retain(|s| {
        collection.source(*s).is_some_and(|src| {
            crate::types::class_of(&src.type_id) == Some(crate::types::SourceClass::Text)
        })
    });
    out
}

/// Whether a visible item of a `keys` text source is on air (ADR-0266 decision 4):
/// in each canvas's program, preview or globals scene or in `scenes` (hold scenes),
/// through visible items of nested scenes. A hidden item does not count, nor does an
/// open settings window.
pub fn keys_on_air(
    collection: &rbs_scene::SceneCollection,
    scenes: impl IntoIterator<Item = rbs_scene::model::SceneId>,
) -> bool {
    use rbs_scene::model::ItemContent;
    let mut todo: Vec<rbs_scene::model::SceneId> = collection
        .canvases()
        .flat_map(|c| [c.program, c.preview, c.globals])
        .flatten()
        .chain(scenes)
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(scene) = collection.scene(id) else {
            continue;
        };
        for item in scene.items.iter().filter(|i| i.visible) {
            match item.content {
                ItemContent::Source(s) => {
                    let keys = collection.source(s).is_some_and(|src| {
                        crate::types::class_of(&src.type_id)
                            == Some(crate::types::SourceClass::Text)
                            && matches!(
                                src.settings.get(keys::KIND),
                                Some(SettingValue::Text(k)) if k == "keys"
                            )
                    });
                    if keys {
                        return true;
                    }
                }
                ItemContent::Scene(inner) => todo.push(inner),
                _ => {}
            }
        }
    }
    false
}

/// Whether `text` has a character usually drawn as a colour glyph (emoji and
/// pictographs), so the host prefers a renderer with `text.color_glyphs`.
pub fn has_color_glyphs(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(u32::from(c),
            0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xFE0F)
    })
}

/// The renderer for `block` (ADR-0129 decision 2): the first of `renderers` that
/// draws colour glyphs when the text has emoji, else the first.
pub fn pick_renderer(
    renderers: &[std::sync::Arc<dyn rbs_text::TextRenderer>],
    block: &TextBlock,
) -> Option<std::sync::Arc<dyn rbs_text::TextRenderer>> {
    let color = rbs_core::capability::CapabilityValue::Flag(true);
    let with_color = || {
        renderers.iter().find(|r| {
            r.capabilities()
                .get(&rbs_text::caps::COLOR_GLYPHS)
                .is_some_and(|v| *v == color)
        })
    };
    has_color_glyphs(&block.text)
        .then(with_color)
        .flatten()
        .or_else(|| renderers.first())
        .cloned()
}

/// Checks `settings` strictly, as an edit from the app or the API is checked: only
/// text keys, each of the right kind and in range, and the box given.
pub fn validate_text(settings: &Settings) -> Result<TextSettings, SourceError> {
    let v = rbs_params::doc::parse(TEXT_SCHEMA, &raw_of(settings)).map_err(|e| {
        let key = TEXT_SCHEMA
            .iter()
            .find(|f| f.key == e.key)
            .map_or("settings", |f| f.key);
        SourceError::InvalidSetting {
            key,
            expected: if key == "settings" {
                "only keys this source type uses"
            } else {
                e.reason
            },
        }
    })?;
    let mut adjusted = Vec::new();
    let t = from_values(&v, &mut adjusted);
    match adjusted.first() {
        Some((key, expected)) => Err(SourceError::InvalidSetting { key, expected }),
        None => Ok(t),
    }
}

/// The rules the schema cannot say, for an edit of the keys `touched` names: a box
/// of at most [`MAX_PIXELS`] and a countdown target that is a time of day.
pub(crate) fn text_rules(
    settings: &Settings,
    touched: &dyn Fn(&str) -> bool,
) -> Result<(), SourceError> {
    if !(touched(keys::WIDTH) || touched(keys::HEIGHT) || touched(keys::TARGET)) {
        return Ok(());
    }
    let (v, _) = rbs_params::doc::parse_lenient(TEXT_SCHEMA, &raw_of(settings));
    let mut adjusted = Vec::new();
    from_values(&v, &mut adjusted);
    match adjusted
        .into_iter()
        .find(|(key, _)| touched(key) || (*key == keys::HEIGHT && touched(keys::WIDTH)))
    {
        Some((key, expected)) => Err(SourceError::InvalidSetting { key, expected }),
        None => Ok(()),
    }
}

/// The text background key before ADR-0274, now an item's style background.
const OLD_BACKGROUND: &str = "background";

/// Reads `settings` as a document is read: a value of the wrong kind takes its default
/// and a value out of range is clamped, and each such key is returned so the host can
/// report `SourceSettingsAdjusted`. Keys of other types are ignored.
pub fn read_text_lenient(settings: &Settings) -> (TextSettings, Vec<&'static str>) {
    let (v, noted) = rbs_params::doc::parse_lenient(TEXT_SCHEMA, &raw_of(settings));
    let mut adjusted: Vec<&'static str> = TEXT_SCHEMA
        .iter()
        .map(|f| f.key)
        .filter(|k| noted.iter().any(|n| n == k))
        .collect();
    // The text background moved to the item's style (ADR-0274): a key left on a source
    // no item showed is reported, so the next edit of the source drops it.
    if settings.contains_key(OLD_BACKGROUND) {
        adjusted.push(OLD_BACKGROUND);
    }
    let mut rules = Vec::new();
    let t = from_values(&v, &mut rules);
    for (key, _) in rules {
        if !adjusted.contains(&key) {
            adjusted.push(key);
        }
    }
    (t, adjusted)
}

fn raw_of(settings: &Settings) -> Vec<(String, rbs_params::doc::Raw)> {
    settings
        .iter()
        .map(|(k, v)| (k.clone(), crate::schema::raw(v)))
        .collect()
}

/// The settings from checked values, with defaults for what is absent; a value the
/// schema cannot judge (the box area, the target form) is adjusted and noted.
fn from_values(
    v: &rbs_params::doc::DocValues,
    adjusted: &mut Vec<(&'static str, &'static str)>,
) -> TextSettings {
    use rbs_params::doc::DocValue;
    let text = |key| v.text(key).map(str::to_owned);
    let flag = |key, default| v.toggle(key).unwrap_or(default);
    let number = |key, default| v.number(key).unwrap_or(default);
    let int = |key, default| v.int(key).unwrap_or(default);
    let color = |key| match v.get(key) {
        Some(DocValue::Color(c)) => Some(*c),
        _ => None,
    };
    let key = |key| match v.get(key) {
        Some(DocValue::Key(k)) => Some(k.as_str()),
        _ => None,
    };
    let kind = key(keys::KIND)
        .and_then(TextKind::parse)
        .unwrap_or(TextKind::Text);
    let (w, h) = match (v.int(keys::WIDTH), v.int(keys::HEIGHT)) {
        (Some(w), Some(h)) => (w as u32, h as u32),
        _ => {
            adjusted.push((keys::WIDTH, "a box width and height"));
            (DEFAULT_BOX[0], DEFAULT_BOX[1])
        }
    };
    let (w, h) = if u64::from(w) * u64::from(h) > MAX_PIXELS {
        // Keep the width and shorten the box to the pixel cap.
        adjusted.push((keys::HEIGHT, "a box of at most 8388608 pixels"));
        (w, (MAX_PIXELS / u64::from(w)) as u32)
    } else {
        (w, h)
    };
    let mut block = TextBlock::new(text(keys::TEXT).unwrap_or_default(), [w, h]);
    block.font = text(keys::FONT).filter(|f| !f.trim().is_empty());
    block.size = number(keys::SIZE, 72.0);
    block.weight = int(keys::WEIGHT, 400) as u16;
    block.italic = flag(keys::ITALIC, false);
    let angle = int(keys::ANGLE, 0);
    block.fill = Fill {
        color: color(keys::COLOR).unwrap_or([255, 255, 255, 255]),
        gradient: color(keys::COLOR2).map(|c| (c, angle as f32)),
    };
    block.align = match key(keys::ALIGN) {
        Some("left") => Align::Left,
        Some("right") => Align::Right,
        _ => Align::Center,
    };
    block.valign = match key(keys::VALIGN) {
        Some("top") => VAlign::Top,
        Some("bottom") => VAlign::Bottom,
        _ => VAlign::Middle,
    };
    block.wrap = flag(keys::WRAP, true);
    block.overflow = match key(keys::OVERFLOW) {
        Some("clip") => Overflow::Clip,
        Some("ellipsis") => Overflow::Ellipsis,
        _ => Overflow::Fit,
    };
    block.line_spacing = number(keys::LINE_SPACING, 1.0);
    block.letter_spacing = number(keys::LETTER_SPACING, 0.0);
    let outline_width = number(keys::OUTLINE_WIDTH, 0.0);
    block.outline = (outline_width > 0.0).then_some(Outline {
        width: outline_width,
        color: color(keys::OUTLINE_COLOR).unwrap_or([0, 0, 0, 255]),
    });
    block.shadow = color(keys::SHADOW_COLOR).map(|c| Shadow {
        color: c,
        offset: [number(keys::SHADOW_X, 0.0), number(keys::SHADOW_Y, 0.0)],
        blur: number(keys::SHADOW_BLUR, 0.0),
    });
    block.padding = number(keys::PADDING, 0.0);
    let fields = flag(keys::FIELDS, false);
    let target = match text(keys::TARGET) {
        Some(t) if crate::text_live::parse_target(&t).is_none() => {
            adjusted.push((keys::TARGET, "a time of day HH:mm or HH:mm:ss"));
            None
        }
        t => t,
    };
    block.tabular_figures = kind != TextKind::Text || fields;
    TextSettings {
        kind,
        block,
        file: text(keys::FILE).filter(|f| !f.trim().is_empty()),
        file_lines: int(keys::FILE_LINES, 0) as u32,
        fields,
        format: text(keys::FORMAT),
        target,
        duration_ms: v.int(keys::DURATION_MS).map(|ms| ms as u64),
        end_text: text(keys::END_TEXT),
        single_line: flag(keys::SINGLE_LINE, false),
        keys_hold_ms: int(keys::KEYS_HOLD_MS, i64::from(KEYS_HOLD_MS.0)) as u32,
    }
}

/// The block a `single_line` source draws (ADR-0150 decision 10): every line break
/// (`\r\n`, `\n`, `\r`) is one space, nothing wraps, and the box is as wide as the
/// text measures (`natural_width`, from [`rbs_text::TextRenderer::measure`] of the
/// returned block's text without a width), within a side of [`MAX_SIDE`] and the
/// [`MAX_PIXELS`] area at the block's height. A wider text keeps the widest box and
/// is cut there (the renderer reports `cut_to_fit`). The height stays as set.
pub fn single_line_block(mut block: TextBlock) -> TextBlock {
    block.text = one_line(&block.text);
    block.wrap = false;
    block
}

/// The box width of a `single_line` block whose text measures `natural_width`.
pub fn single_line_width(natural_width: u32, height: u32) -> u32 {
    let by_area = (MAX_PIXELS / u64::from(height.max(1))).min(u64::from(MAX_SIDE)) as u32;
    natural_width.clamp(1, by_area)
}

fn one_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(pairs: &[(&str, SettingValue)]) -> Settings {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    fn boxed(extra: &[(&str, SettingValue)]) -> Settings {
        let mut s = settings(&[
            (keys::WIDTH, SettingValue::Int(400)),
            (keys::HEIGHT, SettingValue::Int(100)),
        ]);
        s.extend(settings(extra));
        s
    }

    #[test]
    fn defaults_follow_the_adr() {
        let t = validate_text(&boxed(&[(keys::TEXT, SettingValue::Text("Hi".into()))])).unwrap();
        assert_eq!(t.kind, TextKind::Text);
        assert_eq!(t.block.box_size, [400, 100]);
        assert_eq!(t.block.size, 72.0);
        assert_eq!(t.block.weight, 400);
        assert_eq!(t.block.align, Align::Center);
        assert_eq!(t.block.valign, VAlign::Middle);
        assert_eq!(t.block.overflow, Overflow::Fit);
        assert!(t.block.wrap);
        assert_eq!(t.block.fill.color, [255, 255, 255, 255]);
        assert!(t.block.outline.is_none() && t.block.shadow.is_none());
        assert!(t.block.validate().is_ok());
        assert!(t.is_still());
        assert!(!t.single_line);
    }

    #[test]
    fn a_single_line_has_no_breaks_and_its_width_stays_within_the_caps() {
        let t = validate_text(&boxed(&[(keys::SINGLE_LINE, SettingValue::Bool(true))])).unwrap();
        assert!(t.single_line);
        assert!(validate_text(&boxed(&[(keys::SINGLE_LINE, SettingValue::Int(1))])).is_err());
        let mut b = t.block;
        b.text = "a\r\nb\nc\rd".into();
        let b = single_line_block(b);
        assert_eq!(b.text, "a b c d");
        assert!(!b.wrap);
        assert_eq!(single_line_width(900, 100), 900);
        assert_eq!(single_line_width(0, 100), 1);
        assert_eq!(single_line_width(9000, 100), MAX_SIDE);
        // At 4096 high the area cap allows 2048 across.
        assert_eq!(single_line_width(9000, 4096), 2048);
    }

    #[test]
    fn every_setting_reaches_the_block() {
        let t = validate_text(&boxed(&[
            (keys::FONT, SettingValue::Text("Inter".into())),
            (keys::SIZE, SettingValue::Float(30.5)),
            (keys::WEIGHT, SettingValue::Int(700)),
            (keys::ITALIC, SettingValue::Bool(true)),
            (keys::COLOR, SettingValue::Text("#ff0000".into())),
            (keys::COLOR2, SettingValue::Text("#0000ff80".into())),
            (keys::ANGLE, SettingValue::Int(90)),
            (keys::ALIGN, SettingValue::Text("left".into())),
            (keys::VALIGN, SettingValue::Text("bottom".into())),
            (keys::WRAP, SettingValue::Bool(false)),
            (keys::OVERFLOW, SettingValue::Text("ellipsis".into())),
            (keys::LINE_SPACING, SettingValue::Float(1.5)),
            (keys::LETTER_SPACING, SettingValue::Int(-3)),
            (keys::OUTLINE_WIDTH, SettingValue::Float(4.0)),
            (keys::OUTLINE_COLOR, SettingValue::Text("#112233".into())),
            (keys::SHADOW_COLOR, SettingValue::Text("#000000".into())),
            (keys::SHADOW_X, SettingValue::Float(2.0)),
            (keys::SHADOW_Y, SettingValue::Float(3.0)),
            (keys::SHADOW_BLUR, SettingValue::Float(5.0)),
            (keys::PADDING, SettingValue::Float(12.0)),
            (keys::FILE, SettingValue::Text("/tmp/x.txt".into())),
            (keys::FILE_LINES, SettingValue::Int(3)),
        ]))
        .unwrap();
        let b = &t.block;
        assert_eq!(b.font.as_deref(), Some("Inter"));
        assert_eq!((b.size, b.weight, b.italic), (30.5, 700, true));
        assert_eq!(b.fill.color, [255, 0, 0, 255]);
        assert_eq!(b.fill.gradient, Some(([0, 0, 255, 128], 90.0)));
        assert_eq!(
            (b.align, b.valign, b.wrap),
            (Align::Left, VAlign::Bottom, false)
        );
        assert_eq!(b.overflow, Overflow::Ellipsis);
        assert_eq!((b.line_spacing, b.letter_spacing), (1.5, -3.0));
        assert_eq!(
            b.outline.map(|o| (o.width, o.color)),
            Some((4.0, [0x11, 0x22, 0x33, 255]))
        );
        let s = b.shadow.unwrap();
        assert_eq!((s.offset, s.blur), ([2.0, 3.0], 5.0));
        assert_eq!(b.padding, 12.0);
        assert_eq!(t.file.as_deref(), Some("/tmp/x.txt"));
        assert_eq!(t.file_lines, 3);
        assert!(b.validate().is_ok());
    }

    #[test]
    fn edits_out_of_range_are_refused() {
        for (key, value) in [
            (keys::SIZE, SettingValue::Float(0.5)),
            (keys::SIZE, SettingValue::Float(2000.0)),
            (keys::WEIGHT, SettingValue::Int(950)),
            (keys::WIDTH, SettingValue::Int(5000)),
            (keys::OUTLINE_WIDTH, SettingValue::Float(65.0)),
            (keys::SHADOW_X, SettingValue::Float(-300.0)),
            (keys::ALIGN, SettingValue::Text("justify".into())),
            (keys::KIND, SettingValue::Text("weather".into())),
            (keys::COLOR, SettingValue::Text("red".into())),
            (keys::ITALIC, SettingValue::Int(1)),
            (keys::TEXT, SettingValue::Text("x".repeat(MAX_CHARS + 1))),
        ] {
            let err = validate_text(&boxed(&[(key, value)])).unwrap_err();
            assert!(
                matches!(err, SourceError::InvalidSetting { key: k, .. } if k == key),
                "{key}: {err:?}"
            );
        }
        let big = settings(&[
            (keys::WIDTH, SettingValue::Int(4096)),
            (keys::HEIGHT, SettingValue::Int(4096)),
        ]);
        assert!(validate_text(&big).is_err(), "over the pixel cap");
        assert!(validate_text(&Settings::new()).is_err(), "no box");
        assert!(
            validate_text(&boxed(&[(keys::URL, SettingValue::Text("x".into()))])).is_err(),
            "a key of another type"
        );
    }

    #[test]
    fn documents_are_clamped_and_reported() {
        let (t, adjusted) = read_text_lenient(&settings(&[
            (keys::SIZE, SettingValue::Float(5000.0)),
            (keys::WEIGHT, SettingValue::Text("bold".into())),
            (keys::KIND, SettingValue::Text("weather".into())),
            (keys::WIDTH, SettingValue::Int(4096)),
            (keys::HEIGHT, SettingValue::Int(4096)),
            (keys::URL, SettingValue::Text("ignored".into())),
        ]));
        assert_eq!(t.block.size, 1024.0);
        assert_eq!(t.block.weight, 400);
        assert_eq!(t.kind, TextKind::Text);
        assert_eq!(t.block.box_size, [4096, 2048]);
        assert!(t.block.validate().is_ok());
        for key in [keys::SIZE, keys::WEIGHT, keys::KIND, keys::HEIGHT] {
            assert!(adjusted.contains(&key), "{key} not reported: {adjusted:?}");
        }
        let (t, adjusted) = read_text_lenient(&Settings::new());
        assert_eq!(t.block.box_size, DEFAULT_BOX);
        assert_eq!(adjusted, vec![keys::WIDTH]);
    }

    #[test]
    fn the_on_air_set_holds_every_item_of_shown_scenes_hidden_ones_too() {
        use rbs_core::media::Size;
        use rbs_core::timing::FrameRate;
        use rbs_graph::node::NodeTypeId;
        use rbs_scene::SceneCollection;
        use rbs_scene::model::{ItemContent, Layout, SceneScope};
        let mut col = SceneCollection::new();
        let (canvas, _) = col
            .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
            .unwrap();
        let text = |col: &mut SceneCollection, name: &str| {
            col.add_source(
                name,
                NodeTypeId::new(crate::types::TEXT_SOURCE),
                Settings::new(),
            )
            .unwrap()
            .0
        };
        let (shown, hidden, held, off, window) = (
            text(&mut col, "a"),
            text(&mut col, "b"),
            text(&mut col, "d"),
            text(&mut col, "e"),
            text(&mut col, "f"),
        );
        let (color, _) = col
            .add_source(
                "bg",
                NodeTypeId::new(crate::types::COLOR_SOURCE),
                Settings::new(),
            )
            .unwrap();
        let (live, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
        let (hold, _) = col.add_scene("Hold", SceneScope::Shared).unwrap();
        let (other, _) = col.add_scene("Other", SceneScope::Shared).unwrap();
        let full = Layout::new([0.0, 0.0], [100.0, 100.0]);
        col.add_item(live, ItemContent::Source(shown), full, None)
            .unwrap();
        let (item, _) = col
            .add_item(live, ItemContent::Source(hidden), full, None)
            .unwrap();
        col.set_item_visible(item, false).unwrap();
        col.add_item(live, ItemContent::Source(color), full, None)
            .unwrap();
        col.add_item(hold, ItemContent::Source(held), full, None)
            .unwrap();
        col.add_item(other, ItemContent::Source(off), full, None)
            .unwrap();
        col.set_program(canvas, Some(live)).unwrap();
        let set = text_on_air(&col, [hold], [window, color]);
        assert_eq!(set, [shown, hidden, held, window].into_iter().collect());
    }

    #[test]
    fn a_text_marked_as_images_goes_back_to_auto_when_it_starts_to_move() {
        use rbs_graph::node::NodeTypeId;
        use rbs_scene::model::{RecordSeparately, VideoAs};
        let text = NodeTypeId::new(crate::types::TEXT_SOURCE);
        let color = NodeTypeId::new(crate::types::COLOR_SOURCE);
        let images = RecordSeparately::new(true, false).with_video_as(VideoAs::Image);
        let clock = settings(&[(keys::KIND, SettingValue::Text("clock".into()))]);
        let fields = settings(&[(keys::FIELDS, SettingValue::Bool(true))]);
        let plain = settings(&[(keys::TEXT, SettingValue::Text("x".into()))]);
        let auto = Some(images.with_video_as(VideoAs::Auto));
        assert_eq!(crate::mark_after_edit(&text, &clock, images), auto);
        assert_eq!(crate::mark_after_edit(&text, &fields, images), auto);
        assert_eq!(crate::mark_after_edit(&text, &plain, images), None);
        assert_eq!(crate::mark_after_edit(&color, &clock, images), None);
        let video = RecordSeparately::new(true, false).with_video_as(VideoAs::Video);
        assert_eq!(crate::mark_after_edit(&text, &clock, video), None);
    }

    #[test]
    fn only_plain_text_without_fields_is_still() {
        assert!(text_is_still(&Settings::new()));
        assert!(text_is_still(&settings(&[(
            keys::KIND,
            SettingValue::Text("text".into())
        )])));
        for s in [
            settings(&[(keys::KIND, SettingValue::Text("clock".into()))]),
            settings(&[(keys::KIND, SettingValue::Text("weather".into()))]),
            settings(&[(keys::FIELDS, SettingValue::Bool(true))]),
        ] {
            assert!(!text_is_still(&s), "{s:?}");
        }
        let clock =
            validate_text(&boxed(&[(keys::KIND, SettingValue::Text("clock".into()))])).unwrap();
        assert!(!clock.is_still());
        assert!(clock.block.tabular_figures);
    }

    /// ADR-0266: `keys` is a live kind with one setting of its own, kept out of the
    /// option keys, and an older document without it reads with the default.
    #[test]
    fn keys_kind_and_its_hold() {
        let t = validate_text(&boxed(&[(keys::KIND, SettingValue::Text("keys".into()))])).unwrap();
        assert_eq!(t.kind, TextKind::Keys);
        assert_eq!(t.keys_hold_ms, KEYS_HOLD_MS.0);
        assert!(!t.is_still());
        assert!(!text_is_still(&boxed(&[(
            keys::KIND,
            SettingValue::Text("keys".into())
        )])));
        let t = validate_text(&boxed(&[
            (keys::KIND, SettingValue::Text("keys".into())),
            (keys::KEYS_HOLD_MS, SettingValue::Int(300)),
        ]))
        .unwrap();
        assert_eq!(t.keys_hold_ms, 300);
        assert!(validate_text(&boxed(&[(keys::KEYS_HOLD_MS, SettingValue::Int(299))])).is_err());
        let (t, adjusted) =
            read_text_lenient(&boxed(&[(keys::KEYS_HOLD_MS, SettingValue::Int(60_000))]));
        assert_eq!(t.keys_hold_ms, KEYS_HOLD_MS.2);
        assert_eq!(adjusted, vec![keys::KEYS_HOLD_MS]);
        let hold = TEXT_SCHEMA
            .iter()
            .find(|f| f.key == keys::KEYS_HOLD_MS)
            .unwrap();
        assert!(!hold.option);
        assert_eq!(TextKind::parse("keys").map(TextKind::as_str), Some("keys"));
        assert!(KINDS.iter().any(|(k, _)| *k == "keys"));
    }
}
