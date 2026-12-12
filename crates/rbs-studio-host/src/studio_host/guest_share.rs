//! Guest shares (ADR-0139 decisions 4, 6, 9, 10, 13 and 14; specs `control-api.md`
//! "Protocol 1.116", `recording.md` "Outputs that own their chain", `peer-port.md`):
//! this RBS sends a canvas's program to another RBS over a pairing.
//!
//! A share runs through *Share* (an invite, a reserved output and chain slot), the
//! answer, the check phrase and the output. Nothing exists before *Share*; a share
//! costs one socket and its keep-alives while it waits, and the encoder exists only
//! once this side confirmed (decision 10). The pairing itself is the adapter's; the
//! studio sees the share as an output to `rbs-guest://<session id>`
//! (peer-port.md, "Share transport").
//!
//! [`GuestShares`] is the state machine. It reaches the studio through [`ShareStudio`],
//! so tests drive it with a fake peer factory and fake slots.

use rbs_ui::text::Message;
use std::sync::Arc;
use std::time::Duration;

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;

use rbs_core::log::Area;
use rbs_core::time::Timestamp;
use rbs_peer::{
    CodeError, FailureReason, InviteSettings, InviteState, PeerError, PeerEvent, PeerFactory,
    PeerSession, PeerState, PendingInvite, SessionId, ShareNumber, SideSettings,
};

/// Most shares at once (ADR-0139 decision 12).
pub const MAX_SHARES: usize = 2;
/// STUN servers used unless the share is local only (ADR-0139 decision 7,
/// `user-data.md`).
pub const DEFAULT_STUN_SERVERS: &[&str] = &["stun.l.google.com:19302", "stun.cloudflare.com:3478"];
/// The URL scheme of a share's output (peer-port.md, "Share transport").
pub const SHARE_SCHEME: &str = "rbs-guest";
/// How often a share is looked at while it gathers, connects or checks the phrase.
pub const PAIRING_POLL: Duration = Duration::from_millis(100);
/// How often a share is looked at while its invite waits for the answer (up to 30
/// minutes); taking the answer looks at once.
pub const WAITING_POLL: Duration = Duration::from_secs(1);
/// Longest time from the answer to this side's confirmation: the longest answer
/// lifetime (ADR-0139 decision 4). The slots are held no longer (decision 9).
pub const CONFIRM_LIMIT: Duration = Duration::from_secs(600);
/// Looks at a confirmed share whose output cannot start yet (a stopped output's
/// chain still drains) before it fails: 5 s at [`PAIRING_POLL`].
pub const START_TRIES: u32 = 50;
/// How often a live share is looked at.
pub const LIVE_POLL: Duration = Duration::from_millis(500);

/// Video of a share (ADR-0205): by default the shared canvas's size fitted in 4K
/// either way, at a bitrate by its size ([`default_video`]). The frame rate is the
/// canvas's, at most 60 fps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareVideo {
    /// Width, even.
    pub width: u32,
    /// Height, even. The long side is 320 to 3840, the short side 180 to 2160.
    pub height: u32,
    /// Start and highest bitrate, 300 kbit/s to 25 Mbit/s.
    pub bitrate_bps: u64,
    /// One canvas frame in `step` is sent (ADR-0205 decision 2, ADR-0244 decision 3).
    pub step: u32,
}

impl Default for ShareVideo {
    /// 1280 x 720 at 2.5 Mbit/s: the picture of a 720p canvas.
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            bitrate_bps: 2_500_000,
            step: 1,
        }
    }
}

/// Longest wait for the host's picture limit after the check exchange's result
/// (ADR-0244 decision 4).
pub const LIMIT_WAIT: Duration = Duration::from_secs(2);
/// Lowest bitrate the network may set (ADR-0139 decision 9).
pub const FLOOR_BPS: u64 = 300_000;
/// Highest share bitrate (ADR-0205 decision 3).
pub const MAX_BPS: u64 = 25_000_000;
/// The long and short side a share's picture fits in (ADR-0205 decision 1).
pub const MAX_SIDES: (u32, u32) = (3840, 2160);
/// The least long and short side of an explicit picture.
pub const MIN_SIDES: (u32, u32) = (320, 180);
/// The fastest canvas a share takes, in frames per second (ADR-0205 decision 2).
pub const MAX_SHARE_FPS: u32 = 60;
/// Long sides tried, largest first, when an encoder cannot take the fitted size.
const STEP_DOWN: [u32; 6] = [2560, 1920, 1280, 960, 640, 320];

