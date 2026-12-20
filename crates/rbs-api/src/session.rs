//! The session state machine (ADR-0044 decisions 5, 9-13): handshake, authentication,
//! scopes, limits, per-session queues, subscriptions and event coalescing. It is pure:
//! [`Server::handle`] and [`Server::advance`] take the time as an argument and
//! [`Server::next_deadline`] says when to call again, so tests drive it with a
//! `TestClock` and the API thread only wraps it.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use rbs_core::time::Timestamp;

use crate::codec::{Codec, JsonCodec, RequestId};
use crate::control::{Caller, Forwarded, Reply};
use crate::error::{ApiError, ErrorKind};
use crate::event::{Event, EventPayload, StateKey, Topic, TopicSet};
use crate::request::{
    AuthResult, ClientInfo, Command, Description, Empty, HelloResult, METHODS, MethodInfoOwned,
    Request, Response, topic_scope,
};
use crate::scope::{Scope, ScopeSet};
use crate::token::{TokenHash, TokenKind, TokenSlot, TokenStore};
use crate::transport::{
    CloseReason, ConnectionBudget, ConnectionId, ConnectionSender, MessageLimit, PeerInfo,
    SendError, TransportEvent,
};
use crate::types::SourceLevels;
mod admission;
mod ui_routing;
use ui_routing::PendingUi;

