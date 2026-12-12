//! Transitions in a scene collection document: the collection's transition and a
//! scene's override (ADR-0128, ADR-0135), with the kept ids of kinds that are not
//! installed (ADR-0221 decisions 9 and 10).

use super::*;

/// The collection transition in the document (ADR-0128). Each part is omitted while
/// it holds its default.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct TransitionDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    /// The kind outside studio mode (format 27, ADR-0153); absent: Move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    direct: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fade: Option<FadeDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    swipe: Option<SwipeDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slide: Option<SwipeDoc>,
    /// Stinger's settings (format 21, ADR-0140).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stinger: Option<StingerDoc>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StingerDoc {
    /// The media-file source's id; absent: none chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<u32>,
    /// The user's cut point; absent: the found point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cut_ms: Option<u32>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FadeDoc {
    duration_ms: u32,
    easing: GlideEasingDoc,
    /// `"#rrggbb"`; absent: a crossfade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    via: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SwipeDoc {
    duration_ms: u32,
    easing: GlideEasingDoc,
    direction: String,
}

fn rgb_text(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn rgb_parse(t: &str) -> Result<[u8; 3], BodyError> {
    let hex = t
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.is_ascii())
        .ok_or_else(|| BodyError::Value(format!("`{t}` is not a colour of the form #rrggbb")))?;
    let byte = |i: usize| {
        u8::from_str_radix(&hex[i..i + 2], 16)
            .map_err(|_| BodyError::Value(format!("`{t}` is not a colour of the form #rrggbb")))
    };
    Ok([byte(0)?, byte(2)?, byte(4)?])
}

impl From<CollectionTransition> for TransitionDoc {
    fn from(t: CollectionTransition) -> Self {
        let d = CollectionTransition::default();
        let swipe = |s: SwipeSettings| SwipeDoc {
            duration_ms: s.duration_ms,
            easing: s.easing.into(),
            direction: s.direction.as_str().to_owned(),
        };
        Self {
            kind: (t.kind != d.kind).then(|| t.kind.as_str().to_owned()),
            direct: (t.direct != d.direct).then(|| t.direct.as_str().to_owned()),
            fade: (t.fade != d.fade).then(|| FadeDoc {
                duration_ms: t.fade.duration_ms,
                easing: t.fade.easing.into(),
                via: t.fade.via.map(rgb_text),
            }),
            swipe: (t.swipe != d.swipe).then(|| swipe(t.swipe)),
            slide: (t.slide != d.slide).then(|| swipe(t.slide)),
            stinger: (t.stinger != d.stinger).then(|| StingerDoc {
                source: t.stinger.source.map(SourceId::get),
                cut_ms: t.stinger.cut_ms,
            }),
        }
    }
}

/// A stored transition kind: a built-in, or the Cut stand-in and the kept id of a kind
/// that is not installed (a plugin was removed; ADR-0162 decision 5, ADR-0221
/// decision 9). Only an empty value is refused.
fn stored_kind(text: &str, slot: &str) -> Result<(TransitionKind, Option<String>), BodyError> {
    if let Some(kind) = TransitionKind::parse(text) {
        return Ok((kind, None));
    }
    if text.trim().is_empty() {
        return Err(BodyError::Value(format!("{slot}: empty transition kind")));
    }
    rbs_core::warn!(
        rbs_core::log::Area::UserData,
        "{slot}: transition kind `{text}` is not installed; it plays as Cut"
    );
    Ok((TransitionKind::Cut, Some(text.to_owned())))
}

impl TransitionDoc {
    /// The document form of `t`, a kind that is not installed written back by its
    /// kept id (ADR-0221 decision 10).
    pub(super) fn write(t: CollectionTransition, missing: &MissingTransitions) -> Self {
        let mut doc = Self::from(t);
        if missing.kind.is_some() {
            doc.kind.clone_from(&missing.kind);
        }
        if missing.direct.is_some() {
            doc.direct.clone_from(&missing.direct);
        }
        doc
    }

    /// The collection transition and the ids of its kinds that are not installed.
    pub(super) fn read(mut self) -> Result<(CollectionTransition, MissingTransitions), BodyError> {
        let mut missing = MissingTransitions::default();
        let (kind, direct) = (self.kind.take(), self.direct.take());
        let mut t = CollectionTransition::try_from(self)?;
        if let Some(kind) = kind {
            (t.kind, missing.kind) = stored_kind(&kind, "transition")?;
        }
        if let Some(kind) = direct {
            (t.direct, missing.direct) = stored_kind(&kind, "transition direct")?;
        }
        Ok((t, missing))
    }
}

impl TryFrom<TransitionDoc> for CollectionTransition {
    type Error = BodyError;

    /// The settings other than the two kinds.
    fn try_from(doc: TransitionDoc) -> Result<Self, BodyError> {
        // The kinds are read by `TransitionDoc::read`, which keeps one that is not
        // installed (ADR-0221 decision 9).
        let mut t = CollectionTransition::default();
        if let Some(f) = doc.fade {
            t.fade = FadeSettings {
                duration_ms: f.duration_ms,
                easing: f.easing.into(),
                via: f.via.as_deref().map(rgb_parse).transpose()?,
            };
        }
        let swipe = |s: SwipeDoc| -> Result<SwipeSettings, BodyError> {
            Ok(SwipeSettings {
                duration_ms: s.duration_ms,
                easing: s.easing.into(),
                direction: SwipeDirection::parse(&s.direction).ok_or_else(|| {
                    BodyError::Value(format!("unknown direction `{}`", s.direction))
                })?,
            })
        };
        if let Some(s) = doc.swipe {
            t.swipe = swipe(s)?;
        }
        if let Some(s) = doc.slide {
            t.slide = swipe(s)?;
        }
        if let Some(s) = doc.stinger {
            t.stinger = StingerSettings {
                source: s.source.map(SourceId::from_raw),
                cut_ms: s.cut_ms,
            };
        }
        Ok(t)
    }
}

/// A scene's transition override in the document (ADR-0135 decision 9).
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct SceneTransitionDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u32>,
}

impl SceneTransitionDoc {
    /// The document form of `t`, a kind that is not installed written by its kept id.
    pub(super) fn write(t: SceneTransition, missing: &Option<String>) -> Self {
        Self {
            kind: missing
                .clone()
                .or_else(|| t.kind.map(|k| k.as_str().to_owned())),
            duration_ms: t.duration_ms,
        }
    }

    /// The override and, for a kind that is not installed, its kept id (ADR-0221
    /// decision 9).
    pub(super) fn transition(
        self,
        scene: &str,
    ) -> Result<(Option<SceneTransition>, Option<String>), BodyError> {
        let (kind, missing) = match self.kind {
            Some(k) => {
                let (kind, missing) = stored_kind(&k, &format!("scene {scene:?}"))?;
                (Some(kind), missing)
            }
            None => (None, None),
        };
        let t = SceneTransition {
            kind,
            duration_ms: self.duration_ms,
        };
        if !t.is_valid() {
            return Err(BodyError::Value(format!(
                "scene {scene:?}: transition duration above {MAX_GLIDE_MS} ms"
            )));
        }
        Ok((Some(t).filter(|t| !t.is_empty()), missing))
    }
}