/// The canvas's size scaled down, aspect kept, until its long side is at most
/// `long` and its short side at most `short`, rounded down to even numbers.
fn fit_in(canvas: Size, long: u32, short: u32) -> (u32, u32) {
    let (w, h) = (u64::from(canvas.width), u64::from(canvas.height));
    let (cl, cs) = (w.max(h).max(1), w.min(h).max(1));
    // scale = min(1, long / cl, short / cs), as a fraction num / den.
    let (mut num, mut den) = (1_u64, 1_u64);
    if u64::from(long) * den < cl * num {
        (num, den) = (u64::from(long), cl);
    }
    if u64::from(short) * den < cs * num {
        (num, den) = (u64::from(short), cs);
    }
    let even = |v: u64| {
        u32::try_from((v * num / den) & !1)
            .unwrap_or(u32::MAX)
            .max(2)
    };
    (even(w), even(h))
}

/// Whether a frame rate is above `fps` frames per second.
fn faster_than(rate: FrameRate, fps: u32) -> bool {
    let r = rate.per_second();
    u64::from(r.num()) > u64::from(fps) * u64::from(r.den())
}

/// The default start and highest bitrate of a `width` x `height` picture at `rate`
/// (ADR-0205 decision 4).
pub fn default_bitrate(width: u32, height: u32, rate: FrameRate) -> u64 {
    let pixels = u64::from(width) * u64::from(height);
    let base = match pixels {
        0..=921_600 => 2_500_000,
        921_601..=2_073_600 => 5_000_000,
        2_073_601..=3_686_400 => 9_000_000,
        _ => 16_000_000,
    };
    let scaled = if faster_than(rate, 30) {
        base * 3 / 2
    } else {
        base
    };
    scaled.min(MAX_BPS)
}

/// A share's default picture of a canvas of `canvas` at `rate` (ADR-0205 decisions 1,
/// 4 and 5): fitted in 4K either way, then stepped down until `takes` (an encoder
/// takes that size) holds. `None` when no size is taken.
pub fn default_video(
    canvas: Size,
    rate: FrameRate,
    takes: &dyn Fn(u32, u32) -> bool,
) -> Option<ShareVideo> {
    let first = fit_in(canvas, MAX_SIDES.0, MAX_SIDES.1);
    let long = first.0.max(first.1);
    std::iter::once(first)
        .chain(
            STEP_DOWN
                .iter()
                .filter(|l| **l < long)
                .map(|l| fit_in(canvas, *l, *l * 9 / 16)),
        )
        .find(|(w, h)| takes(*w, *h))
        .map(|(width, height)| ShareVideo {
            width,
            height,
            bitrate_bps: default_bitrate(width, height, rate),
            step: rate_divisor(rate),
        })
}

/// How many canvas frames a share of a canvas at `rate` takes one of: the least
/// whole number that brings the rate to at most 60 fps (ADR-0205 decision 2; 120 ->
/// 2, 144 -> 3, 60 -> 1).
pub fn rate_divisor(rate: FrameRate) -> u32 {
    let r = rate.per_second();
    let per = u64::from(MAX_SHARE_FPS) * u64::from(r.den().max(1));
    u32::try_from(u64::from(r.num()).div_ceil(per))
        .unwrap_or(u32::MAX)
        .max(1)
}

impl ShareVideo {
    /// Why the values are out of bounds for a canvas of `canvas`, in words.
    pub fn problem(&self, canvas: Size) -> Option<rbs_ui::text::Message> {
        let even = self.width.is_multiple_of(2) && self.height.is_multiple_of(2);
        let (long, short) = (self.width.max(self.height), self.width.min(self.height));
        if !even
            || !(MIN_SIDES.0..=MAX_SIDES.0).contains(&long)
            || !(MIN_SIDES.1..=MAX_SIDES.1).contains(&short)
        {
            return Some(rbs_ui::text::Message::guest_share_size_range(
                self.width,
                self.height,
            ));
        }
        if self.width > canvas.width || self.height > canvas.height {
            return Some(rbs_ui::text::Message::guest_share_larger_than_canvas(
                canvas.width,
                canvas.height,
                self.width,
                self.height,
            ));
        }
        if !(FLOOR_BPS..=MAX_BPS).contains(&self.bitrate_bps) {
            return Some(rbs_ui::text::Message::guest_share_bitrate_range(
                FLOOR_BPS,
                MAX_BPS,
                self.bitrate_bps,
            ));
        }
        None
    }
}

/// How a share pairs (ADR-0203).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShareMode {
    /// A 6-digit share number on the local network (the control API's default).
    SameNetwork,
    /// An invite code and an answer code.
    #[default]
    Internet,
}

/// What *Share* asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareRequest {
    /// How it pairs.
    pub mode: ShareMode,
    /// How long the invite stays valid; `None`: the default (10 minutes).
    pub lifetime: Option<Duration>,
    /// Compare the check phrase before media flows (on by default).
    pub check_phrase: bool,
    /// Private addresses only, no STUN query.
    pub local_only: bool,
    /// The canvas whose program is sent.
    pub canvas: ShareCanvas,
    /// The picture; `None`: the canvas's ([`default_video`]).
    pub video: Option<ShareVideo>,
    /// *Send at most*: the picture's shorter side at most this (ADR-0244 decision 5).
    pub max_short_side: Option<u32>,
}

