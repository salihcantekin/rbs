//! Guest sources on the host (spec `guest-source.md`, "Lifecycle", "Control API"):
//! the pairing of each guest source, from its answer to the running worker.
//!
//! A guest source is Standby (`unpaired`) until `guest.source.add` or
//! `guest.source.pair` answers an invite. The answering session then holds one socket
//! (Pairing). Once this side is confirmed, the session's receiver goes to the source's
//! worker (Active). A pairing is never saved and never comes back with an undo.
//!
//! [`GuestSources`] is the state machine. It reaches the studio through
//! [`SourceStudio`], so tests drive it with a fake peer factory.

use rbs_ui::text::Message;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use rbs_core::log::Area;
use rbs_core::time::Timestamp;
use rbs_peer::{
    AcceptSettings, FailureReason, MediaHandle, PeerError, PeerEvent, PeerFactory, PeerSession,
    PeerState, SessionId, ShareNumber, SideSettings,
};
use rbs_scene::model::SourceId;
use rbs_sources::guest::{GuestControl, GuestEnd};

use super::guest_share::{
    CONFIRM_LIMIT, DEFAULT_STUN_SERVERS, PAIRING_POLL, ShareRefusal, code_reason,
};

/// Most guest sources that pair or run at once (spec: the cap of 4).
pub const MAX_GUEST_SOURCES: usize = 4;
/// How often a live guest is looked at (its worker's end).
pub const LIVE_POLL: Duration = Duration::from_millis(500);
/// Share numbers whose check failed, refused again until the studio restarts
/// (ADR-0203 decision 1); the oldest is forgotten past this many.
pub const FAILED_NUMBERS: usize = 16;

/// What a guest source pairs with: the guest's invite code, or (same network) the
/// guest's share number. Both are secrets.
#[derive(Clone, Copy)]
pub enum GuestKey<'a> {
    /// An invite code.
    Invite(&'a str),
    /// A share number (ADR-0203).
    Number(ShareNumber),
}

impl<'a> From<&'a str> for GuestKey<'a> {
    fn from(invite: &'a str) -> Self {
        Self::Invite(invite)
    }
}

/// Where a guest source's pairing is (`guest.status` `sources[].state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    /// No pairing.
    Unpaired,
    /// Gathering candidates; no answer code yet.
    Gathering,
    /// Same network: looking for the guest's share.
    Discovering,
    /// Same network: the number check runs.
    Pairing,
    /// The answer code is ready; the guest has not connected yet.
    WaitingForGuest,
    /// Connectivity checks and DTLS run.
    Connecting,
    /// Connected; this side has not confirmed the phrase.
    CheckPhrase,
    /// The worker runs.
    Live,
    /// Ended for `reason`; pair again.
    Failed,
    /// Closed by either side.
    Closed,
}

impl SourceState {
    /// The control API's name.
    pub fn id(self) -> &'static str {
        match self {
            Self::Unpaired => "unpaired",
            Self::Gathering => "gathering",
            Self::Discovering => "discovering",
            Self::Pairing => "pairing",
            Self::WaitingForGuest => "waiting_for_guest",
            Self::Connecting => "connecting",
            Self::CheckPhrase => "check_phrase",
            Self::Live => "live",
            Self::Failed => "failed",
            Self::Closed => "closed",
        }
    }

    /// The pairing holds a session (it counts toward the cap).
    pub fn is_pairing(self) -> bool {
        matches!(
            self,
            Self::Gathering
                | Self::Discovering
                | Self::Pairing
                | Self::WaitingForGuest
                | Self::Connecting
                | Self::CheckPhrase
                | Self::Live
        )
    }
}

/// One guest source as `guest.status` shows it. Never holds a code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStatus {
    /// The source.
    pub source: SourceId,
    /// Where its pairing is.
    pub state: SourceState,
    /// The six check words, once connected.
    pub phrase: Option<String>,
    /// Why it failed or closed: a `guest_*` id.
    pub reason: Option<&'static str>,
    /// When the answer code expires, while the guest has not connected.
    pub expires_at: Option<u64>,
    /// The media path once live (ADR-0243 decision 1).
    pub path: Option<rbs_peer::PeerPath>,
    /// This side's relay for the pairing.
    pub relay: rbs_peer::RelayState,
}

/// What a pairing asks for, from the source's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairRequest {
    /// Compare the check phrase before the guest is shown.
    pub check_phrase: bool,
    /// Host candidates only, no STUN query.
    pub local_only: bool,
}

/// What the state machine needs from the studio.
pub trait SourceStudio {
    /// The control handle of the source's instance, once the studio made one.
    fn control(&self, source: SourceId) -> Option<Arc<GuestControl>>;
    /// The source is still in the collection.
    fn exists(&self, source: SourceId) -> bool;
}