/// The protocol version this server speaks.
///
/// 1.126 adds the visible area: `area.get` and `area.set` (the source region and the
/// item crop through one read and one write, ADR-0204).
/// 1.127 adds `guest.return.set` and `guest.return.status` (ADR-0206): the sound the
/// host sends back to a guest.
/// 1.128 adds the `application` source kind (macOS, ADR-0212), `presence` and
/// `display` on `source.targets` rows, and the `menu_bar` and `window_shadows`
/// settings of an application source.
/// 1.129 adds automation rules (ADR-0200): `automation.list`, `.set`, `.remove`,
/// `.set_enabled`, `.pause`, `.resume`, `.run`, `.types` and the state topic
/// `automation.changed`.
/// 1.137 adds type ids (ADR-0221): `type_id` and `type_missing` on source rows,
/// `type_id` on `source.targets`' answer, `type_id` as an alternative to `kind` in
/// `source.add`, `source.targets` and the recent-target calls; transition kind ids
/// and the missing-transition form (`kind_id`, `kind_missing`, `direct_kind_id`,
/// `direct_kind_missing`, `transition_in_kind_id`, `transition_in_missing`). The 1.46
/// `record_separately` alias now names a guest's sound, as `set_record_separately` does.
/// 1.136 adds `b_frames_max_by_codec` on each `studio.get` encoder (ADR-0219).
/// 1.135 adds `error.data.text` (ADR-0215): the message id and arguments of a refusal,
/// beside the English `error.message`; and `reason_text`, `hint_text` on OBS import
/// report entries.
/// 1.134 adds a motion of that gradient (ADR-0214 phase 2): optional `anim` (`slide` or
/// `rotate`) and `anim_speed` on the same border.
/// 1.133 adds a gradient on an item border (ADR-0214): optional `color2` and `angle` on
/// the border of `item.set_style` and `item.get`.
/// 1.125 adds `guest.source.use`: an unpaired guest source hands its placements to
/// another guest source and is deleted, in one undo step.
/// 1.123 adds empty guest sources: `guest.source.add` with neither `invite` nor
/// `number` adds an unpaired guest source that `guest.source.pair` pairs later.
/// 1.121 lets a guest share follow its canvas (ADR-0205): `canvas` in `guest.share`
/// and its rows, a default picture of the canvas's size up to 3840x2160 either way,
/// `video` limits to 4K and 25 Mbit/s, and `guest_size_unsupported`.
/// 1.120 adds screenshots: `screenshot.take` (the Program picture as a PNG in the
/// recording folder).
/// 1.119 adds same-network pairing and compact codes (ADR-0203): `guest.share`'s
/// `mode`, `share_number` in `guest.share.code`, `number` in `guest.source.add` and
/// `guest.source.pair`, `mode` in a share row, the states `pairing` (shares and
/// sources) and `discovering` (sources).
/// 1.118 adds live filter toggles (ADR-0202): `filter.flip_live` and `live` on a
/// `filter.types` field.
/// 1.117 adds guest sources (spec `guest-source.md`): `guest.source.add`,
/// `guest.source.pair`, `guest.source.answer`, `guest.source.confirm`, the kind `guest`
/// and `sources` in `guest.status` and `guest.changed`.
/// 1.116 adds guest shares (ADR-0139): `guest.share`, `guest.share.code`,
/// `guest.share.accept_answer`, `guest.share.confirm`, `guest.share.stop`, `guest.status`
/// and `guest.changed`.
/// 1.115 adds audio bus editing (ADR-0170): `bus.*`, `source.set_sends`, `bus.changed`.
/// 1.114 adds `ui.panel.full_height` (ADR-0197): a side area runs the full window height.
/// 1.113 adds audio tracks in `record.status` (ADR-0170).
/// 1.112 adds inactive scenes (ADR-0195): `scene.set_active`, `scene.step`, `scene.position`
/// and `active` on `scene.list` rows.
/// 1.111 adds group Properties (ADR-0184, ADR-0185, ADR-0186, ADR-0193): `group.get`,
/// `group.apply` and the topics `group.changed`, `group.render_state` and
/// `group.scroll_finished`; `group.create` refuses grouped items. It also defers
/// nested scenes (ADR-0188): a scene placement is refused with `invalid_params`, and
/// OBS import skips and reports one.
/// 1.110 adds the control API catalog (ADR-0196).
/// 1.109 routes `ui.command.list` and `ui.command.run` to registered UI clients.
/// 1.108 adds optional input and output schemas to `api.describe`.
/// 1.102 adds the slide show source (ADR-0171 decision 9): the kind `slideshow`,
/// `media.next` and `media.previous`, and `index` and `count` on a media state
/// (1.101 is ADR-0168's).
/// 1.99 lets a media source take `on_return: "continue"` (ADR-0152 decision 6,
/// phase 5): on air again, it plays where it would be had it kept playing.
/// 1.98 adds `warm_up_ms` on a source in `source.list` (ADR-0152 decision 10): the
/// last time from Active to its first picture.
/// 1.97 adds the collection's kind outside studio mode (ADR-0153): `direct_kind` on
/// `collection.set_transition` and on the collection's `transition`.
/// 1.96 adds page input and Forget sign-in (ADR-0132): `browser.input` and
/// `browser.forget_sign_in`.
/// 1.95 adds source activity (ADR-0152): `source.set_activity` and
/// `source.get_activity`.
/// 1.94 adds scrolling (ADR-0150): `item.set_scroll`, the live `item.scroll_pause`,
/// `item.scroll_resume`, `item.scroll_restart` and `item.scroll_speed`, `scroll` on an
/// item's layout and the topic `item.scroll_finished`.
/// 1.92 changes leaving studio mode (ADR-0151): `canvas.set_preview {scene: null}`
/// while the program is held puts the scene back as it is on air, as one undo step.
/// 1.90 adds add-ons (ADR-0145): `addon.list`, `addon.install`, `addon.cancel`,
/// `addon.clean`, `addon.remove` and the topic `addon.changed`.
/// 1.89 adds the Stinger transition (ADR-0140): the kind `stinger`, `stinger` on
/// `collection.set_transition` and on the collection's transition, and the
/// `alpha_unsupported` warning.
/// 1.88 changes `item.remove` (ADR-0142): a picture's companion sound items in the
/// same scene go with it; the answer adds `removed_items` and `deleted_sources`.
/// 1.84 adds live text kinds (ADR-0129 decision 11): `text.timer`, and the text
/// settings `kind`, `fields`, `format`, `target`, `duration_ms` and `end_text` are
/// drawn.
/// 1.82 adds importing from OBS (ADR-0131 decision 12): `import.obs.scan`,
/// `import.obs.check` and `import.obs.run`.
/// 1.81 adds scene transitions (ADR-0128 decision 13): `collection.set_transition`,
/// `kind` and `duration_ms` on `scene.switch` and `canvas.transition`, `transition` on
/// `scene.list`, and the topic `transition.state`.
/// 1.63 adds pauses to markers (ADR-0124 decision 10): `pause_markers` in a recording
/// profile's `markers`, `while_paused` on `marker.add`'s answer, and marker times in
/// file time.
/// 1.62 adds the marker settings (ADR-0089): `markers` on a recording profile.
/// 1.83 adds playback controls of a media-file source (ADR-0108 decision 10):
/// `media.play`, `media.pause`, `media.seek`, `media.restart` and `media.state`.
/// 1.77 adds filter latency (ADR-0130 decision 9): `latency_ms` on audio filter types;
/// `filter_latency_ms`, `effective_offset_ms`, `uncompensated_ms`, and in `source.list`
/// `input_late_frames` and `input_resyncs` on a source; `effective_offset_ms` of
/// `sync.measure.changed` is the heard offset `h`.
/// 1.75 adds text sources (ADR-0129 decision 8): `kind: "text"` with `text` on
/// `source.add`, `source.set_text`, `text.fonts` and the error kinds `forbidden` (a
/// text source's `file` cannot be written through the API) and `not_ready`.
/// 1.74 adds the destinations of a stream (ADR-0127 decision 16): `stream.destinations`,
/// `stream.destination.start`, `stream.destination.stop`,
/// `stream.destination.set_enabled`, and `destinations` on a live stream's state.
/// 1.68 adds duplicating, resetting and pasting attributes of sources (ADR-0133):
/// `source.duplicate`, `source.reset`, `source.copy_attributes`,
/// `source.attributes_clipboard`, `source.paste_attributes`, `sources` on
/// `scene.duplicate` (whose answer gains `sources`) and the topic
/// `source.attributes_clipboard.changed`.
/// 1.67 adds holding a stream with a scene (ADR-0124 phase 2b): `picture: "scene"`,
/// `scene` and `sound` on `stream.hold` and `stream.hold_toggle`, `hold_scene` and
/// `hold_sound` in the stream settings, and `hold_picture`, `hold_scene`,
/// `hold_sound`, `hold_fallback`, `hold_sound_fallback` and `hold_fallback_reason` on
/// a live stream's state.
/// 1.66 adds measuring a source's sync offset and the offset remembered per audio
/// device (ADR-0126): `sync.measure_start`, `sync.measure_cancel`, the topic
/// `sync.measure.changed`, `sync.devices`, `sync.forget_device` and
/// `sync.apply_to_device_sources`.
/// 1.65 adds `hold_picture` to the stream settings (ADR-0124): what a hold sends
/// when it names no picture.
/// 1.64 adds holding a stream (ADR-0124): `stream.hold`, `stream.resume`,
/// `stream.hold_toggle`, `output.break_toggle`, `held` and `held_ms` on a live
/// stream's state, the outcome `held` and `kind` on an `outputs` entry.
/// 1.61 adds pausing a recording (ADR-0124): `record.pause`, `record.resume`,
/// `record.pause_toggle`, and `paused`, `paused_ms` and `recorded_ms` on a running
/// recording's state.
/// 1.60 adds `xmeml` (FCP7 XML) to `project.export` and `editor_project` (ADR-0089).
/// 1.59 adds the loudness settings (ADR-0092): `loudness` in `settings.get`,
/// `settings.set` and `settings.changed`, `target` and `true_peak_limit` on
/// `loudness.status`, and Show loudness saved.
/// 1.58 adds editor projects (ADR-0089): `project.export` and `editor_project` on a
/// recording profile.
/// 1.57 adds the export measurement to *Test this computer* (ADR-0087 step D2): the
/// part `export`, `exports` and `exports_skipped` on a finished run, and `calibrate`
/// on `record.estimate`'s rows.
/// 1.56 adds `setting` to `ui.settings.open` (settings search, spec
/// `settings-search.md`): open Settings at one card or setting.
/// 1.55 adds *Test this computer* (ADR-0087 step D1): `calibration.run`,
/// `calibration.cancel`, `calibration.status`, the topic `calibration.state`, and
/// `known_count` on `record.estimate`'s `max_tracks`.
/// 1.54 adds the start gate (ADR-0087 step C2b): `acknowledge_heavy` and
/// `on_hardware_limit` on `record.start`.
/// 1.53 adds the output cost estimate (ADR-0087 step C2a): `record.estimate`, and
/// `estimate` and `skipped` on `record.start`'s answer.
/// 1.52 adds separate picture files (ADR-0086 step 3.5, ADR-0117): `video`, `audio`
/// and `video_as` on `source.set_record_separately`, `record_tracks` on a source, the
/// `video` and `image` track roles and the skip reasons `limit`, `no_picture`,
/// `audio_only` and `open_failed`.
/// 1.51 adds `"mov"` on a recording profile (ADR-0085 step c).
/// 1.50 adds recording markers (ADR-0089): `marker.add` and `marker.remove`.
/// 1.49 adds recording protection (ADR-0090): `protection.status` and
/// `protection.changed`.
/// 1.48 adds scene levels (ADR-0091): `scene.audio.get`, `scene.audio.set`,
/// `scene.audio.own`, `scene.audio.shared`, `scene.audio.reset_source`, `own_audio` on
/// scene rows and `heard` on source rows.
/// 1.47 adds the loudness meter (ADR-0092 stage 1): `loudness.status`,
/// `loudness.set_enabled` and `loudness.reset`.
/// 1.46 adds separate files (ADR-0086): `source.set_record_separately`, `iso` on
/// `record.start`, `tracks` on a running recording and `record_separately` on a source.
/// 1.45 adds `"wav"` and `"flac"` on a recording profile (the mix with no picture).
/// 1.44 is the vertical canvas layouts.
/// 1.138 adds NDI source (`SourceKind::Ndi`, `SourceInfo::ndi`, ADR-0229).
/// 1.139 adds `host_on_air` on `guest.status` share rows (ADR-0208 rule 9).
/// 1.140 adds `guest.source.disconnect` (ADR-0233 decision 4).
/// 1.142 adds the voice check (ADR-0236): `voice_check.start`, `.set_goals`, `.apply`,
/// `.cancel`, `.status` and the state topic `voice_check.changed`.
/// 1.145 adds the zoom of a visible area (ADR-0242): `zoom` on `area.set` and its source
/// part, `source_zoom` and `scene_zoom` on `area.get`.
/// 1.146 adds `relay` on `guest.status`, `path` on its share and source rows and
/// `jitter_target_ms` on its source rows (ADR-0243).
/// 1.147 adds the host's picture limit, what a guest sends and the send and receive
/// rates on `guest.status`, and `max_short_side` on `guest.share` (ADR-0244).
/// 1.148 adds `automation.set_manual_hold`.
/// 1.149 adds device sends (ADR-0246): `device_send.list`, `.set`, `.remove`,
/// `.set_left_out` and the state topic `device_send.changed`.
/// 1.150 adds `cursor_track` to `settings.get`, `settings.set` and `settings.changed`
/// (ADR-0247, ADR-0249).
/// 1.151 adds `item.set_show_style` and the `show_style` of `source.list` rows (ADR-0252).
/// 1.152 adds the stream delay (ADR-0250): `stream.safe_cut`, `.safe_return`,
/// `.restore_delay`, `.end_now`; `delay_ms`, `delay_state`, `delay_held_ms` and
/// `delay_shrunk` on a live stream state; `stream_delay`, `safe_cut_target` and
/// `safe_scene` in the stream settings.
/// 1.153: `scene.remove` also deletes the sources the scene leaves placed nowhere and
/// answers `deleted_sources` (ADR-0260).
/// 1.154 adds `system.info` (ADR-0262): OS, CPU cores, memory and the GPU adapter.
/// 1.155 adds `item.set_opacity`.
/// 1.158 adds `permissions.status` (ADR-0141 decision 13): the OS permissions, read only.
/// 1.159 adds the stream's `adaptive_bitrate` setting and a stream's `bitrate` in
/// `protection.status` (ADR-0090 decision 5).
/// 1.163 adds the `media.state` topic (ADR-0200 decision 13, the media-ended trigger).
/// 1.164 adds `edit.apply` (ADR-0052 decision 7) and `scene` in `item.set_box`.
/// 1.165: optional `item` on `item.set_box`, `look.apply`, `source.duplicate`,
/// `source.copy_attributes`, `source.reset` and `source.fit_chrome`, and `item.move`
/// moves the named item (ADR-0189).
/// 1.166 adds bus filter chains and the master chain: `filter.add` with `bus`, and
/// `filters` and `latency_ms` on `bus.list` rows and its `main` (ADR-0097 decision 6,
/// ADR-0092 decision 2), and `leveler_gain` in `loudness.status` (ADR-0271).
/// 1.167: `source.set_settings` and `edit.apply` refuse a text source's `kind: "keys"`
/// (ADR-0266).
/// 1.168 adds `recording.render_cursor` and `settings.cursor_track.layer_size`
/// (ADR-0247 decisions 9 and 11).
/// 1.169 adds the `group.apply` operations `set_opacity`, `rotate` and
/// `set_show_style`, and `opacity` and `show_style` in `group.get` (ADR-0272).
/// 1.170 adds `addon.check`, the `addon.checked` topic, `language_list` in
/// `addon.list` and add-ons of kind `language` (ADR-0273 decision 10).
/// 1.171 adds `background` to an item style (`item.set_style`, `item.get`) and drops a
/// text source's `background` setting (ADR-0274).
/// 1.172 adds `srt` (state, reason and connection counters) to `source.list` rows
/// (ADR-0275 decision 10).
/// 1.173 adds `also` to a setting field's `shown_when` (several options show it) and
/// ignores a state trigger's scene kept with an event that is not a scene change.
/// 1.174 adds `browser_panel.*` (ADR-0278): a web page such as a live chat in a
/// dockable panel, never on air.
pub const PROTOCOL_VERSION: &str = "1.174";