/// Which canvas a share sends (ADR-0205 decision 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShareCanvas {
    /// The main canvas.
    #[default]
    Main,
    /// The vertical canvas.
    Vertical,
}

impl Default for ShareRequest {
    fn default() -> Self {
        Self {
            mode: ShareMode::Internet,
            lifetime: None,
            check_phrase: true,
            local_only: false,
            canvas: ShareCanvas::Main,
            video: None,
            max_short_side: None,
        }
    }
}

/// Where a share is (the control API's `state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareState {
    /// Gathering candidates; no code yet.
    Gathering,
    /// The invite code (or share number) is ready and waits for the answer.
    WaitingForAnswer,
    /// Same network: a host's number check runs.
    Pairing,
    /// The answer was taken; connectivity checks and DTLS run.
    Connecting,
    /// Connected; this side has not confirmed the phrase.
    CheckPhrase,
    /// Sending.
    Live,
    /// It ended for `reason` and does not recover.
    Failed,
    /// Stopped by this side or closed by the other.
    Closed,
}

impl ShareState {
    /// The control API's name.
    pub fn id(self) -> &'static str {
        match self {
            Self::Gathering => "gathering",
            Self::WaitingForAnswer => "waiting_for_answer",
            Self::Pairing => "pairing",
            Self::Connecting => "connecting",
            Self::CheckPhrase => "check_phrase",
            Self::Live => "live",
            Self::Failed => "failed",
            Self::Closed => "closed",
        }
    }

    /// The share holds nothing any more.
    pub fn is_over(self) -> bool {
        matches!(self, Self::Failed | Self::Closed)
    }
}

/// Why a share was refused or ended, beside the pairing's [`FailureReason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareReason {
    /// A pairing failure.
    Pairing(FailureReason),
    /// The program or the bound hold scene draws a guest (ADR-0139 decision 13).
    ReturnFeed,
    /// The share's output failed or did not start.
    Output,
}

impl ShareReason {
    /// The `guest_*` id.
    pub fn id(self) -> &'static str {
        match self {
            Self::Pairing(r) => r.id(),
            Self::ReturnFeed => "guest_return_feed",
            Self::Output => "guest_output_failed",
        }
    }

    /// In words, for the UI.
    pub fn text(self) -> String {
        match self {
            Self::Pairing(r) => r.to_string(),
            Self::ReturnFeed => Message::guest_return_mix_comes_later().english(),
            Self::Output => Message::guest_share_s_encoder_output_stopped().english(),
        }
    }
}

/// One share as the UI and `guest.status` show it. Never holds a code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareStatus {
    /// The share's id.
    pub id: u32,
    /// Where it is.
    pub state: ShareState,
    /// How it pairs.
    pub mode: ShareMode,
    /// The check words or number, once connected (not a secret).
    pub phrase: Option<String>,
    /// Why it failed or was closed.
    pub reason: Option<ShareReason>,
    /// When the invite expires, seconds since the Unix epoch, while it waits.
    pub expires_at: Option<u64>,
    /// The canvas it sends.
    pub canvas: ShareCanvas,
    /// The picture: planned, and once live the one encoded (ADR-0244 decision 10).
    pub video: ShareVideo,
    /// The rate sent, after the step (live shares).
    pub fps: Option<FrameRate>,
    /// The host's picture limit, once it came (ADR-0244 decision 2).
    pub host_limit: Option<super::guest_return::PictureLimit>,
    /// The current send rate, kbit/s (live shares; ADR-0244 decision 8).
    pub send_kbps: Option<u32>,
    /// Whether the host records or streams, as it said (live shares; ADR-0208 rule 9).
    pub host_on_air: Option<super::guest_return::HostOnAir>,
    /// The host's return picture arrives (live shares; ADR-0206 decision 7).
    pub host_picture: bool,
    /// The media path of a live share (ADR-0243 decision 1).
    pub path: Option<rbs_peer::PeerPath>,
    /// This side's relay for the share's pairing.
    pub relay: rbs_peer::RelayState,
}