struct Pairing {
    session: Option<Box<dyn PeerSession>>,
    /// Same network: the number it paired with, remembered if its check fails.
    number: Option<ShareNumber>,
    state: SourceState,
    phrase: Option<String>,
    reason: Option<&'static str>,
    expires_at: u64,
    confirm_by: Option<Timestamp>,
    control: Option<Arc<GuestControl>>,
}

impl Pairing {
    fn status(&self, source: SourceId) -> SourceStatus {
        let waiting = matches!(
            self.state,
            SourceState::Gathering
                | SourceState::Discovering
                | SourceState::Pairing
                | SourceState::WaitingForGuest
                | SourceState::Connecting
        );
        SourceStatus {
            source,
            state: self.state,
            phrase: self.phrase.clone(),
            reason: self
                .reason
                .or_else(|| self.capped().then_some("guest_decode_cap")),
            expires_at: waiting.then_some(self.expires_at),
            path: self
                .session
                .as_ref()
                .filter(|_| self.state == SourceState::Live)
                .map(|s| s.path()),
            relay: self
                .session
                .as_ref()
                .map_or(rbs_peer::RelayState::Off, |s| s.relay()),
        }
    }

    /// Live and shown, but left without a decoder by the decode cap.
    fn capped(&self) -> bool {
        self.state == SourceState::Live && self.control.as_ref().is_some_and(|c| c.capped())
    }

    /// Ends the pairing: closes the session and stops the worker (the source keeps
    /// its last picture and goes to Standby).
    fn end(&mut self, state: SourceState, reason: Option<&'static str>) {
        if let Some(mut s) = self.session.take() {
            s.close();
        }
        if let Some(c) = self.control.take() {
            c.stop();
            c.blank();
        }
        self.state = state;
        self.reason = reason.or(self.reason);
    }

    fn drive(&mut self, studio: &dyn SourceStudio, source: SourceId, now: Timestamp) {
        if !self.state.is_pairing() {
            return;
        }
        if !studio.exists(source) {
            self.end(SourceState::Closed, None);
            return;
        }
        if let Some(control) = &self.control {
            if !control.running() {
                let reason = control.ended().map(GuestEnd::reason);
                let state = match control.ended() {
                    Some(GuestEnd::Limits) => SourceState::Failed,
                    _ => SourceState::Closed,
                };
                self.end(state, reason.or(Some("guest_disconnected")));
            }
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        while let Some(event) = session.poll_event() {
            match event {
                PeerEvent::Connected { phrase } => self.phrase = Some(phrase.to_string()),
                PeerEvent::Failed(r) => self.reason = Some(r.id()),
                _ => {}
            }
        }
        match session.state() {
            PeerState::Gathering => self.state = SourceState::Gathering,
            PeerState::Discovering => self.state = SourceState::Discovering,
            PeerState::Pairing => self.state = SourceState::Pairing,
            PeerState::Connecting => self.state = SourceState::WaitingForGuest,
            PeerState::Connected { confirmed: false } => self.state = SourceState::CheckPhrase,
            PeerState::Connected { confirmed: true } => self.start(studio, source),
            PeerState::Failed(r) => self.end(SourceState::Failed, Some(r.id())),
            PeerState::Closed => self.end(SourceState::Closed, None),
            _ => {}
        }
        if self.state == SourceState::CheckPhrase
            && now >= *self.confirm_by.get_or_insert(now + CONFIRM_LIMIT)
        {
            self.end(SourceState::Failed, Some(FailureReason::Expired.id()));
        }
    }

    /// This side is confirmed: the receiver goes to the source's worker. Waits while
    /// the studio has no instance yet (the next look tries again).
    fn start(&mut self, studio: &dyn SourceStudio, source: SourceId) {
        let Some(control) = studio.control(source) else {
            self.state = SourceState::CheckPhrase;
            return;
        };
        let Some(receiver) = self.session.as_mut().and_then(|s| s.take_receiver()) else {
            self.end(SourceState::Failed, Some("guest_no_receiver"));
            return;
        };
        match control.connect(receiver) {
            Ok(()) => {
                self.control = Some(control);
                self.state = SourceState::Live;
            }
            Err(e) => {
                rbs_core::warn!(
                    Area::Remote,
                    "guest source {}: the worker did not start: {e}",
                    source.get()
                );
                self.end(SourceState::Failed, Some("guest_decoder"));
            }
        }
    }
}

/// The host's guest source pairings. Empty until one is paired: no socket, thread or
/// timer (P13).
pub struct GuestSources {
    peers: Option<Arc<dyn PeerFactory>>,
    /// The user's relay, for pairings over the internet (ADR-0243 decision 1).
    relay: Option<super::guest_relay::RelaySource>,
    pairings: BTreeMap<SourceId, Pairing>,
    /// Share numbers whose check failed (ADR-0203 decision 1).
    failed_numbers: Vec<ShareNumber>,
}

impl GuestSources {
    /// The relay pairings over the internet use from now on.
    pub fn set_relay(&mut self, relay: super::guest_relay::RelaySource) {
        self.relay = Some(relay);
    }