/// Caps and timeouts (ADR-0044 decision 12). The defaults are the version 1 values in
/// the control API spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Connections at once, including closed ones whose request is still in flight.
    pub max_connections: usize,
    /// Of `max_connections`, how many only loopback and IPC peers can take.
    pub local_reserved_connections: usize,
    /// Remote connections not yet authenticated.
    pub max_pending_handshakes: usize,
    /// Connections per peer address (not applied on loopback or IPC).
    pub max_connections_per_address: usize,
    /// Time from connect to authenticated.
    pub handshake_timeout: Duration,
    /// Largest message before authentication.
    pub pre_auth_max_bytes: usize,
    /// Largest message after authentication.
    pub max_message_bytes: usize,
    /// Requests per second, sustained.
    pub request_rate: u32,
    /// Requests in a burst.
    pub request_burst: u32,
    /// `marker.add` calls per second per session, also the burst (protocol 1.50,
    /// ADR-0089 decision 11); more is `rate_limited`.
    pub marker_add_rate: u32,
    /// Requests waiting behind the one in flight (`busy` beyond).
    pub queue_len: usize,
    /// Answers waiting while the connection does not take messages; beyond, the
    /// connection is closed as too slow.
    pub max_pending_answers: usize,
    /// Unread messages per connection in the transport inbox.
    pub inbox_quota: usize,
    /// Delay after the first failed authentication from an address; doubles per
    /// failure.
    pub backoff_base: Duration,
    /// Longest delay.
    pub backoff_max: Duration,
    /// Addresses remembered for back-off.
    pub backoff_addresses: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_connections: 64,
            local_reserved_connections: 8,
            max_pending_handshakes: 16,
            max_connections_per_address: 8,
            handshake_timeout: Duration::from_secs(10),
            pre_auth_max_bytes: 4 * 1024,
            max_message_bytes: 1024 * 1024,
            request_rate: 50,
            request_burst: 100,
            marker_add_rate: 2,
            queue_len: 16,
            max_pending_answers: 64,
            inbox_quota: 8,
            backoff_base: Duration::from_millis(500),
            backoff_max: Duration::from_secs(30),
            backoff_addresses: 1024,
        }
    }
}

/// How the server runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// Caps and timeouts.
    pub limits: Limits,
    /// The visible "Allow remote admin" setting: remote tokens keep `admin`.
    pub allow_remote_admin: bool,
    /// The server's name and version, sent after authentication.
    pub server: ClientInfo,
    /// A random id of this server run; `seq` counters restart with it.
    pub instance: String,
}

impl ServerConfig {
    /// Default limits, remote admin off, and a random instance id.
    pub fn new(server: ClientInfo) -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)?;
        let instance = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self {
            limits: Limits::default(),
            allow_remote_admin: false,
            server,
            instance,
        })
    }
}

/// Something the server logs: connections, authentication and privileged calls, with
/// the token name (ADR-0044, "Exposure and limits"). Never contains a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditEvent {
    /// A connection was accepted.
    Connected {
        /// The connection.
        conn: ConnectionId,
        /// Who it is.
        peer: PeerInfo,
    },
    /// A connection was authenticated.
    Authenticated {
        /// The connection.
        conn: ConnectionId,
        /// The token's name; `None` for a same-user IPC peer.
        token: Option<String>,
        /// The token's kind (ADR-0134); `None` for a same-user IPC peer.
        kind: Option<TokenKind>,
        /// The name the client reported in `session.hello`: untrusted, for display
        /// after cleaning only (ADR-0134 decision 7), never an identity.
        client: Option<String>,
        /// What it may do.
        scopes: ScopeSet,
    },
    /// An authentication failed.
    AuthFailed {
        /// The connection.
        conn: ConnectionId,
        /// The peer's address, when it has one.
        address: Option<String>,
    },
    /// A call with `admin`, `plugins` or `tokens`.
    Privileged {
        /// The connection.
        conn: ConnectionId,
        /// The token's name; `None` for a same-user IPC peer.
        token: Option<String>,
        /// The token's kind (ADR-0134); `None` for a same-user IPC peer.
        kind: Option<TokenKind>,
        /// The method.
        method: &'static str,
        /// The explicit file path, for `record.start_to_file`.
        detail: Option<String>,
    },
    /// A `live` or `destructive` call, admitted (ADR-0052 decision 5).
    Irreversible {
        /// The connection.
        conn: ConnectionId,
        /// The token's name; `None` for a same-user IPC peer.
        token: Option<String>,
        /// The token's kind (ADR-0134); `None` for a same-user IPC peer.
        kind: Option<TokenKind>,
        /// The method.
        method: &'static str,
    },
    /// A call refused with `not_permitted` (ADR-0052 decision 5).
    NotPermitted {
        /// The connection.
        conn: ConnectionId,
        /// The token's name; `None` for a same-user IPC peer.
        token: Option<String>,
        /// The token's kind (ADR-0134); `None` for a same-user IPC peer.
        kind: Option<TokenKind>,
        /// The method.
        method: &'static str,
        /// `data.reason`: `irreversible`, later `on_air` and `network`.
        reason: &'static str,
    },
    /// The server closed a connection.
    Closed {
        /// The connection.
        conn: ConnectionId,
        /// Why.
        reason: CloseReason,
    },
    /// A connection went away.
    Disconnected {
        /// The connection.
        conn: ConnectionId,
    },
}

/// What the API thread does for the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Resolve this client-scoped request on one UI client.
    Ui(crate::ui::UiForwarded),
    /// Send this command to the control thread (and wake it).
    Forward(Forwarded),
    /// Store this subscriber mask where the control thread reads it. Comes before the
    /// `Forward` of the subscribe that needs it. Sampled topics are not in this mask.
    SetMask(TopicSet),
    /// Sampled topics clients subscribe to (`audio.levels`). The control thread reads
    /// this to keep meters attached; it does not publish those topics itself.
    SetSampled(TopicSet),
    /// Log this.
    Audit(AuditEvent),
}

/// Reads a latest-value topic (`audio.levels`) from read-only, lock-free handles the
/// composition root provides. Runs on the API thread; never wakes the control thread.
pub trait Sampler: Send {
    /// The topic's current value, or `None` when there is nothing to send.
    fn sample(&mut self, topic: Topic) -> Option<EventPayload>;
}

/// Server input.
#[derive(Debug)]
pub enum Input {
    /// A targeted UI client's asynchronous resolution.
    Ui(crate::ui::UiResolved),
    /// From a transport.
    Transport(TransportEvent),
    /// From the control thread.
    Reply(Reply),
    /// From the event slots.
    Events(Vec<Event>),
}

#[derive(Debug, Clone)]
enum Phase {
    AwaitHello,
    AwaitAuth,
    Ready {
        scopes: ScopeSet,
        /// "Allow actions that cannot be undone" (ADR-0052 decision 4).
        irreversible: bool,
        /// The token the session authenticated with; `None` for a tokenless
        /// same-user IPC session.
        token: Option<Bound>,
    },
    Closed,
}

