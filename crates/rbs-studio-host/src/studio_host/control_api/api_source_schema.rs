//! `source.types` and `source.field_options` (protocol 1.130, ADR-0213 decision 8):
//! each installed source type with its settings schema, and the values a running
//! studio suggests for a field. Read on request only; nothing is cached or polled.

use rbs_api::request::{
    FieldOptionList, FieldOptionsParams, SettingField, SettingOption, SourceSchemaCommand,
    SourceTypeInfo, SourceTypeList,
};
use rbs_sources::schema as source_schema;

use super::*;

impl Host {
    pub(super) fn answer_source_schema(
        &mut self,
        command: SourceSchemaCommand,
    ) -> Result<Response, ApiError> {
        match command {
            SourceSchemaCommand::Types => {
                // The add-source kinds, and the guest type, which is not one of them
                // but a type a scene can hold when installed (`guest.source.add`); in
                // registry order (ADR-0221 decision 5).
                let addable = |t: &rbs_sources::SourceType| {
                    self.kinds.iter().any(|k| k.type_id() == t.id)
                        || (t.id.as_str() == rbs_sources::types::GUEST_SOURCE
                            && self.installed.contains(&t.id))
                };
                Ok(Response::SourceTypes(SourceTypeList {
                    types: rbs_sources::type_registry::registry()
                        .types()
                        .filter(|t| addable(t))
                        .map(source_type)
                        .collect(),
                }))
            }
            SourceSchemaCommand::FieldOptions(p) => self.field_options(&p),
        }
    }

    fn field_options(&mut self, p: &FieldOptionsParams) -> Result<Response, ApiError> {
        let invalid = |m: &str| ApiError::new(ErrorKind::InvalidParams, m);
        let type_id = NodeTypeId::new(p.type_id.as_str());
        if !self.kinds.iter().any(|k| k.type_id() == type_id) {
            return Err(invalid("this server has no source type of that id"));
        }
        let list = source_schema::schema(&type_id)
            .and_then(|fields| fields.iter().find(|f| f.key == p.key))
            .and_then(|f| f.suggest)
            .ok_or_else(|| invalid("this setting has no suggested values"))?;
        let options = match list {
            source_schema::SUGGEST_FONTS => match self.studio.text_fonts(&self.adapters.sources) {
                rbs_record::TextFonts::Ready(families) => families
                    .iter()
                    .map(|f| option(f.clone(), f.clone()))
                    .collect(),
                rbs_record::TextFonts::NotReady => {
                    self.texts.fonts_wanted = true;
                    return Err(ApiError::new(
                        ErrorKind::NotReady,
                        "the font list is being read; ask again shortly",
                    ));
                }
                rbs_record::TextFonts::Unavailable => Vec::new(),
            },
            _ => {
                let target = p
                    .target
                    .as_deref()
                    .ok_or_else(|| invalid("a camera list needs \"target\""))?;
                let modes = self
                    .adapters
                    .sources
                    .targets(&type_id)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|t| t.target == target)
                    .map(|t| t.modes)
                    .ok_or_else(|| {
                        ApiError::new(ErrorKind::NotFound, "no camera lists that target")
                    })?;
                if list == source_schema::SUGGEST_CAMERA_MODES {
                    camera_modes(&modes)
                } else {
                    let size = p.width.zip(p.height);
                    camera_rates(&modes, size)
                }
            }
        };
        Ok(Response::FieldOptions(FieldOptionList { options }))
    }
}

fn option(key: String, label: String) -> SettingOption {
    SettingOption { key, label }
}

/// Each size once, largest area first.
fn camera_modes(modes: &[rbs_sources::SourceMode]) -> Vec<SettingOption> {
    let mut sizes: Vec<(u32, u32)> = modes.iter().map(|m| (m.width, m.height)).collect();
    sizes.sort_by(|a, b| {
        (u64::from(b.0) * u64::from(b.1))
            .cmp(&(u64::from(a.0) * u64::from(a.1)))
            .then(b.0.cmp(&a.0))
    });
    sizes.dedup();
    sizes
        .into_iter()
        .map(|(w, h)| option(format!("{w}x{h}"), format!("{w} × {h}")))
        .collect()
}

