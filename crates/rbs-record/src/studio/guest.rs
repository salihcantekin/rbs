//! Guest sources in the studio (spec `guest-source.md`): adopting their two nodes,
//! keeping their control handles, and telling each whether to decode video: shown
//! by a shown scene, and within the decode cap. The worker starts when the host
//! connects a pairing ([`Studio::guest_control`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rbs_engine::Engine;
use rbs_scene::activity::Level;
use rbs_scene::model::SourceId;
use rbs_sources::guest::{GuestControl, GuestSource};

use super::adopt::{SoundTarget, adopt_with_sound};
use super::{Entry, Studio, Watch};
use crate::RecordError;

struct Bound {
    control: Arc<GuestControl>,
    level: Level,
}

/// The control handles of the guest source instances, their levels, and which of
/// them hold a video decoder.
#[derive(Default)]
pub(super) struct Guests {
    bound: BTreeMap<SourceId, Bound>,
    decoding: BTreeSet<SourceId>,
}

impl Guests {
    /// Adopts a guest's picture and sound nodes and keeps its handle. `level` is the
    /// binder's current level: shown at [`Level::Shown`] and above.
    pub(super) fn adopt(
        &mut self,
        engine: &mut Engine,
        entry: &mut Entry,
        g: GuestSource,
        level: Level,
        to: SoundTarget<'_>,
    ) -> Result<(), RecordError> {
        let control = Arc::clone(&g.control);
        self.bound.insert(entry.source, Bound { control, level });
        self.decoding.remove(&entry.source);
        self.apply();
        let halves = (Box::new(g.node) as _, Box::new(g.sound) as _);
        adopt_with_sound(engine, entry, halves, Watch::Video(g.stats), to)
    }

    /// Drops the handles of sources no longer bound; the worker stops with the last.
    pub(super) fn retain(&mut self, bound: &BTreeSet<SourceId>) {
        let before = self.bound.len();
        self.bound.retain(|source, _| bound.contains(source));
        self.decoding.retain(|source| bound.contains(source));
        if self.bound.len() != before {
            self.apply();
        }
    }

    /// A level change from the binder (ADR-0139 decision 12). Nothing for a source
    /// that is not a guest.
    pub(super) fn set_level(&mut self, source: SourceId, level: Level) {
        let Some(b) = self.bound.get_mut(&source) else {
            return;
        };
        if b.level != level {
            b.level = level;
            self.apply();
        }
    }

    /// Evaluates the decode cap again and tells every guest whether to decode.
    fn apply(&mut self) {
        let wanted: Vec<(SourceId, bool)> = self
            .bound
            .iter()
            .filter(|(_, b)| b.level >= Level::Shown)
            .map(|(id, b)| (*id, b.level == Level::OnAir))
            .collect();
        // The capacity is asked only when two or more guests compete for it.
        let cap = if wanted.len() > 1 {
            self.bound
                .values()
                .next()
                .and_then(|b| b.control.sessions_max())
                .and_then(|n| usize::try_from(n).ok())
        } else {
            None
        };
        self.decoding = decoders_for(&wanted, &self.decoding, cap);
        for (id, b) in &self.bound {
            let shown = b.level >= Level::Shown;
            let decodes = self.decoding.contains(id);
            b.control.set_capped(shown && !decodes);
            b.control.set_shown(decodes);
        }
    }
}

/// Which shown guests decode under a cap of `cap` sessions (`None`: no cap). Guests
/// a program or bound hold scene draws (`true`) come first, then those holding a
/// decoder (so two equal guests never swap), then source id order (spec
/// `guest-source.md`, "Limits and the decode cap").
fn decoders_for(
    wanted: &[(SourceId, bool)],
    holding: &BTreeSet<SourceId>,
    cap: Option<usize>,
) -> BTreeSet<SourceId> {
    let mut ranked: Vec<(bool, bool, SourceId)> = wanted
        .iter()
        .map(|(id, on_air)| (!on_air, !holding.contains(id), *id))
        .collect();
    ranked.sort_unstable();
    let take = cap.unwrap_or(ranked.len());
    ranked.into_iter().take(take).map(|(_, _, id)| id).collect()
}

impl Studio {
    /// The control handle of a guest source instance, to start its worker on a
    /// connected pairing's receiver. `None` when `source` has no guest instance.
    pub fn guest_control(&self, source: SourceId) -> Option<Arc<GuestControl>> {
        self.guests
            .bound
            .get(&source)
            .map(|b| Arc::clone(&b.control))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[u32]) -> BTreeSet<SourceId> {
        v.iter().map(|n| SourceId::from_raw(*n)).collect()
    }

    #[test]
    fn without_a_cap_every_shown_guest_decodes() {
        let wanted = [
            (SourceId::from_raw(3), false),
            (SourceId::from_raw(1), false),
        ];
        assert_eq!(decoders_for(&wanted, &ids(&[]), None), ids(&[1, 3]));
    }

    #[test]
    fn the_cap_prefers_guests_a_program_draws_then_source_id() {
        let wanted = [
            (SourceId::from_raw(1), false),
            (SourceId::from_raw(2), true),
            (SourceId::from_raw(3), false),
        ];
        assert_eq!(decoders_for(&wanted, &ids(&[]), Some(2)), ids(&[1, 2]));
        // A program-drawn guest takes the decoder of a preview-only holder.
        assert_eq!(decoders_for(&wanted, &ids(&[1, 3]), Some(1)), ids(&[2]));
    }

    #[test]
    fn equal_guests_never_swap_a_decoder() {
        let wanted = [
            (SourceId::from_raw(1), false),
            (SourceId::from_raw(2), false),
        ];
        assert_eq!(decoders_for(&wanted, &ids(&[2]), Some(1)), ids(&[2]));
        assert_eq!(decoders_for(&wanted, &ids(&[]), Some(1)), ids(&[1]));
    }
}