/// The stored entry a session authenticated with, as it was then.
#[derive(Debug, Clone)]
struct Bound {
    name: String,
    hash: TokenHash,
    /// Stored scopes, before channel limits.
    scopes: ScopeSet,
    irreversible: bool,
    kind: TokenKind,
}

enum Queued {
    Ui(RequestId, crate::ui::UiRequest),
    Answer(RequestId, Result<Response, ApiError>),
    Local(RequestId, Request),
    Forward(RequestId, Command),
}

struct PendingAuth {
    id: RequestId,
    token: String,
    not_before: Timestamp,
}

/// Token bucket in millionths of a request.
struct Bucket {
    level: u64,
    at: Timestamp,
}

/// Refills `bucket` at `rate` per second up to `burst`, then takes one request.
fn refill_and_take(bucket: &mut Bucket, now: Timestamp, rate: u32, burst: u32) -> bool {
    let elapsed = now.saturating_since(bucket.at);
    let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
    let refill = nanos.saturating_mul(u64::from(rate)) / 1000;
    let cap = u64::from(burst) * MICRO;
    bucket.level = bucket.level.saturating_add(refill).min(cap);
    bucket.at = now;
    if bucket.level >= MICRO {
        bucket.level -= MICRO;
        true
    } else {
        false
    }
}

#[derive(Default)]
struct Outgoing {
    blocked: bool,
    answers: VecDeque<Arc<str>>,
    events: BTreeMap<StateKey, Arc<str>>,
}

struct Sampling {
    interval: Duration,
    next: Timestamp,
}

struct Session {
    peer: PeerInfo,
    /// Back-off and per-address key: the address, or its /64 for IPv6.
    address_key: Option<String>,
    sender: Box<dyn ConnectionSender>,
    limit: MessageLimit,
    phase: Phase,
    handshake_deadline: Timestamp,
    transport_closed: bool,
    pending_auth: Option<PendingAuth>,
    /// A same-user IPC session authenticated by `session.hello` that has sent no
    /// other request yet: it may still narrow itself to a token (protocol 1.73,
    /// ADR-0052 decision 3).
    narrowable: bool,
    /// `session.hello`'s `client.name` (untrusted).
    client: Option<String>,
    queue: VecDeque<Queued>,
    /// The method of the request in flight, for auditing the control thread's
    /// `not_permitted` refusals.
    in_flight_method: Option<&'static str>,
    in_flight: bool,
    pending_ui: Option<PendingUi>,
    ui_ticket: Option<crate::ui::UiTicket>,
    ui_commands: VecDeque<Command>,
    bucket: Bucket,
    /// `marker.add` only (protocol 1.50).
    marker_bucket: Bucket,
    out: Outgoing,
    topics: TopicSet,
    sampled: BTreeMap<Topic, Sampling>,
}

impl Session {
    fn is_handshaking(&self) -> bool {
        matches!(self.phase, Phase::AwaitHello | Phase::AwaitAuth)
    }

    fn token_name(&self) -> Option<String> {
        match &self.phase {
            Phase::Ready { token, .. } => token.as_ref().map(|t| t.name.clone()),
            _ => None,
        }
    }

    fn token_kind(&self) -> Option<TokenKind> {
        match &self.phase {
            Phase::Ready { token, .. } => token.as_ref().map(|t| t.kind),
            _ => None,
        }
    }
}

struct Backoff {
    failures: u32,
    until: Timestamp,
}

const MICRO: u64 = 1_000_000;

/// The control API server's sessions. One per API thread.
pub struct Server {
    ui_serial: u64,
    config: ServerConfig,
    codec: Box<dyn Codec>,
    tokens: TokenStore,
    /// ADR-0134 decision 2.
    ai_tools_started: bool,
    tokenless_ipc: bool,
    sessions: BTreeMap<ConnectionId, Session>,
    budget: Arc<ConnectionBudget>,
    backoff: HashMap<String, Backoff>,
    mask: TopicSet,
    /// Sampled topics (`audio.levels`) the ready sessions subscribe to.
    sampled: TopicSet,
    sample_seq: u64,
    /// `audio.levels` rows last encoded, and the connections that were sent them.
    /// A later sample is not encoded when the rows match and every connection due
    /// now was in that send. A connection that has not been sent them still gets
    /// this sample. `None` after a sample with no rows, so the next rows are sent
    /// even when the numbers repeat.
    levels_sent: Option<(Vec<SourceLevels>, Vec<ConnectionId>)>,
    sampler: Option<Box<dyn Sampler>>,
    actions: VecDeque<Action>,
}

impl Server {
    /// A server with the JSON codec and no sampler.
    pub fn new(config: ServerConfig, tokens: impl Into<TokenSlot>) -> Self {
        let TokenSlot {
            store: tokens,
            ai_tools_started,
            tokenless_ipc,
        } = tokens.into();
        let budget = Arc::new(ConnectionBudget::with_local_reserve(
            config.limits.max_connections,
            config.limits.local_reserved_connections,
        ));
        Self {
            ui_serial: 0,
            config,
            codec: Box::new(JsonCodec),
            tokens,
            ai_tools_started,
            tokenless_ipc,
            sessions: BTreeMap::new(),
            budget,
            backoff: HashMap::new(),
            mask: TopicSet::EMPTY,
            sampled: TopicSet::EMPTY,
            sample_seq: 0,
            levels_sent: None,
            sampler: None,
            actions: VecDeque::new(),
        }
    }

    /// Samples latest-value topics with `sampler`.
    pub fn with_sampler(mut self, sampler: Box<dyn Sampler>) -> Self {
        self.sampler = Some(sampler);
        self
    }

    /// The connection budget to give the transport inbox.
    pub fn budget(&self) -> Arc<ConnectionBudget> {
        self.budget.clone()
    }

    /// The configuration.
    pub fn config(&self) -> &ServerConfig {
        &self.config
    }

    /// Changes `allow_remote_admin` for sessions that authenticate from now on (the
    /// WebSocket transport restarts with the new network settings, ADR-0134
    /// decision 2).
    pub fn set_allow_remote_admin(&mut self, allow: bool) {
        self.config.allow_remote_admin = allow;
    }

    /// Sessions the server still holds (open, or closed with a request in flight).
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// The union of state topics API sessions subscribe to.
    pub fn mask(&self) -> TopicSet {
        self.mask
    }

    /// The next action for the API thread.
    pub fn next_action(&mut self) -> Option<Action> {
        self.actions.pop_front()
    }

    /// Replaces the token store, with AI tools stopped and tokenless IPC. Sessions of
    /// tokens no longer in it are closed.
    pub fn set_tokens(&mut self, tokens: TokenStore) {
        self.set_slot(tokens.into());
    }

    /// Replaces the token store and the AI tools flags (ADR-0134 decision 2). Sessions
    /// of tokens no longer in it, or changed, are closed (`Revoked`); sessions of the
    /// AI tools token when AI tools are stopped (`AiToolsStopped`); tokenless IPC
    /// sessions when tokenless IPC turns off (`ServerStopping`).
    pub fn set_slot(&mut self, slot: TokenSlot) {
        self.tokens = slot.store;
        self.ai_tools_started = slot.ai_tools_started;
        self.tokenless_ipc = slot.tokenless_ipc;
        let mut closing: Vec<(ConnectionId, CloseReason)> = Vec::new();
        for (conn, s) in &self.sessions {
            let Phase::Ready { token, .. } = &s.phase else {
                continue;
            };
            match token {
                // Revoked, renamed or re-scoped: the session ends; the client
                // reconnects with what the token allows now.
                Some(t)
                    if !self.tokens.entries().iter().any(|e| {
                        e.hash == t.hash
                            && e.name == t.name
                            && e.scopes == t.scopes
                            && e.irreversible == t.irreversible
                            && e.kind == t.kind
                    }) =>
                {
                    closing.push((*conn, CloseReason::Revoked));
                }
                Some(t) if t.kind == TokenKind::AiTools && !self.ai_tools_started => {
                    closing.push((*conn, CloseReason::AiToolsStopped));
                }
                None if !self.tokenless_ipc => {
                    closing.push((*conn, CloseReason::ServerStopping));
                }
                _ => {}
            }
        }
        for (conn, reason) in closing {
            self.close(conn, reason);
        }
    }

    /// Closes every connection (the server stops).
    pub fn shutdown(&mut self) {
        let conns: Vec<ConnectionId> = self.sessions.keys().copied().collect();
        for conn in conns {
            self.close(conn, CloseReason::ServerStopping);
        }
    }

