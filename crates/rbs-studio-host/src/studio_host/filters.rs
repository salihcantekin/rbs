//! Video filters and the sync offset in the host (ADR-0062): the rows the UI and the
//! control API show, and the edits both make.

use rbs_ui::text::Message;
use std::collections::BTreeMap;
use std::sync::Arc;

use rbs_api::request::FilterDomains;
use rbs_api::types as api;
use rbs_audio_filters::{AudioFilterType, DspSetup};
use rbs_filters::{FilterType, Values};
use rbs_graph::node::NodeTypeId;
use rbs_params::{Curve, Field, FieldKind, Schema, Value, color_text, parse_color};
use rbs_scene::SceneCollection;
use rbs_scene::model::{Filter, FilterId, ItemId, Settings, Source, SourceId};
use rbs_sources::{filter_settings, filter_values, filter_values_lenient};

use super::{Host, Refusal, SourceKind};
use crate::edit_history::EditKind;

/// A built-in filter type of either domain (ADR-0082): what the host edits, shows and
/// lists without caring whether the filter works on pictures or on sound.
#[derive(Clone, Copy)]
pub enum AnyFilter {
    /// A video filter.
    Video(&'static dyn FilterType),
    /// An audio filter.
    Audio(&'static dyn AudioFilterType),
}

impl AnyFilter {
    /// The type with this id, from either of the session's registries (ADR-0162).
    pub fn find(type_id: &str) -> Option<Self> {
        rbs_filters::registry()
            .find(type_id)
            .map(Self::Video)
            .or_else(|| rbs_audio_filters::registry().find(type_id).map(Self::Audio))
    }

    /// The fields, borrowed for the session (the registries are never emptied).
    pub fn schema(self) -> &'static [Field] {
        match self {
            Self::Video(t) => FilterType::fields(t),
            Self::Audio(t) => AudioFilterType::fields(t),
        }
    }

    /// The type id.
    pub fn type_id(self) -> NodeTypeId {
        match self {
            Self::Video(t) => t.type_id(),
            Self::Audio(t) => t.type_id(),
        }
    }

    /// The display name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Video(t) => t.name(),
            Self::Audio(t) => t.name(),
        }
    }

    /// Works on sound.
    pub fn is_audio(self) -> bool {
        matches!(self, Self::Audio(_))
    }
}

impl Schema for AnyFilter {
    fn fields(&self) -> &[Field] {
        self.schema()
    }
}

/// One filter of a source, as the Filters tab and the API show it.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterRow {
    /// Its id in the collection.
    pub id: FilterId,
    /// Its type id.
    pub type_id: String,
    /// Display name, numbered from the second filter of the same type ("Blur 2").
    pub name: String,
    /// Applied or not.
    pub enabled: bool,
    /// The values it runs on air; `None` for a type this build does not have.
    pub values: Option<Values>,
    /// Its stored settings (shown as they are for an unknown type).
    pub stored: Settings,
    /// The live meter of a running audio filter that has one (a noise gate); read it
    /// only while an editor shows it.
    pub meter: Option<MeterHandle>,
    /// The delay it adds while it runs, in ns (ADR-0130 decision 2); 0 when it adds
    /// none, is disabled or is a video filter.
    pub latency_ns: i64,
}

/// A filter meter, equal to another only when it is the same meter (a row changes
/// when its filter's graph node is replaced).
#[derive(Debug, Clone)]
pub struct MeterHandle(pub Arc<rbs_audio_filters::FilterMeter>);

impl PartialEq for MeterHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl FilterRow {
    /// The built-in video type, if this build has it (`None` for an audio filter).
    pub fn ty(&self) -> Option<&'static dyn FilterType> {
        rbs_filters::registry().find(&self.type_id)
    }

    /// The built-in type of either domain, if this build has it.
    pub fn any(&self) -> Option<AnyFilter> {
        AnyFilter::find(&self.type_id)
    }
}

/// The rows of a source's filters, in chain order.
pub fn rows(
    source: &Source,
    meter_of: impl Fn(FilterId) -> Option<Arc<rbs_audio_filters::FilterMeter>>,
    latency_of: impl Fn(FilterId) -> i64,
) -> Vec<FilterRow> {
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    source
        .filters
        .iter()
        .map(|f| {
            let ty = AnyFilter::find(f.type_id.as_str());
            let base = ty.map_or_else(|| f.type_id.as_str().to_owned(), |t| t.name().to_owned());
            let n = seen.entry(f.type_id.as_str()).or_insert(0);
            *n += 1;
            let name = if *n == 1 { base } else { format!("{base} {n}") };
            FilterRow {
                id: f.id,
                type_id: f.type_id.as_str().to_owned(),
                name,
                enabled: f.enabled,
                values: ty.map(|t| filter_values_lenient(&t, &f.effective_settings()).0),
                stored: f.settings.clone(),
                meter: meter_of(f.id).map(MeterHandle),
                latency_ns: latency_of(f.id),
            }
        })
        .collect()
}

