//! Where Go live sends the program and how it is encoded: the server URL, whether a
//! stream key is saved (the key itself lives only in the system's credential store,
//! `stream_key`), reconnecting, the SRT latency and the encoder settings. Kept in the
//! `stream` section of the output profile in use (ADR-0051); `stream.toml`, which
//! older versions kept, is read once to make the first profile. Toolkit-free and tested without a window.

use rbs_ui::text::Message;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use rbs_api::request::{HoldPicture, HoldSound, SafeCutTarget};
use rbs_core::media::ContainerId;
use rbs_scene::model::MAIN_BUS_NAME;
use rbs_transport::{ReconnectPolicy, TransportInput};
use serde::{Deserialize, Serialize};

use crate::record_profile::{Encoding, OutputSize, RateMode, output_size_problem};
use crate::studio_host::Refusal;

/// The file format version this build writes and reads.
const FORMAT: u32 = 1;

/// Default video bitrate of a stream in kbit/s: what streaming services take for
/// 1080p H.264 (as `rbs-cli stream`).
pub const DEFAULT_STREAM_KBPS: u32 = 6_000;

/// SRT latencies offered besides the transport's default (120 ms), in ms.
pub const SRT_LATENCIES_MS: [u16; 4] = [200, 500, 1_000, 2_000];

/// The SRT transport's own latency when none is set, in ms.
pub const SRT_DEFAULT_LATENCY_MS: u16 = 120;

/// Reconnect policy when reconnecting is on: up to 10 tries, 1 s doubling to 30 s apart
/// (as `rbs-cli stream`).
pub const RECONNECT: ReconnectPolicy = ReconnectPolicy::Backoff {
    initial: Duration::from_secs(1),
    max: Duration::from_secs(30),
    attempts: Some(10),
};

/// How the program reaches the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// `rtmp://host[:port]/app`: H.264 and AAC packets, the stream key required.
    Rtmp,
    /// `srt://host:port`: MPEG-TS, the stream id optional.
    Srt,
}

impl Protocol {
    /// The name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Protocol::Rtmp => "RTMP",
            Protocol::Srt => "SRT",
        }
    }

    /// What the transport takes: packets for RTMP, MPEG-TS chunks for SRT.
    pub fn input(self) -> TransportInput {
        match self {
            Protocol::Rtmp => TransportInput::Packets,
            Protocol::Srt => TransportInput::Container(ContainerId::MpegTs),
        }
    }

    /// The server needs a stream key (RTMP); SRT's stream id is optional.
    pub fn needs_key(self) -> bool {
        self == Protocol::Rtmp
    }
}

/// A server URL taken apart: its protocol and its host name (for the live indicator).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// The protocol.
    pub protocol: Protocol,
    /// The host name or address, without port or path.
    pub host: String,
}

/// Why a server address cannot be used. Each kind keeps the address (or the part of it
/// named); the text is shown under the Server field.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerError {
    /// No `scheme://`.
    NoScheme(String),
    /// A scheme other than rtmp, rtmps or srt (the scheme).
    Unsupported(String),
    /// Options after `?` (the address before them): secrets belong in the key field.
    Options(String),
    /// An IPv6 `[` without its `]`.
    Unclosed(String),
    /// No server name.
    NoHost(String),
    /// A port that is not 1 to 65535.
    BadPort {
        /// The address.
        url: String,
        /// The port as written.
        port: String,
    },
    /// An RTMP address without an application name.
    NoApp(String),
    /// An SRT address without a port.
    NoPort(String),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServerError::NoScheme(url) => write!(
                f,
                "{url} is not a server address: it starts with rtmp://, rtmps:// or srt://."
            ),
            ServerError::Unsupported(other) => write!(
                f,
                "RBS streams over rtmp://, rtmps:// and srt:// so far; {other}:// is not supported yet."
            ),
            ServerError::Options(url) => write!(
                f,
                "{url}: an address cannot have options after ?. Put the stream key or stream id in the Stream key field."
            ),
            ServerError::Unclosed(url) => write!(f, "{url}: the address in [ ] is not closed."),
            ServerError::NoHost(url) => write!(f, "{url} has no server name."),
            ServerError::BadPort { url, port } => write!(f, "{url}: {port} is not a port number."),
            ServerError::NoApp(url) => write!(
                f,
                "{url} has no application name: it looks like rtmp://server/app."
            ),
            ServerError::NoPort(url) => {
                write!(f, "{url} has no port: it looks like srt://server:port.")
            }
        }
    }
}

impl std::error::Error for ServerError {}

