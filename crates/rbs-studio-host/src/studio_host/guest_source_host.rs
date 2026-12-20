//! Guest sources on the host's studio (spec `guest-source.md`, "Control API"): adding
//! one with its answer in one undo step, pairing it again, and the status rows.
//! The pairing state machine is [`guest_sources::GuestSources`].

use std::sync::Arc;

use rbs_record::Studio;
use rbs_scene::SceneCollection;
use rbs_scene::model::{ItemContent, ItemId, Layout, SettingValue, Settings, SourceId};
use rbs_sources::guest::{GuestControl, settings as guest_settings};
use rbs_sources::types;

use rbs_api::{ApiError, ErrorKind};

use super::control_api::api_guest::{refusal, with_reason};
use super::guest_share::ShareRefusal;
use super::guest_sources::GuestKey;
use super::guest_sources::{GuestSources, PairRequest, SourceState, SourceStatus, SourceStudio};
use super::{Host, SourceKind};
use crate::edit_history::EditKind;

/// The studio as a guest pairing sees it.
pub(super) struct SourceView<'a> {
    pub(super) studio: &'a Studio,
    pub(super) collection: &'a SceneCollection,
}

impl SourceStudio for SourceView<'_> {
    fn control(&self, source: SourceId) -> Option<Arc<GuestControl>> {
        self.studio.guest_control(source)
    }

    fn exists(&self, source: SourceId) -> bool {
        self.collection
            .source(source)
            .is_some_and(|s| s.type_id.as_str() == types::GUEST_SOURCE)
    }
}

/// What `guest.source.add` asks for, besides the invite.
#[derive(Debug, Clone, Default)]
pub(super) struct AddGuest {
    pub(super) scene: Option<u32>,
    pub(super) name: Option<String>,
    pub(super) check_phrase: Option<bool>,
    pub(super) local_only: Option<bool>,
    pub(super) jitter_ms: Option<u32>,
}

/// One status row: the pairing's status, the picture size and whether it decodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SourceRow {
    pub(super) status: SourceStatus,
    pub(super) size: Option<(u32, u32)>,
    pub(super) decoding: bool,
    pub(super) jitter_target_ms: Option<u32>,
    /// What the guest said it sends (ADR-0244 decision 6).
    pub(super) picture: Option<super::guest_return::PictureInfo>,
    /// The received media rate, kbit/s, while live (ADR-0244 decision 8).
    pub(super) receive_kbps: Option<u32>,
}

/// Seconds since the Unix epoch, for the answer's expiry.
fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn request_of(settings: &Settings) -> PairRequest {
    let s = guest_settings::read_settings(settings);
    PairRequest {
        check_phrase: s.check_phrase,
        local_only: s.local_only,
    }
}

impl Host {
    /// `guest.source.add`: answers the invite, then adds the source to the scene, in
    /// one undo step. A refused invite or a full cap adds nothing.
    pub(super) fn guest_source_add(
        &mut self,
        key: Option<GuestKey<'_>>,
        add: AddGuest,
    ) -> Result<(SourceId, ItemId, u64), ApiError> {
        let mut settings = Settings::new();
        if let Some(on) = add.check_phrase {
            settings.insert("check_phrase".into(), SettingValue::Bool(on));
        }
        if let Some(on) = add.local_only {
            settings.insert("local_only".into(), SettingValue::Bool(on));
        }
        if let Some(ms) = add.jitter_ms {
            settings.insert("jitter_ms".into(), SettingValue::Int(i64::from(ms)));
        }
        let name = add.name.filter(|n| !n.trim().is_empty());
        if let Some(n) = &name {
            settings.insert(guest_settings::NAME.into(), SettingValue::Text(n.clone()));
        }
        guest_settings::validate(&settings).map_err(|(key, expected)| {
            ApiError::new(
                ErrorKind::InvalidParams,
                format!("{key}: expected {expected}"),
            )
        })?;
        let Some(size) = self.collection.canvas(self.canvas).map(|c| c.size) else {
            return Err(ApiError::new(ErrorKind::NotFound, "the canvas is gone"));
        };
        let sources = &self.guests.sources;
        // An empty guest holds no pairing, so it takes no room (1.123).
        let mut session = match key {
            Some(key) => {
                sources.check_room(None).map_err(refusal)?;
                Some(
                    sources
                        .answer(key, request_of(&settings))
                        .map_err(refusal)?,
                )
            }
            None => None,
        };
        let layout = Layout::fit(size.width, size.height, size.width, size.height);
        let base = name
            .clone()
            .unwrap_or_else(|| rbs_ui::text::show(&rbs_ui::text::Message::app_w_new_guest()));
        let added = self.placing_into(add.scene, |h| {
            let id = h
                .add_still(&base, SourceKind::Guest, settings, layout, None)
                .map_err(|e| super::failures::refused(&e))?;
            Ok((id, h.edited()))
        });
        let (source, scene) = match added {
            Ok(v) => v,
            Err(e) => {
                if let Some(session) = &mut session {
                    session.close();
                }
                return Err(e);
            }
        };
        let item = self
            .collection
            .scene(scene)
            .and_then(|s| {
                s.items
                    .iter()
                    .find(|i| i.content == ItemContent::Source(source))
            })
            .map(|i| i.id)
            .ok_or_else(|| ApiError::new(ErrorKind::Failed, "the guest's item is gone"))?;
        // A new guest starts muted, which for a guest means backstage: the host hears
        // it on the monitor, the audience does not until the host unmutes it (ADR-0208
        // rule 3c, ADR-0233 decision 1). A live control: not an undo step.
        self.set_source_audio(source, None, Some(true))
            .map_err(|e| super::failures::refused(&e))?;
        let expires = match session {
            Some(session) => self.guests.sources.adopt(source, session, now_unix()),
            None => 0,
        };
        if let Some(GuestKey::Number(n)) = key {
            self.guests.sources.remember_number(source, n);
        }
        self.guests.due = Some(self.clock.now());
        Ok((source, item, expires))
    }