    /// Pairings through `peers`; `None`: refused as unavailable.
    pub fn new(peers: Option<Arc<dyn PeerFactory>>) -> Self {
        Self {
            peers,
            relay: None,
            pairings: BTreeMap::new(),
            failed_numbers: Vec::new(),
        }
    }

    /// Checks that one more pairing fits: an adapter is there and the cap is not
    /// reached. `again` is a source whose own pairing would be replaced.
    pub fn check_room(&self, again: Option<SourceId>) -> Result<(), ShareRefusal> {
        if self.peers.is_none() {
            return Err(ShareRefusal::Unavailable);
        }
        let running = self
            .pairings
            .iter()
            .filter(|(id, p)| p.state.is_pairing() && Some(**id) != again)
            .count();
        if running >= MAX_GUEST_SOURCES {
            return Err(ShareRefusal::Slot {
                text: Message::guest_most_guests_pair_run_once(&MAX_GUEST_SOURCES).english(),
                reason: "guest_cap",
            });
        }
        Ok(())
    }

    /// Answers `invite` (a secret, never logged): the answering session starts and
    /// nothing is kept for the source yet. Call [`Self::adopt`] with the result once
    /// the source exists.
    pub fn answer<'a>(
        &self,
        key: impl Into<GuestKey<'a>>,
        request: PairRequest,
    ) -> Result<Box<dyn PeerSession>, ShareRefusal> {
        let peers = self.peers.clone().ok_or(ShareRefusal::Unavailable)?;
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
        let settings = AcceptSettings::new(side);
        let invite = match key.into() {
            GuestKey::Invite(invite) => invite,
            GuestKey::Number(number) => {
                if self.failed_numbers.contains(&number) {
                    let reason = FailureReason::WrongNumber;
                    return Err(ShareRefusal::Invalid {
                        text: reason.to_string(),
                        reason: Some(reason.id()),
                    });
                }
                return peers
                    .pair_local(number, &settings)
                    .map_err(|e| ShareRefusal::Failed(e.to_string()));
            }
        };
        peers.accept_invite(invite, &settings).map_err(|e| match e {
            PeerError::Code(code) => ShareRefusal::Invalid {
                text: code.to_string(),
                reason: Some(code_reason(code)),
            },
            other => ShareRefusal::Failed(other.to_string()),
        })
    }

    /// Keeps the answering session for `source`, replacing (and closing) an older
    /// pairing. `now_unix` gives the answer's expiry, which is returned.
    pub fn adopt(&mut self, source: SourceId, session: Box<dyn PeerSession>, now_unix: u64) -> u64 {
        if let Some(old) = self.pairings.get_mut(&source) {
            old.end(SourceState::Closed, None);
        }
        let expires_at = now_unix + rbs_peer::settings::DEFAULT_ANSWER_LIFETIME.as_secs();
        self.pairings.insert(
            source,
            Pairing {
                session: Some(session),
                number: None,
                state: SourceState::Gathering,
                phrase: None,
                reason: None,
                expires_at,
                confirm_by: None,
                control: None,
            },
        );
        rbs_core::info!(Area::Remote, "guest source {}: gathering", source.get());
        expires_at
    }

    /// Same network: `source` paired with `number`; a failed check remembers it.
    pub fn remember_number(&mut self, source: SourceId, number: ShareNumber) {
        if let Some(p) = self.pairings.get_mut(&source) {
            p.number = Some(number);
        }
    }

    /// The answer code and its expiry. A secret: never logged or put in an event.
    pub fn answer_code(&self, source: SourceId) -> Result<(String, u64), ShareRefusal> {
        let p = self.pairings.get(&source).ok_or(ShareRefusal::NotFound)?;
        let code = p
            .session
            .as_ref()
            .filter(|_| p.state.is_pairing() && p.state != SourceState::Live)
            .and_then(|s| s.answer_code())
            .ok_or_else(|| ShareRefusal::Conflict("the answer code is not ready".to_owned()))?;
        Ok((code.expose().to_owned(), p.expires_at))
    }

