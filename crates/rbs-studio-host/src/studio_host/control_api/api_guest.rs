//! Control API answers for guest shares (protocol 1.116, ADR-0139 decision 14;
//! routed by `ApiTarget::run`). The match is exhaustive: every guest method is here.
//! Codes go only into `guest.share.code`'s answer, which only `admin` tokens reach.

use rbs_ui::text::Message;
use std::time::Duration;

use rbs_api::request::{
    GuestCommand, GuestHostOnAir, GuestPath, GuestRelayState, GuestRelayStatus, GuestShareMode,
    GuestShareRow, GuestState, GuestStatus,
};

use super::api_guest_source::api_source_row;
use super::*;
use crate::studio_host::guest_return::{HostOnAir, ReturnRefusal};
use crate::studio_host::guest_share::{
    ShareCanvas, ShareMode, ShareRefusal, ShareRequest, ShareState, ShareStatus, ShareVideo,
};
use crate::studio_host::guest_source_host::SourceRow;

impl ApiTarget<'_> {
    pub(super) fn answer_guest(&mut self, command: GuestCommand) -> Result<Response, ApiError> {
        let host = &mut *self.host;
        if !host.guests.enabled {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "the guest feature is turned off (ADR-0209)",
            ));
        }
        let answer = match command {
            GuestCommand::Share(p) => {
                let mut request = ShareRequest {
                    // ADR-0203 decision 4: a client that leaves the mode out gets a
                    // share number.
                    mode: match p.mode.unwrap_or_default() {
                        GuestShareMode::SameNetwork => ShareMode::SameNetwork,
                        GuestShareMode::Internet => ShareMode::Internet,
                    },
                    lifetime: p.lifetime_s.map(|s| Duration::from_secs(u64::from(s))),
                    ..ShareRequest::default()
                };
                request.check_phrase = p.check_phrase.unwrap_or(true);
                request.local_only = p.local_only.unwrap_or(false);
                request.canvas = match p.canvas.unwrap_or_default() {
                    api::OutputCanvas::Main => ShareCanvas::Main,
                    api::OutputCanvas::Vertical => ShareCanvas::Vertical,
                };
                request.max_short_side = p.max_short_side;
                request.video = p.video.map(|v| ShareVideo {
                    width: v.width,
                    height: v.height,
                    bitrate_bps: u64::from(v.bitrate_kbps) * 1000,
                    step: 1,
                });
                let share = host.guest_share(&request).map_err(refusal)?;
                Response::GuestShareStarted(rbs_api::request::GuestShareStarted {
                    share,
                    state: GuestState::Gathering,
                })
            }
            GuestCommand::ShareCode(p) => {
                let code = host.guests.shares.code(p.share).map_err(refusal)?;
                return Ok(Response::GuestCode(rbs_api::request::GuestCode {
                    code: code.code.unwrap_or_default(),
                    share_number: code.number,
                    expires_at: code.expires_at,
                }));
            }
            GuestCommand::AcceptAnswer(p) => {
                let state = host
                    .guests
                    .shares
                    .accept_answer(p.share, &p.answer)
                    .map_err(refusal)?;
                host.guests.due = Some(host.clock.now());
                Response::GuestShareState(rbs_api::request::GuestShareState {
                    state: api_state(state),
                })
            }
            GuestCommand::Confirm(p) => {
                let state = host.guests.shares.confirm(p.share).map_err(refusal)?;
                host.guests.due = Some(host.clock.now());
                Response::GuestShareState(rbs_api::request::GuestShareState {
                    state: api_state(state),
                })
            }
            GuestCommand::Stop(p) => {
                host.guest_share_stop(p.share).map_err(refusal)?;
                Response::Done(Empty {})
            }
            GuestCommand::Status => {
                return Ok(Response::GuestStatus(api::Snapshot {
                    seq: {
                        host.guest_changed();
                        host.events.seq_map([Topic::GuestChanged])
                    },
                    data: api_guest_status(
                        &host.guest_share_status(),
                        &host.guest_source_rows(),
                        host.guest_relay_set(),
                    ),
                }));
            }
            GuestCommand::ReturnSet(p) => {
                host.guest_return_api(&p).map_err(|e| {
                    let kind = match e {
                        ReturnRefusal::NoSuchSource => ErrorKind::InvalidParams,
                        _ => ErrorKind::Conflict,
                    };
                    let text = match &e {
                        ReturnRefusal::Slot(text) => text.clone(),
                        other => format!("the return cannot start: {}", other.id()),
                    };
                    with_reason(kind, text, e.id())
                })?;
                Response::Done(Empty {})
            }
            GuestCommand::HostFeedSet(p) => {
                let added = host.guest_feed_set(&p);
                if added > 0 {
                    host.apply(self.notify);
                }
                Response::GuestHostFeedState(rbs_api::request::GuestHostFeedState {
                    echo_cancellation_added: added,
                })
            }
            GuestCommand::ReturnStatus => {
                return Ok(Response::GuestReturnStatus(host.guest_return_rows()));
            }
            other => return self.answer_guest_source(other),
        };
        host.guest_changed();
        Ok(answer)
    }
}

