//! Control API answers for guest sources (protocol 1.117, spec `guest-source.md`).
//! The invite and the answer are secrets: the answer goes only into
//! `guest.source.answer`'s result, which only `admin` tokens reach.

use rbs_api::request::{
    GuestAnswer, GuestCommand, GuestSourceAdded, GuestSourceConfirmed, GuestSourcePaired,
    GuestSourceRow, GuestSourceState,
};
use rbs_scene::model::SourceId;

use super::api_guest::refusal;
use super::*;
use crate::studio_host::guest_source_host::{AddGuest, SourceRow};
use crate::studio_host::guest_sources::{GuestKey, SourceState};

impl ApiTarget<'_> {
    /// The `guest.source.*` methods.
    pub(super) fn answer_guest_source(
        &mut self,
        command: GuestCommand,
    ) -> Result<Response, ApiError> {
        let notify = self.notify;
        let host = &mut *self.host;
        let answer = match command {
            GuestCommand::SourceAdd(p) => {
                let add = AddGuest {
                    scene: p.scene,
                    name: p.name,
                    check_phrase: p.check_phrase,
                    local_only: p.local_only,
                    jitter_ms: p.jitter_ms,
                };
                // Neither an invite nor a number: an empty guest, paired later (1.123).
                let key = guest_key_or_none(&p.invite, p.number.as_deref())?;
                let (source, item, answer_expires_at) = host.guest_source_add(key, add)?;
                host.apply(notify);
                Response::GuestSourceAdded(GuestSourceAdded {
                    source: source.get(),
                    item: item.get(),
                    answer_expires_at,
                })
            }
            GuestCommand::SourcePair(p) => {
                let key = guest_key(&p.invite, p.number.as_deref())?;
                let answer_expires_at = host
                    .guest_source_pair(SourceId::from_raw(p.source), key)
                    .map_err(refusal)?;
                Response::GuestSourcePaired(GuestSourcePaired { answer_expires_at })
            }
            GuestCommand::SourceAnswer(p) => {
                let (answer, expires_at) = host
                    .guests
                    .sources
                    .answer_code(SourceId::from_raw(p.source))
                    .map_err(refusal)?;
                return Ok(Response::GuestAnswer(GuestAnswer { answer, expires_at }));
            }
            GuestCommand::SourceConfirm(p) => {
                let state = host
                    .guests
                    .sources
                    .confirm(SourceId::from_raw(p.source))
                    .map_err(refusal)?;
                host.guests.due = Some(host.clock.now());
                Response::GuestSourceConfirmed(GuestSourceConfirmed {
                    state: api_source_state(state),
                })
            }
            GuestCommand::SourceDisconnect(p) => {
                let source = SourceId::from_raw(p.source);
                if host.collection.source(source).is_none() {
                    return Err(ApiError::new(ErrorKind::NotFound, "no such guest source"));
                }
                // The return goes first: it uses the pairing's session.
                host.end_return(source);
                host.guests.sources.end(source);
                Response::Done(Empty {})
            }
            GuestCommand::SourceUse(p) => {
                host.guest_source_use(SourceId::from_raw(p.source), SourceId::from_raw(p.with))?;
                host.apply(notify);
                Response::Done(Empty {})
            }
            other => {
                return Err(rbs_api::control::unsupported(&rbs_api::Command::Guest(
                    other,
                )));
            }
        };
        host.guest_changed();
        Ok(answer)
    }
}

/// As [`guest_key`], but neither given is `None`: a guest source with no pairing yet.
fn guest_key_or_none<'a>(
    invite: &'a str,
    number: Option<&str>,
) -> Result<Option<GuestKey<'a>>, ApiError> {
    if invite.is_empty() && number.is_none() {
        return Ok(None);
    }
    guest_key(invite, number).map(Some)
}

/// `invite` or `number`, exactly one (protocol 1.119). Never echoes either.
fn guest_key<'a>(invite: &'a str, number: Option<&str>) -> Result<GuestKey<'a>, ApiError> {
    match (invite.is_empty(), number) {
        (false, None) => Ok(GuestKey::Invite(invite)),
        (true, Some(n)) => rbs_peer::ShareNumber::parse(n)
            .map(GuestKey::Number)
            .ok_or_else(|| ApiError::new(ErrorKind::InvalidParams, "number: expected six digits")),
        _ => Err(ApiError::new(
            ErrorKind::InvalidParams,
            "give either invite or number",
        )),
    }
}

/// The API's state of a guest source.
fn api_source_state(state: SourceState) -> GuestSourceState {
    match state {
        SourceState::Unpaired => GuestSourceState::Unpaired,
        SourceState::Gathering => GuestSourceState::Gathering,
        SourceState::Discovering => GuestSourceState::Discovering,
        SourceState::Pairing => GuestSourceState::Pairing,
        SourceState::WaitingForGuest => GuestSourceState::WaitingForGuest,
        SourceState::Connecting => GuestSourceState::Connecting,
        SourceState::CheckPhrase => GuestSourceState::CheckPhrase,
        SourceState::Live => GuestSourceState::Live,
        SourceState::Failed => GuestSourceState::Failed,
        SourceState::Closed => GuestSourceState::Closed,
    }
}

/// One guest source of `guest.status`: never a code.
pub(super) fn api_source_row(row: &SourceRow) -> GuestSourceRow {
    let s = &row.status;
    GuestSourceRow {
        source: s.source.get(),
        state: api_source_state(s.state),
        phrase: s.phrase.clone(),
        reason: s.reason.map(str::to_owned),
        expires_at: s.expires_at,
        width: row.size.map(|(w, _)| w),
        height: row.size.map(|(_, h)| h),
        decoding: row.decoding,
        path: s.path.map(super::api_guest::api_path),
        jitter_target_ms: row.jitter_target_ms,
        picture: row.picture.map(|p| rbs_api::request::GuestPictureInfo {
            width: p.width,
            height: p.height,
            fps_num: p.fps_num,
            fps_den: p.fps_den,
            kbps: p.kbps,
        }),
        receive_kbps: row.receive_kbps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neither_invite_nor_number_adds_an_empty_guest() {
        assert!(matches!(guest_key_or_none("", None), Ok(None)));
        assert!(matches!(
            guest_key_or_none("rbs-guest:1:x", None),
            Ok(Some(GuestKey::Invite(_)))
        ));
        assert!(matches!(
            guest_key_or_none("", Some("482 913")),
            Ok(Some(GuestKey::Number(_)))
        ));
        // Both is still refused, and a bad number is not an empty guest.
        assert!(guest_key_or_none("x", Some("482913")).is_err());
        assert!(guest_key_or_none("", Some("12")).is_err());
    }
}
