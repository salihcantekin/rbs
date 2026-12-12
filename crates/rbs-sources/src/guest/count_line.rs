//! The once-a-minute summary of a guest worker's drops (spec `guest-source.md`,
//! "Counters"): what was dropped or refused since the last line, by cause, written on
//! the worker's own thread and only while some count moved. Never per frame. While
//! pictures flow it also gives the stages they wait in: packets the decoder held and
//! how late the picture node showed them.

use std::fmt::Write as _;

use rbs_core::time::Timestamp;

use super::worker::GuestCounts;
pub use crate::timeline::count_line::COUNT_LINE_PERIOD;
use crate::timeline::count_line::{MinuteWindow, sub};

/// Keeps the counts of the last line.
#[derive(Debug, Default)]
pub struct CountLine {
    last: GuestCounts,
    window: MinuteWindow,
}

impl CountLine {
    /// The line for the minute that ended at `now`, or `None` when the minute is not
    /// over or nothing was dropped in it. The first call starts the minute.
    pub fn due(&mut self, now: Timestamp, counts: GuestCounts) -> Option<String> {
        if !self.window.elapsed(now) {
            return None;
        }
        let last = std::mem::replace(&mut self.last, counts);
        let causes = [
            ("gated", sub(counts.gated, last.gated)),
            ("other_track", sub(counts.other_track, last.other_track)),
            ("outliers", sub(counts.outliers, last.outliers)),
            ("before_map", sub(counts.before_map, last.before_map)),
            ("hidden", sub(counts.hidden, last.hidden)),
            ("jitter", sub(counts.jitter, last.jitter)),
            (
                "keyframe_asks",
                sub(counts.keyframe_asks, last.keyframe_asks),
            ),
            ("wrong_size", sub(counts.wrong_size, last.wrong_size)),
            (
                "decoder_faults",
                sub(counts.decoder_faults, last.decoder_faults),
            ),
            ("concealed", sub(counts.concealed, last.concealed)),
            (
                "sound_restarts",
                sub(counts.sound_restarts, last.sound_restarts),
            ),
            (
                "sound_corrupt",
                sub(counts.sound_corrupt, last.sound_corrupt),
            ),
            ("no_surface", sub(counts.no_surface, last.no_surface)),
            (
                "not_taken",
                sub(counts.nodes.not_taken, last.nodes.not_taken),
            ),
        ];
        let late = sub(counts.late_pictures, last.late_pictures);
        let arrived_late = sub(counts.video_late_arrivals, last.video_late_arrivals);
        let shown = sub(counts.nodes.shown, last.nodes.shown);
        let submitted = sub(counts.submitted, last.submitted);
        let sound_late = sub(counts.nodes.sound_late_blocks, last.nodes.sound_late_blocks);
        let early = sub(counts.early_pictures, last.early_pictures);
        let quiet =
            causes.iter().all(|(_, n)| *n == 0) && late == 0 && arrived_late == 0 && early == 0;
        if quiet && shown == 0 && submitted == 0 && sound_late == 0 {
            return None;
        }
        let mut line = format!("pictures={}", sub(counts.pictures, last.pictures));
        if submitted > 0 {
            let _ = write!(line, " submitted={submitted}");
        }
        // The stages a picture waits in after its release (spec "Counters"): packets
        // the decoder held, in tenths, and how far past its stamp the node showed it.
        if let Some(tenths) = sub(counts.held_sum, last.held_sum)
            .saturating_mul(10)
            .checked_div(submitted)
        {
            let _ = write!(line, " decoder_held_mean={}.{}", tenths / 10, tenths % 10);
        }
        let age_ns = sub(counts.nodes.shown_age_ns, last.nodes.shown_age_ns);
        if let Some(mean_ns) = age_ns.checked_div(shown) {
            let mean_ms = mean_ns / 1_000_000;
            let _ = write!(line, " shown={shown} shown_age_mean_ms={mean_ms}");
        }
        if let Some(mean_ns) = sub(counts.late_ns, last.late_ns).checked_div(late) {
            let mean_ms = mean_ns / 1_000_000;
            let _ = write!(line, " late_pictures={late} late_mean_ms={mean_ms}");
        }
        let arrival_ns = sub(counts.video_late_arrival_ns, last.video_late_arrival_ns);
        if let Some(mean_ns) = arrival_ns.checked_div(arrived_late) {
            let mean_ms = mean_ns / 1_000_000;
            let _ = write!(
                line,
                " video_late_arrivals={arrived_late} video_late_arrival_mean_ms={mean_ms}"
            );
        }
        if early > 0 {
            // The largest lead seen so far: the node waited that long for them.
            let max_ms = counts.early_max_ns / 1_000_000;
            let _ = write!(line, " early_pictures={early} early_max_ms={max_ms}");
        }
        for (name, n) in causes.iter().filter(|(_, n)| *n > 0) {
            let _ = write!(line, " {name}={n}");
        }
        if sound_late > 0 {
            let _ = write!(line, " sound_late_blocks={sound_late}");
        }
        // The jitter target in use, and how often the automatic one rose this minute
        // (ADR-0243 decision 3).
        if counts.target_ms > 0 {
            let _ = write!(line, " target_ms={}", counts.target_ms);
        }
        let rises = sub(counts.target_rises, last.target_rises);
        if rises > 0 {
            let _ = write!(line, " target_rises={rises}");
        }
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> Timestamp {
        Timestamp::from_nanos(s * 1_000_000_000)
    }

    #[test]
    fn keyframe_asks_and_pictures_the_node_never_took_are_named() {
        let mut l = CountLine::default();
        let mut c = GuestCounts::default();
        assert_eq!(l.due(at(0), c), None);
        c.pictures = 1_700;
        c.jitter = 66;
        c.keyframe_asks = 3;
        c.nodes.not_taken = 40;
        assert_eq!(
            l.due(at(60), c).as_deref(),
            Some("pictures=1700 jitter=66 keyframe_asks=3 not_taken=40")
        );
    }

    #[test]
    fn the_line_names_the_jitter_target_and_this_minutes_rises() {
        let mut l = CountLine::default();
        let mut c = GuestCounts::default();
        assert_eq!(l.due(at(0), c), None);
        c.pictures = 1_800;
        c.jitter = 2;
        c.target_ms = 270;
        c.target_rises = 1;
        assert_eq!(
            l.due(at(60), c).as_deref(),
            Some("pictures=1800 jitter=2 target_ms=270 target_rises=1")
        );
        c.jitter = 4;
        assert_eq!(
            l.due(at(120), c).as_deref(),
            Some("pictures=0 jitter=2 target_ms=270")
        );
    }

    #[test]
    fn a_line_comes_once_a_minute_with_the_minutes_drops_only() {
        let mut l = CountLine::default();
        let mut c = GuestCounts::default();
        assert_eq!(l.due(at(0), c), None);
        c.jitter = 3;
        c.pictures = 1_800;
        assert_eq!(l.due(at(59), c), None, "the minute is not over");
        assert_eq!(l.due(at(60), c).as_deref(), Some("pictures=1800 jitter=3"));
        c.pictures = 3_600;
        assert_eq!(l.due(at(120), c), None, "nothing dropped this minute");
        c.decoder_faults = 1;
        c.hidden = 2;
        assert_eq!(
            l.due(at(180), c).as_deref(),
            Some("pictures=0 hidden=2 decoder_faults=1")
        );
        c.late_pictures = 30;
        c.late_ns = 30 * 28_000_000;
        assert_eq!(
            l.due(at(240), c).as_deref(),
            Some("pictures=0 late_pictures=30 late_mean_ms=28"),
            "late pictures alone make a line"
        );
        c.video_late_arrivals = 30;
        c.video_late_arrival_ns = 30 * 240_000_000;
        assert_eq!(
            l.due(at(300), c).as_deref(),
            Some("pictures=0 video_late_arrivals=30 video_late_arrival_mean_ms=240")
        );
        c.early_pictures = 450;
        c.early_max_ns = 14_600_000_000;
        assert_eq!(
            l.due(at(360), c).as_deref(),
            Some("pictures=0 early_pictures=450 early_max_ms=14600"),
            "pictures handed on long before their stamp make a line"
        );
    }

    #[test]
    fn while_pictures_flow_the_line_gives_the_stages_they_wait_in() {
        let mut l = CountLine::default();
        let mut c = GuestCounts::default();
        assert_eq!(l.due(at(0), c), None);
        c.pictures = 1_800;
        c.submitted = 1_800;
        c.held_sum = 1_800 * 7 + 900;
        c.nodes.shown = 1_790;
        c.nodes.shown_age_ns = 1_790 * 21_000_000;
        assert_eq!(
            l.due(at(60), c).as_deref(),
            Some(
                "pictures=1800 submitted=1800 decoder_held_mean=7.5 shown=1790 shown_age_mean_ms=21"
            )
        );
        c.no_surface = 5;
        c.nodes.sound_late_blocks = 4;
        assert_eq!(
            l.due(at(120), c).as_deref(),
            Some("pictures=0 no_surface=5 sound_late_blocks=4"),
            "only this minute's counts"
        );
    }
}