    /// When [`Server::advance`] must run next: the earliest handshake timeout, delayed
    /// authentication or sampling time; `None` when nothing is due (no wake-up).
    pub fn next_deadline(&self) -> Option<Timestamp> {
        let mut next: Option<Timestamp> = None;
        let mut take = |t: Timestamp| next = Some(next.map_or(t, |n| n.min(t)));
        for s in self.sessions.values() {
            if s.is_handshaking() {
                take(s.handshake_deadline);
            }
            if let Some(p) = &s.pending_auth {
                take(p.not_before);
            }
            if matches!(s.phase, Phase::Ready { .. }) && self.sampler.is_some() {
                for sampling in s.sampled.values() {
                    take(sampling.next);
                }
            }
        }
        next
    }

    /// Handles one input at time `now`.
    pub fn handle(&mut self, input: Input, now: Timestamp) {
        match input {
            Input::Transport(TransportEvent::Connected {
                id,
                peer,
                sender,
                limit,
            }) => {
                self.connected(id, peer, sender, limit, now);
            }
            Input::Transport(TransportEvent::Message { id, text }) => self.message(id, &text, now),
            Input::Transport(TransportEvent::Oversized { id, .. }) => self.oversized(id),
            Input::Transport(TransportEvent::Writable { id }) => {
                if let Some(s) = self.sessions.get_mut(&id) {
                    s.out.blocked = false;
                }
                self.flush(id);
            }
            Input::Transport(TransportEvent::Closed { id }) => self.transport_closed(id),
            Input::Reply(reply) => self.reply(reply, now),
            Input::Ui(resolved) => self.resolve_ui(resolved, now),
            Input::Events(events) => self.events(&events),
        }
    }

    /// Runs what is due at `now`: handshake timeouts, delayed authentications,
    /// sampling.
    pub fn advance(&mut self, now: Timestamp) {
        let conns: Vec<ConnectionId> = self.sessions.keys().copied().collect();
        for conn in conns {
            let Some(s) = self.sessions.get_mut(&conn) else {
                continue;
            };
            if s.is_handshaking() && now >= s.handshake_deadline {
                self.close(conn, CloseReason::HandshakeTimeout);
                continue;
            }
            if s.pending_auth.as_ref().is_some_and(|p| now >= p.not_before) {
                // Another attempt from the address may have failed meanwhile: then this
                // one waits for the new delay, so parallel attempts gain nothing.
                let until = s
                    .address_key
                    .as_ref()
                    .and_then(|a| self.backoff.get(a))
                    .map(|b| b.until);
                match until {
                    Some(until) if until > now => {
                        if let Some(p) = s.pending_auth.as_mut() {
                            p.not_before = until;
                        }
                    }
                    _ => {
                        if let Some(p) = s.pending_auth.take() {
                            self.authenticate(conn, p.id, &p.token, now);
                        }
                    }
                }
            }
        }
        self.sample(now);
    }

    fn connected(
        &mut self,
        conn: ConnectionId,
        peer: PeerInfo,
        sender: Box<dyn ConnectionSender>,
        limit: MessageLimit,
        now: Timestamp,
    ) {
        let limits = &self.config.limits;
        let address_key = peer
            .address
            .as_deref()
            .filter(|_| !peer.is_local())
            .map(address_key);
        // The pending-handshake cap counts and refuses remote peers only, so remote
        // clients cannot lock out loopback and IPC clients (decision 12). Local peers
        // are bounded by the connection budget, which remote peers cannot fill without
        // a token: at most this many of its slots are unauthenticated remote ones.
        let remote_pending = self
            .sessions
            .values()
            .filter(|s| s.is_handshaking() && !s.peer.is_local())
            .count();
        let same_address = match &address_key {
            Some(key) => self
                .sessions
                .values()
                .filter(|s| !matches!(s.phase, Phase::Closed))
                .filter(|s| s.address_key.as_ref() == Some(key))
                .count(),
            None => 0,
        };
        let refuse = !peer.is_local()
            && (remote_pending >= limits.max_pending_handshakes
                || same_address >= limits.max_connections_per_address);
        self.actions.push_back(Action::Audit(AuditEvent::Connected {
            conn,
            peer: peer.clone(),
        }));
        self.sessions.insert(
            conn,
            Session {
                peer,
                address_key,
                sender,
                limit,
                phase: Phase::AwaitHello,
                handshake_deadline: now + limits.handshake_timeout,
                transport_closed: false,
                pending_auth: None,
                narrowable: false,
                client: None,
                in_flight_method: None,
                queue: VecDeque::new(),
                in_flight: false,
                pending_ui: None,
                ui_ticket: None,
                ui_commands: VecDeque::new(),
                bucket: Bucket {
                    level: u64::from(limits.request_burst) * MICRO,
                    at: now,
                },
                marker_bucket: Bucket {
                    level: u64::from(limits.marker_add_rate) * MICRO,
                    at: now,
                },
                out: Outgoing::default(),
                topics: TopicSet::EMPTY,
                sampled: BTreeMap::new(),
            },
        );
        if refuse {
            self.close(conn, CloseReason::TooManyConnections);
        }
    }

    fn message(&mut self, conn: ConnectionId, text: &str, now: Timestamp) {
        let limits = self.config.limits.clone();
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        let handshaking = s.is_handshaking();
        match s.phase {
            Phase::Closed => return,
            _ if handshaking && text.len() > limits.pre_auth_max_bytes => {
                self.close(conn, CloseReason::MessageTooLarge);
                return;
            }
            _ if text.len() > limits.max_message_bytes => {
                let e = ApiError::new(ErrorKind::MessageTooLarge, "message too large");
                self.send_now(conn, None, Err(e));
                return;
            }
            _ => {}
        }
        let decoded = self.codec.decode(text);
        let id = match &decoded {
            Ok(i) => Some(i.id.clone()),
            Err(m) => m.id.clone(),
        };
        if !self.take_request(conn, now) {
            let e = ApiError::new(ErrorKind::RateLimited, "too many requests");
            self.send_now(conn, id.as_ref(), Err(e));
            return;
        }
        let marker = matches!(
            &decoded,
            Ok(i) if matches!(i.request, Request::Command(Command::MarkerAdd(_)))
        );
        if marker && !self.take_marker(conn, now) {
            let e = ApiError::new(
                ErrorKind::RateLimited,
                "too many markers: at most 2 a second",
            );
            self.send_now(conn, id.as_ref(), Err(e));
            return;
        }
        let incoming = match decoded {
            Ok(i) => i,
            Err(mut m) => {
                let handshake_method = m
                    .method
                    .as_deref()
                    .is_some_and(|name| name.starts_with("session."));
                if handshaking && m.method.is_some() && !handshake_method {
                    // Before authentication only the handshake is revealed (decision 9):
                    // no method list, no parameter schema.
                    m.error = ApiError::new(
                        ErrorKind::NotAuthenticated,
                        "send session.hello, then session.authenticate",
                    );
                }
                let ready = self
                    .sessions
                    .get(&conn)
                    .is_some_and(|s| matches!(s.phase, Phase::Ready { .. }));
                match (ready, m.id) {
                    // An answer with an id waits its turn behind the request in flight.
                    (true, Some(id)) => self.enqueue(conn, Queued::Answer(id, Err(m.error)), now),
                    (_, id) => self.send_now(conn, id.as_ref(), Err(m.error)),
                }
                return;
            }
        };
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        match (s.phase.clone(), incoming.request) {
            (Phase::AwaitHello, Request::Hello(hello)) => {
                let speaks_v1 = hello
                    .protocols
                    .iter()
                    .any(|p| p == "1" || p.starts_with("1."));
                if !speaks_v1 {
                    let e = ApiError::new(
                        ErrorKind::UnsupportedProtocol,
                        format!("this server speaks protocol {PROTOCOL_VERSION}"),
                    );
                    self.send_now(conn, Some(&incoming.id), Err(e));
                    self.close(conn, CloseReason::UnsupportedProtocol);
                    return;
                }
                s.client = Some(hello.client.name.clone());
                // While only AI tools are started, IPC is token-only (ADR-0134
                // decision 2): hello grants nothing and authentication follows.
                let same_user = s.peer.is_same_user_ipc() && self.tokenless_ipc;
                let scopes = same_user.then_some(ScopeSet::ALL);
                if let Some(scopes) = scopes {
                    s.phase = Phase::Ready {
                        scopes,
                        irreversible: true,
                        token: None,
                    };
                    s.narrowable = true;
                    s.limit.set(limits.max_message_bytes);
                    self.actions
                        .push_back(Action::Audit(AuditEvent::Authenticated {
                            conn,
                            token: None,
                            kind: None,
                            client: s.client.clone(),
                            scopes,
                        }));
                } else {
                    s.phase = Phase::AwaitAuth;
                }
                let result = HelloResult {
                    protocol: PROTOCOL_VERSION.into(),
                    instance: self.config.instance.clone(),
                    scopes,
                };
                self.send_now(conn, Some(&incoming.id), Ok(Response::Hello(result)));
            }
            (Phase::AwaitAuth, Request::Authenticate(auth)) => {
                if s.pending_auth.is_some() {
                    let e = ApiError::new(ErrorKind::Busy, "authentication in progress");
                    self.send_now(conn, Some(&incoming.id), Err(e));
                    return;
                }
                let not_before = s
                    .address_key
                    .as_ref()
                    .and_then(|a| self.backoff.get(a))
                    .map_or(now, |b| b.until);
                if now >= not_before {
                    self.authenticate(conn, incoming.id, &auth.token, now);
                } else if let Some(s) = self.sessions.get_mut(&conn) {
                    s.pending_auth = Some(PendingAuth {
                        id: incoming.id,
                        token: auth.token,
                        not_before,
                    });
                }
            }
            (Phase::AwaitHello | Phase::AwaitAuth, _) => {
                let e = ApiError::new(
                    ErrorKind::NotAuthenticated,
                    "send session.hello, then session.authenticate",
                );
                self.send_now(conn, Some(&incoming.id), Err(e));
            }
            (Phase::Ready { .. }, Request::Authenticate(auth)) if s.narrowable => {
                s.narrowable = false;
                self.narrow(conn, incoming.id, &auth.token);
            }
            (Phase::Ready { scopes, .. }, request) => {
                s.narrowable = false;
                if s.queue.len() >= limits.queue_len {
                    let e = ApiError::new(ErrorKind::Busy, "request queue full");
                    self.send_now(conn, Some(&incoming.id), Err(e));
                    return;
                }
                let queued = match admit(incoming.id, request, scopes) {
                    Queued::Forward(id, command) => self.admit_engine(conn, id, command),
                    other => other,
                };
                self.enqueue(conn, queued, now);
            }
            (Phase::Closed, _) => {}
        }
    }