/// The sync offset of every source with one, in nanoseconds, for the studio's start
/// (ADR-0062 decision 10: the collection is the one source of truth).
pub fn audio_offsets(collection: &SceneCollection) -> BTreeMap<SourceId, i64> {
    collection
        .sources()
        .filter(|s| s.audio.sync_offset_ms != 0)
        .map(|s| (s.id, i64::from(s.audio.sync_offset_ms) * 1_000_000))
        .collect()
}

fn json_of(v: Value) -> serde_json::Value {
    match v {
        Value::Toggle(b) => serde_json::Value::Bool(b),
        Value::Number(n) => format!("{n}")
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        Value::Color(c) => serde_json::Value::String(color_text(c)),
        Value::Source(id) => id.map_or(serde_json::Value::Null, serde_json::Value::from),
        // A choice needs its field to name the option: see `json_of_field`.
        #[allow(unreachable_patterns)]
        _ => serde_json::Value::Null,
    }
}

/// `v` as JSON for `field`: a choice is its option's key.
fn json_of_field(field: &Field, v: Value) -> serde_json::Value {
    match (&field.kind, v) {
        (FieldKind::Choice { options, .. }, Value::Choice(i)) => options
            .key(usize::from(i))
            .map_or(serde_json::Value::Null, |key| {
                serde_json::Value::String(key.to_owned())
            }),
        _ => json_of(v),
    }
}

fn json_of_stored(v: &rbs_scene::model::SettingValue) -> serde_json::Value {
    use rbs_scene::model::SettingValue as S;
    match v {
        S::Bool(b) => serde_json::Value::Bool(*b),
        S::Int(i) => serde_json::Value::from(*i),
        S::Float(f) => serde_json::Number::from_f64(*f).map_or(serde_json::Value::Null, Into::into),
        S::Text(t) => serde_json::Value::String(t.clone()),
        #[allow(unreachable_patterns)]
        _ => serde_json::Value::Null,
    }
}

/// A filter's full values as `filter.set_settings` takes them (a choice by its
/// option's key): what the window sends for a release or a picked value (ADR-0168).
pub fn api_settings(ty: &AnyFilter, values: &Values) -> BTreeMap<String, serde_json::Value> {
    values
        .to_pairs(ty)
        .into_iter()
        .zip(ty.fields())
        .map(|((k, v), field)| (k.to_owned(), json_of_field(field, v)))
        .collect()
}

/// The API's row of a filter: the values on air, or the stored settings for an
/// unknown type.
pub fn api_row(row: &FilterRow) -> api::FilterInfo {
    let settings = match (row.any(), &row.values) {
        (Some(ty), Some(values)) => api_settings(&ty, values),
        _ => row
            .stored
            .iter()
            .map(|(k, v)| (k.clone(), json_of_stored(v)))
            .collect(),
    };
    api::FilterInfo {
        id: row.id.get(),
        type_id: row.type_id.clone(),
        enabled: row.enabled,
        settings,
    }
}

/// One field of a type as the API lists it.
fn api_field(f: &Field) -> api::FilterField {
    let mut field = api::FilterField {
        key: f.key.to_string(),
        label: f.label.to_string(),
        kind: "unknown".to_owned(),
        help: (!f.help.is_empty()).then(|| f.help.to_string()),
        curve: None,
        options: None,
        min: None,
        max: None,
        step: None,
        unit: None,
        default: serde_json::Value::Null,
        live: f.live,
    };
    match f.kind {
        FieldKind::Number {
            min,
            max,
            default,
            step,
            ref unit,
            curve,
            ..
        } => {
            field.kind = "number".to_owned();
            field.min = Some(min);
            field.max = Some(max);
            field.step = Some(step);
            field.unit = (!unit.is_empty()).then(|| unit.to_string());
            field.curve = Some(
                match curve {
                    Curve::Log => "log",
                    _ => "linear",
                }
                .to_owned(),
            );
            field.default = json_of(Value::Number(default));
        }
        FieldKind::Color { default } => {
            field.kind = "color".to_owned();
            field.default = json_of(Value::Color(default));
        }
        FieldKind::Toggle { default } => {
            field.kind = "toggle".to_owned();
            field.default = json_of(Value::Toggle(default));
        }
        FieldKind::Source => {
            field.kind = "source".to_owned();
            field.default = json_of(Value::Source(None));
        }
        FieldKind::Choice { ref options, .. } => {
            field.kind = "choice".to_owned();
            field.options = Some(
                options
                    .iter()
                    .map(|(key, label)| api::FilterOption {
                        key: key.to_owned(),
                        label: label.to_owned(),
                    })
                    .collect(),
            );
            field.default = json_of_field(f, f.kind.default_value());
        }
        #[allow(unreachable_patterns)]
        _ => {}
    }
    field
}

