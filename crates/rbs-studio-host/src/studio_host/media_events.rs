//! The `media.state` topic (protocol 1.157): one key per media file or slide show,
//! published when its play state changes. The automation engine's media-ended
//! trigger reads it (ADR-0200 decision 13).
//!
//! The states come from the play-state ticks the control thread already takes for
//! the window ([`Host::report_media`]): every round, and every [`MEDIA_TICK`] while
//! one plays or for [`FOLLOW`] ticks after an update, so a film that goes on air on a
//! later render tick is seen playing and its end is seen within a tick. No media
//! source, no work (P13); with no subscriber a change only moves the key's `seq`.

use rbs_api::request::{MediaPlayState as Wire, MediaStateInfo};

use super::*;

/// Ticks polled after a studio update or a media command, so a source that starts on
/// a later render tick (a wake on air, a transition) is seen playing: 2 s.
const FOLLOW: u8 = 8;

/// The `MediaTick::state` code of `standby`.
const STANDBY: u8 = 4;

/// What the control thread last sent of the media play states.
#[derive(Default)]
pub(super) struct MediaSent {
    /// The ticks sent last ([`Update::Media`]); `None` sends them again.
    pub(super) ticks: Option<Vec<MediaTick>>,
    /// The play state each source last had on `media.state`, as a
    /// [`MediaTick::state`] code.
    published: BTreeMap<SourceId, u8>,
    /// Ticks still polled after an update or a media command.
    follow: u8,
}

impl MediaSent {
    /// After a studio update or a media command: poll for [`FOLLOW`] ticks.
    pub(super) fn follow(&mut self) {
        self.follow = FOLLOW;
    }

    /// Whether the next tick is still followed; counts one down.
    pub(super) fn take_follow(&mut self) -> bool {
        let on = self.follow > 0;
        self.follow = self.follow.saturating_sub(1);
        on
    }
}

impl Host {
    /// Publishes the media sources whose play state differs from the one last
    /// published. A source that left the studio's scenes (no instance) is `standby`,
    /// as `media.state` answers; a deleted source's key is forgotten.
    pub(super) fn publish_media_states(&mut self, ticks: &[MediaTick]) {
        let deleted: Vec<SourceId> = self
            .media_sent
            .published
            .keys()
            .filter(|id| self.collection.source(**id).is_none())
            .copied()
            .collect();
        for id in deleted {
            self.media_sent.published.remove(&id);
            self.events.forget(media_key(id));
        }
        let left: Vec<SourceId> = self
            .media_sent
            .published
            .iter()
            .filter(|(id, state)| **state != STANDBY && !ticks.iter().any(|t| t.id == **id))
            .map(|(id, _)| *id)
            .collect();
        for id in left {
            self.publish_media_state(id, STANDBY, None);
        }
        for tick in ticks {
            if self.media_sent.published.get(&tick.id) != Some(&tick.state) {
                self.publish_media_state(tick.id, tick.state, Some(tick));
            }
        }
    }

    /// One change on `media.state:<id>`, built from the tick the state was read in
    /// (never read again, so the published state is the one recorded).
    fn publish_media_state(&mut self, id: SourceId, state: u8, tick: Option<&MediaTick>) {
        self.media_sent.published.insert(id, state);
        let slides = tick.is_some_and(|t| t.count > 0);
        let info = MediaStateInfo {
            source: id.get(),
            state: match state {
                0 => Wire::Playing,
                1 => Wire::Paused,
                2 => Wire::Cued,
                3 => Wire::Ended,
                5 => Wire::Unavailable,
                _ => Wire::Standby,
            },
            cursor_ms: tick.map_or(0, |t| u64::from(t.cursor_ms)),
            duration_ms: tick.map(|t| u64::from(t.duration_ms)).filter(|ms| *ms > 0),
            index: tick
                .and_then(|t| u32::try_from(t.index).ok())
                .filter(|_| slides),
            count: tick.map(|t| t.count).filter(|_| slides),
        };
        self.events
            .changed(media_key(id), move || EventPayload::MediaState(info));
    }
}

fn media_key(id: SourceId) -> StateKey {
    StateKey {
        topic: Topic::MediaState,
        object: Some(id.get()),
    }
}
