//! The source type registry (ADR-0162 decision 4, step 2; ADR-0221 part A).
//!
//! Every source type is a [`SourceType`] record found by its type id: what it declares
//! (category, adapter port, separate-recording tracks, stillness, live settings,
//! activity traits) is data the host and engine read, never a `match` on built-in
//! types. How a built-in type probes, lists targets and instantiates is the private
//! code of this crate behind the record's backend; a plugin backend arrives with the
//! loader (ADR-0162 step 3). The session has one registry ([`registry`]), the
//! built-in types unless the composition root [`install`]s another.

use std::borrow::Cow;
use std::fmt;
use std::sync::OnceLock;

use rbs_audio_io::EndpointKind;
use rbs_capture::TargetKind;
use rbs_graph::node::NodeTypeId;
use rbs_scene::activity::ActivityTraits;

use crate::activity::{BROWSER_ACTIVITY, CAPTURE_ACTIVITY, MEDIA_ACTIVITY, SLIDESHOW_ACTIVITY};
use crate::schema::TypeSchema;
use crate::types::{self, SourceClass, keys};

/// Which adapter port a type's targets and OS permission come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourcePort {
    /// The capture port, for this target kind.
    Capture(TargetKind),
    /// The audio input port, for this endpoint kind.
    Audio(EndpointKind),
    /// Lists its targets through a helper and needs the Local Network permission on macOS
    /// (ADR-0229 decision 4).
    Network,
    /// No adapter port: the type needs no OS permission and lists no targets.
    None,
}

/// The feeds of one source that a separate recording can write (ADR-0086, ADR-0117).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tracks {
    /// Its picture.
    pub picture: bool,
    /// Its sound.
    pub sound: bool,
}

impl Tracks {
    /// A picture and no sound.
    pub const PICTURE: Tracks = Tracks {
        picture: true,
        sound: false,
    };
    /// Sound and no picture.
    pub const SOUND: Tracks = Tracks {
        picture: false,
        sound: true,
    };
    /// Both.
    pub const BOTH: Tracks = Tracks {
        picture: true,
        sound: true,
    };
}

/// Whether a type's picture changes only when its settings change (ADR-0129
/// decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stillness {
    /// Always still (a picture, a colour).
    Always,
    /// Never still (a capture, a film, a page).
    Never,
    /// Its settings decide (a text: still only as plain text).
    BySettings,
}

/// The settings keys a running source takes in place (ADR-0108 decision 12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveKeys {
    /// Compiled-in keys.
    Static(&'static [&'static str]),
    /// Keys read at run time.
    Owned(Vec<String>),
}

impl LiveKeys {
    /// No keys.
    pub const NONE: LiveKeys = LiveKeys::Static(&[]);