/// `filter.types`' answer for `domains`: video types first, then audio types. An
/// audio type's latency is for `setup`, the running graph's (ADR-0130 decision 2).
/// Video types whose host services the host does not serve (`serves`) are left out
/// (spec `video-filters.md`, "Pointer types").
pub fn api_types(
    domains: FilterDomains,
    setup: DspSetup,
    serves: rbs_filters::Needs,
) -> api::FilterTypeList {
    api_types_in(rbs_filters::registry(), domains, setup, serves)
}

/// [`api_types`] with the video types of `video` (the session's registry, or a test's).
fn api_types_in(
    video: &'static rbs_filters::FilterRegistry,
    domains: FilterDomains,
    setup: DspSetup,
    serves: rbs_filters::Needs,
) -> api::FilterTypeList {
    let video = matches!(domains, FilterDomains::Video | FilterDomains::All)
        .then(|| video.offered(serves).map(AnyFilter::Video))
        .into_iter()
        .flatten();
    let audio = matches!(domains, FilterDomains::Audio | FilterDomains::All)
        .then(|| rbs_audio_filters::registry().listed().map(AnyFilter::Audio))
        .into_iter()
        .flatten();
    api::FilterTypeList {
        types: video
            .chain(audio)
            .map(|t| api::FilterTypeInfo {
                type_id: t.type_id().as_str().to_owned(),
                domain: if t.is_audio() { "audio" } else { "video" }.to_owned(),
                name: t.name().to_owned(),
                fields: t.fields().iter().map(api_field).collect(),
                latency_ms: match t {
                    AnyFilter::Audio(a) => {
                        let rate = f64::from(setup.format.sample_rate.hz().max(1));
                        let ms = f64::from(a.latency_frames(setup)) * 1_000.0 / rate;
                        Some((ms * 1_000.0).round() / 1_000.0)
                    }
                    AnyFilter::Video(_) => None,
                },
            })
            .collect(),
    }
}

