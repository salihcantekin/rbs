//! Guest sources (protocol 1.117, spec `guest-source.md`): this RBS shows another
//! RBS's guest share. The invite and the answer are secrets: never in an event, the
//! settings, the undo history or a log line, and redacted in `Debug`.

use serde::{Deserialize, Serialize};

/// `guest.source.add` (`admin`, `edit`, network): answers an invite and adds a guest
/// source to `scene` in one undo step. A bad invite is `invalid_params` with a
/// `guest_*` code reason; more than 4 pairing or live guests is `conflict` with
/// `data.reason` `guest_cap`.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestSourceAdd {
    /// The guest's invite code, a secret. Give this or `number`; give neither to add an
    /// empty guest to pair later (protocol 1.123).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub invite: String,
    /// The guest's 6-digit share number (same network, protocol 1.119), a secret. Give
    /// this or `invite`. A number whose check failed is refused until restart with
    /// `data.reason` `guest_wrong_number`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    /// The scene it is placed in; absent: the current scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<u32>,
    /// Its name; absent: "Guest".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Compare the check phrase before the guest is shown; default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_phrase: Option<bool>,
    /// Private addresses only, no STUN query; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only: Option<bool>,
    /// The jitter buffer, 40 to 1000 ms; default 150.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_ms: Option<u32>,
}

impl std::fmt::Debug for GuestSourceAdd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestSourceAdd")
            .field("invite", &"<secret>")
            .field("number", &self.number.as_ref().map(|_| "<secret>"))
            .field("scene", &self.scene)
            .field("check_phrase", &self.check_phrase)
            .field("local_only", &self.local_only)
            .field("jitter_ms", &self.jitter_ms)
            .finish_non_exhaustive()
    }
}

/// The result of `guest.source.add`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestSourceAdded {
    /// The new source's id.
    pub source: u32,
    /// The new item's id.
    pub item: u32,
    /// When the answer code expires, seconds since the Unix epoch; 0 for an empty guest
    /// (protocol 1.123), which has no answer yet.
    pub answer_expires_at: u64,
}

/// `guest.source.pair` (`admin`, `edit`, network): pairs an unpaired guest source
/// again with a new invite.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestSourcePair {
    /// The guest source.
    pub source: u32,
    /// The guest's invite code, a secret. Give this or `number`; give neither to add an
    /// empty guest to pair later (protocol 1.123).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub invite: String,
    /// The guest's share number (protocol 1.119), a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
}

impl std::fmt::Debug for GuestSourcePair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestSourcePair")
            .field("source", &self.source)
            .field("invite", &"<secret>")
            .field("number", &self.number.as_ref().map(|_| "<secret>"))
            .finish()
    }
}

/// The result of `guest.source.pair`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestSourcePaired {
    /// When the answer code expires, seconds since the Unix epoch.
    pub answer_expires_at: u64,
}

/// `guest.source.use` (`admin`, `edit`, protocol 1.125): an unpaired guest source
/// hands every placement to another guest source and is deleted, in one undo step.
/// Each item keeps its place, box, crop, style, visibility and group; the unpaired
/// source's filters and volume go with it. `invalid_params` when either is not a
/// guest source or both are the same, `conflict` with `data.reason` `guest_paired`
/// while `source` has a pairing that has not ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestSourceUse {
    /// The unpaired guest source whose placements move.
    pub source: u32,
    /// The guest source that takes them.
    pub with: u32,
}

/// What `guest.return.set` sends back to the guest (ADR-0206 decision 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestReturnSound {
    /// No return sound: the return output stops.
    Off,
    /// The host's microphones (every audio input source). The default.
    #[default]
    HostMic,
    /// The sources in `sources`.
    Sources,
    /// The whole mix, every source on `main` (the other guests included, ADR-0208 rule
    /// 4b), without this guest's own sources.
    Main,
}

/// The picture `guest.return.set` sends back (protocol 1.139, ADR-0206 decision 7):
/// one picture for every guest that gets one (ADR-0208 rule 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestReturnPicture {
    /// No picture. The default.
    #[default]
    Off,
    /// The main canvas's program as it is, this guest included.
    Program,
}

impl GuestReturnPicture {
    /// Whether it is [`GuestReturnPicture::Off`].
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

/// `guest.return.set` (`admin`, `live`, protocol 1.127, ADR-0206): sets the sound the
/// host sends back to one guest, or turns it off. The guest's own sources are never
/// in it. `conflict` with `data.reason` `guest_not_live` (no live pairing),
/// `guest_return_unsupported` (the guest's RBS cannot receive a return),
/// `check_skipped` (the pairing's check was skipped), `guest_no_headphones` (the
/// guest is not on headphones; echo cancellation is not on yet), `too_many_returns`
/// (4 run) or `no_encoder_slot`; `invalid_params` with `no_such_source` for a source
/// that does not exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestReturnSet {
    /// The guest source whose pairing gets the return.
    pub source: u32,
    /// What is sent back; absent: the host's microphones.
    #[serde(default)]
    pub sound: GuestReturnSound,
    /// For `sound` `sources`: the sources sent (at their faders).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<u32>,
    /// The picture sent with the sound (protocol 1.139); absent: kept as it is (off
    /// for a new return).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<GuestReturnPicture>,
}