    /// Whether `key` is one of them.
    pub fn contains(&self, key: &str) -> bool {
        match self {
            LiveKeys::Static(k) => k.contains(&key),
            LiveKeys::Owned(k) => k.iter().any(|k| k == key),
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        match self {
            LiveKeys::Static(k) => k.is_empty(),
            LiveKeys::Owned(k) => k.is_empty(),
        }
    }
}

/// A source type: its id and what it declares.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct SourceType {
    /// The type id, stored in scene files.
    pub id: NodeTypeId,
    /// Its English name, as `source.types` and the add-source list show it.
    pub name: Cow<'static, str>,
    /// Its settings description (ADR-0213).
    pub schema: &'static TypeSchema,
    /// Its Sources list filter category (ADR-0195); `other` when none fits.
    pub category: Cow<'static, str>,
    /// The adapter port its targets and permission come from.
    pub port: SourcePort,
    /// The feeds a separate recording can write.
    pub tracks: Tracks,
    /// Whether its picture is still.
    pub still: Stillness,
    /// Whether it takes every settings change in place (ADR-0129 decision 5).
    pub live_settings: bool,
    /// The keys it takes in place when only they change.
    pub live_keys: LiveKeys,
    /// When it runs and what it does when it comes back (ADR-0152).
    pub activity: ActivityTraits,
    /// Its picture and sound are another RBS's program over a pairing (a guest,
    /// `guest-source.md`): a guest share is refused while the program draws one
    /// (ADR-0139 decision 13), read from this flag, not the type id.
    pub carries_peer_program: bool,
    /// Whether pointer filters (halo, click rings, pointer zoom) fit it: it is a capture
    /// of a display, window or application, whose picture the pointer can be placed on.
    /// The Filters menus offer pointer filters only to such a source.
    pub pointer_filters: bool,
    /// Whether it plays to an end: it takes `media.*` commands and publishes
    /// `media.state`, so a media-ended automation rule can name it (ADR-0200
    /// decision 13). The Rule window offers only such sources there.
    pub plays_to_end: bool,
    /// Whether it is played by the media player (ADR-0108, ADR-0277 decision 5): a
    /// media file or a sound file. The host keeps a held first play, the playback card
    /// and the `media.*` commands for such a source; a slide show plays to an end but
    /// is not one.
    pub media_player: bool,
    /// Whether one source at most may capture each of its targets: a device that takes
    /// one client at a time, such as a camera, where a second open takes the device
    /// from the first. A second source of the same target is placed as the existing
    /// source when added, refused when retargeted, and rests while another runs, where
    /// the capture adapter declares `capture.one_session` for the kind (the studio host
    /// checks that; macOS cameras are shared and do not).
    pub one_source_per_target: bool,
    /// The settings keys that reach the network (ADR-0275 decision 10): the host's
    /// `check_network` refuses a change to one of them from a caller without the
    /// `network` permission. Empty for every type that sets its address elsewhere.
    pub network_keys: &'static [&'static str],
    /// The write-only settings keys (`TextHint::Secret`, ADR-0275 decision 5): the host
    /// keeps their values in its credential store under the source's `secret_ref` and
    /// stores only the marker [`secret_marker`] names. Empty for every other type.
    pub secret_keys: &'static [&'static str],
    /// Whether a running source holds a live video decoder session that counts toward
    /// the decode-session cap (guest and SRT; ADR-0275 decision 7).
    pub decode_sessions: bool,
    /// The built-in code that runs it.
    pub(crate) family: SourceClass,
}

impl SourceType {
    fn builtin(
        id: &'static str,
        name: &'static str,
        category: &'static str,
        family: SourceClass,
    ) -> Self {
        let port = match family {
            SourceClass::Capture(k) => SourcePort::Capture(k),
            SourceClass::Audio(k) => SourcePort::Audio(k),
            _ => SourcePort::None,
        };
        let tracks = match family {
            SourceClass::Audio(_) | SourceClass::AudioFile => Tracks::SOUND,
            SourceClass::Media | SourceClass::Guest => Tracks::BOTH,
            _ => Tracks::PICTURE,
        };
        let still = match family {
            SourceClass::Still => Stillness::Always,
            SourceClass::Text => Stillness::BySettings,
            _ => Stillness::Never,
        };
        // The live keys, and whether it plays to an end (`media.*`, `media.state`).
        let (live_keys, plays_to_end) = match family {
            SourceClass::Media => (LiveKeys::Static(&MEDIA_LIVE_KEYS), true),
            SourceClass::AudioFile => (LiveKeys::Static(&AUDIO_FILE_LIVE_KEYS), true),
            // CSS, zoom, the script and the timers reach the running page over IPC
            // (ADR-0132 decision 4, ADR-0149 decision 1).
            SourceClass::Browser => (LiveKeys::Static(&crate::browser::BROWSER_LIVE_KEYS), false),
            // Every schema key but `transition` (ADR-0171 decision 4).
            SourceClass::Slideshow => (LiveKeys::Static(crate::slideshow::LIVE_KEYS), true),
            _ => (LiveKeys::NONE, false),
        };
        let activity = match family {
            SourceClass::Media | SourceClass::AudioFile => MEDIA_ACTIVITY,
            SourceClass::Browser => BROWSER_ACTIVITY,
            SourceClass::Capture(_) | SourceClass::Guest => CAPTURE_ACTIVITY,
            SourceClass::Slideshow => SLIDESHOW_ACTIVITY,
            _ => ActivityTraits::PLACED,
        };
        Self {
            id: NodeTypeId::new_static(id),
            name: Cow::Borrowed(name),
            schema: crate::schema::builtin_schema(id, family),
            category: Cow::Borrowed(category),
            port,
            tracks,
            still,
            // Text sources take every settings change in place (ADR-0129 decision 5).
            live_settings: family == SourceClass::Text,
            live_keys,
            activity,
            carries_peer_program: family == SourceClass::Guest,
            pointer_filters: matches!(
                family,
                SourceClass::Capture(
                    TargetKind::Display | TargetKind::Window | TargetKind::Application
                )
            ),
            plays_to_end,
            media_player: matches!(family, SourceClass::Media | SourceClass::AudioFile),
            one_source_per_target: family == SourceClass::Capture(TargetKind::Camera),
            network_keys: &[],
            secret_keys: &[],
            decode_sessions: family == SourceClass::Guest,
            family,
        }
    }