/// Why a share call was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareRefusal {
    /// No pairing adapter in this build.
    Unavailable,
    /// The id names no share.
    NotFound,
    /// The canvas to share does not exist (`vertical` without one).
    NoCanvas,
    /// Not now: too many shares, a code still gathering, not connected yet.
    Conflict(String),
    /// The request is out of bounds, or a bad answer code (`reason` is its id).
    Invalid {
        /// In words.
        text: String,
        /// The `guest_*` id of a bad code, when it is one.
        reason: Option<&'static str>,
    },
    /// Refused with a share reason (`guest_return_feed`).
    Reason(ShareReason),
    /// No output or chain slot (`too_many_outputs`, `no_encoder_slot`).
    Slot {
        /// In words.
        text: String,
        /// `too_many_outputs` or `no_encoder_slot`.
        reason: &'static str,
    },
    /// The adapter failed (a socket, a thread).
    Failed(String),
}

/// What the state machine needs from the studio.
pub trait ShareStudio {
    /// The picture a share of `canvas` sends: `requested` checked against the canvas
    /// and the encoders, or the canvas's default (ADR-0205 decisions 1 to 5).
    /// `NotFound` when the canvas does not exist.
    fn picture(
        &self,
        canvas: ShareCanvas,
        requested: Option<ShareVideo>,
    ) -> Result<ShareVideo, ShareRefusal>;
    /// Reserves an output and chain slot of `canvas` (ADR-0139 decision 9).
    fn reserve(&mut self, canvas: ShareCanvas) -> Result<u64, ShareRefusal>;
    /// Gives a reservation back.
    fn release(&mut self, reservation: u64);
    /// Starts the share's output to `url` on `reservation`; an output id. The
    /// reservation stays held on an error.
    fn start(
        &mut self,
        url: &str,
        reservation: u64,
        canvas: ShareCanvas,
        video: ShareVideo,
    ) -> Result<u64, StartError>;
    /// Stops an output.
    fn stop(&mut self, output: u64);
    /// The output failed for good.
    fn failed(&self, output: u64) -> bool;
    /// The scene `canvas` shows or its bound hold scene draws a guest source (ADR-0139
    /// decision 13, ADR-0205 decision 7).
    fn draws_guest(&self, canvas: ShareCanvas) -> bool;
    /// The frame rate of `canvas`, `None` when it does not exist.
    fn rate(&self, _canvas: ShareCanvas) -> Option<FrameRate> {
        None
    }
    /// An H.264 encoder takes a `width` x `height` picture.
    fn takes(&self, _width: u32, _height: u32) -> bool {
        true
    }
    /// The picture limit the host of the session `media` sent (ADR-0244 decision 2).
    fn host_limit(
        &self,
        _media: &rbs_peer::MediaHandle,
    ) -> Option<super::guest_return::PictureLimit> {
        None
    }
    /// Tells the host of `media` what the share sends (ADR-0244 decision 6).
    fn tell_picture(
        &self,
        _media: &rbs_peer::MediaHandle,
        _info: super::guest_return::PictureInfo,
    ) {
    }
    /// Media bytes the session `media` sent so far (ADR-0244 decision 8).
    fn bytes_sent(&self, _media: &rbs_peer::MediaHandle) -> Option<u64> {
        None
    }
}

/// Why [`ShareStudio::start`] failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// A free chain still waits for a stopped output's drain; try again soon.
    Busy,
    /// It cannot start.
    Failed(String),
}

enum Pairing {
    Invite(Box<dyn PendingInvite>),
    Session(Box<dyn PeerSession>),
    None,
}

/// The code of [`GuestShares::code`]: a secret, never logged or put in an event.
#[derive(Clone, PartialEq, Eq)]
pub struct ShareCode {
    /// The invite code (internet mode).
    pub code: Option<String>,
    /// The share number (same network), six digits.
    pub number: Option<String>,
    /// When the invite expires, seconds since the Unix epoch.
    pub expires_at: u64,
}

impl std::fmt::Debug for ShareCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShareCode(<secret>)")
    }
}

struct Share {
    id: u32,
    mode: ShareMode,
    /// Same network: the number last seen, to notice a retired one.
    number: Option<ShareNumber>,
    pairing: Pairing,
    reservation: Option<u64>,
    output: Option<u64>,
    state: ShareState,
    phrase: Option<String>,
    reason: Option<ShareReason>,
    canvas: ShareCanvas,
    video: ShareVideo,
    /// The answer's deadline for this side's confirmation, set on the first look
    /// after the answer.
    confirm_by: Option<Timestamp>,
    /// Looks at a confirmed share whose output start was busy.
    start_tries: u32,
    /// *Send at most* (ADR-0244 decision 5).
    max_short_side: Option<u32>,
    /// The share asked for its own picture: a lower bitrate is kept.
    explicit: bool,
    /// The host's limit, once it came.
    host_limit: Option<super::guest_return::PictureLimit>,
    /// When the output starts without a limit (ADR-0244 decision 4).
    limit_by: Option<Timestamp>,
    /// A limit after the output started was logged.
    late_logged: bool,
    /// The rate sent once live.
    fps: Option<FrameRate>,
    /// The sent bytes of the live looks.
    sent: super::guest_share_fit::RateRing,
}

