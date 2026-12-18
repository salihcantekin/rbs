//! The tracks' entries (ADR-0170 decision 9): Add track, a track strip's Rename track
//! and Remove track (`track` is the track's place in the Mixer's Tracks group), and a
//! source's Send to tracks and Send levels. They show at the Advanced level only (U16).

use super::text::{m, txt};
use rbs_ui::command::{CommandId, Disabled};

use super::{Run, Shown};
use crate::studio_ui::MAX_TRACKS;

/// What a track entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackOp {
    /// Ask for a new track's name, or add one called this.
    Add(Option<String>),
    /// Ask for track `i`'s new name, or rename it to this.
    Rename(usize, Option<String>),
    /// Remove track `i`.
    Remove(usize),
    /// Turn the source's send to the bus (`main` or a track's name) on or off.
    Send(i32, String),
    /// Open the source's Send levels card under its Mixer strip.
    SendLevels(i32),
    /// Open the Filters window of track `i`, or of the master (`None`).
    Filters(Option<usize>),
    /// Add filter type (its id) to the bus called this (`main`: the master).
    AddFilter(String, String),
}

/// Whether `base` is a track entry.
pub(super) fn is_track(base: &str) -> bool {
    matches!(
        base,
        "mixer.track.add"
            | "mixer.track.rename"
            | "mixer.track.remove"
            | "source.sends"
            | "ui.mixer.send_levels"
            | "ui.mixer.bus_filters"
    )
}

fn track_of(id: &CommandId) -> Option<usize> {
    id.param("track")?.parse().ok()
}

impl Shown<'_> {
    /// Whether a track entry can run now.
    pub(super) fn track_enabled(&self, id: &CommandId) -> Result<(), Disabled> {
        self.running()?;
        let tracks = self.studio.tracks();
        match id.base() {
            "mixer.track.add" if tracks.names().count() >= MAX_TRACKS => {
                Err(txt(&m::menu_there_are_five_tracks_with_master))
            }
            "mixer.track.add" => Ok(()),
            // Without `track`: the master's.
            "ui.mixer.bus_filters" if id.param("track").is_none() => Ok(()),
            "source.sends" | "ui.mixer.send_levels" if self.source(id)?.audio => Ok(()),
            "source.sends" | "ui.mixer.send_levels" => {
                Err(txt(&m::menu_the_source_has_no_sound_in))
            }
            _ => match track_of(id).and_then(|i| tracks.name(i)) {
                Some(_) => Ok(()),
                None => Err(txt(&m::menu_the_track_is_gone)),
            },
        }
    }

    /// Track entries show at the Advanced level; Send to tracks and Send levels while
    /// there is a track.
    pub(super) fn track_applies(&self, id: &CommandId) -> bool {
        let (advanced, _) = self.experience.levels();
        let sends = matches!(id.base(), "source.sends" | "ui.mixer.send_levels");
        advanced && (!sends || self.studio.tracks().names().next().is_some())
    }

    /// Send to tracks' choices: Master and each track, checked where the source sends.
    pub(super) fn send_choices(&self, id: &CommandId) -> Vec<(String, String, bool)> {
        match self.source(id) {
            Ok(f) => self.studio.send_choices(f.id),
            Err(_) => Vec::new(),
        }
    }
}

/// What a track entry runs; `bus` is Send to tracks' chosen value.
pub(super) fn run(id: &CommandId, state: &Shown<'_>, bus: Option<&str>) -> Option<Run> {
    let name = |key| id.param(key).map(str::to_owned);
    Some(Run::Track(match id.base() {
        "mixer.track.add" => TrackOp::Add(name("name")),
        "mixer.track.rename" => TrackOp::Rename(track_of(id)?, name("rename")),
        "mixer.track.remove" => TrackOp::Remove(track_of(id)?),
        "ui.mixer.bus_filters" => match id.param("track") {
            None => TrackOp::Filters(None),
            Some(_) => TrackOp::Filters(Some(track_of(id)?)),
        },
        "source.sends" => TrackOp::Send(state.source(id).ok()?.id, bus?.to_owned()),
        "ui.mixer.send_levels" => TrackOp::SendLevels(state.source(id).ok()?.id),
        _ => return None,
    }))
}