    /// The OS permission a source of this type with `settings` needs (ADR-0275
    /// decision 4): what [`PermissionKind::of_type`] answers for the type, except for a
    /// type whose network keys say where it connects (SRT), where the settings decide:
    /// a listener and a caller to a local address need Local Network on macOS, a
    /// caller to a public address needs nothing.
    ///
    /// [`PermissionKind::of_type`]: crate::permissions::PermissionKind::of_type
    pub fn permission_for(
        &self,
        settings: &rbs_scene::model::Settings,
    ) -> Option<crate::permissions::PermissionKind> {
        let of_type = crate::permissions::PermissionKind::of_type(&self.id);
        if self.network_keys.is_empty() || of_type.is_none() {
            return of_type;
        }
        crate::srt::needs_local_network(settings).then_some(of_type?)
    }
}

/// Whether `key` is the marker of a secret key (`has_passphrase`, `has_stream_id`).
pub fn is_secret_marker(key: &str) -> bool {
    matches!(key, keys::HAS_STREAM_ID | keys::HAS_PASSPHRASE)
}

/// The marker key the host stores for the secret key `key` (`passphrase` →
/// `has_passphrase`), or `None` for a key that is no type's secret.
pub fn secret_marker(key: &str) -> Option<&'static str> {
    match key {
        keys::STREAM_ID => Some(keys::HAS_STREAM_ID),
        keys::PASSPHRASE => Some(keys::HAS_PASSPHRASE),
        _ => None,
    }
}

/// A media file takes `loop`, `restart_when_shown` and its play range in place
/// (ADR-0108 decision 12); `restart_when_shown` is now the deprecated spelling of the
/// activity policy (ADR-0152 decision 10).
static MEDIA_LIVE_KEYS: [&str; 4] = [
    keys::LOOP,
    keys::RESTART_WHEN_SHOWN,
    keys::START_MS,
    keys::END_MS,
];

/// A sound file takes `loop` and its play range in place (ADR-0277 decision 1); its
/// return edge is only the activity policy, so it has no `restart_when_shown`.
static AUDIO_FILE_LIVE_KEYS: [&str; 3] = [keys::LOOP, keys::START_MS, keys::END_MS];

/// Source types by id, in the order the host lists them (Add source's order).
#[derive(Clone, Default)]
pub struct SourceTypeRegistry {
    types: Vec<SourceType>,
}

impl fmt::Debug for SourceTypeRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.types.iter().map(|t| t.id.as_str()))
            .finish()
    }
}