impl ServerError {
    /// In the user's words, shown under the Server field (ADR-0215). The `Display`
    /// text is the log's.
    pub fn message(&self) -> Message {
        match self {
            ServerError::NoScheme(url) => Message::stream_server_no_scheme(url),
            ServerError::Unsupported(scheme) => Message::stream_server_unsupported(scheme),
            ServerError::Options(url) => Message::stream_server_options(url),
            ServerError::Unclosed(url) => Message::stream_server_unclosed(url),
            ServerError::NoHost(url) => Message::stream_server_no_host(url),
            ServerError::BadPort { url, port } => Message::stream_server_bad_port(url, port),
            ServerError::NoApp(url) => Message::stream_server_no_app(url),
            ServerError::NoPort(url) => Message::stream_server_no_port(url),
        }
    }
}

/// Checks a server URL: `rtmp://host[:port]/app`, `rtmps://host[:port]/app` (RTMP over
/// TLS, ADR-0127 decision 10; the same protocol for everything else) or
/// `srt://host:port`.
pub fn parse_server(url: &str) -> Result<Server, ServerError> {
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(ServerError::NoScheme(url.to_owned()));
    };
    let protocol = match scheme.to_ascii_lowercase().as_str() {
        "rtmp" | "rtmps" => Protocol::Rtmp,
        "srt" => Protocol::Srt,
        other => {
            return Err(ServerError::Unsupported(other.to_owned()));
        }
    };
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, p),
        None => (rest, ""),
    };
    if rest.contains('?') {
        // `?streamid=` or `?passphrase=` would put a secret in the URL, the settings
        // file and the log: secrets go in the Stream key field only.
        return Err(ServerError::Options(
            url.split_once('?').map_or(url, |(u, _)| u).to_owned(),
        ));
    }
    let (host, port) = match authority.strip_prefix('[') {
        // An IPv6 address: `[::1]:port`.
        Some(v6) => match v6.split_once(']') {
            Some((h, after)) => (h, after.strip_prefix(':')),
            None => return Err(ServerError::Unclosed(url.to_owned())),
        },
        None => match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        },
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c == '@') {
        return Err(ServerError::NoHost(url.to_owned()));
    }
    if let Some(p) = port
        && p.parse::<u16>().map_or(true, |p| p == 0)
    {
        return Err(ServerError::BadPort {
            url: url.to_owned(),
            port: p.to_owned(),
        });
    }
    match protocol {
        Protocol::Rtmp if path.trim_matches('/').is_empty() => {
            Err(ServerError::NoApp(url.to_owned()))
        }
        Protocol::Srt if port.is_none() => Err(ServerError::NoPort(url.to_owned())),
        _ => Ok(Server {
            protocol,
            host: host.to_owned(),
        }),
    }
}

fn yes() -> bool {
    true
}

fn stream_encoding() -> Encoding {
    Encoding::new(DEFAULT_STREAM_KBPS)
}

/// What the next stream uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamProfile {
    /// File format version (1).
    pub format_version: u32,
    /// The server URL (`rtmp://host/app` or `srt://host:port`); empty until set. Never
    /// holds the key.
    #[serde(default)]
    pub server: String,
    /// A stream key was saved in the credential store (the key itself is never here).
    #[serde(default)]
    pub key_saved: bool,
    /// Reconnect when the connection drops ([`RECONNECT`]).
    #[serde(default = "yes")]
    pub reconnect: bool,
    /// SRT latency in ms; `None`: the transport's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub srt_latency_ms: Option<u16>,
    /// The encoder settings.
    #[serde(default = "stream_encoding")]
    pub encoding: Encoding,
    /// Record when the stream starts, with the recording settings; ending the stream
    /// stops that recording. Off by default.
    #[serde(default)]
    pub auto_record: bool,
    /// Encoded picture size. Omitted until the user picks one: absent means this
    /// stream's canvas (ADR-0102).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_size: Option<OutputSize>,
    /// What a hold sends when it names no picture: Hold stream and Break in the
    /// window, and the control API without `picture` (ADR-0124). Omitted when
    /// `freeze`, the default.
    #[serde(default, skip_serializing_if = "is_freeze")]
    pub hold_picture: HoldPicture,
    /// The scene a hold with a scene shows (ADR-0124 phase 2b), by its id in the
    /// collection. Omitted while none is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_scene: Option<u32>,
    /// The sound such a hold sends. Omitted when `silence`, the default.
    #[serde(default, skip_serializing_if = "is_silence")]
    pub hold_sound: HoldSound,
    /// The bus the stream sends, by name (ADR-0170 decision 3); destinations with
    /// their own encoding send it too. Omitted when `main`, the default.
    #[serde(default = "main_bus", skip_serializing_if = "is_main_bus")]
    pub audio_bus: String,
    /// Stream delay in whole seconds, 1 to [`MAX_STREAM_DELAY_S`] (ADR-0250 decision
    /// 2). Omitted while off, the default; the next Go live uses a change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_delay: Option<u16>,
    /// What Cut to safe goes to (decision 8). Omitted when `scene`, the default.
    #[serde(default, skip_serializing_if = "is_scene_target")]
    pub safe_cut_target: SafeCutTarget,
    /// The safe scene, by its id in the collection. Omitted while none is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_scene: Option<u32>,
    /// The video bitrate follows the network: lowered while the connection loses
    /// data, raised back when it recovers (ADR-0090 decision 5). Only a CBR stream on
    /// an encoder of its own adapts. Omitted while off, the default; the next Go live
    /// uses a change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub adaptive_bitrate: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The longest stream delay the settings take, in seconds (ADR-0250 decision 2).