    /// `guest.source.pair`: answers a new invite for an existing guest source.
    pub(super) fn guest_source_pair(
        &mut self,
        source: SourceId,
        key: GuestKey<'_>,
    ) -> Result<u64, ShareRefusal> {
        let settings = self
            .collection
            .source(source)
            .filter(|s| s.type_id.as_str() == types::GUEST_SOURCE)
            .map(|s| s.settings.clone())
            .ok_or(ShareRefusal::NotFound)?;
        let sources = &self.guests.sources;
        sources.check_room(Some(source))?;
        let session = sources.answer(key, request_of(&settings))?;
        let expires = self.guests.sources.adopt(source, session, now_unix());
        if let GuestKey::Number(n) = key {
            self.guests.sources.remember_number(source, n);
        }
        self.guests.due = Some(self.clock.now());
        Ok(expires)
    }

    /// `guest.source.use` (protocol 1.125): the unpaired guest `source` hands every
    /// placement to the guest `with` and is deleted, in one undo step.
    pub(super) fn guest_source_use(
        &mut self,
        source: SourceId,
        with: SourceId,
    ) -> Result<(), ApiError> {
        let state = self.guests.sources.status(source).state;
        let name = use_check(&self.collection, state, source, with)?;
        let mut draft = self.collection.clone();
        let (_, undo) = draft
            .place_instead(source, with)
            .map_err(|e| super::failures::refused(&super::Refusal::of(&e)))?;
        self.collection = draft;
        self.edits
            .history
            .record(EditKind::Delete, &name, 0, vec![undo]);
        Ok(())
    }

    /// One look at the guest source pairings.
    pub(super) fn drive_guest_sources(
        &mut self,
        now: rbs_core::time::Timestamp,
    ) -> (bool, Option<std::time::Duration>) {
        let view = SourceView {
            studio: &self.studio,
            collection: &self.collection,
        };
        let answer = self.guests.sources.drive(&view, now);
        self.drive_returns();
        self.sample_received(now);
        answer
    }

    /// Adds each live guest's received byte total to its rate ring; forgets the rings
    /// of guests that are not live (ADR-0244 decision 8).
    fn sample_received(&mut self, now: rbs_core::time::Timestamp) {
        let live = self.guests.sources.live_sources();
        self.guests.received.retain(|id, _| live.contains(id));
        for id in live {
            if let Some(bytes) = self
                .studio
                .guest_control(id)
                .and_then(|c| c.received_bytes())
            {
                self.guests.received.entry(id).or_default().push(now, bytes);
            }
        }
    }

    /// The rows of every guest source in the collection, by source id.
    pub(super) fn guest_source_rows(&self) -> Vec<SourceRow> {
        let mut rows = rows(&self.guests.sources, &self.studio, &self.collection);
        let link = self.guests.returns.link.as_deref();
        for row in &mut rows {
            let id = row.status.source;
            row.receive_kbps = self
                .guests
                .received
                .get(&id)
                .and_then(super::guest_share_fit::RateRing::kbps);
            row.picture = link.and_then(|l| {
                let (_, media) = self.guests.sources.live_session(id)?;
                l.peer_picture(&media)
            });
        }
        rows
    }
}