/// `(key, value)` pairs from JSON settings, checked for kind only (ranges are checked
/// by `Values`).
fn pairs(
    ty: AnyFilter,
    settings: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<(&'static str, Value)>, Refusal> {
    settings
        .iter()
        .map(|(key, v)| {
            let field = ty
                .schema()
                .iter()
                .find(|f| f.key == key.as_str())
                .ok_or_else(|| {
                    Refusal::Invalid(Message::filter_has_setting(ty.name(), format!("{:?}", key)))
                })?;
            let value = match (&field.kind, v) {
                (FieldKind::Number { .. }, serde_json::Value::Number(n)) => {
                    n.as_f64().map(|f| Value::Number(f as f32))
                }
                (FieldKind::Color { .. }, serde_json::Value::String(t)) => {
                    parse_color(t).map(Value::Color)
                }
                (FieldKind::Toggle { .. }, serde_json::Value::Bool(b)) => Some(Value::Toggle(*b)),
                (FieldKind::Source, serde_json::Value::Null) => Some(Value::Source(None)),
                (FieldKind::Source, serde_json::Value::Number(n)) => n
                    .as_u64()
                    .and_then(|id| u32::try_from(id).ok())
                    .map(|id| Value::Source(Some(id))),
                (FieldKind::Choice { options, .. }, serde_json::Value::String(t)) => options
                    .position(t)
                    .and_then(|i| u8::try_from(i).ok())
                    .map(Value::Choice),
                _ => None,
            }
            .ok_or_else(|| Refusal::Invalid(Message::filter_has_wrong_kind_value(&*field.label)))?;
            Ok((field.key.as_ref(), value))
        })
        .collect()
}

/// `values` with every live toggle set to its value in `on_air`.
fn keep_live(ty: &AnyFilter, values: Values, on_air: &Values) -> Result<Values, Refusal> {
    let live: Vec<(&'static str, Value)> = ty
        .schema()
        .iter()
        .enumerate()
        .filter(|(_, f)| f.live)
        .map(|(i, f)| (f.key.as_ref(), Value::Toggle(on_air.toggle(i))))
        .collect();
    if live.is_empty() {
        return Ok(values);
    }
    values.with(ty, live).map_err(|e| invalid(&e))
}

fn invalid(e: &rbs_filters::ParamError) -> Refusal {
    Refusal::Invalid(crate::error_text::param_error(e))
}

impl Host {
    /// The source that holds `filter`, and the filter.
    pub(super) fn filter_owner(&self, filter: FilterId) -> Result<(SourceId, &Filter), Refusal> {
        self.collection
            .sources()
            .find_map(|s| s.filters.iter().find(|f| f.id == filter).map(|f| (s.id, f)))
            .ok_or_else(|| Refusal::NotFound(Message::filter_there_filter(filter.get())))
    }

    fn source_name(&self, id: SourceId) -> Result<String, Refusal> {
        self.collection
            .source(id)
            .map(|s| s.name.clone())
            .ok_or_else(|| Refusal::NotFound(Message::attribute_there_source(id.get())))
    }

    /// Refuses a key source (a `Source` field, ADR-0095) that is the filter's own source,
    /// does not exist or has a picture: only sound sources can be a key.
    fn check_key_sources(
        &self,
        owner: SourceId,
        ty: &AnyFilter,
        values: &Values,
    ) -> Result<(), Refusal> {
        for (i, field) in ty.fields().iter().enumerate() {
            if !matches!(field.kind, FieldKind::Source) {
                continue;
            }
            let Some(id) = values.source(i) else { continue };
            let key = SourceId::from_raw(id);
            if key == owner {
                return Err(Refusal::Invalid(Message::filter_use_own_sound(
                    &(self.source_name(owner)?),
                    field.label.to_lowercase(),
                )));
            }
            let source = self.collection.source(key).ok_or_else(|| {
                Refusal::NotFound(Message::filter_there_source(
                    &id,
                    field.label.to_lowercase(),
                ))
            })?;
            if !SourceKind::of(&source.type_id).is_some_and(SourceKind::is_audio) {
                return Err(Refusal::Invalid(
                    Message::filter_has_picture_only_sound_source(
                        &source.name,
                        field.label.to_lowercase(),
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Adds an enabled filter at the end of a source's chain (one undo step).
    pub(super) fn add_filter(
        &mut self,
        source: SourceId,
        type_id: &str,
        settings: &BTreeMap<String, serde_json::Value>,
    ) -> Result<FilterId, Refusal> {
        let name = self.source_name(source)?;
        let ty = AnyFilter::find(type_id).ok_or_else(|| {
            Refusal::Invalid(Message::filter_there_filter_type(format!("{:?}", type_id)))
        })?;
        let has_sound = self
            .collection
            .source(source)
            .and_then(|s| SourceKind::of(&s.type_id))
            .is_some_and(SourceKind::is_audio);
        // A source with a picture takes video filters, one with only sound takes audio
        // filters (ADR-0082); the wrong domain is refused in both directions.
        if has_sound != ty.is_audio() {
            return Err(Refusal::Invalid(if has_sound {
                Message::filter_sound_only_video_filter(&name, ty.name())
            } else {
                Message::filter_picture_audio_filter(&name, ty.name())
            }));
        }
        let values = Values::from_pairs(&ty, pairs(ty, settings)?).map_err(|e| invalid(&e))?;
        self.check_key_sources(source, &ty, &values)?;
        self.check_pointer_source(source, &ty.type_id(), ty.name())?;
        self.check_one_mover(source, &ty.type_id())?;
        let (id, undo) = self
            .collection
            .add_filter(source, ty.type_id(), filter_settings(&ty, &values))
            .map_err(|e| Refusal::of(&e))?;
        // A pointer filter goes in its part of the chain (ADR-0165 decision 3,
        // ADR-0202 decision 4c); any other filter stays at the end.
        let mut records = vec![undo];
        let ordered = if super::pointer_chain::is_pointer(&ty.type_id()) {
            self.pointer_filters_first(source, &mut records)
        } else {
            Ok(())
        };
        if let Err(e) = ordered {
            self.roll_back(records);
            return Err(e);
        }
        self.edits
            .history
            .record(EditKind::Filter, &name, 0, records);
        Ok(id)
    }

    /// Applies a built-in look (ADR-0075) to a source and its item on the studio's
    /// canvas as one undo step: the item's style when the look has one, and each filter
    /// of the look replacing the source's filter of that type (set enabled with the
    /// look's values) or added at the end of the chain. `Ok(false)` when nothing
    /// changes.
    pub(super) fn apply_look(
        &mut self,
        source: SourceId,
        item: Option<ItemId>,
        look: &str,
    ) -> Result<bool, Refusal> {
        let look = rbs_scene::look::find(look)
            .ok_or_else(|| Refusal::NotFound(Message::filter_there_look(format!("{:?}", look))))?;
        let name = self.source_name(source)?;
        let has_picture = self
            .collection
            .source(source)
            .and_then(|s| SourceKind::of(&s.type_id))
            .is_none_or(|k| !k.is_audio());
        if !has_picture {
            return Err(Refusal::Invalid(Message::filter_has_picture_change(&name)));
        }
        // Everything is checked before anything is changed, the named placement too
        // (ADR-0189), even for a look without a style.
        if item.is_some() {
            self.placement(source, item)?;
        }
        let mut filters = Vec::new();
        for f in &look.filters {
            let ty = rbs_filters::registry().find(f.type_id).ok_or_else(|| {
                Refusal::Invalid(Message::filter_there_filter_type(format!(
                    "{:?}",
                    f.type_id
                )))
            })?;
            let values = filter_values(ty, &f.settings).map_err(|e| invalid(&e))?;
            filters.push((ty, filter_settings(ty, &values)));
        }
        let mut records = Vec::new();
        let result = self.apply_look_steps(source, item, &look, filters, &mut records);
        match result {
            Ok(()) if records.is_empty() => Ok(false),
            Ok(()) => {
                self.edits.history.record(EditKind::Look, &name, 0, records);
                Ok(true)
            }
            Err(e) => {
                self.roll_back(records);
                Err(e)
            }
        }
    }

    fn apply_look_steps(
        &mut self,
        source: SourceId,
        item: Option<ItemId>,
        look: &rbs_scene::look::Look,
        filters: Vec<(&'static dyn FilterType, Settings)>,
        records: &mut Vec<rbs_scene::Undo>,
    ) -> Result<(), Refusal> {
        if let Some(style) = look.style {
            let (_, item) = self.placement(source, item)?;
            let (item_id, mut layout) = (item.id, self.shown_layout(item));
            let own = item
                .overrides
                .contains_key(&self.canvas)
                .then_some(self.canvas);
            if layout.style != style {
                layout.style = style;
                let undo = self
                    .save_live_layout(item_id, own, layout)
                    .map_err(|e| Refusal::of(&e))?;
                records.push(undo);
            }
        }
        for (ty, settings) in filters {
            let existing = self.collection.source(source).and_then(|s| {
                s.filters
                    .iter()
                    .find(|f| f.type_id == ty.type_id())
                    .map(|f| (f.id, f.enabled, f.settings.clone()))
            });
            match existing {
                Some((id, enabled, old)) => {
                    if old != settings {
                        let undo = self
                            .collection
                            .set_filter_settings(source, id, settings)
                            .map_err(|e| Refusal::of(&e))?;
                        records.push(undo);
                    }
                    if !enabled {
                        let undo = self
                            .collection
                            .set_filter_enabled(source, id, true)
                            .map_err(|e| Refusal::of(&e))?;
                        records.push(undo);
                    }
                }
                None => {
                    let (_, undo) = self
                        .collection
                        .add_filter(source, ty.type_id(), settings)
                        .map_err(|e| Refusal::of(&e))?;
                    records.push(undo);
                }
            }
        }
        Ok(())
    }

    /// Adds the voice chain to a sound source as one undo step (ADR-0130 decision 10):
    /// noise suppression, the equaliser with its low cut on, the compressor and the
    /// limiter, each at its defaults otherwise. A filter of one of those types that the
    /// source already has is kept where it is and turned on with the chain's values, as
    /// a look does (ADR-0075); the others are added at the end in that order.
    /// `Ok(false)` when nothing changes.
    pub(super) fn add_voice_chain(&mut self, source: SourceId) -> Result<bool, Refusal> {
        use rbs_audio_filters::{compressor, equaliser, limiter, noise};
        let name = self.source_name(source)?;
        let has_sound = self
            .collection
            .source(source)
            .and_then(|s| SourceKind::of(&s.type_id))
            .is_some_and(SourceKind::is_audio);
        if !has_sound {
            return Err(Refusal::Invalid(
                Message::filter_has_picture_voice_chain_sound(&name),
            ));
        }
        let chain: [(&str, &[(&str, Value)]); 4] = [
            (noise::NOISE_SUPPRESSION, &[]),
            (equaliser::EQUALISER, &[("low_cut", Value::Toggle(true))]),
            (compressor::COMPRESSOR, &[]),
            (limiter::LIMITER, &[]),
        ];
        // Everything is checked before anything is changed.
        let mut filters = Vec::new();
        for (type_id, pairs) in chain {
            let ty = AnyFilter::find(type_id).ok_or_else(|| {
                Refusal::Invalid(Message::filter_there_filter_type(format!("{:?}", type_id)))
            })?;
            let values = Values::from_pairs(&ty, pairs.iter().copied()).map_err(|e| invalid(&e))?;
            filters.push((ty, filter_settings(&ty, &values)));
        }
        let mut records = Vec::new();
        let mut step =
            |host: &mut Self, ty: AnyFilter, settings: Settings| -> Result<(), Refusal> {
                let existing = host.collection.source(source).and_then(|s| {
                    s.filters
                        .iter()
                        .find(|f| f.type_id == ty.type_id())
                        .map(|f| (f.id, f.enabled, f.settings.clone()))
                });
                match existing {
                    Some((id, enabled, old)) => {
                        if old != settings {
                            records.push(
                                host.collection
                                    .set_filter_settings(source, id, settings)
                                    .map_err(|e| Refusal::of(&e))?,
                            );
                        }
                        if !enabled {
                            records.push(
                                host.collection
                                    .set_filter_enabled(source, id, true)
                                    .map_err(|e| Refusal::of(&e))?,
                            );
                        }
                    }
                    None => {
                        let (_, undo) = host
                            .collection
                            .add_filter(source, ty.type_id(), settings)
                            .map_err(|e| Refusal::of(&e))?;
                        records.push(undo);
                    }
                }
                Ok(())
            };
        let mut result = Ok(());
        for (ty, settings) in filters {
            result = step(self, ty, settings);
            if result.is_err() {
                break;
            }
        }
        match result {
            Ok(()) if records.is_empty() => Ok(false),
            Ok(()) => {
                self.edits
                    .history
                    .record(EditKind::Filter, &name, 0, records);
                Ok(true)
            }
            Err(e) => {
                self.roll_back(records);
                Err(e)
            }
        }
    }

    /// Removes a filter (one undo step).
    pub(super) fn remove_filter(&mut self, filter: FilterId) -> Result<(), Refusal> {
        let (source, _) = self.filter_owner(filter)?;
        let name = self.source_name(source)?;
        let undo = self
            .collection
            .remove_filter(source, filter)
            .map_err(|e| Refusal::of(&e))?;
        self.edits
            .history
            .record(EditKind::Filter, &name, 0, vec![undo]);
        Ok(())
    }

    /// Moves a filter to `index` in its chain; `Ok(false)` when it is there already.
    pub(super) fn move_filter(&mut self, filter: FilterId, index: usize) -> Result<bool, Refusal> {
        let (source, _) = self.filter_owner(filter)?;
        let name = self.source_name(source)?;
        let chain = &self
            .collection
            .source(source)
            .map(|s| s.filters.clone())
            .unwrap_or_default();
        if index >= chain.len() {
            return Err(Refusal::Invalid(
                Message::filter_chain_has_filters_position_past(chain.len(), index),
            ));
        }
        // Each filter stays in its part of the chain (ADR-0165 decision 3, ADR-0202).
        use super::pointer_chain::{Part, clamp_move, part_of};
        let part = chain
            .iter()
            .find(|f| f.id == filter)
            .map_or(Part::Other, |f| part_of(&f.type_id));
        let count = |p: Part| {
            chain
                .iter()
                .filter(|f| f.id != filter && part_of(&f.type_id) == p)
                .count()
        };
        let asked = index;
        let index = clamp_move(
            part,
            index,
            count(Part::Draw),
            count(Part::Move),
            chain.len(),
        );
        if index != asked && chain.get(index).is_some_and(|f| f.id == filter) {
            return Err(Refusal::Invalid(
                match part {
                    Part::Draw => Message::filter_pointer_filters_stay_before_other(),
                    Part::Move => Message::filter_pointer_zoom_stays_after_other(),
                    Part::Other => Message::filter_filter_stays_after_pointer_filters(),
                }
                .to_owned(),
            ));
        }
        if chain.get(index).is_some_and(|f| f.id == filter) {
            return Ok(false);
        }
        let undo = self
            .collection
            .move_filter(source, filter, index)
            .map_err(|e| Refusal::of(&e))?;
        self.edits
            .history
            .record(EditKind::Filter, &name, 0, vec![undo]);
        Ok(true)
    }

    /// Turns a filter on or off; `Ok(false)` when it already is.
    pub(super) fn set_filter_enabled(
        &mut self,
        filter: FilterId,
        enabled: bool,
    ) -> Result<bool, Refusal> {
        let (source, f) = self.filter_owner(filter)?;
        if f.enabled == enabled {
            return Ok(false);
        }
        let name = self.source_name(source)?;
        let undo = self
            .collection
            .set_filter_enabled(source, filter, enabled)
            .map_err(|e| Refusal::of(&e))?;
        self.edits
            .history
            .record(EditKind::Filter, &name, 0, vec![undo]);
        Ok(true)
    }

    /// Patches a filter's settings on top of the values on air (ADR-0062 decision 8):
    /// refused only for what the patch sends; the full set is written. `Ok(false)` when
    /// nothing changes and the stored settings needed no repair.
    pub(super) fn patch_filter(
        &mut self,
        filter: FilterId,
        patch: &BTreeMap<String, serde_json::Value>,
    ) -> Result<bool, Refusal> {
        let (_, f) = self.filter_owner(filter)?;
        let ty = AnyFilter::find(f.type_id.as_str()).ok_or_else(|| {
            Refusal::Invalid(Message::filter_version_has_filter_type_only(format!(
                "{:?}",
                f.type_id.as_str()
            )))
        })?;
        let (on_air, _) = filter_values_lenient(&ty, &f.effective_settings());
        let pairs = pairs(ty, patch)?;
        // A live toggle is flipped with `filter.flip_live`, never patched (ADR-0202).
        if let Some(field) = ty
            .fields()
            .iter()
            .find(|field| field.live && pairs.iter().any(|(key, _)| *key == field.key))
        {
            return Err(Refusal::Invalid(
                Message::filter_live_setting_use_filter_flip(&*field.label),
            ));
        }
        let values = on_air.with(&ty, pairs).map_err(|e| invalid(&e))?;
        self.set_filter_values(filter, values)
    }

    /// Writes a filter's full validated values (a slider release, a typed value, Reset
    /// to defaults); one undo step. `Ok(false)` when the values on air already are
    /// these and the stored settings need no repair.
    pub(super) fn set_filter_values(
        &mut self,
        filter: FilterId,
        values: Values,
    ) -> Result<bool, Refusal> {
        let (source, f) = self.filter_owner(filter)?;
        let ty = AnyFilter::find(f.type_id.as_str())
            .ok_or_else(|| Refusal::Invalid(Message::filter_filter_available_version()))?;
        self.check_key_sources(source, &ty, &values)?;
        let (on_air, adjusted) = filter_values_lenient(&ty, &f.effective_settings());
        // Live toggles keep their current values: a full write never changes them
        // (ADR-0202 decision 5).
        let values = keep_live(&ty, values, &on_air)?;
        let settings = filter_settings(&ty, &values);
        if on_air == values && adjusted.is_empty() && settings == f.settings {
            return Ok(false);
        }
        let name = self.source_name(source)?;
        let undo = self
            .collection
            .set_filter_settings(source, filter, settings)
            .map_err(|e| Refusal::of(&e))?;
        self.edits
            .history
            .record(EditKind::Filter, &name, 0, vec![undo]);
        Ok(true)
    }

    /// Sets or flips a live toggle of a filter (ADR-0202 decision 5): not an undo step,
    /// saved with the collection. `Ok(false)` when it already has that value.
    pub(super) fn flip_filter_live(
        &mut self,
        filter: FilterId,
        key: &str,
        value: Option<bool>,
    ) -> Result<bool, Refusal> {
        let (source, f) = self.filter_owner(filter)?;
        let ty = AnyFilter::find(f.type_id.as_str())
            .ok_or_else(|| Refusal::Invalid(Message::filter_filter_available_version()))?;
        let index = ty
            .fields()
            .iter()
            .position(|field| field.key == key && field.live)
            .ok_or_else(|| {
                Refusal::Invalid(Message::filter_has_live_setting(
                    ty.name(),
                    format!("{:?}", key),
                ))
            })?;
        let (on_air, _) = filter_values_lenient(&ty, &f.effective_settings());
        let now = on_air.toggle(index);
        let wanted = value.unwrap_or(!now);
        if wanted == now {
            return Ok(false);
        }
        // The record is dropped: a live value is no step of the shared undo stack.
        self.collection
            .set_filter_live(source, filter, key, wanted)
            .map_err(|e| Refusal::of(&e))?;
        Ok(true)
    }

    /// Sets the sync offset of a source's sound in milliseconds: a live control, not
    /// an undo step (ADR-0062 decision 10), sent to the running input at once, and
    /// remembered with the source's audio device (ADR-0126 decision 9). `Ok(false)`
    /// when it already is.
    pub(super) fn set_source_sync_offset(
        &mut self,
        source: SourceId,
        offset_ms: i32,
    ) -> Result<bool, Refusal> {
        let s = self
            .collection
            .source(source)
            .ok_or_else(|| Refusal::NotFound(Message::sync_there_source(source.get())))?;
        let sound = SourceKind::of(&s.type_id).is_some_and(SourceKind::is_audio);
        if !sound {
            return Err(Refusal::Invalid(Message::filter_has_sound_delay(&s.name)));
        }
        if s.audio.sync_offset_ms == offset_ms {
            return Ok(false);
        }
        self.collection
            .set_source_sync_offset(source, offset_ms)
            .map_err(|e| Refusal::of(&e))?;
        self.studio
            .set_audio_offset(source, i64::from(offset_ms) * 1_000_000);
        // Every call is a committed value (the row sends on field commit or release,
        // never per drag step), so the device remembers it (ADR-0126 decision 9).
        self.remember_device_offset(source, offset_ms);
        Ok(true)
    }
}

#[cfg(test)]
mod missing_type_tests {
    use super::*;
    use rbs_scene::model::SettingValue;

    /// A filter whose type nobody registered (a plugin was removed) is listed with its
    /// stored settings as they are and no values (ADR-0162 decision 5).
    #[test]
    fn an_unregistered_filter_type_is_shown_with_its_stored_settings() {
        let id = "com.example.plugin.fx";
        assert!(AnyFilter::find(id).is_none());
        let stored: Settings = [
            ("amount".to_owned(), SettingValue::Float(0.5)),
            ("tint".to_owned(), SettingValue::Text("#ff8800".to_owned())),
        ]
        .into_iter()
        .collect();
        let row = FilterRow {
            id: FilterId::from_raw(7),
            type_id: id.to_owned(),
            name: "Plugin fx".to_owned(),
            enabled: true,
            values: None,
            stored: stored.clone(),
            meter: None,
            latency_ns: 0,
        };
        assert!(row.any().is_none());
        let info = api_row(&row);
        assert_eq!(info.type_id, id);
        assert_eq!(info.settings.len(), 2);
        assert_eq!(info.settings["amount"], serde_json::json!(0.5));
        assert_eq!(info.settings["tint"], serde_json::json!("#ff8800"));
    }

    /// A type that needs a person mask (Background removal, ADR-0179).
    struct Mask(Vec<rbs_filters::Pass>);

    impl FilterType for Mask {
        fn type_id(&self) -> rbs_graph::node::NodeTypeId {
            rbs_graph::node::NodeTypeId::new_static("com.example.mask")
        }
        fn name(&self) -> &str {
            "Mask"
        }
        fn fields(&self) -> &[rbs_filters::Field] {
            &[]
        }
        fn passes(&self) -> &[rbs_filters::Pass] {
            &self.0
        }
        fn uniforms(&self, _: &Values, _: [u32; 2], _: &mut [rbs_filters::Uniforms]) {}
        fn needs(&self) -> rbs_filters::Needs {
            rbs_filters::Needs::PERSON_MASK
        }
    }

    /// `filter.types` lists a person mask type exactly when the host serves a person
    /// mask, as the app's Add filter does (regression: it left Background removal out
    /// while `filter.add` accepted it).
    #[test]
    fn filter_types_lists_a_person_mask_type_only_when_served() {
        use rbs_filters::Needs;
        let mut registry = rbs_filters::FilterRegistry::with_builtins();
        assert!(
            registry
                .register(Arc::new(Mask(vec![rbs_filters::Pass {
                    shader: std::borrow::Cow::Borrowed(
                        "@fragment fn fs_main(in: FilterIn) -> @location(0) vec4<f32> \
                 { return sample_linear(in.uv); }",
                    ),
                    target: rbs_filters::Scale::Full,
                    source: rbs_filters::PassSource::Input,
                }])))
                .is_ok()
        );
        let registry: &'static _ = Box::leak(Box::new(registry));
        let graph = rbs_audio::AudioGraphConfig::default();
        let setup = DspSetup::new(graph.format, graph.block_frames);
        let listed = |serves| {
            api_types_in(registry, FilterDomains::Video, setup, serves)
                .types
                .iter()
                .any(|t| t.type_id == "com.example.mask")
        };
        assert!(!listed(Needs::NONE));
        assert!(!listed(Needs::POINTER));
        assert!(listed(Needs::PERSON_MASK));
        assert!(listed(Needs::POINTER.with(Needs::PERSON_MASK)));
    }
}
