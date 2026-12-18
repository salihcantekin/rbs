//! The `media.state` topic (protocol 1.157): one key per media file or slide show,
//! published when its play state changes. The automation engine's media-ended
//! trigger reads it (ADR-0200 decision 13).
//!
//! The states come from the play-state ticks the control thread already takes for
//! the window ([`Host::report_media`]): every round, and every [`MEDIA_TICK`] while
//! one plays, so an end is seen within a tick. No media source, no work (P13); with
//! no subscriber nothing is built or sent.

use super::*;

/// What the control thread last sent of the media play states.
#[derive(Default)]
pub(super) struct MediaSent {
    /// The ticks sent last ([`Update::Media`]); `None` sends them again.
    pub(super) ticks: Option<Vec<MediaTick>>,
    /// The play state each source last had on `media.state`, as a
    /// [`MediaTick::state`] code.
    published: BTreeMap<SourceId, u8>,
}

impl Host {
    /// Publishes the media sources whose play state differs from the one last
    /// published, and forgets the keys of sources that left the studio.
    pub(super) fn publish_media_states(&mut self, ticks: &[MediaTick]) {
        let gone: Vec<SourceId> = self
            .media_sent
            .published
            .keys()
            .filter(|id| !ticks.iter().any(|t| t.id == **id))
            .copied()
            .collect();
        for id in gone {
            self.media_sent.published.remove(&id);
            self.events.forget(StateKey {
                topic: Topic::MediaState,
                object: Some(id.get()),
            });
        }
        for tick in ticks {
            if self.media_sent.published.insert(tick.id, tick.state) == Some(tick.state) {
                continue;
            }
            if !self.events.wanted(Topic::MediaState) {
                continue;
            }
            // The answer `media.state` gives, built only for a subscriber.
            let raw = tick.id.get();
            let Ok(info) = self.media_command(raw, MediaOp::State) else {
                continue;
            };
            let key = StateKey {
                topic: Topic::MediaState,
                object: Some(raw),
            };
            self.events
                .changed(key, move || EventPayload::MediaState(info));
        }
    }
}