pub const MAX_STREAM_DELAY_S: u16 = 120;

/// The stream delay offered when the user turns it on, in seconds (decision 2).
pub const DEFAULT_STREAM_DELAY_S: u16 = 10;

/// Most payload bytes a stream's delay queue holds (ADR-0250 decision 4): 512 MiB.
pub const STREAM_DELAY_MEMORY_LIMIT: usize = 512 * 1024 * 1024;

fn is_scene_target(t: &SafeCutTarget) -> bool {
    *t == SafeCutTarget::Scene
}

fn main_bus() -> String {
    MAIN_BUS_NAME.to_owned()
}

fn is_main_bus(bus: &str) -> bool {
    bus == MAIN_BUS_NAME
}

fn is_silence(s: &HoldSound) -> bool {
    *s == HoldSound::Silence
}

fn is_freeze(p: &HoldPicture) -> bool {
    *p == HoldPicture::Freeze
}

impl StreamProfile {
    /// No server yet, no key, reconnecting on, the SRT default latency, and CBR
    /// 6000 kbit/s video with the recording's other defaults.
    pub fn new() -> Self {
        Self {
            format_version: FORMAT,
            server: String::new(),
            key_saved: false,
            reconnect: true,
            srt_latency_ms: None,
            encoding: stream_encoding(),
            auto_record: false,
            output_size: None,
            hold_picture: HoldPicture::Freeze,
            hold_scene: None,
            hold_sound: HoldSound::Silence,
            audio_bus: main_bus(),
            stream_delay: None,
            safe_cut_target: SafeCutTarget::Scene,
            safe_scene: None,
            adaptive_bitrate: false,
        }
    }

    /// The delay a Go live with these settings builds (ADR-0250), `None` while off.
    pub fn delay(&self) -> Option<rbs_record::StreamDelay> {
        self.stream_delay.map(|s| rbs_record::StreamDelay {
            delay: Duration::from_secs(u64::from(s)),
            memory_limit: STREAM_DELAY_MEMORY_LIMIT,
        })
    }

    /// The server taken apart, `None` when it is empty or not valid.
    pub fn parsed(&self) -> Option<Server> {
        parse_server(&self.server).ok()
    }

    /// The reconnect policy.
    pub fn reconnect_policy(&self) -> ReconnectPolicy {
        if self.reconnect {
            RECONNECT
        } else {
            ReconnectPolicy::Off
        }
    }

    /// Opaque transport options: the SRT latency when one is set and the server is SRT.
    pub fn transport_options(&self) -> Vec<(String, String)> {
        match (self.parsed().map(|s| s.protocol), self.srt_latency_ms) {
            (Some(Protocol::Srt), Some(ms)) => vec![("latency_ms".to_owned(), ms.to_string())],
            _ => Vec::new(),
        }
    }

    /// Why this profile cannot be used to go live, in words, or `None`. An empty server
    /// is not a problem of the file: [`StreamProfile::missing`] says it.
    pub fn problem(&self) -> Option<Message> {
        if self.format_version != FORMAT {
            return Some(Message::setting_error_newer_version(self.format_version));
        }
        if !self.server.is_empty()
            && let Err(why) = parse_server(&self.server)
        {
            return Some(why.message());
        }
        if let Some(ms) = self.srt_latency_ms
            && ms == 0
        {
            return Some(Message::stream_srt_latency_0_ms_possible());
        }
        if let Some(why) = crate::record_profile::bus_name_problem(&self.audio_bus) {
            return Some(why);
        }
        if self
            .stream_delay
            .is_some_and(|s| s == 0 || s > MAX_STREAM_DELAY_S)
        {
            return Some(Message::stream_delay_range(MAX_STREAM_DELAY_S));
        }
        self.encoding
            .problem()
            .or_else(|| output_size_problem(self.output_size))
    }