    /// Queues an answer or request behind the one in flight (`busy` when full).
    fn enqueue(&mut self, conn: ConnectionId, queued: Queued, now: Timestamp) {
        let max = self.config.limits.queue_len;
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        if s.queue.len() >= max {
            let id = match &queued {
                Queued::Answer(id, _)
                | Queued::Local(id, _)
                | Queued::Forward(id, _)
                | Queued::Ui(id, _) => id.clone(),
            };
            let e = ApiError::new(ErrorKind::Busy, "request queue full");
            self.send_now(conn, Some(&id), Err(e));
            return;
        }
        s.queue.push_back(queued);
        self.pump(conn, now);
    }

    /// A message over the connection's limit, dropped by the transport.
    fn oversized(&mut self, conn: ConnectionId) {
        let Some(s) = self.sessions.get(&conn) else {
            return;
        };
        match s.phase {
            Phase::Closed => {}
            Phase::AwaitHello | Phase::AwaitAuth => self.close(conn, CloseReason::MessageTooLarge),
            Phase::Ready { .. } => {
                let e = ApiError::new(ErrorKind::MessageTooLarge, "message too large");
                self.send_now(conn, None, Err(e));
            }
        }
    }

    fn take_request(&mut self, conn: ConnectionId, now: Timestamp) -> bool {
        let limits = &self.config.limits;
        let Some(s) = self.sessions.get_mut(&conn) else {
            return false;
        };
        refill_and_take(
            &mut s.bucket,
            now,
            limits.request_rate,
            limits.request_burst,
        )
    }

    /// One `marker.add` from the session's own bucket (ADR-0089 decision 11).
    fn take_marker(&mut self, conn: ConnectionId, now: Timestamp) -> bool {
        let rate = self.config.limits.marker_add_rate;
        let Some(s) = self.sessions.get_mut(&conn) else {
            return false;
        };
        refill_and_take(&mut s.marker_bucket, now, rate, rate)
    }

    fn authenticate(&mut self, conn: ConnectionId, id: RequestId, token: &str, now: Timestamp) {
        self.bind_token(conn, id, token, Some(now));
    }

    /// Narrows a same-user IPC session to a token's scopes for the rest of its life
    /// (protocol 1.73, ADR-0052 decision 3). Only reached before any other request
    /// was admitted, so nothing ran with all scopes after the client chose a token.
    /// A wrong token fails as on any channel; IPC has no back-off (same user,
    /// 256-bit tokens).
    fn narrow(&mut self, conn: ConnectionId, id: RequestId, token: &str) {
        self.bind_token(conn, id, token, None);
    }

    /// `session.authenticate`: binds the session to the stored entry of `token`.
    /// `now` is `Some` on the authenticating path (failures count for back-off, and
    /// the message limit grows), `None` when narrowing.
    ///
    /// The AI tools token (ADR-0134 decision 3) is accepted only on a same-user IPC
    /// session; on any other it fails like an unknown token. On IPC, after its hash
    /// matched and only then, a stopped AI tools gives `not_permitted` with
    /// `data.reason: "ai_tools_off"` and closes: the one non-uniform refusal, for a
    /// peer that could read the token file anyway.
    fn bind_token(
        &mut self,
        conn: ConnectionId,
        id: RequestId,
        token: &str,
        now: Option<Timestamp>,
    ) {
        let allow_remote_admin = self.config.allow_remote_admin;
        let max_message = self.config.limits.max_message_bytes;
        let ai_tools_started = self.ai_tools_started;
        let entry = self.tokens.verify(token).map(|e| Bound {
            name: e.name.clone(),
            hash: e.hash,
            scopes: e.scopes,
            irreversible: e.irreversible,
            kind: e.kind,
        });
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        let same_user = s.peer.is_same_user_ipc();
        let entry = entry.filter(|e| e.kind == TokenKind::User || same_user);
        match entry {
            Some(bound) if bound.kind == TokenKind::AiTools && !ai_tools_started => {
                let mut data = serde_json::Map::new();
                data.insert("reason".into(), "ai_tools_off".into());
                let e = ApiError::with_data(
                    ErrorKind::NotPermitted,
                    "AI tools are stopped in RBS: press Start in Settings, AI tools",
                    data,
                );
                self.send_now(conn, Some(&id), Err(e));
                self.close(conn, CloseReason::AiToolsStopped);
            }
            Some(bound) => {
                let scopes = bound
                    .scopes
                    .for_channel(s.peer.is_local(), allow_remote_admin);
                let irreversible = bound.irreversible;
                let name = bound.name.clone();
                let kind = bound.kind;
                s.phase = Phase::Ready {
                    scopes,
                    irreversible,
                    token: Some(bound),
                };
                if now.is_some() {
                    s.limit.set(max_message);
                }
                self.actions
                    .push_back(Action::Audit(AuditEvent::Authenticated {
                        conn,
                        token: Some(name),
                        kind: Some(kind),
                        client: s.client.clone(),
                        scopes,
                    }));
                let result = AuthResult {
                    scopes,
                    irreversible,
                    server: self.config.server.clone(),
                };
                self.send_now(conn, Some(&id), Ok(Response::Authenticated(result)));
            }
            None => {
                let address = s.peer.address.clone();
                if let (Some(now), Some(key)) = (now, s.address_key.clone()) {
                    self.record_failure(key, now);
                }
                self.actions
                    .push_back(Action::Audit(AuditEvent::AuthFailed { conn, address }));
                let e = ApiError::new(ErrorKind::AuthFailed, "authentication failed");
                self.send_now(conn, Some(&id), Err(e));
                self.close(conn, CloseReason::AuthFailed);
            }
        }
    }