impl Share {
    fn status(&self) -> ShareStatus {
        let expires_at = match (&self.pairing, self.state) {
            (
                Pairing::Invite(i),
                ShareState::Gathering | ShareState::WaitingForAnswer | ShareState::Pairing,
            ) => Some(i.expires_at_unix()),
            _ => None,
        };
        ShareStatus {
            id: self.id,
            state: self.state,
            mode: self.mode,
            phrase: self.phrase.clone(),
            reason: self.reason,
            expires_at,
            canvas: self.canvas,
            video: self.video,
            fps: self.fps.filter(|_| self.output.is_some()),
            host_limit: self.host_limit,
            send_kbps: if self.state == ShareState::Live {
                self.sent.kbps()
            } else {
                None
            },
            host_on_air: None,
            host_picture: false,
            path: match (&self.pairing, self.state) {
                (Pairing::Session(s), ShareState::Live) => Some(s.path()),
                _ => None,
            },
            relay: match &self.pairing {
                Pairing::Invite(i) => i.relay(),
                Pairing::Session(s) => s.relay(),
                Pairing::None => rbs_peer::RelayState::Off,
            },
        }
    }

    /// What the share sends, as the host is told (ADR-0244 decision 6).
    fn info(&self, fps: FrameRate) -> super::guest_return::PictureInfo {
        let r = fps.per_second();
        super::guest_return::PictureInfo {
            width: self.video.width,
            height: self.video.height,
            fps_num: r.num(),
            fps_den: r.den(),
            kbps: u32::try_from(self.video.bitrate_bps / 1000).unwrap_or(u32::MAX),
        }
    }

    /// A limit that came after the output started is logged once, not applied.
    fn note_late_limit(&mut self, studio: &dyn ShareStudio, media: &rbs_peer::MediaHandle) {
        if self.host_limit.is_none() && !self.late_logged && studio.host_limit(media).is_some() {
            self.late_logged = true;
            rbs_core::info!(
                Area::Remote,
                "guest share {}: the host's picture limit came after the output started; not applied",
                self.id
            );
        }
    }

    /// Ends the share: closes the pairing, stops the output, gives the slots back.
    fn end(
        &mut self,
        studio: &mut dyn ShareStudio,
        state: ShareState,
        reason: Option<ShareReason>,
    ) {
        match &mut self.pairing {
            Pairing::Invite(i) => i.close(),
            Pairing::Session(s) => s.close(),
            Pairing::None => {}
        }
        self.pairing = Pairing::None;
        if let Some(output) = self.output.take() {
            studio.stop(output);
        }
        if let Some(r) = self.reservation.take() {
            studio.release(r);
        }
        self.state = state;
        self.reason = reason;
    }

    /// One look at the pairing and the output. True when the status changed.
    fn drive(&mut self, studio: &mut dyn ShareStudio, now: Timestamp) -> bool {
        let before = self.status();
        if self.state.is_over() {
            return false;
        }
        if let Pairing::Invite(invite) = &mut self.pairing
            && let Some(session) = invite.take_session()
        {
            // Same network: a host's number check succeeded.
            self.pairing = Pairing::Session(session);
            self.state = ShareState::Connecting;
            self.reason = None;
        }
        match &mut self.pairing {
            Pairing::Invite(invite) => match invite.state() {
                InviteState::Gathering => {}
                InviteState::Waiting | InviteState::Pairing => {
                    let number = invite.share_number();
                    if self.number.is_some() && number.is_some() && number != self.number {
                        self.reason = Some(ShareReason::Pairing(FailureReason::NumberRetired));
                    }
                    self.number = number.or(self.number);
                    self.state = if invite.state() == InviteState::Pairing {
                        ShareState::Pairing
                    } else {
                        ShareState::WaitingForAnswer
                    };
                }
                InviteState::Failed(r) => {
                    self.end(studio, ShareState::Failed, Some(ShareReason::Pairing(r)));
                }
                InviteState::Used | InviteState::Closed => {
                    self.end(studio, ShareState::Closed, None);
                }
                _ => {}
            },
            Pairing::Session(session) => {
                while let Some(event) = session.poll_event() {
                    match event {
                        PeerEvent::Connected { phrase } => {
                            self.phrase = Some(phrase.to_string());
                        }
                        PeerEvent::Failed(r) => {
                            self.reason = Some(ShareReason::Pairing(r));
                        }
                        _ => {}
                    }
                }
                let state = session.state();
                let session_id = session.session_id();
                let media = session.media();
                self.follow(studio, state, session_id, &media, now);
                if self.state == ShareState::Live
                    && let Some(bytes) = studio.bytes_sent(&media)
                {
                    self.sent.push(now, bytes);
                }
                if matches!(self.state, ShareState::Connecting | ShareState::CheckPhrase)
                    && now >= *self.confirm_by.get_or_insert(now + CONFIRM_LIMIT)
                {
                    let expired = Some(ShareReason::Pairing(FailureReason::Expired));
                    self.end(studio, ShareState::Failed, expired);
                }
            }
            Pairing::None => {}
        }
        if self.state == ShareState::Live {
            if studio.draws_guest(self.canvas) {
                self.end(studio, ShareState::Failed, Some(ShareReason::ReturnFeed));
            } else if self.output.is_some_and(|o| studio.failed(o)) {
                self.end(studio, ShareState::Failed, Some(ShareReason::Output));
            }
        }
        self.status() != before
    }