    /// What is still missing before Go live can work: the server, or (RTMP) the key.
    pub fn missing(&self) -> Option<Message> {
        if self.server.is_empty() {
            return Some(Message::stream_enter_server_settings_stream());
        }
        match self.parsed() {
            Some(s) if s.protocol.needs_key() && !self.key_saved => {
                Some(Message::stream_enter_stream_key_settings_stream())
            }
            _ => None,
        }
    }
}

impl StreamProfile {
    /// These settings as the control API shows them (`settings.get`): the server's
    /// protocol but not its address, and whether a key is saved.
    pub fn to_api(&self) -> rbs_api::types::StreamSettings {
        use rbs_api::types as api;
        api::StreamSettings {
            protocol: self.parsed().map(|s| match s.protocol {
                Protocol::Rtmp => api::StreamProtocol::Rtmp,
                Protocol::Srt => api::StreamProtocol::Srt,
            }),
            key_saved: self.key_saved,
            reconnect: self.reconnect,
            srt_latency_ms: self.srt_latency_ms,
            encoding: self.encoding.to_api(),
            auto_record: self.auto_record,
            output_size: self.output_size.map(|s| rbs_api::types::Dimensions {
                width: s.width,
                height: s.height,
            }),
            hold_picture: self.hold_picture,
            hold_scene: self.hold_scene,
            hold_sound: self.hold_sound,
            audio_bus: (!is_main_bus(&self.audio_bus)).then(|| self.audio_bus.clone()),
            stream_delay: self.stream_delay,
            safe_cut_target: self.safe_cut_target,
            safe_scene: self.safe_scene,
            adaptive_bitrate: self.adaptive_bitrate,
        }
    }

    /// These settings with what a control API client may change (`settings.set`)
    /// replaced: the server and the key stay. Refused, in words, when the result cannot
    /// be used.
    pub fn with_api(&self, patch: &rbs_api::types::StreamSettingsPatch) -> Result<Self, Refusal> {
        let mut p = self.clone();
        p.reconnect = patch.reconnect;
        p.srt_latency_ms = patch.srt_latency_ms;
        p.encoding = Encoding::from_api(&patch.encoding);
        if let Some(on) = patch.auto_record {
            p.auto_record = on;
        }
        if let Some(picture) = patch.hold_picture {
            p.hold_picture = picture;
        }
        if let Some(scene) = patch.hold_scene {
            p.hold_scene = scene;
        }
        if let Some(sound) = patch.hold_sound {
            p.hold_sound = sound;
        }
        if let Some(bus) = &patch.audio_bus {
            p.audio_bus.clone_from(bus);
        }
        if let Some(delay) = patch.stream_delay {
            p.stream_delay = delay;
        }
        if let Some(target) = patch.safe_cut_target {
            p.safe_cut_target = target;
        }
        if let Some(scene) = patch.safe_scene {
            p.safe_scene = scene;
        }
        if let Some(on) = patch.adaptive_bitrate {
            p.adaptive_bitrate = on;
        }
        // Omitted or null stores the same as this stream's canvas (protocol 1.39).
        p.output_size = patch.output_size.map(|s| OutputSize {
            width: s.width,
            height: s.height,
        });
        // Free text the form never offers would make every later Go live fail.
        if let Some(name) = &p.encoding.profile
            && !["high", "main", "baseline"].contains(&name.as_str())
        {
            return Err(Refusal::Invalid(
                Message::stream_codec_profile_high_main_baseline(format!("{:?}", name)),
            ));
        }
        if p.encoding
            .encoder
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 128 || id.chars().any(char::is_control))
        {
            return Err(Refusal::Invalid(Message::stream_encoder_id_adapter_id()));
        }
        match p.problem() {
            // The saved server is not the caller's to read: a problem with it is not
            // repeated.
            Some(_) if !p.server.is_empty() && parse_server(&p.server).is_err() => Err(
                Refusal::Failed(Message::stream_saved_server_used_see_settings()),
            ),
            Some(why) => Err(Refusal::Invalid(why)),
            None => Ok(p),
        }
    }
}