/// `guest.host_feed.set` (`admin`, `live`, protocol 1.127, ADR-0206): this RBS as a
/// guest says whether it is on headphones and where and how it plays the sound the
/// host sends back. Every field is optional; absent keeps it. The host sends a return
/// only to a guest on headphones until echo cancellation exists (ADR-0206 decision 8).
/// `headphones: false` set explicitly adds the echo cancellation filter (ADR-0207, its
/// reference is the return playback) to every microphone (audio input source) that
/// has none, in one undo step, and the answer counts them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestHostFeedSet {
    /// The guest is on headphones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headphones: Option<bool>,
    /// The playback device id; empty: the system default output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The playout target, 40 to 200 ms (clamped); default 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playout_ms: Option<u32>,
    /// Opens (`true`) or closes the Host view window, which shows the host's return
    /// picture while one arrives (protocol 1.139, ADR-0206 decision 9). The window
    /// itself is the client's; the studio runs its picture only while it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<bool>,
}

/// The answer of `guest.host_feed.set`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestHostFeedState {
    /// How many microphones got the echo cancellation filter now (0 when `headphones`
    /// is not set to false, or every microphone has it already). A client tells the
    /// guest when it is above 0: the filter is an ordinary, saved filter of the
    /// source, named "Echo cancellation", that the guest may remove.
    pub echo_cancellation_added: u32,
}

/// One running return, in `guest.return.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestReturnRow {
    /// The guest source.
    pub source: u32,
    /// What is sent back.
    pub sound: GuestReturnSound,
    /// For `sources`: which.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<u32>,
    /// The picture sent with it (protocol 1.139); absent: off.
    #[serde(default, skip_serializing_if = "GuestReturnPicture::is_off")]
    pub picture: GuestReturnPicture,
}

/// `guest.return.status` (`admin`, `read`, protocol 1.127): the running returns.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestReturnStatus {
    /// One row per running return.
    pub returns: Vec<GuestReturnRow>,
}

/// One guest source, for `guest.source.answer` and `guest.source.confirm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GuestSourceRef {
    /// The guest source.
    pub source: u32,
}

/// `guest.source.answer` (`admin`, `read`): the answer code for the guest. `conflict`
/// while it is still being made or once the pairing is past it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestAnswer {
    /// The code, a secret: show it, copy it, never log it.
    pub answer: String,
    /// When it expires, seconds since the Unix epoch.
    pub expires_at: u64,
}

impl std::fmt::Debug for GuestAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestAnswer")
            .field("answer", &"<secret>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// The state after `guest.source.confirm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestSourceConfirmed {
    /// Its state.
    pub state: GuestSourceState,
}

/// Where a guest source's pairing is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GuestSourceState {
    /// No pairing: after a load, an undo, or the end of a pairing (`guest.source.pair`).
    Unpaired,
    /// Gathering candidates; no answer code yet.
    Gathering,
    /// Same network: looking for the guest's share (protocol 1.119).
    Discovering,
    /// Same network: the number check runs (protocol 1.119).
    Pairing,
    /// The answer code is ready; the guest has not connected.
    WaitingForGuest,
    /// Connectivity checks and DTLS run.
    Connecting,
    /// Connected; this side has not confirmed the phrase.
    CheckPhrase,
    /// Showing the guest.
    Live,
    /// Ended for `reason`; pair again.
    Failed,
    /// Closed by either side.
    Closed,
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// One guest source of `guest.status`. Never holds a code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestSourceRow {
    /// The guest source.
    pub source: u32,
    /// Its state.
    pub state: GuestSourceState,
    /// The six check words, once connected; not a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrase: Option<String>,
    /// Why it failed or closed: a `guest_*` id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When the answer code expires, seconds since the Unix epoch, while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// The picture's width, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// The picture's height, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// A video decoder runs for it (it is shown and within the decode cap).
    pub decoding: bool,
    /// The media path once live (protocol 1.146).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<super::GuestPath>,
    /// The jitter target in use while its worker runs, in milliseconds: the saved
    /// `jitter_ms`, or the automatic target's current value (protocol 1.146,
    /// ADR-0243 decision 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_target_ms: Option<u32>,
    /// What the guest said it sends (protocol 1.147, ADR-0244 decision 6); absent from
    /// an older guest. `width` and `height` above stay the decoded size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<super::GuestPictureInfo>,
    /// The received media rate in kbit/s while live (protocol 1.147).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receive_kbps: Option<u32>,
}