    fn record_failure(&mut self, address: String, now: Timestamp) {
        let limits = &self.config.limits;
        // Forget an address once its delay ended longer ago than the longest delay.
        let quiet = limits.backoff_max;
        self.backoff
            .retain(|_, b| now.saturating_since(b.until) <= quiet);
        if self.backoff.len() >= limits.backoff_addresses && !self.backoff.contains_key(&address) {
            if let Some(oldest) = self
                .backoff
                .iter()
                .min_by_key(|(_, b)| b.until)
                .map(|(a, _)| a.clone())
            {
                self.backoff.remove(&oldest);
            }
        }
        let b = self.backoff.entry(address).or_insert(Backoff {
            failures: 0,
            until: now,
        });
        b.failures = b.failures.saturating_add(1);
        let factor = 1u32 << (b.failures - 1).min(16);
        let delay = limits
            .backoff_base
            .saturating_mul(factor)
            .min(limits.backoff_max);
        b.until = now + delay;
    }

    /// Answers queued requests in order until one is forwarded and in flight.
    fn pump(&mut self, conn: ConnectionId, now: Timestamp) {
        loop {
            let Some(s) = self.sessions.get_mut(&conn) else {
                return;
            };
            if s.in_flight || !matches!(s.phase, Phase::Ready { .. }) {
                return;
            }
            let Some(next) = s.queue.pop_front() else {
                return;
            };
            match next {
                Queued::Answer(id, result) => self.send_now(conn, Some(&id), result),
                Queued::Local(id, Request::Unsubscribe(u)) => {
                    for t in u.topics {
                        s.topics = s.topics.without(t);
                        s.sampled.remove(&t);
                    }
                    self.update_mask();
                    self.send_now(conn, Some(&id), Ok(Response::Done(Empty {})));
                }
                Queued::Local(id, Request::Describe(params)) => {
                    let answer = describe(&params).map(Response::Describe);
                    self.send_now(conn, Some(&id), answer);
                }
                Queued::Local(id, _) => {
                    self.send_now(
                        conn,
                        Some(&id),
                        Err(ApiError::new(
                            ErrorKind::Internal,
                            "unexpected local request",
                        )),
                    );
                }
                Queued::Ui(id, request) => {
                    self.forward_ui(conn, id, request);
                    return;
                }
                Queued::Forward(id, command) => {
                    if s.ui_ticket
                        .as_ref()
                        .is_some_and(|ticket| !ticket.is_active())
                    {
                        self.reply(
                            Reply {
                                conn,
                                id,
                                result: Err(ApiError::new(
                                    ErrorKind::Conflict,
                                    "the UI request was cancelled",
                                )),
                            },
                            now,
                        );
                        return;
                    }
                    let Phase::Ready {
                        scopes,
                        irreversible,
                        token,
                        ..
                    } = &s.phase
                    else {
                        return;
                    };
                    let caller = Caller {
                        token: token.as_ref().map(|t| t.name.clone()),
                        irreversible: *irreversible,
                        scopes: *scopes,
                        remote: !s.peer.is_local(),
                        automation: None,
                    };
                    if let Command::EventsSubscribe(sub) = &command {
                        for t in &sub.topics {
                            s.topics = s.topics.with(*t);
                            if t.is_sampled() {
                                let hz = sub
                                    .rates
                                    .get(t)
                                    .copied()
                                    .unwrap_or(t.max_rate_hz())
                                    .clamp(1, t.max_rate_hz());
                                let interval = Duration::from_secs(1) / hz;
                                s.sampled.insert(
                                    *t,
                                    Sampling {
                                        interval,
                                        next: now + interval,
                                    },
                                );
                            }
                        }
                        self.update_mask();
                    }
                    if let Some(s) = self.sessions.get_mut(&conn) {
                        s.in_flight = true;
                        s.in_flight_method = Some(command.method());
                    }
                    self.actions.push_back(Action::Forward(Forwarded {
                        conn,
                        id,
                        command,
                        caller,
                    }));
                    return;
                }
            }
        }
    }

    fn reply(&mut self, reply: Reply, now: Timestamp) {
        let Reply {
            conn,
            id,
            mut result,
        } = reply;
        if self
            .sessions
            .get(&conn)
            .and_then(|session| session.ui_ticket.as_ref())
            .is_some_and(|ticket| !ticket.is_active())
        {
            result = Err(ApiError::new(
                ErrorKind::Conflict,
                "the UI request was cancelled",
            ));
        }
        if self.continue_ui(conn, &id, &result, now) {
            return;
        }
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        s.in_flight = false;
        if let Some(ticket) = s.ui_ticket.take() {
            ticket.cancel();
        }
        let method = s.in_flight_method.take();
        // A refusal made on the control thread is audited here, as it is forwarded
        // (ADR-0052 decision 5).
        if let (Err(e), Some(method)) = (&result, method)
            && e.kind == ErrorKind::NotPermitted
        {
            let reason = match e
                .data
                .as_ref()
                .and_then(|d| d.get("reason"))
                .and_then(|r| r.as_str())
            {
                Some("on_air") => "on_air",
                Some("network") => "network",
                Some("scopes") => "scopes",
                _ => "irreversible",
            };
            let token = s.token_name();
            let kind = s.token_kind();
            self.actions
                .push_back(Action::Audit(AuditEvent::NotPermitted {
                    conn,
                    token,
                    kind,
                    method,
                    reason,
                }));
        }
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        if matches!(s.phase, Phase::Closed) {
            self.forget_if_done(conn);
            return;
        }
        self.send_now(conn, Some(&id), result);
        self.pump(conn, now);
    }

    fn events(&mut self, events: &[Event]) {
        for event in events {
            let key = event.key();
            let conns: Vec<ConnectionId> = self
                .sessions
                .iter()
                .filter(|(_, s)| matches!(s.phase, Phase::Ready { .. }))
                .filter(|(_, s)| s.topics.contains(key.topic))
                .map(|(c, _)| *c)
                .collect();
            // Nobody subscribes to this topic: skip the encode (G-10).
            if conns.is_empty() {
                continue;
            }
            let text: Arc<str> = self.codec.encode_event(event).into();
            for conn in conns {
                self.send_event(conn, key, &text);
            }
        }
    }

    fn sample(&mut self, now: Timestamp) {
        let Some(mut sampler) = self.sampler.take() else {
            return;
        };
        for topic in Topic::ALL.into_iter().filter(|t| t.is_sampled()) {
            let due: Vec<ConnectionId> = self
                .sessions
                .iter()
                .filter(|(_, s)| matches!(s.phase, Phase::Ready { .. }))
                .filter(|(_, s)| s.sampled.get(&topic).is_some_and(|x| now >= x.next))
                .map(|(c, _)| *c)
                .collect();
            if due.is_empty() {
                continue;
            }
            for conn in &due {
                if let Some(x) = self
                    .sessions
                    .get_mut(conn)
                    .and_then(|s| s.sampled.get_mut(&topic))
                {
                    x.next = x.next + x.interval;
                    if x.next <= now {
                        x.next = now + x.interval;
                    }
                }
            }
            let Some(payload) = sampler.sample(topic) else {
                if topic == Topic::AudioLevels {
                    self.levels_sent = None;
                }
                continue;
            };
            if topic == Topic::AudioLevels {
                if let EventPayload::AudioLevels(rows) = &payload
                    && self.levels_sent.as_ref().is_some_and(|(sent, got)| {
                        sent == rows && due.iter().all(|id| got.contains(id))
                    })
                {
                    continue;
                }
                self.levels_sent = match &payload {
                    EventPayload::AudioLevels(rows) => Some((rows.clone(), due.clone())),
                    _ => None,
                };
            }
            self.sample_seq += 1;
            let event = Event {
                object: None,
                seq: self.sample_seq,
                payload,
            };
            let text: Arc<str> = self.codec.encode_event(&event).into();
            for conn in due {
                self.send_event(conn, StateKey::topic(topic), &text);
            }
        }
        self.sampler = Some(sampler);
    }

    fn update_mask(&mut self) {
        let mask = self
            .sessions
            .values()
            .filter(|s| matches!(s.phase, Phase::Ready { .. }))
            .fold(TopicSet::EMPTY, |m, s| m.union(s.topics));
        let state = TopicSet::of(mask.iter().filter(|t| !t.is_sampled()));
        let sampled = TopicSet::of(mask.iter().filter(|t| t.is_sampled()));
        if state != self.mask {
            self.mask = state;
            self.actions.push_back(Action::SetMask(state));
        }
        if sampled != self.sampled {
            self.sampled = sampled;
            self.actions.push_back(Action::SetSampled(sampled));
        }
    }