/// What "Record when the stream starts" costs, for the notice under the setting.
/// `same_encoder`: both pick the same encoder (both automatic, or the same one). With
/// the same video settings as well the recording joins the stream's video encoder
/// (ADR-0047 decision 3), otherwise every frame is encoded twice. Either way the file
/// grows for as long as the stream runs: about so many GB an hour at the recording's
/// bitrate (VBR peaks aside; not known for constant quality). Each variant is one whole
/// text, so it can be translated as one (U86).
pub fn auto_record_note(record: &Encoding, stream: &Encoding, same_encoder: bool) -> String {
    let shared = same_encoder && record.video_settings() == stream.video_settings();
    let gb = match record.rate_control {
        RateMode::ConstantQuality => None,
        _ => {
            // kbit/s for an hour is kbit/s * 3600 / 8 kB; GB with one decimal.
            let kbps = u64::from(record.video_kbps) + u64::from(record.audio_kbps);
            let tenths = (kbps * 3600 / 8 + 50_000) / 100_000;
            Some(format!("{}.{}", tenths / 10, tenths % 10))
        }
    };
    match (shared, gb) {
        (true, Some(gb)) => {
            rbs_ui::text::show(&Message::stream_recording_stream_have_same_video(&gb))
        }
        (true, None) => rbs_ui::text::show(&Message::stream_recording_stream_have_same_video_2()),
        (false, Some(gb)) => {
            rbs_ui::text::show(&Message::stream_recording_stream_have_different_video(&gb))
        }
        (false, None) => {
            rbs_ui::text::show(&Message::stream_recording_stream_have_different_video_2())
        }
    }
}

impl Default for StreamProfile {
    fn default() -> Self {
        Self::new()
    }
}

fn file(config: &Path) -> PathBuf {
    config.join("stream.toml")
}

/// The saved profile; the defaults when there is none. A file that cannot be read gives
/// the defaults and the reason.
pub fn load(config: &Path) -> (StreamProfile, Option<rbs_ui::text::Message>) {
    let path = file(config);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (StreamProfile::new(), None),
        Err(e) => {
            return (
                StreamProfile::new(),
                Some(crate::error_text::file_note_io(&path, &e)),
            );
        }
    };
    match toml::from_str::<StreamProfile>(&text) {
        Ok(p) => match p.problem() {
            None => (p, None),
            Some(why) => (
                StreamProfile::new(),
                Some(crate::error_text::file_note(&path, why)),
            ),
        },
        Err(e) => (
            StreamProfile::new(),
            Some(crate::error_text::file_note_syntax(&path, &e)),
        ),
    }
}