    /// Follows the session's state: the output starts once this side is confirmed and
    /// the host's limit came, or [`LIMIT_WAIT`] after the check's result (ADR-0244
    /// decision 4).
    fn follow(
        &mut self,
        studio: &mut dyn ShareStudio,
        state: PeerState,
        session_id: SessionId,
        media: &rbs_peer::MediaHandle,
        now: Timestamp,
    ) {
        if matches!(state, PeerState::Connected { .. }) {
            self.limit_by.get_or_insert(now + LIMIT_WAIT);
        }
        match state {
            PeerState::Gathering | PeerState::Connecting => self.state = ShareState::Connecting,
            PeerState::Connected { confirmed: false } => self.state = ShareState::CheckPhrase,
            PeerState::Connected { confirmed: true } => {
                if self.output.is_some() {
                    self.note_late_limit(studio, media);
                    return;
                }
                if self.host_limit.is_none() {
                    self.host_limit = studio.host_limit(media);
                }
                if self.host_limit.is_none() && self.limit_by.is_some_and(|by| now < by) {
                    self.state = ShareState::Connecting;
                    return;
                }
                if studio.draws_guest(self.canvas) {
                    self.end(studio, ShareState::Failed, Some(ShareReason::ReturnFeed));
                    return;
                }
                let Some(reservation) = self.reservation.take() else {
                    self.end(studio, ShareState::Failed, Some(ShareReason::Output));
                    return;
                };
                let url = format!("{SHARE_SCHEME}://{session_id}");
                self.reservation = Some(reservation);
                let rate = studio.rate(self.canvas);
                if let Some(rate) = rate {
                    let takes = |w: u32, h: u32| studio.takes(w, h);
                    self.video = super::guest_share_fit::fitted(
                        self.video,
                        rate,
                        self.host_limit,
                        self.max_short_side,
                        self.explicit,
                        &takes,
                    );
                }
                match studio.start(&url, reservation, self.canvas, self.video) {
                    Ok(output) => {
                        self.reservation = None;
                        self.output = Some(output);
                        self.state = ShareState::Live;
                        self.fps =
                            rate.map(|r| super::guest_share_fit::sent_rate(r, self.video.step));
                        if let Some(fps) = self.fps {
                            studio.tell_picture(media, self.info(fps));
                        }
                    }
                    Err(StartError::Busy) if self.start_tries < START_TRIES => {
                        self.start_tries += 1;
                        self.state = ShareState::CheckPhrase;
                    }
                    Err(e) => {
                        if let StartError::Failed(text) = e {
                            rbs_core::warn!(
                                Area::Remote,
                                "guest share {}: the output did not start: {text}",
                                self.id
                            );
                        }
                        self.end(studio, ShareState::Failed, Some(ShareReason::Output));
                    }
                }
            }
            PeerState::Failed(r) => {
                self.end(studio, ShareState::Failed, Some(ShareReason::Pairing(r)));
            }
            PeerState::Closed => {
                let reason = self.reason;
                self.end(studio, ShareState::Closed, reason);
            }
            _ => {}
        }
    }
}

/// The host's shares. Empty until *Share*: no socket, thread or timer (P13).
pub struct GuestShares {
    peers: Option<Arc<dyn PeerFactory>>,
    /// The user's relay, for pairings over the internet (ADR-0243 decision 1).
    relay: Option<super::guest_relay::RelaySource>,
    shares: Vec<Share>,
    next: u32,
}

impl GuestShares {
    /// The relay pairings over the internet use from now on.
    pub fn set_relay(&mut self, relay: super::guest_relay::RelaySource) {
        self.relay = Some(relay);
    }

    /// Shares through `peers`; `None`: *Share* is refused as unavailable.
    pub fn new(peers: Option<Arc<dyn PeerFactory>>) -> Self {
        Self {
            peers,
            relay: None,
            shares: Vec::new(),
            next: 1,
        }
    }

