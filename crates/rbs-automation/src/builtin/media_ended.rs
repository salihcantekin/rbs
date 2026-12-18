//! `org.rbs.trigger.media-ended`: a media file or a slide show reached its end
//! (ADR-0200 decision 13, the later media-ended trigger). It reads the `media.state`
//! topic (protocol 1.163): a source with Loop on never ends, so it never fires.
//! The end holds the last picture, so a firing skipped for a passing reason (the
//! manual hold after a scene put on air by hand, a cooldown, a run still going) tries
//! again each second while the source stays ended.

use std::time::Duration;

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

/// A skipped firing tries again after this long while the source stays ended.
const RETRY_MS: u64 = 1_000;

struct Compiled {
    source: u32,
    /// After a skip for a passing reason: when to try again.
    retry_at: Option<Timestamp>,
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
        Ok(Box::new(Compiled {
            source,
            retry_at: None,
        }))
    }
}

impl Trigger for Compiled {
    fn needs(&self) -> Needs {
        Needs {
            events: true,
            ..Needs::default()
        }
    }

    fn fire(&mut self, cx: &Context<'_>, signal: Signal<'_>) -> bool {
        let ended = cx.studio.media_ended.contains(&self.source);
        if !ended {
            // Played again, left the air or deleted: the old end is gone.
            self.retry_at = None;
        }
        match signal {
            Signal::Changes(changes)
                if changes.iter().any(|c| {
                    *c == Change::MediaEnded {
                        source: self.source,
                    }
                }) =>
            {
                self.retry_at = None;
                true
            }
            _ => match self.retry_at {
                Some(at) if ended && cx.at.now >= at => {
                    self.retry_at = None;
                    true
                }
                _ => false,
            },
        }
    }

    fn skipped(&mut self, cx: &Context<'_>) {
        if cx.studio.media_ended.contains(&self.source) {
            self.retry_at = Some(cx.at.now + Duration::from_millis(RETRY_MS));
        }
    }

    fn deadline(&self, _cx: &Context<'_>) -> Option<Timestamp> {
        self.retry_at
    }

    fn refs(&self) -> Refs {
        Refs {
            sources: vec![self.source],
            ..Refs::default()
        }
    }
}
