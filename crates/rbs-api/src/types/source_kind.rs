//! Built-in source classes exposed by the control API.

use serde::{Deserialize, Serialize};

/// A kind of source the user can add.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// A whole display.
    Screen,
    /// One window.
    Window,
    /// The windows of one application on one display, with its menus (protocol
    /// 1.128, ADR-0212). Offered only where the server can capture it (macOS);
    /// elsewhere `source.add` answers `failed`, and older servers `invalid_params`.
    Application,
    /// A camera or capture card.
    Camera,
    /// A microphone or line input.
    AudioInput,
    /// What the computer plays.
    SystemAudio,
    /// What one application plays.
    ApplicationAudio,
    /// A picture: a file or a built-in sample (protocol 1.34, ADR-0075).
    Image,
    /// A solid colour (protocol 1.34, ADR-0075).
    Color,
    /// A local media file (protocol TBD, ADR-0108).
    Media,
    /// A browser page from the helper process (protocol TBD, ADR-0109).
    Browser,
    /// A text drawn by the server's text renderer (protocol 1.75, ADR-0129).
    Text,
    /// The pictures of one folder shown one after another (protocol 1.102, ADR-0171).
    Slideshow,
    /// Picture and sound from another RBS's guest share (protocol 1.117, ADR-0139).
    /// Added with `guest.source.add`, not `source.add`.
    Guest,
    /// Picture and sound from an NDI sender on the local network (protocol 1.138, ADR-0229).
    /// Offered only when the user's NDI runtime is present on this computer.
    Ndi,
}

impl SourceKind {
    /// Every kind, in declaration order.
    pub const ALL: [SourceKind; 15] = [
        Self::Screen,
        Self::Window,
        Self::Application,
        Self::Camera,
        Self::AudioInput,
        Self::SystemAudio,
        Self::ApplicationAudio,
        Self::Image,
        Self::Color,
        Self::Media,
        Self::Browser,
        Self::Text,
        Self::Slideshow,
        Self::Guest,
        Self::Ndi,
    ];

    /// The stored type id of the kind (protocol 1.137, ADR-0221), the same string
    /// scene files and `source.types` use.
    pub const fn type_id(self) -> &'static str {
        match self {
            Self::Screen => "org.rbs.source.display",
            Self::Window => "org.rbs.source.window",
            Self::Application => "org.rbs.source.application",
            Self::Camera => "org.rbs.source.camera",
            Self::AudioInput => "org.rbs.source.audio-input",
            Self::SystemAudio => "org.rbs.source.audio-output",
            Self::ApplicationAudio => "org.rbs.source.application-audio",
            Self::Image => "org.rbs.source.image",
            Self::Color => "org.rbs.source.color",
            Self::Media => "org.rbs.source.media",
            Self::Browser => "org.rbs.source.browser",
            Self::Text => "org.rbs.source.text",
            Self::Slideshow => "org.rbs.source.slideshow",
            Self::Guest => "org.rbs.source.guest",
            Self::Ndi => "org.rbs.source.ndi",
        }
    }

    /// The kind of a type id; `None` for a type without a short name.
    pub fn of_type_id(type_id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.type_id() == type_id)
    }
}

/// Which type a request names with `kind` and `type_id` (protocol 1.137, ADR-0221
/// decision 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedType {
    /// A type with a short name.
    Kind(SourceKind),
    /// A type known only by its id.
    Id(String),
}

impl NamedType {
    /// Resolves the pair: one of them, or both naming the same type. The error is
    /// the English sentence of the `invalid_params` answer.
    pub fn of(kind: Option<SourceKind>, type_id: Option<&str>) -> Result<Self, &'static str> {
        match (kind, type_id) {
            (None, None) => Err("Give `kind` or `type_id`."),
            (Some(k), None) => Ok(Self::Kind(k)),
            (k, Some(id)) => match (k, SourceKind::of_type_id(id)) {
                (Some(k), Some(of)) if k == of => Ok(Self::Kind(k)),
                (Some(_), _) => Err("`kind` and `type_id` name different source types."),
                (None, Some(of)) => Ok(Self::Kind(of)),
                (None, None) => Ok(Self::Id(id.to_owned())),
            },
        }
    }

    /// The type id.
    pub fn type_id(&self) -> &str {
        match self {
            Self::Kind(k) => k.type_id(),
            Self::Id(id) => id,
        }
    }

    /// The short name, when there is one.
    pub fn kind(&self) -> Option<SourceKind> {
        match self {
            Self::Kind(k) => Some(*k),
            Self::Id(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_ids_name_each_other_once() {
        for k in SourceKind::ALL {
            assert_eq!(SourceKind::of_type_id(k.type_id()), Some(k));
        }
        assert_eq!(SourceKind::of_type_id("com.example.source"), None);
    }

    #[test]
    fn a_request_names_one_type() {
        let text = Some("org.rbs.source.text");
        assert_eq!(
            NamedType::of(Some(SourceKind::Text), text),
            Ok(NamedType::Kind(SourceKind::Text))
        );
        assert_eq!(
            NamedType::of(None, text),
            Ok(NamedType::Kind(SourceKind::Text))
        );
        assert!(NamedType::of(Some(SourceKind::Camera), text).is_err());
        assert!(NamedType::of(Some(SourceKind::Camera), Some("com.example.x")).is_err());
        assert!(NamedType::of(None, None).is_err());
        assert_eq!(
            NamedType::of(None, Some("com.example.x")),
            Ok(NamedType::Id("com.example.x".into()))
        );
    }
}