impl SourceTypeRegistry {
    /// The built-in types, in [`types::ALL`] order.
    pub fn with_builtins() -> Self {
        use SourceClass as C;
        let t = SourceType::builtin;
        Self {
            types: vec![
                t(
                    types::DISPLAY_SOURCE,
                    "Screen capture",
                    "screen",
                    C::Capture(TargetKind::Display),
                ),
                t(
                    types::WINDOW_SOURCE,
                    "Window capture",
                    "window",
                    C::Capture(TargetKind::Window),
                ),
                // Owner D6 (ADR-0212): an application is filtered with windows.
                t(
                    types::APPLICATION_SOURCE,
                    "Application capture",
                    "window",
                    C::Capture(TargetKind::Application),
                ),
                t(
                    types::CAMERA_SOURCE,
                    "Camera",
                    "camera",
                    C::Capture(TargetKind::Camera),
                ),
                t(
                    types::AUDIO_INPUT_SOURCE,
                    "Audio input",
                    "audio",
                    C::Audio(EndpointKind::Input),
                ),
                t(
                    types::AUDIO_OUTPUT_SOURCE,
                    "System audio",
                    "audio",
                    C::Audio(EndpointKind::OutputLoopback),
                ),
                t(
                    types::APPLICATION_AUDIO_SOURCE,
                    "Application audio",
                    "audio",
                    C::Audio(EndpointKind::Application),
                ),
                t(
                    types::AUDIO_FILE_SOURCE,
                    "Audio file",
                    "audio",
                    C::AudioFile,
                ),
                t(types::IMAGE_SOURCE, "Image", "picture", C::Still),
                t(
                    types::SLIDESHOW_SOURCE,
                    "Slide show",
                    "slideshow",
                    C::Slideshow,
                ),
                // Owner, 2026-12-20: shown as "Shape" (it draws the item's shape); the
                // type id and the API's `color` stay.
                t(types::COLOR_SOURCE, "Shape", "picture", C::Still),
                // Owner, 2026-12-20: shown as "Video file" (the type id and `media` stay).
                t(types::MEDIA_SOURCE, "Video file", "media", C::Media),
                t(types::BROWSER_SOURCE, "Browser", "browser", C::Browser),
                t(types::TEXT_SOURCE, "Text", "text", C::Text),
                t(types::GUEST_SOURCE, "Guest", "other", C::Guest),
                {
                    // Owner, 2026-12-20: network receivers have their own category.
                    let mut ndi = t(types::NDI_SOURCE, "NDI", "network", C::Ndi);
                    ndi.port = SourcePort::Network;
                    ndi.tracks = Tracks::BOTH;
                    ndi.still = Stillness::Never;
                    ndi.live_keys = LiveKeys::Static(&crate::ndi::NDI_LIVE_KEYS);
                    ndi.activity = CAPTURE_ACTIVITY;
                    ndi
                },
                {
                    // ADR-0275 decision 4: everything but the running code is a field.
                    let mut srt = t(types::SRT_SOURCE, "SRT", "network", C::Srt);
                    srt.port = SourcePort::Network;
                    srt.tracks = Tracks::BOTH;
                    srt.still = Stillness::Never;
                    srt.live_keys = LiveKeys::Static(crate::srt::SRT_LIVE_KEYS);
                    srt.activity = CAPTURE_ACTIVITY;
                    srt.network_keys = crate::srt::SRT_NETWORK_KEYS;
                    srt.secret_keys = crate::srt::SRT_SECRET_KEYS;
                    srt.decode_sessions = true;
                    srt
                },
            ],
        }
    }

    /// The type with this id.
    pub fn find(&self, type_id: &str) -> Option<&SourceType> {
        self.types.iter().find(|t| t.id.as_str() == type_id)
    }

    /// Every type, in registry order.
    pub fn types(&self) -> impl Iterator<Item = &SourceType> + '_ {
        self.types.iter()
    }

    /// The number of types.
    pub fn len(&self) -> usize {
        self.types.len()
    }

    /// Whether it holds no type.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}

static SESSION: OnceLock<SourceTypeRegistry> = OnceLock::new();

/// Makes `registry` the session's registry. Call once at start-up from the composition
/// root, before anything reads [`registry`]; when it is too late or already done, the
/// registry is handed back and nothing changes.
pub fn install(registry: SourceTypeRegistry) -> Result<(), SourceTypeRegistry> {
    let mut slot = Some(registry);
    let _ = SESSION.get_or_init(|| {
        slot.take()
            .unwrap_or_else(SourceTypeRegistry::with_builtins)
    });
    match slot {
        None => Ok(()),
        Some(refused) => Err(refused),
    }
}

/// The session's registry: the one [`install`] set, or the built-in types when nothing
/// was installed before the first read.
pub fn registry() -> &'static SourceTypeRegistry {
    SESSION.get_or_init(SourceTypeRegistry::with_builtins)
}

/// The session's record of `type_id`, or `None` for a type nobody registered.
pub fn source_type(type_id: &NodeTypeId) -> Option<&'static SourceType> {
    registry().find(type_id.as_str())
}

/// The device a source of `type_id` capturing `target` from `adapter` holds, when its
/// type takes one source per target ([`SourceType::one_source_per_target`]): two
/// sources with the same key would open one device twice. `None` for every other type
/// and for a source with no target yet.
pub fn exclusive_device(type_id: &NodeTypeId, adapter: &str, target: &str) -> Option<String> {
    if target.is_empty() || !source_type(type_id).is_some_and(|t| t.one_source_per_target) {
        return None;
    }
    Some(format!("{adapter}\u{1f}{target}"))
}

/// [`exclusive_device`] of a stored source, from its `adapter` and `target` settings.
pub fn exclusive_device_of(
    type_id: &NodeTypeId,
    settings: &rbs_scene::model::Settings,
) -> Option<String> {
    let text = |key: &str| match settings.get(key) {
        Some(rbs_scene::model::SettingValue::Text(t)) => t.as_str(),
        _ => "",
    };
    exclusive_device(type_id, text(keys::ADAPTER), text(keys::TARGET))
}

