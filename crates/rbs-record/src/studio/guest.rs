//! Sources with live decode sessions in the studio (spec `guest-source.md`,
//! `srt-source.md` "Decode sessions"): adopting guest sources' two nodes, keeping
//! their control handles, and telling each source whose type counts toward the
//! decode-session cap (the record's `decode_sessions`) whether to decode: within the
//! cap, ranked on air first, then shown, then hidden sources that keep decoding while
//! hidden (SRT, ADR-0275 decision 7). A guest's worker starts when the host connects
//! a pairing ([`Studio::guest_control`]); an SRT source's when the host has read its
//! secrets ([`Studio::srt_control`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rbs_engine::Engine;
use rbs_scene::activity::Level;
use rbs_scene::model::SourceId;
use rbs_sources::guest::{GuestControl, GuestSource};
use rbs_sources::srt::SrtControl;

use super::adopt::{SoundTarget, adopt_with_sound};
use super::{Entry, Studio, Watch};
use crate::RecordError;

/// What the decode-session arbiter tells a source's control handle.
pub(super) trait DecodeSession: Send + Sync {
    /// The video decoders' declared session capacity.
    fn sessions_max(&self) -> Option<u32>;
    /// Keeps its decoder while no shown scene draws it (it cannot ask its sender for
    /// a keyframe, so closing it would show a stale picture at a cut).
    fn decodes_hidden(&self) -> bool;
    /// `shown`: a shown scene draws it; `decodes`: it holds a decoder session.
    fn assign(&self, shown: bool, decodes: bool);
}

impl DecodeSession for GuestControl {
    fn sessions_max(&self) -> Option<u32> {
        GuestControl::sessions_max(self)
    }
    fn decodes_hidden(&self) -> bool {
        false
    }
    fn assign(&self, shown: bool, decodes: bool) {
        self.set_capped(shown && !decodes);
        self.set_shown(decodes);
    }
}

impl DecodeSession for SrtControl {
    fn sessions_max(&self) -> Option<u32> {
        SrtControl::sessions_max(self)
    }
    fn decodes_hidden(&self) -> bool {
        true
    }
    fn assign(&self, shown: bool, decodes: bool) {
        self.set_shown(shown);
        self.set_capped(!decodes);
    }
}

struct Bound {
    session: Arc<dyn DecodeSession>,
    level: Level,
}

/// The decode-session sources' handles, their levels, and which of them hold a
/// video decoder; the typed handles the host asks for.
#[derive(Default)]
pub(super) struct Guests {
    bound: BTreeMap<SourceId, Bound>,
    decoding: BTreeSet<SourceId>,
    guests: BTreeMap<SourceId, Arc<GuestControl>>,
    srt: BTreeMap<SourceId, Arc<SrtControl>>,
}

impl Guests {
    /// Adopts a guest's picture and sound nodes and keeps its handle. `level` is the
    /// binder's current level: shown at [`Level::Shown`] and above. `counted`: the
    /// type's record counts it toward the decode-session cap.
    pub(super) fn adopt(
        &mut self,
        engine: &mut Engine,
        entry: &mut Entry,
        g: GuestSource,
        (level, counted): (Level, bool),
        to: SoundTarget<'_>,
    ) -> Result<(), RecordError> {
        let control = Arc::clone(&g.control);
        self.guests.insert(entry.source, Arc::clone(&control));
        self.bind(entry.source, control, level, counted);
        let halves = (Box::new(g.node) as _, Box::new(g.sound) as _);
        adopt_with_sound(engine, entry, halves, Watch::Video(g.stats), to)
    }

    /// Adopts an SRT source's picture and sound nodes and keeps its handle (ADR-0275).
    /// Its worker starts when the host has read its secrets.
    pub(super) fn adopt_srt(
        &mut self,
        engine: &mut Engine,
        entry: &mut Entry,
        s: rbs_sources::srt::SrtSource,
        (level, counted): (Level, bool),
        to: SoundTarget<'_>,
    ) -> Result<(), RecordError> {
        let control = Arc::clone(&s.control);
        self.srt.insert(entry.source, Arc::clone(&control));
        self.bind(entry.source, control, level, counted);
        let halves = (Box::new(s.node) as _, Box::new(s.sound) as _);
        adopt_with_sound(engine, entry, halves, Watch::Video(s.stats), to)
    }

    fn bind(
        &mut self,
        source: SourceId,
        session: Arc<dyn DecodeSession>,
        level: Level,
        counted: bool,
    ) {
        self.decoding.remove(&source);
        if counted {
            self.bound.insert(source, Bound { session, level });
        } else {
            self.bound.remove(&source);
            session.assign(level >= Level::Shown, true);
        }
        self.apply();
    }

