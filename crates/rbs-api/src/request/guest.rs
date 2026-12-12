//! Guest shares (protocol 1.116, ADR-0139 decision 14) and the guest methods' dispatch: this RBS sends the main
//! canvas's program to another RBS. Codes are returned only to `admin` tokens and are
//! never in an event or a log line.

use serde::{Deserialize, Serialize};

use crate::types::OutputCanvas;

/// `guest.share` (`admin`, `live`): an invite of the main canvas's program. Refused
/// with `conflict` and `data.reason` `guest_return_feed` while the program or a
/// bound hold scene draws a guest, `no_encoder_slot` or `too_many_outputs` when no
/// slot is free; nothing is opened then.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestShare {
    /// `same_network` (default): a 6-digit share number the host types; `internet`: an
    /// invite code and an answer code (protocol 1.119, ADR-0203).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<GuestShareMode>,
    /// How long the invite stays valid, 60 to 1800 seconds; default 600.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifetime_s: Option<u32>,
    /// Compare the check phrase before the program is sent; default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_phrase: Option<bool>,
    /// Private addresses only, no STUN query; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only: Option<bool>,
    /// The canvas whose program is sent: `main` (default) or `vertical`; `vertical`
    /// without a vertical canvas is `not_found` (protocol 1.121, ADR-0205).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputCanvas>,
    /// The picture. Default (protocol 1.121, ADR-0205): the canvas's size fitted in
    /// 3840x2160 either way, at a bitrate by its size. The frame rate is the canvas's,
    /// at most 60 fps (a faster canvas sends every second or third frame).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<GuestShareVideo>,
    /// *Send at most*: the picture's shorter side at most 360, 540, 720 or 1080, after
    /// the host's limit; another value is `invalid_params` (protocol 1.147, ADR-0244
    /// decision 5). Absent: no extra limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_short_side: Option<u32>,
}

/// How a share pairs (protocol 1.119, ADR-0203).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestShareMode {
    /// A share number on the local network; no check, no STUN.
    #[default]
    SameNetwork,
    /// An invite code and an answer code, with the check number.
    Internet,
}

/// The picture of [`GuestShare`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestShareVideo {
    /// Even. The long side is 320 to 3840, the short side 180 to 2160, and neither
    /// is larger than the canvas's (protocol 1.121).
    pub width: u32,
    /// Even.
    pub height: u32,
    /// Start and highest bitrate, 300 to 25000 kbit/s; the network may lower it.
    pub bitrate_kbps: u32,
}

/// The result of `guest.share`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestShareStarted {
    /// The share's id.
    pub share: u32,
    /// Its state, `gathering` at first.
    pub state: GuestState,
}

/// One share, for `guest.share.code`, `guest.share.confirm` and `guest.share.stop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestShareRef {
    /// The share's id.
    pub share: u32,
}

/// `guest.share.code` (`admin`, `read`): the invite code, or in `same_network` mode
/// the share number. `conflict` while it is still being made or after the answer was
/// taken.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestCode {
    /// The invite code (`internet` mode), a secret: show it, copy it, never log it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// The share number (`same_network` mode, protocol 1.119): six digits, a secret,
    /// shown as `482 913`. It changes after three failed tries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_number: Option<String>,
    /// When it expires, seconds since the Unix epoch.
    pub expires_at: u64,
}

impl std::fmt::Debug for GuestCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestCode")
            .field("code", &"<secret>")
            .field(
                "share_number",
                &self.share_number.as_ref().map(|_| "<secret>"),
            )
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// `guest.share.accept_answer` (`admin`, `live`): the guest's answer code. A bad
/// answer is `invalid_params` with `data.reason` set to a `guest_*` code reason, and
/// the share keeps waiting.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestAcceptAnswer {
    /// The share's id.
    pub share: u32,
    /// The answer code, a secret.
    pub answer: String,
}

impl std::fmt::Debug for GuestAcceptAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestAcceptAnswer")
            .field("share", &self.share)
            .field("answer", &"<secret>")
            .finish()
    }
}

/// The state after `guest.share.accept_answer` or `guest.share.confirm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestShareState {
    /// Its state.
    pub state: GuestState,
}

/// Where a share is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestState {
    /// Gathering candidates; no code yet.
    Gathering,
    /// The invite code (or share number) is ready and waits for the answer (or the
    /// host).
    WaitingForAnswer,
    /// `same_network`: a host's number check runs (protocol 1.119).
    Pairing,
    /// Connectivity checks and DTLS run.
    Connecting,
    /// Connected; this side has not confirmed the phrase.
    CheckPhrase,
    /// Sending.
    Live,
    /// Ended for `reason`; new codes are needed.
    Failed,
    /// Stopped or closed.
    Closed,
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// `guest.status` (`read`) and `guest.changed`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestStatus {
    /// The shares, oldest first; an ended one stays until the next `guest.share`.
    pub shares: Vec<GuestShareRow>,
    /// The guest sources, by source id (protocol 1.117).
    #[serde(default)]
    pub sources: Vec<super::GuestSourceRow>,
    /// This side's relay server (protocol 1.146, ADR-0243 decision 1); absent from an
    /// older server. Never its address, user name or password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<GuestRelayStatus>,
}

/// Which way a connected pairing's media goes (protocol 1.146).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestPath {
    /// Straight between the two computers.
    Direct,
    /// Through a relay server.
    Relayed,
    /// A path this client does not know.
    #[serde(other)]
    Other,
}