    /// Starts a share: checks, reserves the slots, starts the invite.
    pub fn share(
        &mut self,
        studio: &mut dyn ShareStudio,
        request: &ShareRequest,
    ) -> Result<u32, ShareRefusal> {
        let peers = self.peers.clone().ok_or(ShareRefusal::Unavailable)?;
        let video = studio.picture(request.canvas, request.video)?;
        if let Some(m) = request.max_short_side
            && !super::guest_share_fit::MAX_SHORT_SIDES.contains(&m)
        {
            return Err(ShareRefusal::Invalid {
                text: Message::guest_share_max_short_side(m).english(),
                reason: None,
            });
        }
        let running = self.shares.iter().filter(|s| !s.state.is_over()).count();
        if running >= MAX_SHARES {
            return Err(ShareRefusal::Conflict(format!(
                "at most {MAX_SHARES} shares run at once"
            )));
        }
        if studio.draws_guest(request.canvas) {
            return Err(ShareRefusal::Reason(ShareReason::ReturnFeed));
        }
        let stun = if request.local_only {
            Vec::new()
        } else {
            DEFAULT_STUN_SERVERS
                .iter()
                .map(|s| (*s).to_owned())
                .collect()
        };
        let mut side = SideSettings::with_stun_servers(stun);
        side.check_phrase = request.check_phrase;
        side.omit_private_addresses = false;
        side.relay =
            super::guest_relay::RelaySource::for_pairing(self.relay.as_ref(), request.local_only);
        let mut settings = InviteSettings::new(side);
        if let Some(lifetime) = request.lifetime {
            settings.lifetime = lifetime;
        }
        settings.validate().map_err(|e| ShareRefusal::Invalid {
            text: e.to_string(),
            reason: None,
        })?;
        let reservation = studio.reserve(request.canvas)?;
        let made = match request.mode {
            ShareMode::SameNetwork => peers.create_local_share(&settings),
            ShareMode::Internet => peers.create_invite(&settings),
        };
        let invite = match made {
            Ok(invite) => invite,
            Err(e) => {
                studio.release(reservation);
                return Err(ShareRefusal::Failed(e.to_string()));
            }
        };
        // Ended shares are kept until a new one, so their reason can be read.
        self.shares.retain(|s| !s.state.is_over());
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        self.shares.push(Share {
            id,
            mode: request.mode,
            number: None,
            pairing: Pairing::Invite(invite),
            reservation: Some(reservation),
            output: None,
            state: ShareState::Gathering,
            phrase: None,
            reason: None,
            canvas: request.canvas,
            video,
            confirm_by: None,
            start_tries: 0,
            max_short_side: request.max_short_side,
            explicit: request.video.is_some(),
            host_limit: None,
            limit_by: None,
            late_logged: false,
            fps: None,
            sent: super::guest_share_fit::RateRing::default(),
        });
        rbs_core::info!(Area::Remote, "guest share {id}: gathering");
        Ok(id)
    }

    fn find(&mut self, id: u32) -> Result<&mut Share, ShareRefusal> {
        self.shares
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(ShareRefusal::NotFound)
    }

    /// The invite code or share number and its expiry. A secret: never logged or put
    /// in an event.
    pub fn code(&mut self, id: u32) -> Result<ShareCode, ShareRefusal> {
        let share = self.find(id)?;
        let mode = share.mode;
        match &share.pairing {
            Pairing::Invite(invite) => {
                let expires_at = invite.expires_at_unix();
                let still = || ShareRefusal::Conflict("the code is still being made".to_owned());
                match mode {
                    ShareMode::Internet => invite.code().map(|code| ShareCode {
                        code: Some(code.expose().to_owned()),
                        number: None,
                        expires_at,
                    }),
                    ShareMode::SameNetwork => invite.share_number().map(|n| ShareCode {
                        code: None,
                        number: Some(format!("{:06}", n.expose())),
                        expires_at,
                    }),
                }
                .ok_or_else(still)
            }
            _ => Err(ShareRefusal::Conflict(
                "the share is past its invite".to_owned(),
            )),
        }
    }

    /// Takes the guest's answer code. A bad answer leaves the share waiting.
    pub fn accept_answer(&mut self, id: u32, answer: &str) -> Result<ShareState, ShareRefusal> {
        let share = self.find(id)?;
        let Pairing::Invite(invite) = &mut share.pairing else {
            return Err(ShareRefusal::Conflict(
                "the share already has its answer".to_owned(),
            ));
        };
        let session = invite.accept_answer(answer).map_err(|e| match e {
            PeerError::Code(code) => ShareRefusal::Invalid {
                text: code.to_string(),
                reason: Some(code_reason(code)),
            },
            PeerError::AlreadyUsed => {
                ShareRefusal::Conflict("the share already has its answer".to_owned())
            }
            other => ShareRefusal::Invalid {
                text: other.to_string(),
                reason: None,
            },
        })?;
        share.pairing = Pairing::Session(session);
        share.state = ShareState::Connecting;
        Ok(share.state)
    }