    /// Drops the handles of sources no longer bound; a worker stops with the last.
    pub(super) fn retain(&mut self, bound: &BTreeSet<SourceId>) {
        let before = self.bound.len();
        self.bound.retain(|source, _| bound.contains(source));
        self.decoding.retain(|source| bound.contains(source));
        self.guests.retain(|source, _| bound.contains(source));
        self.srt.retain(|source, _| bound.contains(source));
        if self.bound.len() != before {
            self.apply();
        }
    }

    /// The SRT source's handle, when it has an instance.
    pub(super) fn srt_control_of(&self, source: SourceId) -> Option<&Arc<SrtControl>> {
        self.srt.get(&source)
    }

    /// A level change from the binder (ADR-0139 decision 12). Nothing for a source
    /// without a decode session.
    pub(super) fn set_level(&mut self, source: SourceId, level: Level) {
        let Some(b) = self.bound.get_mut(&source) else {
            return;
        };
        if b.level != level {
            b.level = level;
            self.apply();
        }
    }

    /// Evaluates the decode cap again and tells every source whether to decode.
    fn apply(&mut self) {
        let wanted: Vec<(SourceId, Rank)> = self
            .bound
            .iter()
            .filter_map(|(id, b)| rank(b.level, b.session.decodes_hidden()).map(|r| (*id, r)))
            .collect();
        // The capacity is asked only when two or more sources compete for it.
        let cap = if wanted.len() > 1 {
            self.bound
                .values()
                .find_map(|b| b.session.sessions_max())
                .and_then(|n| usize::try_from(n).ok())
        } else {
            None
        };
        self.decoding = decoders_for(&wanted, &self.decoding, cap);
        for (id, b) in &self.bound {
            b.session
                .assign(b.level >= Level::Shown, self.decoding.contains(id));
        }
    }
}

/// How much a source wants a decoder: lower ranks first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// A program or bound hold scene draws it.
    OnAir,
    /// A shown scene draws it.
    Shown,
    /// No shown scene draws it, but it keeps its decoder while it can.
    Hidden,
}

fn rank(level: Level, decodes_hidden: bool) -> Option<Rank> {
    if level == Level::OnAir {
        Some(Rank::OnAir)
    } else if level >= Level::Shown {
        Some(Rank::Shown)
    } else {
        decodes_hidden.then_some(Rank::Hidden)
    }
}

/// Which sources decode under a cap of `cap` sessions (`None`: no cap). Lower
/// [`Rank`]s come first, then those holding a decoder (so two equal sources never
/// swap), then source id order (spec `guest-source.md`, "Limits and the decode cap";
/// `srt-source.md`, "Decode sessions").
fn decoders_for(
    wanted: &[(SourceId, Rank)],
    holding: &BTreeSet<SourceId>,
    cap: Option<usize>,
) -> BTreeSet<SourceId> {
    let mut ranked: Vec<(Rank, bool, SourceId)> = wanted
        .iter()
        .map(|(id, rank)| (*rank, !holding.contains(id), *id))
        .collect();
    ranked.sort_unstable();
    let take = cap.unwrap_or(ranked.len());
    ranked.into_iter().take(take).map(|(_, _, id)| id).collect()
}

impl Studio {
    /// The control handle of a guest source instance, to start its worker on a
    /// connected pairing's receiver. `None` when `source` has no guest instance.
    pub fn guest_control(&self, source: SourceId) -> Option<Arc<GuestControl>> {
        self.guests.guests.get(&source).map(Arc::clone)
    }

    /// The control handle of an SRT source instance (ADR-0275), to start its worker
    /// with the secrets the host read. `None` when `source` has no SRT instance.
    pub fn srt_control(&self, source: SourceId) -> Option<Arc<SrtControl>> {
        self.guests.srt.get(&source).map(Arc::clone)
    }

    /// An SRT source instance's status as the control API and the health row tell it
    /// (protocol 1.172, `srt-source.md` "Connection life"): the worker's, with the
    /// decode cap's reason `guest_decode_cap` while a shown scene draws a capped
    /// source and the worker has none. `None` when `source` has no SRT instance, or
    /// one whose worker does not run and that has no reason (Standby).
    pub fn srt_status(&self, source: SourceId) -> Option<rbs_sources::srt::SrtStatus> {
        let control = self.guests.srt.get(&source)?;
        let mut status = control.status();
        if !control.running() && status.reason.is_none() {
            return None;
        }
        if status.reason.is_none()
            && control.capped()
            && self.binder.level_of(source).0 >= Level::Shown
        {
            status.reason = Some("guest_decode_cap");
        }
        Some(status)
    }

