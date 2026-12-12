//! A running guest share's minute line in the log (spec `guest-source.md`,
//! "Counters", the sending side): once a minute, on the control thread, what the
//! share's output encoded, dropped and sent since the last line, and the render and
//! audio ticks that came late meanwhile. It reads the counters the output already
//! keeps; nothing is counted for it on a hot path, and nothing runs while no share
//! does (ADR-0013).

use std::time::Duration;

use rbs_core::time::Timestamp;

use super::OutputStats;

/// Between two lines.
pub(super) const SHARE_LINE_PERIOD: Duration = Duration::from_secs(60);

/// A share's counters the output stats leave out: the late render and audio ticks,
/// and the keyframe requests from the guest and the ones forwarded to the encoder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Extra {
    pub late_render: u64,
    pub late_audio: u64,
    pub keyframe_requests: u64,
    pub keyframes_forwarded: u64,
}

/// One share output's counters at its last line.
#[derive(Debug, Clone, Copy)]
struct Last<K> {
    output: K,
    at: Timestamp,
    stats: OutputStats,
    late: Extra,
}

/// The share outputs' counters at their last lines, by output id `K`.
#[derive(Debug)]
pub(super) struct ShareLines<K> {
    last: Vec<Last<K>>,
}

impl<K> Default for ShareLines<K> {
    fn default() -> Self {
        Self { last: Vec::new() }
    }
}

impl<K: Copy + PartialEq> ShareLines<K> {
    /// The lines due at `now` for the outputs `running` (number, id, and its counters
    /// with the [`Extra`] ones), and the time until the next is due.
    /// An output seen for the first time only starts its minute; one that is gone is
    /// forgotten. `None` for the wait while no output runs.
    pub(super) fn due(
        &mut self,
        now: Timestamp,
        running: &[(u64, K, OutputStats, Extra)],
    ) -> (Vec<String>, Option<Duration>) {
        self.last
            .retain(|l| running.iter().any(|(_, id, _, _)| *id == l.output));
        let mut lines = Vec::new();
        let mut next: Option<Duration> = None;
        for &(n, id, stats, late) in running {
            let at = match self.last.iter_mut().find(|l| l.output == id) {
                None => {
                    self.last.push(Last {
                        output: id,
                        at: now,
                        stats,
                        late,
                    });
                    now
                }
                Some(l) if now.saturating_since(l.at) >= SHARE_LINE_PERIOD => {
                    lines.push(line(n, &l.stats, &stats, l.late, late));
                    *l = Last {
                        output: id,
                        at: now,
                        stats,
                        late,
                    };
                    now
                }
                Some(l) => l.at,
            };
            let left = (at + SHARE_LINE_PERIOD).saturating_since(now);
            next = Some(next.map_or(left, |n| n.min(left)));
        }
        (lines, next)
    }
}

/// While a guest source is live (the receiving side): the render and audio ticks
/// that came late in the minute, so a guest picture that stutters can be told from a
/// render loop that cannot keep up.
#[derive(Debug, Default)]
pub(super) struct LateLine {
    last: Option<(Timestamp, (u64, u64))>,
}

impl LateLine {
    /// The line due at `now`, and the wait until the next; `None` for the wait while
    /// no guest source is live (`late` is then not read).
    pub(super) fn due(
        &mut self,
        now: Timestamp,
        live: usize,
        late: impl FnOnce() -> (u64, u64),
    ) -> (Option<String>, Option<Duration>) {
        if live == 0 {
            self.last = None;
            return (None, None);
        }
        let late = match self.last {
            Some((at, _)) if now.saturating_since(at) < SHARE_LINE_PERIOD => {
                return (None, Some((at + SHARE_LINE_PERIOD).saturating_since(now)));
            }
            _ => late(),
        };
        let line = self.last.replace((now, late)).map(|(_, b)| {
            format!(
                "guest sources live={live}: late_render_ticks={} late_audio_ticks={}",
                late.0.saturating_sub(b.0),
                late.1.saturating_sub(b.1),
            )
        });
        (line, Some(SHARE_LINE_PERIOD))
    }
}

fn line(n: u64, b: &OutputStats, a: &OutputStats, lb: Extra, la: Extra) -> String {
    format!(
        "guest share output {n}: frames={} dropped={} packets={} transport_drops={} late_render_ticks={} late_audio_ticks={} keyframe_requests={} keyframes_forwarded={}",
        a.frames.saturating_sub(b.frames),
        a.dropped.saturating_sub(b.dropped),
        a.packets.saturating_sub(b.packets),
        a.transport_drops.saturating_sub(b.transport_drops),
        la.late_render.saturating_sub(lb.late_render),
        la.late_audio.saturating_sub(lb.late_audio),
        la.keyframe_requests.saturating_sub(lb.keyframe_requests),
        la.keyframes_forwarded
            .saturating_sub(lb.keyframes_forwarded),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> Timestamp {
        Timestamp::from_nanos(s * 1_000_000_000)
    }

    fn extra(late_render: u64, late_audio: u64, requests: u64, forwarded: u64) -> Extra {
        Extra {
            late_render,
            late_audio,
            keyframe_requests: requests,
            keyframes_forwarded: forwarded,
        }
    }

    fn stats(frames: u64, dropped: u64) -> OutputStats {
        OutputStats {
            frames,
            dropped,
            packets: frames * 2,
            ..OutputStats::default()
        }
    }

    #[test]
    fn a_share_gets_one_line_a_minute_with_the_minutes_counts() {
        let id = 7_u64;
        let mut l = ShareLines::default();
        let (lines, next) = l.due(at(0), &[(1, id, stats(0, 0), Extra::default())]);
        assert!(lines.is_empty(), "the first look starts the minute");
        assert_eq!(next, Some(SHARE_LINE_PERIOD));
        let (lines, next) = l.due(at(30), &[(1, id, stats(900, 0), extra(0, 0, 1, 1))]);
        assert!(lines.is_empty());
        assert_eq!(next, Some(Duration::from_secs(30)));
        let (lines, _) = l.due(at(60), &[(1, id, stats(1_800, 12), extra(40, 1, 5, 2))]);
        assert_eq!(
            lines,
            [
                "guest share output 1: frames=1800 dropped=12 packets=3600 transport_drops=0 late_render_ticks=40 late_audio_ticks=1 keyframe_requests=5 keyframes_forwarded=2"
            ]
        );
        let (lines, next) = l.due(at(61), &[]);
        assert!(lines.is_empty());
        assert_eq!(next, None, "no wait while no share runs");
    }

    #[test]
    fn a_live_guest_source_gets_the_minutes_late_ticks() {
        let mut l = LateLine::default();
        assert_eq!(l.due(at(0), 0, || unreachable!()), (None, None));
        assert_eq!(l.due(at(0), 1, || (5, 0)), (None, Some(SHARE_LINE_PERIOD)));
        assert_eq!(
            l.due(at(20), 1, || unreachable!()),
            (None, Some(Duration::from_secs(40)))
        );
        assert_eq!(
            l.due(at(60), 1, || (305, 2)),
            (
                Some("guest sources live=1: late_render_ticks=300 late_audio_ticks=2".to_owned()),
                Some(SHARE_LINE_PERIOD)
            )
        );
        assert_eq!(l.due(at(61), 0, || unreachable!()), (None, None));
    }
}