/// This side's relay server in `guest.status` (protocol 1.146).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestRelayStatus {
    /// Where it is.
    pub state: GuestRelayState,
    /// Why it could not be used, in plain English (`not_reached` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The relay's state (protocol 1.146).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestRelayState {
    /// No relay is set.
    Off,
    /// A relay is set and no pairing used it yet, or one is allocating.
    Pending,
    /// The last pairing got an allocation on it.
    Ready,
    /// The last pairing could not use it.
    NotReached,
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// One share of [`GuestStatus`]. Never holds a code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestShareRow {
    /// The share's id.
    pub share: u32,
    /// Its state.
    pub state: GuestState,
    /// How it pairs (protocol 1.119).
    #[serde(default = "internet")]
    pub mode: GuestShareMode,
    /// The six check words, once connected; not a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrase: Option<String>,
    /// Why it failed or closed: a `guest_*` id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When the invite expires, seconds since the Unix epoch, while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// The canvas it sends (protocol 1.121; absent: main).
    #[serde(default)]
    pub canvas: OutputCanvas,
    /// The picture's width: planned, and once live the width encoded after the host's
    /// limit (protocol 1.147, ADR-0244 decision 10).
    pub width: u32,
    /// The picture's height, likewise.
    pub height: u32,
    /// The start and highest bitrate in kbit/s, likewise.
    pub bitrate_kbps: u32,
    /// The frame rate sent once live, as a fraction (protocol 1.147).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps_num: Option<u32>,
    /// Its denominator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps_den: Option<u32>,
    /// The host's picture limit, once it came; absent from an older host (protocol
    /// 1.147, ADR-0244 decision 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_limit: Option<GuestPictureLimit>,
    /// The current send rate in kbit/s while live (protocol 1.147, ADR-0244
    /// decision 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_kbps: Option<u32>,
    /// Whether the host of a live share records or streams, as it said (protocol 1.139,
    /// ADR-0208 rule 9); absent before it said so or from an older host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_on_air: Option<GuestHostOnAir>,
    /// The host's return picture arrives (protocol 1.139, ADR-0206 decision 7): a frame
    /// came within the last second. Absent: false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub host_picture: bool,
    /// The media path of a live share (protocol 1.146); absent before it is live or
    /// from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<GuestPath>,
}

/// The host's picture limit (`guest.status` share rows, protocol 1.147).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestPictureLimit {
    /// Width of the box that holds every canvas of the host.
    pub width: u32,
    /// Its height.
    pub height: u32,
    /// The highest canvas rate, whole frames per second.
    pub fps: u32,
}

/// What a guest said it sends (`guest.status` source rows, protocol 1.147).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestPictureInfo {
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// The frame rate sent, as a fraction.
    pub fps_num: u32,
    /// Its denominator.
    pub fps_den: u32,
    /// The start bitrate in kbit/s.
    pub kbps: u32,
}

/// Whether the host records or streams (`guest.status` share rows, protocol 1.139).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestHostOnAir {
    /// Neither.
    None,
    /// The host records.
    Recording,
    /// The host streams (it may record too).
    Live,
}

fn internet() -> GuestShareMode {
    GuestShareMode::Internet
}

/// The guest methods (protocol 1.116): one [`Command`](super::Command) variant, so
/// the namespace's dispatch stays in one place.
#[derive(Debug, Clone, PartialEq)]
pub enum GuestCommand {
    /// `guest.share`.
    Share(GuestShare),
    /// `guest.share.code`.
    ShareCode(GuestShareRef),
    /// `guest.share.accept_answer`.
    AcceptAnswer(GuestAcceptAnswer),
    /// `guest.share.confirm`.
    Confirm(GuestShareRef),
    /// `guest.share.stop`.
    Stop(GuestShareRef),
    /// `guest.status`.
    Status,
    /// `guest.source.add` (protocol 1.117).
    SourceAdd(super::GuestSourceAdd),
    /// `guest.source.pair` (protocol 1.117).
    SourcePair(super::GuestSourcePair),
    /// `guest.source.answer` (protocol 1.117).
    SourceAnswer(super::GuestSourceRef),
    /// `guest.source.confirm` (protocol 1.117).
    SourceConfirm(super::GuestSourceRef),
    /// `guest.source.use` (protocol 1.125).
    SourceUse(super::GuestSourceUse),
    /// `guest.source.disconnect` (protocol 1.140).
    SourceDisconnect(super::GuestSourceRef),
    /// `guest.return.set` (protocol 1.127).
    ReturnSet(super::GuestReturnSet),
    /// `guest.return.status` (protocol 1.127).
    ReturnStatus,
    /// `guest.host_feed.set` (protocol 1.127).
    HostFeedSet(super::GuestHostFeedSet),
}

impl GuestCommand {
    /// The method's wire name.
    pub fn method(&self) -> &'static str {
        match self {
            Self::Share(_) => "guest.share",
            Self::ShareCode(_) => "guest.share.code",
            Self::AcceptAnswer(_) => "guest.share.accept_answer",
            Self::Confirm(_) => "guest.share.confirm",
            Self::Stop(_) => "guest.share.stop",
            Self::Status => "guest.status",
            Self::SourceAdd(_) => "guest.source.add",
            Self::SourcePair(_) => "guest.source.pair",
            Self::SourceAnswer(_) => "guest.source.answer",
            Self::SourceConfirm(_) => "guest.source.confirm",
            Self::SourceUse(_) => "guest.source.use",
            Self::SourceDisconnect(_) => "guest.source.disconnect",
            Self::ReturnSet(_) => "guest.return.set",
            Self::ReturnStatus => "guest.return.status",
            Self::HostFeedSet(_) => "guest.host_feed.set",
        }
    }

    /// It opens a connection to a computer the caller chooses (ADR-0139 decision 14).
    pub fn reaches_network(&self) -> bool {
        matches!(
            self,
            Self::Share(_) | Self::AcceptAnswer(_) | Self::SourceAdd(_) | Self::SourcePair(_)
        )
    }
}
