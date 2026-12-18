//! `org.rbs.trigger.media-ended`: a media file or a slide show reached its end
//! (ADR-0200 decision 13, the later media-ended trigger). It reads the `media.state`
//! topic (protocol 1.157): a source with Loop on never ends, so it never fires.

use rbs_core::time::Timestamp;
use rbs_params::doc::{DocField, DocKind, DocValues};

use crate::error::SettingsError;
use crate::registry::{Context, Needs, Refs, Signal, Trigger, TriggerType};
use crate::state::Change;

/// The media-ended trigger type.
#[derive(Debug, Clone, Copy)]
pub struct MediaEnded;

const FIELDS: &[DocField] = &[DocField::new("source", "Source", DocKind::source())
    .required()
    .with_help("A media file or slide show. Fires when it plays to its end with Loop off.")];

struct Compiled {
    source: u32,
}

impl TriggerType for MediaEnded {
    fn id(&self) -> &'static str {
        super::MEDIA_ENDED
    }

    fn name(&self) -> &'static str {
        "Media ended"
    }

    fn fields(&self) -> &'static [DocField] {
        FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Trigger>, SettingsError> {
        let source = values.id("source").ok_or(SettingsError::Missing {
            field: "source",
            ask: "choose a media file or slide show",
        })?;
        Ok(Box::new(Compiled { source }))
    }
}

impl Trigger for Compiled {
    fn needs(&self) -> Needs {
        Needs {
            events: true,
            ..Needs::default()
        }
    }

    fn fire(&mut self, _cx: &Context<'_>, signal: Signal<'_>) -> bool {
        match signal {
            Signal::Changes(changes) => changes.iter().any(|c| {
                *c == Change::MediaEnded {
                    source: self.source,
                }
            }),
            _ => false,
        }
    }

    fn deadline(&self, _cx: &Context<'_>) -> Option<Timestamp> {
        None
    }

    fn refs(&self) -> Refs {
        Refs {
            sources: vec![self.source],
            ..Refs::default()
        }
    }
}