/// The API's state of a share.
fn api_state(state: ShareState) -> GuestState {
    match state {
        ShareState::Gathering => GuestState::Gathering,
        ShareState::WaitingForAnswer => GuestState::WaitingForAnswer,
        ShareState::Pairing => GuestState::Pairing,
        ShareState::Connecting => GuestState::Connecting,
        ShareState::CheckPhrase => GuestState::CheckPhrase,
        ShareState::Live => GuestState::Live,
        ShareState::Failed => GuestState::Failed,
        ShareState::Closed => GuestState::Closed,
    }
}

/// A pairing's path as `guest.status` names it (protocol 1.146).
pub(super) fn api_path(p: rbs_peer::PeerPath) -> GuestPath {
    match p {
        rbs_peer::PeerPath::Relayed => GuestPath::Relayed,
        _ => GuestPath::Direct,
    }
}

/// This side's relay for `guest.status` (protocol 1.146): what the pairings found,
/// the one that could not use it first; with none, `pending` while a relay is set.
fn api_relay(shares: &[ShareStatus], sources: &[SourceRow], relay_set: bool) -> GuestRelayStatus {
    let states = shares
        .iter()
        .map(|s| s.relay)
        .chain(sources.iter().map(|r| r.status.relay));
    merge_relay(states, relay_set)
}

/// The relay states of all pairings folded into one: `not_reached` wins (with its
/// reason), then `ready`, else `pending` while a relay is set, else `off`.
fn merge_relay(
    states: impl Iterator<Item = rbs_peer::RelayState>,
    relay_set: bool,
) -> GuestRelayStatus {
    use rbs_peer::RelayState;
    let mut best = if relay_set {
        RelayState::Pending
    } else {
        RelayState::Off
    };
    for s in states {
        best = match (best, s) {
            (RelayState::NotReached(r), _) | (_, RelayState::NotReached(r)) => {
                RelayState::NotReached(r)
            }
            (_, RelayState::Ready) | (RelayState::Ready, _) => RelayState::Ready,
            (b, _) => b,
        };
    }
    let (state, reason) = match best {
        RelayState::Ready => (GuestRelayState::Ready, None),
        RelayState::Pending => (GuestRelayState::Pending, None),
        RelayState::NotReached(r) => (GuestRelayState::NotReached, Some(r.to_owned())),
        _ => (GuestRelayState::Off, None),
    };
    GuestRelayStatus { state, reason }
}