    /// Every SRT source instance's control handle, by source id: the host starts the
    /// ones it has not started yet.
    pub fn srt_controls(&self) -> impl Iterator<Item = (SourceId, &Arc<SrtControl>)> {
        self.guests.srt.iter().map(|(id, c)| (*id, c))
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
            (SourceId::from_raw(3), Rank::Shown),
            (SourceId::from_raw(1), Rank::Shown),
        ];
        assert_eq!(decoders_for(&wanted, &ids(&[]), None), ids(&[1, 3]));
    }

    #[test]
    fn the_cap_prefers_guests_a_program_draws_then_source_id() {
        let wanted = [
            (SourceId::from_raw(1), Rank::Shown),
            (SourceId::from_raw(2), Rank::OnAir),
            (SourceId::from_raw(3), Rank::Shown),
        ];
        assert_eq!(decoders_for(&wanted, &ids(&[]), Some(2)), ids(&[1, 2]));
        // A program-drawn guest takes the decoder of a preview-only holder.
        assert_eq!(decoders_for(&wanted, &ids(&[1, 3]), Some(1)), ids(&[2]));
    }

    #[test]
    fn equal_guests_never_swap_a_decoder() {
        let wanted = [
            (SourceId::from_raw(1), Rank::Shown),
            (SourceId::from_raw(2), Rank::Shown),
        ];
        assert_eq!(decoders_for(&wanted, &ids(&[2]), Some(1)), ids(&[2]));
        assert_eq!(decoders_for(&wanted, &ids(&[]), Some(1)), ids(&[1]));
    }

    #[test]
    fn hidden_srt_sources_rank_after_shown_guests_and_srt_sources() {
        let wanted = [
            (SourceId::from_raw(1), Rank::Hidden),
            (SourceId::from_raw(2), Rank::Shown),
            (SourceId::from_raw(3), Rank::Shown),
            (SourceId::from_raw(4), Rank::OnAir),
        ];
        assert_eq!(decoders_for(&wanted, &ids(&[1]), Some(3)), ids(&[2, 3, 4]));
        assert_eq!(
            decoders_for(&wanted, &ids(&[]), Some(4)),
            ids(&[1, 2, 3, 4])
        );
        // A shown holder keeps its decoder against an equal shown source.
        assert_eq!(decoders_for(&wanted, &ids(&[3]), Some(2)), ids(&[3, 4]));
    }

    #[test]
    fn a_hidden_guest_wants_no_decoder_and_a_hidden_srt_source_does() {
        assert_eq!(rank(Level::OnAir, false), Some(Rank::OnAir));
        assert_eq!(rank(Level::Shown, true), Some(Rank::Shown));
        assert_eq!(rank(Level::Placed, false), None);
        assert_eq!(rank(Level::Placed, true), Some(Rank::Hidden));
    }

    /// A control handle that records what the arbiter told it.
    #[derive(Default)]
    struct Fake {
        hidden: bool,
        told: std::sync::Mutex<Option<(bool, bool)>>,
    }

    impl DecodeSession for Fake {
        fn sessions_max(&self) -> Option<u32> {
            Some(1)
        }
        fn decodes_hidden(&self) -> bool {
            self.hidden
        }
        fn assign(&self, shown: bool, decodes: bool) {
            *self.told.lock().unwrap() = Some((shown, decodes));
        }
    }

    fn told(f: &Fake) -> Option<(bool, bool)> {
        *f.told.lock().unwrap()
    }

    #[test]
    fn the_cap_is_shared_by_every_source_whose_record_counts_decode_sessions() {
        let mut g = Guests::default();
        let guest = Arc::new(Fake::default());
        let srt = Arc::new(Fake {
            hidden: true,
            ..Fake::default()
        });
        let other = Arc::new(Fake {
            hidden: true,
            ..Fake::default()
        });
        g.bind(SourceId::from_raw(2), srt.clone(), Level::Placed, true);
        assert_eq!(
            told(&srt),
            Some((false, true)),
            "alone, a hidden SRT source decodes"
        );
        g.bind(SourceId::from_raw(1), guest.clone(), Level::Shown, true);
        assert_eq!(
            told(&guest),
            Some((true, true)),
            "a shown guest outranks it"
        );
        assert_eq!(told(&srt), Some((false, false)));
        g.set_level(SourceId::from_raw(1), Level::Placed);
        assert_eq!(
            told(&srt),
            Some((false, true)),
            "the hidden guest lets it go"
        );
        // A type whose record does not count decode sessions is never capped.
        g.bind(SourceId::from_raw(3), other.clone(), Level::Placed, false);
        assert_eq!(told(&other), Some((false, true)));
        g.retain(&ids(&[1]));
        assert!(g.srt.is_empty() && g.bound.len() == 1);
    }
}
