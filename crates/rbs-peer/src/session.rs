//! The pairing session traits (docs/specs/peer-port.md, "Contract").
//!
//! An adapter runs each pairing on one owner thread (ADR-0139 decision 2, Threading).
//! Every call here returns at once: candidate gathering, connectivity checks and DTLS
//! run on that thread, and their progress is read through `state` and `poll_event`.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use crate::code::{PairingCode, SessionId, TransportKind};
use crate::error::{FailureReason, PeerError};
use crate::phrase::CheckPhrase;
use crate::settings::{AcceptSettings, InviteSettings};
use crate::share_number::ShareNumber;

/// One pairing transport. Registered by type id, such as `org.rbs.peer.webrtc`.
pub trait PeerFactory: Send + Sync {
    /// The registry type id.
    fn type_id(&self) -> &'static str;
    /// The transport this factory's codes name.
    fn transport(&self) -> TransportKind;
    /// Starts an invite: validates the settings, opens one socket and starts the owner
    /// thread, which gathers candidates. Returns at once; the code is ready when
    /// [`PendingInvite::state`] is [`InviteState::Waiting`].
    fn create_invite(&self, settings: &InviteSettings)
    -> Result<Box<dyn PendingInvite>, PeerError>;
    /// Reads and checks an invite, then starts the answering session the same way.
    /// Returns at once; the answer code is ready when the session leaves
    /// [`PeerState::Gathering`] ([`PeerSession::answer_code`]).
    fn accept_invite(
        &self,
        invite: &str,
        settings: &AcceptSettings,
    ) -> Result<Box<dyn PeerSession>, PeerError>;
    /// Same network (ADR-0203 decision 1): starts a share shown by its number
    /// ([`PendingInvite::share_number`]). Returns at once, like `create_invite`.
    fn create_local_share(
        &self,
        settings: &InviteSettings,
    ) -> Result<Box<dyn PendingInvite>, PeerError> {
        let _ = settings;
        Err(PeerError::Unsupported)
    }
    /// Same network: starts the host's session for a typed share number. Returns at
    /// once; the session is [`PeerState::Discovering`], then [`PeerState::Pairing`].
    fn pair_local(
        &self,
        number: ShareNumber,
        settings: &AcceptSettings,
    ) -> Result<Box<dyn PeerSession>, PeerError> {
        let _ = (number, settings);
        Err(PeerError::Unsupported)
    }
}

/// Where an invite is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InviteState {
    /// Gathering candidates; no code yet.
    Gathering,
    /// The code (or share number) is ready and waits for its answer.
    Waiting,
    /// Same network: a host's pairing run is in progress.
    Pairing,
    /// An answer was taken; the session owns the connection now.
    Used,
    /// The invite failed or expired ([`FailureReason::Expired`]); it does not recover.
    Failed(FailureReason),
    /// Closed by this side.
    Closed,
}

/// An invite waiting for its answer.
pub trait PendingInvite: Send {
    /// The pairing session.
    fn session_id(&self) -> SessionId;
    /// The current state.
    fn state(&self) -> InviteState;
    /// The invite code, once gathering is done. A secret: never logged, never in events.
    fn code(&self) -> Option<&PairingCode>;
    /// Advisory expiry, seconds since the Unix epoch.
    fn expires_at_unix(&self) -> u64;
    /// Takes the answer. A malformed or wrong answer leaves the invite usable. After
    /// success the invite is [`InviteState::Used`]: the returned session owns the
    /// socket and the owner thread, further answers are [`PeerError::AlreadyUsed`],
    /// and [`PendingInvite::close`] no longer touches the connection.
    fn accept_answer(&mut self, answer: &str) -> Result<Box<dyn PeerSession>, PeerError>;
    /// A local share's number while it is shown (it changes when one is retired).
    /// A secret, like a code. `None` for an invite made by `create_invite`.
    fn share_number(&self) -> Option<ShareNumber> {
        None
    }
    /// A local share's offering session, once, after a host's run succeeded. `None`
    /// before that, after it was taken and for an invite made by `create_invite`.
    fn take_session(&mut self) -> Option<Box<dyn PeerSession>> {
        None
    }
    /// This side's relay server while the invite waits. Provided ([`RelayState::Off`]).
    fn relay(&self) -> RelayState {
        RelayState::Off
    }
    /// Closes the socket and the owner thread unless a session took them. Idempotent.
    fn close(&mut self);
}

/// Which side of a pairing a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PeerRole {
    /// The sharing side, which made the invite and sends media.
    Offerer,
    /// The host, which made the answer and receives media.
    Answerer,
}

