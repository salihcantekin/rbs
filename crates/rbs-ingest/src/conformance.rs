//! Conformance checks of the ingest port (`docs/specs/ingest-port.md`, "Conformance").
//!
//! [`ItemChecker`] is fed every item an adapter's session hands out, with the master
//! time it was taken at, and reports the first broken invariant. Adapter test suites
//! (loopback pairs, the fake) run their item streams through it. Test support only:
//! behind the `conformance` feature.

use std::fmt;

use rbs_core::time::Timestamp;

use crate::config::IngestMode;
use crate::session::{IngestItem, IngestState, RefusalReason};

/// A broken invariant, with the index of the offending item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Index of the item in the checked stream, from 0.
    pub index: usize,
    /// The spec invariant broken.
    pub invariant: u8,
    /// What was wrong.
    pub what: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "item {}: invariant {}: {}",
            self.index, self.invariant, self.what
        )
    }
}

/// Where the checked session is, as far as its states tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Start,
    Waiting,
    Connected,
    Stopped,
}

/// Checks a stream of taken items against the port's ordering, timing and state
/// invariants.
#[derive(Debug, Clone)]
pub struct ItemChecker {
    mode: IngestMode,
    phase: Phase,
    last_state: Option<IngestState>,
    last_release: Option<Timestamp>,
    index: usize,
}

impl ItemChecker {
    /// A checker for a session in `mode`.
    pub fn new(mode: IngestMode) -> Self {
        Self {
            mode,
            phase: Phase::Start,
            last_state: None,
            last_release: None,
            index: 0,
        }
    }

    /// Checks one item, taken at master time `taken_at`.
    pub fn check(&mut self, item: &IngestItem, taken_at: Timestamp) -> Result<(), Violation> {
        let index = self.index;
        self.index += 1;
        let fail = |invariant: u8, what: String| {
            Err(Violation {
                index,
                invariant,
                what,
            })
        };
        match item {
            IngestItem::Chunk(chunk) => {
                if self.phase != Phase::Connected {
                    return fail(5, "a chunk outside a connection".to_owned());
                }
                if chunk.data.is_empty() {
                    return fail(3, "an empty chunk".to_owned());
                }
                if chunk.release > taken_at {
                    return fail(
                        4,
                        "a chunk was handed out before its release time".to_owned(),
                    );
                }
                if let Some(last) = self.last_release {
                    if chunk.release < last {
                        return fail(3, "release times went backwards".to_owned());
                    }
                }
                self.last_release = Some(chunk.release);
                Ok(())
            }
            IngestItem::State(state) => {
                if let Err(what) = self.transition(*state) {
                    return fail(6, what);
                }
                Ok(())
            }
        }
    }

    /// Checks a whole stream taken at one time.
    pub fn check_all<'a>(
        &mut self,
        items: impl IntoIterator<Item = &'a IngestItem>,
        taken_at: Timestamp,
    ) -> Result<(), Violation> {
        items
            .into_iter()
            .try_for_each(|item| self.check(item, taken_at))
    }

    fn transition(&mut self, next: IngestState) -> Result<(), String> {
        use IngestState::*;
        let prev = self.last_state;
        if self.phase == Phase::Stopped {
            return Err(format!("{next:?} after a final refusal"));
        }
        let allowed = match self.mode {
            IngestMode::Caller => matches!(
                (prev, next),
                (None | Some(Refused(_)) | Some(Lost(_)), Connecting)
                    | (Some(Connecting), Connected | Refused(_))
                    | (Some(Connected), Lost(_))
            ),
            IngestMode::Listener => match (prev, next) {
                (None, Listening | Refused(_)) => bind_refusal(next) || next == Listening,
                (Some(Listening), Connected | Refused(_)) => true,
                (Some(Refused(r)), Listening) => is_bind(r),
                (Some(Refused(r)), Connected) => !is_bind(r),
                (Some(Refused(r)), Refused(n)) => is_bind(r) == is_bind(n) || !is_bind(r),
                (Some(Connected), Lost(_)) => true,
                (Some(Lost(_)), Listening) => true,
                _ => false,
            },
        };
        if !allowed {
            return Err(format!("{prev:?} -> {next:?}"));
        }
        self.phase = match next {
            Connected => {
                self.last_release = None;
                Phase::Connected
            }
            Refused(r) if self.mode == IngestMode::Caller && r.is_final() => Phase::Stopped,
            _ => Phase::Waiting,
        };
        self.last_state = Some(next);
        Ok(())
    }
}