fn rows(sources: &GuestSources, studio: &Studio, collection: &SceneCollection) -> Vec<SourceRow> {
    let mut ids: Vec<SourceId> = collection
        .sources()
        .filter(|s| s.type_id.as_str() == types::GUEST_SOURCE)
        .map(|s| s.id)
        .collect();
    ids.sort();
    ids.into_iter()
        .map(|id| SourceRow {
            status: sources.status(id),
            size: studio.picture_size(id),
            decoding: studio.guest_control(id).is_some_and(|c| c.decoding()),
            jitter_target_ms: studio.guest_control(id).and_then(|c| c.jitter_target_ms()),
            picture: None,
            receive_kbps: None,
        })
        .collect()
}

/// The checks of `guest.source.use`: both are guest sources, not the same one, and
/// `source` (whose pairing is in `state`) has no pairing that has not ended. Gives
/// `source`'s name.
fn use_check(
    collection: &SceneCollection,
    state: SourceState,
    source: SourceId,
    with: SourceId,
) -> Result<String, ApiError> {
    let invalid = |text: String| ApiError::new(ErrorKind::InvalidParams, text);
    let guest = |id: SourceId, key: &str| match collection.source(id) {
        None => Err(ApiError::new(
            ErrorKind::NotFound,
            format!("{key}: no source {}", id.get()),
        )),
        Some(s) if s.type_id.as_str() != types::GUEST_SOURCE => {
            Err(invalid(format!("{key}: not a guest source")))
        }
        Some(s) => Ok(s.name.clone()),
    };
    let name = guest(source, "source")?;
    guest(with, "with")?;
    if source == with {
        return Err(invalid("source and with are the same guest source".into()));
    }
    // A pairing that has not ended belongs to this source; ending it is the user's
    // choice, not a side effect.
    if !matches!(
        state,
        SourceState::Unpaired | SourceState::Failed | SourceState::Closed
    ) {
        return Err(with_reason(
            ErrorKind::Conflict,
            "source is paired: end its pairing first".to_owned(),
            "guest_paired",
        ));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {

    use super::*;
    use rbs_graph::node::NodeTypeId;

    fn fixture() -> (SceneCollection, SourceId, SourceId, SourceId) {
        let mut col = SceneCollection::new();
        let guest = |col: &mut SceneCollection, name: &str| {
            col.add_source(name, NodeTypeId::new(types::GUEST_SOURCE), Settings::new())
                .unwrap()
                .0
        };
        let empty = guest(&mut col, "Guest");
        let live = guest(&mut col, "Guest 2");
        let (colour, _) = col
            .add_source(
                "Colour",
                NodeTypeId::new(types::COLOR_SOURCE),
                Settings::new(),
            )
            .unwrap();
        (col, empty, live, colour)
    }

    fn reason(e: &ApiError) -> Option<&str> {
        e.data.as_ref()?.get("reason")?.as_str()
    }

    #[test]
    fn an_ended_or_absent_pairing_may_hand_over_and_gives_the_name() {
        let (col, empty, live, _) = fixture();
        for state in [
            SourceState::Unpaired,
            SourceState::Failed,
            SourceState::Closed,
        ] {
            assert_eq!(use_check(&col, state, empty, live).unwrap(), "Guest");
        }
    }

    #[test]
    fn a_running_pairing_is_a_conflict_and_wrong_sources_are_refused() {
        let (col, empty, live, colour) = fixture();
        for state in [
            SourceState::Gathering,
            SourceState::Discovering,
            SourceState::Pairing,
            SourceState::WaitingForGuest,
            SourceState::Connecting,
            SourceState::CheckPhrase,
            SourceState::Live,
        ] {
            let e = use_check(&col, state, empty, live).unwrap_err();
            assert_eq!(e.kind, ErrorKind::Conflict, "{state:?}");
            assert_eq!(reason(&e), Some("guest_paired"));
        }
        let unpaired = SourceState::Unpaired;
        let kind = |s, w| use_check(&col, unpaired, s, w).unwrap_err().kind;
        assert_eq!(kind(empty, empty), ErrorKind::InvalidParams, "the same");
        assert_eq!(
            kind(empty, colour),
            ErrorKind::InvalidParams,
            "with: colour"
        );
        assert_eq!(
            kind(colour, live),
            ErrorKind::InvalidParams,
            "source: colour"
        );
        let gone = SourceId::from_raw(99);
        assert_eq!(kind(gone, live), ErrorKind::NotFound);
        assert_eq!(kind(empty, gone), ErrorKind::NotFound);
    }
}