    /// This side's user compared the phrase.
    pub fn confirm(&mut self, source: SourceId) -> Result<SourceState, ShareRefusal> {
        let p = self
            .pairings
            .get_mut(&source)
            .ok_or(ShareRefusal::NotFound)?;
        let not_connected = || ShareRefusal::Conflict("the guest is not connected".to_owned());
        let session = p.session.as_mut().ok_or_else(not_connected)?;
        session.confirm_phrase().map_err(|_| not_connected())?;
        Ok(p.state)
    }

    /// Whether a pairing holds a session: a studio restart would end it.
    pub fn any_pairing(&self) -> bool {
        self.pairings.values().any(|p| p.state.is_pairing())
    }

    /// Ends `source`'s pairing, keeping the source (`guest.source.disconnect`, ADR-0233
    /// decision 4): it can pair again. False when it had none running.
    pub fn end(&mut self, source: SourceId) -> bool {
        let Some(p) = self.pairings.get_mut(&source) else {
            return false;
        };
        if !p.state.is_pairing() {
            return false;
        }
        p.end(SourceState::Closed, None);
        log_state(source, p);
        true
    }

    /// Ends every pairing (the studio restarts or ends).
    pub fn end_all(&mut self) {
        for (id, p) in &mut self.pairings {
            if p.state.is_pairing() {
                p.end(SourceState::Closed, None);
                log_state(*id, p);
            }
        }
    }

    /// One look at every pairing: whether a status changed, and when to look again
    /// (`None`: none pairs or runs).
    pub fn drive(&mut self, studio: &dyn SourceStudio, now: Timestamp) -> (bool, Option<Duration>) {
        let mut changed = false;
        for (id, p) in &mut self.pairings {
            let before = p.status(*id);
            p.drive(studio, *id, now);
            if p.state == SourceState::Failed
                && p.reason == Some(FailureReason::WrongNumber.id())
                && let Some(number) = p.number.take()
            {
                if self.failed_numbers.len() >= FAILED_NUMBERS {
                    self.failed_numbers.remove(0);
                }
                self.failed_numbers.push(number);
            }
            if p.status(*id) != before {
                changed = true;
                if p.state != before.state {
                    log_state(*id, p);
                }
            }
        }
        // Pairings of removed sources are forgotten once ended.
        self.pairings
            .retain(|id, p| p.state.is_pairing() || studio.exists(*id));
        let next = self
            .pairings
            .values()
            .filter(|p| p.state.is_pairing())
            .map(|p| match p.state {
                SourceState::Live => LIVE_POLL,
                _ => PAIRING_POLL,
            })
            .min();
        (changed, next)
    }

    /// The guest sources whose pairing is live now.
    pub fn live_sources(&self) -> Vec<SourceId> {
        self.pairings
            .iter()
            .filter(|(_, p)| p.state == SourceState::Live)
            .map(|(s, _)| *s)
            .collect()
    }

    /// The session id and media handle of `source`'s pairing while it is live (the
    /// return feed's, ADR-0206), else `None`.
    pub fn live_session(&self, source: SourceId) -> Option<(SessionId, MediaHandle)> {
        let p = self.pairings.get(&source)?;
        if p.state != SourceState::Live {
            return None;
        }
        let s = p.session.as_ref()?;
        Some((s.session_id(), s.media()))
    }

    /// The sources whose pairing holds a session (connecting or live): state undo
    /// cannot bring back (ADR-0260 decision 3).
    pub fn with_session(&self) -> impl Iterator<Item = SourceId> + '_ {
        self.pairings
            .iter()
            .filter(|(_, p)| p.session.is_some())
            .map(|(id, _)| *id)
    }

    /// The status of `source`: its pairing's, or `unpaired`.
    pub fn status(&self, source: SourceId) -> SourceStatus {
        self.pairings
            .get(&source)
            .map(|p| p.status(source))
            .unwrap_or(SourceStatus {
                source,
                state: SourceState::Unpaired,
                phrase: None,
                reason: None,
                expires_at: None,
                path: None,
                relay: rbs_peer::RelayState::Off,
            })
    }
}

/// One line per state change: the source id, the state and the reason id, never a
/// code, a phrase or an address.
fn log_state(source: SourceId, p: &Pairing) {
    let id = source.get();
    match (p.state, p.reason) {
        (SourceState::Failed, Some(r)) => {
            rbs_core::warn!(Area::Remote, "guest source {id}: failed ({r})");
        }
        (state, Some(r)) => {
            rbs_core::info!(Area::Remote, "guest source {id}: {} ({r})", state.id());
        }
        (state, None) => rbs_core::info!(Area::Remote, "guest source {id}: {}", state.id()),
    }
}