fn is_bind(reason: RefusalReason) -> bool {
    matches!(reason, RefusalReason::PortInUse | RefusalReason::BindFailed)
}

fn bind_refusal(state: IngestState) -> bool {
    matches!(state, IngestState::Refused(r) if is_bind(r))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{IngestChunk, LossReason};
    use bytes::Bytes;

    fn t(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    fn chunk(release_ms: u64) -> IngestItem {
        IngestItem::Chunk(IngestChunk::new(
            Bytes::from_static(&[0x47; 188]),
            t(release_ms),
        ))
    }

    fn state(s: IngestState) -> IngestItem {
        IngestItem::State(s)
    }

    #[test]
    fn a_caller_session_that_reconnects_passes() {
        let items = [
            state(IngestState::Connecting),
            state(IngestState::Refused(RefusalReason::Unreachable)),
            state(IngestState::Connecting),
            state(IngestState::Connected),
            chunk(10),
            chunk(10),
            chunk(12),
            state(IngestState::Lost(LossReason::TimedOut)),
            state(IngestState::Connecting),
            state(IngestState::Connected),
            chunk(5),
        ];
        assert_eq!(
            ItemChecker::new(IngestMode::Caller).check_all(&items, t(20)),
            Ok(())
        );
    }

    #[test]
    fn a_listener_keeps_listening_after_a_refused_caller() {
        let items = [
            state(IngestState::Refused(RefusalReason::PortInUse)),
            state(IngestState::Listening),
            state(IngestState::Refused(RefusalReason::Passphrase)),
            state(IngestState::Refused(RefusalReason::Busy)),
            state(IngestState::Connected),
            chunk(1),
            state(IngestState::Lost(LossReason::PeerClosed)),
            state(IngestState::Listening),
        ];
        assert_eq!(
            ItemChecker::new(IngestMode::Listener).check_all(&items, t(20)),
            Ok(())
        );
    }

    #[test]
    fn an_early_chunk_is_a_violation() {
        let items = [
            state(IngestState::Connecting),
            state(IngestState::Connected),
            chunk(30),
        ];
        let err = ItemChecker::new(IngestMode::Caller).check_all(&items, t(20));
        assert_eq!(err.map_err(|v| (v.index, v.invariant)), Err((2, 4)));
    }

    #[test]
    fn backwards_release_times_are_a_violation() {
        let items = [
            state(IngestState::Connecting),
            state(IngestState::Connected),
            chunk(10),
            chunk(9),
        ];
        let err = ItemChecker::new(IngestMode::Caller).check_all(&items, t(20));
        assert_eq!(err.map_err(|v| v.invariant), Err(3));
    }

    #[test]
    fn a_chunk_outside_a_connection_is_a_violation() {
        let items = [state(IngestState::Connecting), chunk(1)];
        let err = ItemChecker::new(IngestMode::Caller).check_all(&items, t(20));
        assert_eq!(err.map_err(|v| v.invariant), Err(5));
    }

    #[test]
    fn a_caller_stops_after_a_final_refusal() {
        let items = [
            state(IngestState::Connecting),
            state(IngestState::Refused(RefusalReason::StreamId)),
            state(IngestState::Connecting),
        ];
        let err = ItemChecker::new(IngestMode::Caller).check_all(&items, t(20));
        assert_eq!(err.map_err(|v| (v.index, v.invariant)), Err((2, 6)));
    }

    #[test]
    fn a_listener_never_reports_connecting() {
        let items = [state(IngestState::Connecting)];
        let err = ItemChecker::new(IngestMode::Listener).check_all(&items, t(0));
        assert_eq!(err.map_err(|v| v.invariant), Err(6));
    }
}