/// Writes the profile (replacing the file in one step).
pub fn save(config: &Path, profile: &StreamProfile) -> std::io::Result<()> {
    std::fs::create_dir_all(config)?;
    let text = toml::to_string(profile).map_err(std::io::Error::other)?;
    let path = file(config);
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_profile::{OutputSize, RateMode};

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rbs-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// ADR-0170 decision 3: `audio_bus` is omitted at `main`, round-trips, is checked,
    /// and an API patch without it leaves it.
    #[test]
    fn the_audio_bus_defaults_to_main_and_a_patch_without_it_keeps_it() {
        let mut p = StreamProfile::new();
        let text = toml::to_string(&p).unwrap();
        assert!(!text.contains("audio_bus"), "{text}");
        assert_eq!(p.to_api().audio_bus, None);
        p.audio_bus = "vod".into();
        let back: StreamProfile = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.audio_bus, "vod");
        let mut patch: rbs_api::types::StreamSettingsPatch =
            serde_json::from_value(serde_json::to_value(p.to_api()).unwrap()).unwrap();
        assert_eq!(patch.audio_bus.as_deref(), Some("vod"));
        patch.audio_bus = None;
        assert_eq!(p.with_api(&patch).unwrap().audio_bus, "vod");
        patch.audio_bus = Some("main".into());
        assert_eq!(p.with_api(&patch).unwrap().audio_bus, "main");
        patch.audio_bus = Some(String::new());
        assert!(p.with_api(&patch).is_err());
    }

    #[test]
    fn servers_are_checked() {
        let ok = [
            (
                "rtmp://live.example.com/app",
                Protocol::Rtmp,
                "live.example.com",
            ),
            (
                "RTMP://a.rtmp.youtube.com/live2",
                Protocol::Rtmp,
                "a.rtmp.youtube.com",
            ),
            ("rtmp://127.0.0.1:1935/live", Protocol::Rtmp, "127.0.0.1"),
            (
                "rtmps://live-api-s.facebook.com:443/rtmp/",
                Protocol::Rtmp,
                "live-api-s.facebook.com",
            ),
            (
                "srt://ingest.example.com:9000",
                Protocol::Srt,
                "ingest.example.com",
            ),
            ("srt://[::1]:9000", Protocol::Srt, "::1"),
        ];
        for (url, protocol, host) in ok {
            assert_eq!(
                parse_server(url),
                Ok(Server {
                    protocol,
                    host: host.to_owned()
                }),
                "{url}"
            );
        }
        let bad = [
            ("live.example.com/app", "starts with rtmp://"),
            ("rtmpt://live.example.com/app", "rtmpt:// is not supported"),
            ("https://x/app", "https:// is not supported"),
            // A guest share's output is started by the share only (ADR-0139).
            ("rbs-guest://0707/app", "rbs-guest:// is not supported"),
            ("rtmp://live.example.com", "no application name"),
            ("rtmp://live.example.com/", "no application name"),
            ("rtmp:///app", "no server name"),
            ("rtmp://x:99999/app", "not a port"),
            ("srt://ingest.example.com", "no port"),
            ("srt://[::1:9000", "not closed"),
            ("srt://x:9000?streamid=secret", "Stream key field"),
            ("rtmp://x/app?key=secret", "Stream key field"),
        ];
        for (url, why) in bad {
            let e = parse_server(url).unwrap_err().to_string();
            assert!(e.contains(why), "{url}: {e}");
            assert!(
                !e.contains("secret"),
                "the refusal never repeats a secret: {e}"
            );
        }
    }

    #[test]
    fn defaults_suit_streaming_and_say_what_is_missing() {
        let mut p = StreamProfile::new();
        assert_eq!(p.problem(), None);
        assert_eq!(p.encoding.video_kbps, 6_000);
        assert_eq!(p.encoding.rate_control, RateMode::Cbr);
        assert_eq!(p.encoding.keyframe_seconds, 2);
        assert_eq!(p.reconnect_policy(), RECONNECT);
        assert!(p.missing().unwrap().english().contains("server"));
        p.server = "rtmp://live.example.com/app".into();
        assert!(p.missing().unwrap().english().contains("stream key"));
        p.key_saved = true;
        assert_eq!(p.missing(), None);
        p.server = "srt://ingest.example.com:9000".into();
        p.key_saved = false;
        assert_eq!(p.missing(), None, "SRT's stream id is optional");
        p.server = "ftp://x".into();
        assert!(p.problem().is_some());
    }

    #[test]
    fn adaptive_bitrate_is_saved_only_when_on_and_patched_only_when_named() {
        let mut p = StreamProfile::new();
        let text = toml::to_string(&p).unwrap();
        assert!(!text.contains("adaptive_bitrate"), "{text}");
        assert!(!p.to_api().adaptive_bitrate);
        p.adaptive_bitrate = true;
        let text = toml::to_string(&p).unwrap();
        assert!(text.contains("adaptive_bitrate = true"), "{text}");
        assert!(
            toml::from_str::<StreamProfile>(&text)
                .unwrap()
                .adaptive_bitrate
        );
        // A patch without it (an older client) leaves it; one with it changes it.
        let api = p.to_api();
        let mut patch: rbs_api::types::StreamSettingsPatch =
            serde_json::from_value(serde_json::to_value(&api).unwrap()).unwrap();
        patch.adaptive_bitrate = None;
        assert!(p.with_api(&patch).unwrap().adaptive_bitrate);
        patch.adaptive_bitrate = Some(false);
        assert!(!p.with_api(&patch).unwrap().adaptive_bitrate);
    }

    #[test]
    fn the_hold_picture_is_saved_only_when_black() {
        let mut p = StreamProfile::new();
        let text = toml::to_string(&p).unwrap();
        assert!(!text.contains("hold_picture"), "{text}");
        p.hold_picture = HoldPicture::Black;
        let text = toml::to_string(&p).unwrap();
        assert!(text.contains("hold_picture = \"black\""), "{text}");
        assert_eq!(
            toml::from_str::<StreamProfile>(&text).unwrap().hold_picture,
            HoldPicture::Black
        );
        // A control API patch without it leaves it; one with it changes it.
        let mut patch = rbs_api::types::StreamSettingsPatch {
            reconnect: p.reconnect,
            srt_latency_ms: None,
            encoding: p.encoding.to_api(),
            auto_record: None,
            output_size: None,
            hold_picture: None,
            hold_scene: None,
            hold_sound: None,
            audio_bus: None,
            stream_delay: None,
            safe_cut_target: None,
            safe_scene: None,
            adaptive_bitrate: None,
        };
        assert_eq!(p.with_api(&patch).unwrap().hold_picture, HoldPicture::Black);
        patch.hold_picture = Some(HoldPicture::Freeze);
        assert_eq!(
            p.with_api(&patch).unwrap().hold_picture,
            HoldPicture::Freeze
        );
        assert_eq!(p.to_api().hold_picture, HoldPicture::Black);
        // A hold scene and its sound (ADR-0124 phase 2b): saved only when set, and
        // `null` in a patch clears the scene.
        assert!(!text.contains("hold_scene") && !text.contains("hold_sound"));
        patch.hold_picture = Some(HoldPicture::Scene);
        patch.hold_scene = Some(Some(7));
        patch.hold_sound = Some(HoldSound::Scene);
        let scene = p.with_api(&patch).unwrap();
        let text = toml::to_string(&scene).unwrap();
        assert!(text.contains("hold_picture = \"scene\""), "{text}");
        assert!(text.contains("hold_scene = 7"), "{text}");
        assert!(text.contains("hold_sound = \"scene\""), "{text}");
        let back = toml::from_str::<StreamProfile>(&text).unwrap();
        assert_eq!(
            (back.hold_scene, back.hold_sound),
            (Some(7), HoldSound::Scene)
        );
        assert_eq!(scene.to_api().hold_scene, Some(7));
        patch.hold_scene = Some(None);
        assert_eq!(scene.with_api(&patch).unwrap().hold_scene, None);
        patch.hold_scene = None;
        assert_eq!(scene.with_api(&patch).unwrap().hold_scene, Some(7));
    }

    #[test]
    fn srt_latency_is_passed_only_to_srt() {
        let mut p = StreamProfile::new();
        p.srt_latency_ms = Some(500);
        p.server = "rtmp://live.example.com/app".into();
        assert!(p.transport_options().is_empty());
        p.server = "srt://ingest.example.com:9000".into();
        assert_eq!(
            p.transport_options(),
            [("latency_ms".to_owned(), "500".to_owned())]
        );
        p.reconnect = false;
        assert_eq!(p.reconnect_policy(), ReconnectPolicy::Off);
    }

    #[test]
    fn the_auto_record_note_says_whether_frames_are_encoded_twice_and_the_disk_use() {
        let stream = StreamProfile::new().encoding;
        // A new recording profile uses constant quality (2026-12-02): no size to give.
        let record = crate::record_profile::RecordProfile::new().encoding();
        let note = auto_record_note(&record, &stream, true);
        assert!(note.contains("encoded twice"), "{note}");
        assert!(note.contains("free disk space"), "{note}");
        // At the saved CBR rate the note gives the size.
        let mut cbr = crate::record_profile::RecordProfile::new();
        cbr.rate_control = RateMode::Cbr;
        let record = cbr.encoding();
        let note = auto_record_note(&record, &stream, true);
        assert!(note.contains("encoded twice"), "{note}");
        // 12000 + 160 kbit/s for an hour: 5.47 GB.
        assert!(note.contains("about 5.5 GB"), "{note}");
        let note = auto_record_note(&stream, &stream, true);
        assert!(note.contains("share one encoder"), "{note}");
        assert!(note.contains("about 2.8 GB"), "{note}");
        // Shared as ADR-0047 shares: fields that do nothing in this mode and the audio
        // bitrate do not count; another encoder does.
        let mut other = stream.clone();
        other.quality = 30;
        other.audio_kbps = 192;
        assert!(auto_record_note(&other, &stream, true).contains("share one encoder"));
        assert!(auto_record_note(&stream, &stream, false).contains("encoded twice"));
        let mut cq = stream.clone();
        cq.rate_control = RateMode::ConstantQuality;
        let note = auto_record_note(&cq, &stream, true);
        assert!(!note.contains("GB"), "{note}");
    }

    #[test]
    fn a_saved_profile_loads_back_and_never_holds_a_key() {
        let d = dir("stream-profile");
        assert_eq!(load(&d), (StreamProfile::new(), None));
        let mut p = StreamProfile::new();
        p.server = "srt://ingest.example.com:9000".into();
        p.key_saved = true;
        p.reconnect = false;
        p.srt_latency_ms = Some(1_000);
        p.encoding.video_kbps = 8_000;
        p.encoding.rate_control = RateMode::Vbr;
        p.encoding.encoder = Some("org.rbs.codec.nvenc".into());
        p.auto_record = true;
        save(&d, &p).unwrap();
        assert_eq!(load(&d), (p.clone(), None));
        let text = std::fs::read_to_string(file(&d)).unwrap();
        assert!(text.contains("[encoding]"), "{text}");
        assert!(!text.to_lowercase().contains("secret"), "{text}");
        assert!(
            !text.contains("output_size"),
            "same as canvas is left out of the file: {text}"
        );
        p.output_size = Some(OutputSize {
            width: 1280,
            height: 720,
        });
        save(&d, &p).unwrap();
        assert_eq!(load(&d).0.output_size, p.output_size);
        let text = std::fs::read_to_string(file(&d)).unwrap();
        assert!(text.contains("width = 1280"), "{text}");
        assert!(text.contains("height = 720"), "{text}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_old_stream_file_encodes_at_its_canvas() {
        let d = dir("old-stream");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            file(&d),
            "format_version = 1\nserver = \"rtmp://live.example.com/app\"\n",
        )
        .unwrap();
        let (p, why) = load(&d);
        assert_eq!(why, None);
        assert_eq!(p.output_size, None);
        assert_eq!(p.server, "rtmp://live.example.com/app");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_control_api_sees_and_changes_all_but_the_server_and_the_key() {
        let mut p = StreamProfile::new();
        p.server = "srt://ingest.example.com:9000".into();
        p.key_saved = true;
        let api = p.to_api();
        assert_eq!(api.protocol, Some(rbs_api::types::StreamProtocol::Srt));
        let text = serde_json::to_string(&api).unwrap();
        assert!(!text.contains("ingest.example.com"), "{text}");
        let mut patch = rbs_api::types::StreamSettingsPatch {
            reconnect: false,
            srt_latency_ms: Some(1_000),
            encoding: api.encoding.clone(),
            auto_record: None,
            output_size: None,
            hold_picture: None,
            hold_scene: None,
            hold_sound: None,
            audio_bus: None,
            stream_delay: None,
            safe_cut_target: None,
            safe_scene: None,
            adaptive_bitrate: None,
        };
        patch.encoding.video_kbps = 9_000;
        let changed = p.with_api(&patch).unwrap();
        assert_eq!(changed.server, p.server);
        assert!(changed.key_saved);
        assert!(!changed.reconnect);
        assert_eq!(changed.srt_latency_ms, Some(1_000));
        assert_eq!(changed.encoding.video_kbps, 9_000);
        assert_eq!(changed.to_api().encoding, patch.encoding);
        // "Record when the stream starts" stays unless the patch names it.
        assert!(!changed.auto_record);
        // Omitting the size stores the same as the canvas, including over a saved one.
        p.output_size = Some(OutputSize {
            width: 1280,
            height: 720,
        });
        assert_eq!(p.with_api(&patch).unwrap().output_size, None);
        patch.output_size = Some(rbs_api::types::Dimensions {
            width: 1280,
            height: 720,
        });
        assert_eq!(
            p.with_api(&patch).unwrap().output_size,
            Some(OutputSize {
                width: 1280,
                height: 720,
            })
        );
        patch.output_size = None;
        p.output_size = None;
        patch.auto_record = Some(true);
        assert!(p.with_api(&patch).unwrap().auto_record);
        patch.auto_record = None;
        patch.encoding.video_kbps = 1;
        assert!(p.with_api(&patch).unwrap_err().text().contains("bitrate"));
        patch.encoding.video_kbps = 6_000;
        patch.encoding.profile = Some("high10".into());
        assert!(p.with_api(&patch).unwrap_err().text().contains("high10"));
        patch.encoding.profile = Some("main".into());
        patch.encoding.encoder = Some("x".repeat(200));
        assert!(p.with_api(&patch).is_err());
        patch.encoding.encoder = None;
        // A saved server that is not valid is not repeated to the caller.
        patch.encoding.video_kbps = 6_000;
        p.server = "srt://secret.example.com".into();
        let why = p.with_api(&patch).unwrap_err();
        assert!(!why.text().contains("secret"), "{why}");
        assert_eq!(StreamProfile::new().to_api().protocol, None);
    }

    #[test]
    fn a_bad_file_gives_the_defaults_and_why() {
        let d = dir("bad-stream-profile");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(file(&d), "format_version = 1\nserver = \"https://x/app\"\n").unwrap();
        let (p, why) = load(&d);
        assert_eq!(p, StreamProfile::new());
        assert!(why.unwrap().english().contains("not supported"));
        std::fs::write(file(&d), "format_version = 1\nkey = \"abc\"\n").unwrap();
        assert!(load(&d).1.unwrap().english().contains("unknown field"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