    /// This side's user compared the phrase.
    pub fn confirm(&mut self, id: u32) -> Result<ShareState, ShareRefusal> {
        let share = self.find(id)?;
        let Pairing::Session(session) = &mut share.pairing else {
            return Err(ShareRefusal::Conflict(
                "the share is not connected".to_owned(),
            ));
        };
        session
            .confirm_phrase()
            .map_err(|_| ShareRefusal::Conflict("the share is not connected".to_owned()))?;
        Ok(share.state)
    }

    /// Stops a share and frees all it holds.
    pub fn stop(&mut self, studio: &mut dyn ShareStudio, id: u32) -> Result<(), ShareRefusal> {
        let share = self.find(id)?;
        if !share.state.is_over() {
            share.end(studio, ShareState::Closed, None);
            log_state(share);
        }
        Ok(())
    }

    /// Stops every share (the studio restarts or ends).
    pub fn stop_all(&mut self, studio: &mut dyn ShareStudio) {
        for share in &mut self.shares {
            if !share.state.is_over() {
                share.end(studio, ShareState::Closed, None);
                log_state(share);
            }
        }
    }

    /// One look at every share. Whether any status changed, and when to look again
    /// (`None`: no share runs, nothing to wait for).
    pub fn drive(
        &mut self,
        studio: &mut dyn ShareStudio,
        now: Timestamp,
    ) -> (bool, Option<Duration>) {
        let mut changed = false;
        for share in &mut self.shares {
            let before = share.state;
            changed |= share.drive(studio, now);
            if share.state != before {
                log_state(share);
            }
        }
        let next = self
            .shares
            .iter()
            .filter(|s| !s.state.is_over())
            .map(|s| match s.state {
                ShareState::Live => LIVE_POLL,
                ShareState::WaitingForAnswer => WAITING_POLL,
                _ => PAIRING_POLL,
            })
            .min();
        (changed, next)
    }

    /// The live shares' pairings, for the return feed's playback (ADR-0206): the
    /// share's number, the session id and its media handle.
    pub fn live_sessions(&self) -> Vec<(u32, rbs_peer::SessionId, rbs_peer::MediaHandle)> {
        self.shares
            .iter()
            .filter(|s| s.state == ShareState::Live)
            .filter_map(|s| match &s.pairing {
                Pairing::Session(session) => Some((s.id, session.session_id(), session.media())),
                _ => None,
            })
            .collect()
    }

    /// The pictures of the shares that hold a reservation but have no output yet:
    /// planned outputs for the ADR-0087 estimate.
    pub fn reserved_videos(&self) -> Vec<(ShareCanvas, ShareVideo)> {
        self.shares
            .iter()
            .filter(|s| s.reservation.is_some() && s.output.is_none())
            .map(|s| (s.canvas, s.video))
            .collect()
    }

    /// Whether a share has not ended: a studio restart would end it.
    pub fn any_running(&self) -> bool {
        self.shares.iter().any(|s| !s.state.is_over())
    }

    /// Whether a share of `canvas` has not ended, reserved or live (ADR-0205
    /// decision 8).
    pub fn any_running_on(&self, canvas: ShareCanvas) -> bool {
        self.shares
            .iter()
            .any(|s| s.canvas == canvas && !s.state.is_over())
    }

    /// The shares, oldest first, ended ones until the next *Share*.
    pub fn status(&self) -> Vec<ShareStatus> {
        self.shares.iter().map(Share::status).collect()
    }
}

/// One line per state change: the share's id, state and reason id, never a code.
fn log_state(share: &Share) {
    match (share.state, share.reason) {
        (ShareState::Failed, Some(reason)) => rbs_core::warn!(
            Area::Remote,
            "guest share {}: failed ({})",
            share.id,
            reason.id()
        ),
        (state, Some(reason)) => rbs_core::info!(
            Area::Remote,
            "guest share {}: {} ({})",
            share.id,
            state.id(),
            reason.id()
        ),
        (state, None) => {
            rbs_core::info!(Area::Remote, "guest share {}: {}", share.id, state.id());
        }
    }
}

/// The `guest_*` id of a refused code (`data.reason` of `invalid_params`).
pub fn code_reason(error: CodeError) -> &'static str {
    match error {
        CodeError::NotACode => "guest_not_a_code",
        CodeError::TooLarge | CodeError::Malformed => "guest_code_damaged",
        CodeError::NewerVersion { .. } => "guest_code_newer",
        CodeError::UnknownTransport => "guest_code_transport",
        CodeError::WrongKind => "guest_code_wrong_kind",
        CodeError::WrongSession => "guest_code_wrong_session",
        CodeError::Expired => "guest_expired",
        _ => "guest_code_damaged",
    }
}
