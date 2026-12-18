//! OBS audio tracks to RBS buses and sends (ADR-0170 decision 14).
//!
//! Track 1 is `main`. Every other track the imported recording or stream uses becomes
//! a bus, named after OBS's track name (or "Track N"), lowest track first. A source
//! with sound sends to a bus at full level when OBS had it on that track, and is
//! taken out of `main` when OBS had it off track 1. Tracks no imported output uses are
//! left out: OBS mixed them, but nothing wrote them.

use std::collections::BTreeMap;

use rbs_scene::model::{Bus, BusId, Canvas, MAIN_BUS_NAME, MAX_SOURCE_VOLUME, Sends};

use crate::ObsProfileFacts;
use crate::build::{Imported, Names};

/// Adds the buses of the used tracks to `canvas`, sets each source's sends from its
/// track bits and fills the outputs' bus names in `profile`.
pub(crate) fn apply<'a>(
    canvas: &mut Canvas,
    profile: Option<&mut ObsProfileFacts>,
    sources: impl Iterator<Item = &'a Imported>,
) {
    let mut buses: BTreeMap<u8, (BusId, String)> = BTreeMap::new();
    if let Some(p) = profile {
        let out = &mut p.output;
        let mut used: Vec<u8> = Vec::new();
        if out.recording.is_some() {
            used.extend(&out.tracks.recording);
        }
        if out.stream.is_some() {
            used.push(out.tracks.stream);
        }
        used.sort_unstable();
        used.dedup();
        let mut names = Names::default();
        names.unique(MAIN_BUS_NAME, MAIN_BUS_NAME);
        let mut next = 1;
        for n in used.into_iter().filter(|n| (2..=6).contains(n)) {
            let fallback = format!("Track {n}");
            let name = names.unique(&out.tracks.wanted_name(n), &fallback);
            let id = BusId::from_raw(next);
            next += 1;
            canvas.buses.push(Bus::new(id, &name));
            buses.insert(n, (id, name));
        }
        let name_of = |n: u8| {
            buses
                .get(&n)
                .map_or_else(|| MAIN_BUS_NAME.to_owned(), |(_, name)| name.clone())
        };
        if let Some(r) = &mut out.recording {
            let tracks: Vec<String> = out.tracks.recording.iter().map(|n| name_of(*n)).collect();
            if tracks != [MAIN_BUS_NAME] {
                r.audio_tracks = tracks;
            }
        }
        if let Some(s) = &mut out.stream {
            s.audio_bus = buses.get(&out.tracks.stream).map(|(_, name)| name.clone());
        }
    }
    for src in sources {
        let Some(bits) = src.mixers else {
            continue;
        };
        let mut sends = Sends::default();
        if bits & 1 == 0 {
            sends.set(BusId::MAIN, 0.0);
        }
        for (n, (id, _)) in &buses {
            if bits & (1 << (n - 1)) != 0 {
                sends.set(*id, MAX_SOURCE_VOLUME);
            }
        }
        if !sends.is_default() {
            canvas.sends.insert(src.id, sends);
        }
    }
}