/// The English labels of every built-in source type and of the built-in video and
/// audio filter types: names, fields, help sentences and option labels, for the
/// translation catalogue (ADR-0213 decision 9, ADR-0273 decision 7). Types a plugin
/// registers are not included. Sorted by context, without repeats.
pub fn label_entries() -> Vec<rbs_params::labels::LabelEntry> {
    let mut out = Vec::new();
    for ty in SourceTypeRegistry::with_builtins().types() {
        rbs_params::labels::push_name(&mut out, ty.id.as_str(), &ty.name);
        rbs_params::labels::push_doc_fields(&mut out, ty.id.as_str(), ty.schema.fields);
    }
    out.extend(rbs_filters::label_entries());
    out.extend(rbs_audio_filters::label_entries());
    rbs_params::labels::tidy(&mut out);
    out
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn every_built_in_type_and_field_label_is_collected_without_clashes() {
        let labels = label_entries();
        assert_eq!(rbs_params::labels::conflict(&labels), None);
        let reg = SourceTypeRegistry::with_builtins();
        for ty in reg.types() {
            let name_context = format!("param.{}", ty.id.as_str());
            assert!(
                labels
                    .iter()
                    .any(|e| e.context == name_context && e.msgid == *ty.name),
                "{} has no name entry",
                ty.id
            );
            for f in ty.schema.fields {
                let context = format!("param.{}.{}", ty.id.as_str(), f.key);
                assert!(
                    labels.iter().any(|e| e.context == context),
                    "{context} is missing"
                );
            }
        }
        // Video and audio filters are included.
        assert!(labels.iter().any(|e| e.msgid == "Noise gate"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_guest_type_carries_a_peers_program() {
        let reg = SourceTypeRegistry::with_builtins();
        let carrying: Vec<_> = reg
            .types()
            .filter(|t| t.carries_peer_program)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(carrying, [crate::types::GUEST_SOURCE]);
    }

    #[test]
    fn only_display_window_and_application_captures_take_pointer_filters() {
        let reg = SourceTypeRegistry::with_builtins();
        let fitting: Vec<_> = reg
            .types()
            .filter(|t| t.pointer_filters)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(
            fitting,
            [
                types::DISPLAY_SOURCE,
                types::WINDOW_SOURCE,
                types::APPLICATION_SOURCE
            ]
        );
    }

    #[test]
    fn a_camera_target_names_its_device_and_other_types_none() {
        let camera = NodeTypeId::new_static(types::CAMERA_SOURCE);
        let display = NodeTypeId::new_static(types::DISPLAY_SOURCE);
        let brio = exclusive_device(&camera, "mf", "cam:brio");
        assert!(brio.is_some());
        assert_eq!(brio, exclusive_device(&camera, "mf", "cam:brio"));
        assert_ne!(brio, exclusive_device(&camera, "mf", "cam:other"));
        assert_ne!(brio, exclusive_device(&camera, "avf", "cam:brio"));
        assert_eq!(exclusive_device(&camera, "mf", ""), None);
        assert_eq!(exclusive_device(&display, "wgc", "display:1"), None);
        let mut settings = rbs_scene::model::Settings::new();
        settings.insert(
            keys::ADAPTER.into(),
            rbs_scene::model::SettingValue::Text("mf".into()),
        );
        settings.insert(
            keys::TARGET.into(),
            rbs_scene::model::SettingValue::Text("cam:brio".into()),
        );
        assert_eq!(exclusive_device_of(&camera, &settings), brio);
    }

    #[test]
    fn only_cameras_take_one_source_per_target() {
        let reg = SourceTypeRegistry::with_builtins();
        let one: Vec<_> = reg
            .types()
            .filter(|t| t.one_source_per_target)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(one, [types::CAMERA_SOURCE]);
    }

    #[test]
    fn only_media_files_sound_files_and_slide_shows_play_to_an_end() {
        let reg = SourceTypeRegistry::with_builtins();
        let ids = |f: &dyn Fn(&SourceType) -> bool| -> Vec<&str> {
            reg.types()
                .filter(|t| f(t))
                .map(|t| t.id.as_str())
                .collect()
        };
        let mut expected = [
            types::MEDIA_SOURCE,
            types::AUDIO_FILE_SOURCE,
            types::SLIDESHOW_SOURCE,
        ];
        expected.sort_by_key(|id| types::ALL.iter().position(|a| a == id));
        assert_eq!(ids(&|t| t.plays_to_end), expected);
        // The slide show plays to an end but is not played by the media player.
        assert_eq!(
            ids(&|t| t.media_player),
            [types::AUDIO_FILE_SOURCE, types::MEDIA_SOURCE]
        );
    }

    #[test]
    fn a_sound_file_is_an_audio_source_with_the_media_play_keys() {
        let reg = SourceTypeRegistry::with_builtins();
        let audio = reg.find(types::AUDIO_FILE_SOURCE).cloned().expect("type");
        assert_eq!(audio.category, "audio");
        assert_eq!(audio.tracks, Tracks::SOUND);
        assert_eq!(audio.port, SourcePort::None);
        assert_eq!(audio.activity, MEDIA_ACTIVITY);
        for key in [keys::LOOP, keys::START_MS, keys::END_MS] {
            assert!(audio.live_keys.contains(key), "{key}");
        }
        assert!(!audio.live_keys.contains(keys::RESTART_WHEN_SHOWN));
        let fields: Vec<_> = audio.schema.fields.iter().map(|f| f.key).collect();
        assert_eq!(fields, [keys::LOOP, keys::START_MS, keys::END_MS]);
    }

    #[test]
    fn only_guest_and_srt_count_decode_sessions_and_only_srt_has_network_keys() {
        let reg = SourceTypeRegistry::with_builtins();
        let ids = |f: &dyn Fn(&SourceType) -> bool| -> Vec<&str> {
            reg.types()
                .filter(|t| f(t))
                .map(|t| t.id.as_str())
                .collect()
        };
        assert_eq!(
            ids(&|t| t.decode_sessions),
            [types::GUEST_SOURCE, types::SRT_SOURCE]
        );
        assert_eq!(ids(&|t| !t.network_keys.is_empty()), [types::SRT_SOURCE]);
        assert_eq!(ids(&|t| !t.secret_keys.is_empty()), [types::SRT_SOURCE]);
        let srt = reg.find(types::SRT_SOURCE).cloned().expect("srt");
        for k in srt.secret_keys {
            let marker = secret_marker(k).expect("marker");
            assert!(srt.network_keys.contains(k) && srt.network_keys.contains(&marker));
        }
        assert_eq!(secret_marker(keys::PATH), None);
        assert_eq!(srt.category, "network");
        assert_eq!(srt.port, SourcePort::Network);
        assert_eq!(srt.tracks, Tracks::BOTH);
        assert_eq!(srt.still, Stillness::Never);
        assert!(srt.live_keys.contains(keys::SOUND));
        assert!(!srt.live_keys.contains(keys::LATENCY));
        assert_eq!(srt.activity, CAPTURE_ACTIVITY);
        assert_eq!(
            reg.find(types::NDI_SOURCE)
                .map(|t| t.category.clone())
                .as_deref(),
            Some("network")
        );
    }

    #[test]
    fn builtins_follow_the_id_list_once_each() {
        let reg = SourceTypeRegistry::with_builtins();
        let ids: Vec<_> = reg.types().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, types::ALL);
        for t in reg.types() {
            assert!(types::SOURCE_CATEGORIES.contains(&t.category.as_ref()));
        }
    }

    #[test]
    fn declarations_answer_what_the_classes_did() {
        let reg = SourceTypeRegistry::with_builtins();
        let get = |id| reg.find(id).cloned().unwrap_or_else(|| panic!("{id}"));
        assert_eq!(get(types::AUDIO_INPUT_SOURCE).tracks, Tracks::SOUND);
        assert_eq!(get(types::MEDIA_SOURCE).tracks, Tracks::BOTH);
        assert_eq!(get(types::BROWSER_SOURCE).tracks, Tracks::PICTURE);
        assert_eq!(get(types::TEXT_SOURCE).still, Stillness::BySettings);
        assert!(get(types::TEXT_SOURCE).live_settings);
        assert!(get(types::MEDIA_SOURCE).live_keys.contains(keys::END_MS));
        assert!(!get(types::MEDIA_SOURCE).live_keys.contains(keys::PATH));
        assert_eq!(
            get(types::CAMERA_SOURCE).port,
            SourcePort::Capture(TargetKind::Camera)
        );
        assert_eq!(get(types::COLOR_SOURCE).port, SourcePort::None);
        assert!(reg.find("com.example.plugin.source").is_none());
    }
}