/// The standard rates a mode offers (of `size` when given), lowest first.
fn camera_rates(modes: &[rbs_sources::SourceMode], size: Option<(u32, u32)>) -> Vec<SettingOption> {
    source_schema::STANDARD_RATES
        .into_iter()
        .filter(|r| {
            modes.iter().any(|m| {
                size.is_none_or(|s| s == (m.width, m.height)) && (m.min_fps..=m.max_fps).contains(r)
            })
        })
        .map(|r| option(r.to_string(), format!("{r} fps")))
        .collect()
}

/// A source type as `source.types` lists it, from its registry record (ADR-0221).
fn source_type(t: &rbs_sources::SourceType) -> SourceTypeInfo {
    let schema = t.schema;
    SourceTypeInfo {
        type_id: t.id.as_str().to_owned(),
        kind: api::SourceKind::of_type_id(t.id.as_str()),
        name: t.name.to_string(),
        category: t.category.to_string(),
        fields: schema
            .fields
            .iter()
            .map(|f| SettingField {
                option: f.option,
                pair: f.pair.map(str::to_owned),
                suggest: f.suggest.map(str::to_owned),
                ..rbs_automation::describe::setting_field(f)
            })
            .collect(),
        outside: schema.outside.iter().map(|k| (*k).to_owned()).collect(),
        rules: schema.rules.iter().map(|r| (*r).to_owned()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(width: u32, height: u32, min_fps: u32, max_fps: u32) -> rbs_sources::SourceMode {
        rbs_sources::SourceMode {
            width,
            height,
            min_fps,
            max_fps,
        }
    }

    #[test]
    fn camera_lists_count_each_size_once_and_keep_to_the_modes() {
        let modes = [
            mode(1280, 720, 5, 60),
            mode(1920, 1080, 30, 30),
            mode(1280, 720, 5, 30),
        ];
        let keys = |o: Vec<SettingOption>| o.into_iter().map(|o| o.key).collect::<Vec<_>>();
        assert_eq!(keys(camera_modes(&modes)), ["1920x1080", "1280x720"]);
        assert_eq!(keys(camera_rates(&modes, Some((1920, 1080)))), ["30"]);
        assert_eq!(
            keys(camera_rates(&modes, None)),
            ["5", "10", "15", "20", "24", "25", "30", "48", "50", "60"]
        );
    }

    #[test]
    fn every_kind_has_a_described_type() {
        use SourceKind as K;
        let every = [
            K::Screen,
            K::Window,
            K::Application,
            K::Camera,
            K::AudioInput,
            K::SystemAudio,
            K::ApplicationAudio,
            K::Image,
            K::Color,
            K::Media,
            K::Browser,
            K::Text,
            K::Slideshow,
            K::Guest,
        ];
        let row = |k: SourceKind| {
            let id = k.type_id();
            source_type(rbs_sources::source_type(&id).expect("registered"))
        };
        for kind in every {
            let t = row(kind);
            assert_eq!(
                t.name,
                kind.label(),
                "the record names it as the window does"
            );
            assert!(
                !t.fields.is_empty() || !t.outside.is_empty(),
                "{}",
                t.type_id
            );
        }
        let camera = row(SourceKind::Camera);
        let width = camera.fields.iter().find(|f| f.key == "width").unwrap();
        assert!(width.option);
        assert_eq!(width.pair.as_deref(), Some("height"));
        assert_eq!(width.suggest.as_deref(), Some("camera_modes"));
        assert_eq!(camera.outside, ["adapter", "target"]);
        let text = row(SourceKind::Text);
        assert!(text.fields.iter().any(|f| f.key == "font" && f.option));
        assert!(text.fields.iter().any(|f| f.key == "text" && !f.option));
        assert!(!text.rules.is_empty());
    }
}