/// `guest.status` and `guest.changed`: never a code.
pub(in crate::studio_host) fn api_guest_status(
    shares: &[ShareStatus],
    sources: &[SourceRow],
    relay_set: bool,
) -> GuestStatus {
    GuestStatus {
        relay: Some(api_relay(shares, sources, relay_set)),
        sources: sources.iter().map(api_source_row).collect(),
        shares: shares
            .iter()
            .map(|s| GuestShareRow {
                share: s.id,
                state: api_state(s.state),
                mode: match s.mode {
                    ShareMode::SameNetwork => GuestShareMode::SameNetwork,
                    ShareMode::Internet => GuestShareMode::Internet,
                },
                phrase: s.phrase.clone(),
                reason: s.reason.map(|r| r.id().to_owned()),
                expires_at: s.expires_at,
                canvas: match s.canvas {
                    ShareCanvas::Main => api::OutputCanvas::Main,
                    ShareCanvas::Vertical => api::OutputCanvas::Vertical,
                },
                width: s.video.width,
                height: s.video.height,
                bitrate_kbps: u32::try_from(s.video.bitrate_bps / 1000).unwrap_or(u32::MAX),
                host_on_air: s.host_on_air.map(|o| match o {
                    HostOnAir::None => GuestHostOnAir::None,
                    HostOnAir::Recording => GuestHostOnAir::Recording,
                    HostOnAir::Live => GuestHostOnAir::Live,
                }),
                host_picture: s.host_picture,
                path: s.path.map(api_path),
                fps_num: s.fps.map(|f| f.per_second().num()),
                fps_den: s.fps.map(|f| f.per_second().den()),
                host_limit: s.host_limit.map(|l| rbs_api::request::GuestPictureLimit {
                    width: l.width,
                    height: l.height,
                    fps: l.fps,
                }),
                send_kbps: s.send_kbps,
            })
            .collect(),
    }
}

pub(in crate::studio_host) fn with_reason(kind: ErrorKind, text: String, reason: &str) -> ApiError {
    let mut data = serde_json::Map::new();
    data.insert("reason".into(), reason.into());
    ApiError::with_data(kind, text, data)
}

/// A share refusal as an API error; `data.reason` carries a `guest_*` or slot id.
pub(in crate::studio_host) fn refusal(r: ShareRefusal) -> ApiError {
    match r {
        ShareRefusal::Unavailable => ApiError::new(
            ErrorKind::Conflict,
            "guest sharing is not available in this build",
        ),
        ShareRefusal::NotFound => ApiError::new(ErrorKind::NotFound, "no such share"),
        ShareRefusal::NoCanvas => {
            api_error_of(ErrorKind::NotFound, &Message::guest_there_vertical_canvas())
        }
        ShareRefusal::Conflict(text) => ApiError::new(ErrorKind::Conflict, text),
        ShareRefusal::Invalid { text, reason } => match reason {
            Some(reason) => with_reason(ErrorKind::InvalidParams, text, reason),
            None => ApiError::new(ErrorKind::InvalidParams, text),
        },
        ShareRefusal::Reason(reason) => {
            with_reason(ErrorKind::Conflict, reason.text(), reason.id())
        }
        ShareRefusal::Slot { text, reason } => with_reason(ErrorKind::Conflict, text, reason),
        ShareRefusal::Failed(text) => failed(text),
    }
}

#[cfg(test)]
mod relay_tests {
    use super::*;
    use rbs_peer::RelayState;

    #[test]
    fn the_relay_state_folds_not_reached_first_then_ready() {
        let fold = |states: &[RelayState], set| merge_relay(states.iter().copied(), set);
        assert_eq!(fold(&[], false).state, GuestRelayState::Off);
        assert_eq!(fold(&[], true).state, GuestRelayState::Pending);
        assert_eq!(
            fold(&[RelayState::Off, RelayState::Ready], true).state,
            GuestRelayState::Ready
        );
        let failed = fold(
            &[
                RelayState::Ready,
                RelayState::NotReached("no answer"),
                RelayState::Ready,
            ],
            true,
        );
        assert_eq!(failed.state, GuestRelayState::NotReached);
        assert_eq!(failed.reason.as_deref(), Some("no answer"));
        assert_eq!(api_path(rbs_peer::PeerPath::Relayed), GuestPath::Relayed);
        assert_eq!(api_path(rbs_peer::PeerPath::Direct), GuestPath::Direct);
    }
}