/// Where a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PeerState {
    /// The answering side is gathering candidates; no answer code yet.
    Gathering,
    /// Same network: the host looks for the share that shows the number.
    Discovering,
    /// Same network: the host runs the number check with the share.
    Pairing,
    /// Codes exchanged (or the answer code is ready); connectivity checks and DTLS run.
    Connecting,
    /// DTLS is up. `confirmed` says whether this side may use media yet.
    Connected {
        /// This side's check is confirmed by its user, or turned off.
        confirmed: bool,
    },
    /// The pairing failed; it does not recover.
    Failed(FailureReason),
    /// Closed by this side or the other.
    Closed,
}

/// Something that happened to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PeerEvent {
    /// The answering side's answer code is ready.
    AnswerReady,
    /// DTLS is connected and the check phrase is known.
    Connected {
        /// The phrase both users compare.
        phrase: CheckPhrase,
    },
    /// This side is confirmed by its user, or, when its check is off, right after
    /// [`PeerEvent::Connected`].
    Confirmed,
    /// The pairing failed.
    Failed(FailureReason),
    /// The session closed.
    Closed,
}

/// An opaque handle to a session's media path. The composition root passes it to the
/// adapter's transport (sending side) or the guest source (receiving side), which
/// downcast it to their own type; engine code never looks inside (ADR-0139 decision 2).
#[derive(Clone)]
pub struct MediaHandle(Arc<dyn Any + Send + Sync>);

impl MediaHandle {
    /// Wraps an adapter's media type.
    pub fn new<T: Any + Send + Sync>(inner: Arc<T>) -> Self {
        Self(inner)
    }

    /// The adapter's media type, when it is `T`.
    pub fn downcast<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        Arc::clone(&self.0).downcast::<T>().ok()
    }
}

impl fmt::Debug for MediaHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MediaHandle")
    }
}

/// Which way a connected session's media goes (ADR-0243 decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum PeerPath {
    /// Straight between the two sides (host or server-reflexive addresses).
    #[default]
    Direct,
    /// Through this side's or the other side's relay server.
    Relayed,
}

/// This side's relay server (ADR-0243 decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum RelayState {
    /// No relay is set.
    #[default]
    Off,
    /// Still allocating.
    Pending,
    /// An allocation is in use for this pairing.
    Ready,
    /// The relay could not be used; the reason in plain English, never a secret.
    NotReached(&'static str),
}

/// A paired (or pairing) session.
pub trait PeerSession: Send {
    /// The pairing session id.
    fn session_id(&self) -> SessionId;
    /// This side's role.
    fn role(&self) -> PeerRole;
    /// The current state.
    fn state(&self) -> PeerState;
    /// The answer code of an answering session, once gathering is done; `None` on the
    /// offering side. A secret: never logged, never in events.
    fn answer_code(&self) -> Option<&PairingCode>;
    /// The next event, oldest first. Never blocks.
    fn poll_event(&mut self) -> Option<PeerEvent>;
    /// The check phrase, once DTLS is connected.
    fn check_phrase(&self) -> Option<CheckPhrase>;
    /// This side's user confirmed that the phrases match.
    /// [`PeerError::NotConnected`] before DTLS is up.
    fn confirm_phrase(&mut self) -> Result<(), PeerError>;
    /// The media path. Media flows through it only while this side is confirmed.
    fn media(&self) -> MediaHandle;
    /// The receiving half for the guest source, once: `Some` the first time on an
    /// answering session, `None` after that and on an offering session (spec
    /// `guest-source.md`). Provided, so existing adapters keep compiling.
    fn take_receiver(&mut self) -> Option<Box<dyn crate::PeerReceiver>> {
        None
    }
    /// The media path once connected; [`PeerPath::Direct`] before. Provided, so
    /// existing adapters keep compiling (ADR-0243 decision 1).
    fn path(&self) -> PeerPath {
        PeerPath::Direct
    }
    /// This side's relay server. Provided ([`RelayState::Off`]).
    fn relay(&self) -> RelayState {
        RelayState::Off
    }
    /// Ends the session and its owner thread. Idempotent.
    fn close(&mut self);
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn a_media_handle_downcasts_only_to_its_own_type() {
        let handle = MediaHandle::new(Arc::new(42_u32));
        assert_eq!(*handle.downcast::<u32>().unwrap(), 42);
        assert!(handle.downcast::<u64>().is_none());
        assert_eq!(format!("{handle:?}"), "MediaHandle");
    }
}