    fn send_now(
        &mut self,
        conn: ConnectionId,
        id: Option<&RequestId>,
        result: Result<Response, ApiError>,
    ) {
        let text: Arc<str> = self.codec.encode_response(id, &result).into();
        let max = self.config.limits.max_pending_answers;
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        if matches!(s.phase, Phase::Closed) {
            return;
        }
        if !s.out.blocked {
            match s.sender.try_send(&text) {
                Ok(()) | Err(SendError::Closed) => return,
                Err(SendError::Full) => s.out.blocked = true,
            }
        }
        s.out.answers.push_back(text);
        if s.out.answers.len() > max {
            self.close(conn, CloseReason::TooSlow);
        }
    }

    fn send_event(&mut self, conn: ConnectionId, key: StateKey, text: &Arc<str>) {
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        if s.out.blocked {
            // Only the latest event per state key waits: bounded by the live keys.
            s.out.events.insert(key, text.clone());
            return;
        }
        if let Err(SendError::Full) = s.sender.try_send(text) {
            s.out.blocked = true;
            s.out.events.insert(key, text.clone());
        }
    }

    fn flush(&mut self, conn: ConnectionId) {
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        while !s.out.blocked {
            if let Some(text) = s.out.answers.pop_front() {
                if let Err(SendError::Full) = s.sender.try_send(&text) {
                    s.out.blocked = true;
                    s.out.answers.push_front(text);
                }
            } else if let Some((key, text)) = s.out.events.pop_first() {
                if let Err(SendError::Full) = s.sender.try_send(&text) {
                    s.out.blocked = true;
                    s.out.events.insert(key, text);
                }
            } else {
                break;
            }
        }
    }

    /// Closes a connection from the server side. The session stays until the transport
    /// reports it gone and its in-flight request is answered.
    fn close(&mut self, conn: ConnectionId, reason: CloseReason) {
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        if matches!(s.phase, Phase::Closed) {
            return;
        }
        s.phase = Phase::Closed;
        s.ui_commands.clear();
        if let Some(ticket) = s.ui_ticket.take() {
            ticket.cancel();
        }
        if let Some(pending) = s.pending_ui.take() {
            pending.ticket.cancel();
            s.in_flight = false;
        }
        s.queue.clear();
        s.pending_auth = None;
        s.topics = TopicSet::EMPTY;
        s.sampled.clear();
        s.out = Outgoing::default();
        if !s.transport_closed {
            s.sender.close(reason);
        }
        self.actions
            .push_back(Action::Audit(AuditEvent::Closed { conn, reason }));
        self.update_mask();
    }

    fn transport_closed(&mut self, conn: ConnectionId) {
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        s.transport_closed = true;
        s.ui_commands.clear();
        if let Some(ticket) = s.ui_ticket.take() {
            ticket.cancel();
        }
        if let Some(pending) = s.pending_ui.take() {
            pending.ticket.cancel();
            s.in_flight = false;
        }
        if !matches!(s.phase, Phase::Closed) {
            s.phase = Phase::Closed;
            s.queue.clear();
            s.pending_auth = None;
            s.topics = TopicSet::EMPTY;
            s.sampled.clear();
            s.out = Outgoing::default();
            self.update_mask();
        }
        self.actions
            .push_back(Action::Audit(AuditEvent::Disconnected { conn }));
        self.forget_if_done(conn);
    }

    /// Forgets a session once the transport dropped it and no request of it is in
    /// flight; only then its connection slot is free.
    fn forget_if_done(&mut self, conn: ConnectionId) {
        let done = self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.transport_closed && !s.in_flight);
        if done {
            self.sessions.remove(&conn);
            self.budget.release();
        }
    }

    /// The token name of a session (tests and logs).
    pub fn token_of(&self, conn: ConnectionId) -> Option<String> {
        self.sessions.get(&conn).and_then(Session::token_name)
    }
}

/// The key for per-address caps and back-off: the address, or for IPv6 its /64, since
/// one host usually holds a whole /64.
fn address_key(address: &str) -> String {
    match address.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(v6)) if v6.to_ipv4_mapped().is_none() => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        Ok(std::net::IpAddr::V6(v6)) => v6
            .to_ipv4_mapped()
            .map_or_else(|| address.to_owned(), |v4| v4.to_string()),
        _ => address.to_owned(),
    }
}

fn method_scope_of(method: &str) -> Option<Scope> {
    crate::request::method_scope(method).flatten()
}

/// Checks an authenticated request and decides how it is answered: in order, either
/// locally, by the control thread, or with an error.
fn admit(id: RequestId, request: Request, scopes: ScopeSet) -> Queued {
    let denied = |scope: Scope| {
        Queued::Answer(
            id.clone(),
            Err(ApiError::new(
                ErrorKind::ScopeDenied,
                format!("needs scope {scope}"),
            )),
        )
    };
    if let Some(scope) = request.scope() {
        if !scopes.contains(scope) {
            return denied(scope);
        }
    }
    match request {
        Request::Hello(_) | Request::Authenticate(_) => Queued::Answer(
            id,
            Err(ApiError::new(
                ErrorKind::InvalidRequest,
                "the session is already authenticated",
            )),
        ),
        Request::Describe(_) | Request::Unsubscribe(_) => Queued::Local(id, request),
        Request::Command(Command::EventsSubscribe(sub)) => {
            if let Some(t) = sub
                .topics
                .iter()
                .find(|t| !scopes.contains(topic_scope(**t)))
            {
                return denied(topic_scope(*t));
            }
            if let Some((t, _)) = sub
                .rates
                .iter()
                .find(|(t, hz)| !t.is_sampled() || **hz == 0)
            {
                return Queued::Answer(
                    id,
                    Err(ApiError::new(
                        ErrorKind::InvalidParams,
                        format!("no sampling rate for {t}: only latest-value topics, above 0 Hz"),
                    )),
                );
            }
            Queued::Forward(id, Command::EventsSubscribe(sub))
        }
        Request::Command(command) => Queued::Forward(id, command),
        Request::Ui(request) => Queued::Ui(id, request),
    }
}

/// Most names in each list of `api.describe`'s parameters, and the longest name.
const DESCRIBE_MAX_NAMES: usize = 64;
const DESCRIBE_MAX_NAME_LEN: usize = 64;

/// `api.describe` (ADR-0196): the catalogue, with schemas only when asked for, and
/// only the namespaces' shards the selected methods live in are parsed.
fn describe(params: &crate::request::DescribeParams) -> Result<Description, ApiError> {
    use crate::request::DescribeDetail;
    let bad = |what: &str| ApiError::new(ErrorKind::InvalidParams, what.to_owned());
    for list in [&params.namespaces, &params.methods] {
        if list.len() > DESCRIBE_MAX_NAMES || list.iter().any(|n| n.len() > DESCRIBE_MAX_NAME_LEN) {
            return Err(bad("too many or too long names"));
        }
    }
    let namespace_of = |name: &str| name.split('.').next().unwrap_or("").to_owned();
    if let Some(unknown) = params
        .namespaces
        .iter()
        .find(|ns| !METHODS.iter().any(|m| namespace_of(m.name) == **ns))
    {
        return Err(bad(&format!("no namespace {unknown:?}")));
    }
    if let Some(unknown) = params
        .methods
        .iter()
        .find(|name| !METHODS.iter().any(|m| m.name == name.as_str()))
    {
        return Err(bad(&format!("no method {unknown:?}")));
    }
    let all = params.namespaces.is_empty() && params.methods.is_empty();
    let mut methods = Vec::new();
    for m in METHODS {
        let selected = all
            || params.methods.iter().any(|n| n == m.name)
            || params.namespaces.contains(&namespace_of(m.name));
        if !selected {
            continue;
        }
        let pair = match params.detail {
            DescribeDetail::Index => None,
            DescribeDetail::Schemas => match crate::schema::method_schemas(m.name) {
                Some(Ok(pair)) => Some(pair),
                Some(Err(why)) => return Err(ApiError::new(ErrorKind::Internal, why)),
                None => None,
            },
        };
        methods.push(MethodInfoOwned {
            name: m.name.into(),
            scope: m.scope,
            effect: Some(m.effect),
            input_schema: pair.map(|p| p.input_schema.clone()),
            output_schema: pair.map(|p| p.output_schema.clone()),
        });
    }
    Ok(Description {
        protocol: PROTOCOL_VERSION.into(),
        methods,
        topics: Topic::ALL.to_vec(),
    })
}
