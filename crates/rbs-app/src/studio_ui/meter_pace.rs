//! The meter tick and its pace (code-health C6, audit R5): 30 Hz while any meter shows
//! a level, a slower poll once every meter has rested at the floor for a while, so a
//! shown Mixer with nothing to hear stops waking the UI thread 30 times a second.
//!
//! Nothing can wake the UI when sound starts: the levels are atomics the audio thread
//! writes, and posting to the UI from there would break P6. So the timer is not stopped
//! but slowed; the first sound after a rest shows within [`METER_IDLE_PERIOD`].

use std::time::Duration;

use super::{StudioUi, due_readout, meter_view, write_meter_row};

/// Meter refresh while the Mixer is visible and something shows a level (U16: 30 Hz).
pub const METER_PERIOD: Duration = Duration::from_millis(33);
/// Meter refresh once every meter has rested for [`QUIET_TICKS`].
pub const METER_IDLE_PERIOD: Duration = Duration::from_millis(250);
/// Ticks at [`METER_PERIOD`] with every meter at rest (about a second) before the pace
/// slows: a level that stops leaves its bar and peak line to fall at the full rate.
const QUIET_TICKS: u32 = 30;
/// Accessible meter values change at most this often (U16): every 30th meter tick.
const REPORT_EVERY: u32 = 30;

/// Counts the meter ticks, and those in a row on which every meter was at rest.
#[derive(Debug, Default)]
pub(super) struct MeterPace {
    ticks: u32,
    quiet: u32,
}

impl MeterPace {
    /// After a tick: `at_rest` is true when every meter showed no level and no peak.
    pub(super) fn after_tick(&mut self, at_rest: bool) {
        self.quiet = if at_rest {
            self.quiet.saturating_add(1)
        } else {
            0
        };
    }

    /// Counts a tick; true on every [`REPORT_EVERY`]th, when the readouts are due.
    pub(super) fn next_tick_reports(&mut self) -> bool {
        self.ticks = self.ticks.wrapping_add(1);
        self.ticks.is_multiple_of(REPORT_EVERY)
    }

    /// The period the meter timer should run at now.
    pub(super) fn period(&self) -> Duration {
        if self.quiet >= QUIET_TICKS {
            METER_IDLE_PERIOD
        } else {
            METER_PERIOD
        }
    }
}

/// A meter shows nothing: its bar and its peak line are at the floor. A latched clip
/// indicator does not move, so it does not count.
pub(super) fn at_rest(view: &rbs_ui::meter::MeterView) -> bool {
    view.level <= 0.0 && view.peak <= 0.0
}

impl StudioUi {
    /// One meter refresh: takes each source's peaks since the last call. The
    /// accessible dB values are due once a second; they are written apart from the rows
    /// ([`super::meter_values`]), so they cost no redraw.
    pub fn tick_meters(&mut self) {
        let now = self.meter_start.elapsed();
        let report = self.meter_pace.next_tick_reports();
        let mut rest = true;
        for s in self.slots.iter_mut() {
            let view = meter_view(&s.level, &mut s.ballistics, now);
            rest &= at_rest(&view);
            let id = s.source.get() as i32;
            let value = due_readout(report, &mut s.ballistics, &mut s.readout);
            let Some(&index) = self.meter_values.index.get(&id) else {
                continue;
            };
            if let Some(text) = value {
                self.meter_values.set(index, &text);
            }
            // Write the row only when a snapped value changes: every write redraws
            // the whole window, so a silent or steady meter must not cost a frame
            // (audit U-02). The id is a map lookup, not a scan of the rows.
            let native = crate::meter_bridge::set_view(id, &view);
            write_meter_row(&*self.meters, index, &mut s.shown, &view, native);
        }
        rest &= self.tick_strips(now, report);
        self.tick_loudness(report);
        crate::meter_bridge::flush();
        self.meter_pace.after_tick(rest);
    }

    /// The period the meter timer should run at after the last tick.
    pub fn meter_period(&self) -> Duration {
        self.meter_pace.period()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_ui::meter::MeterView;

    #[test]
    fn the_pace_slows_after_a_quiet_second_and_returns_on_the_first_level() {
        let mut pace = MeterPace::default();
        assert_eq!(pace.period(), METER_PERIOD);
        for _ in 0..QUIET_TICKS - 1 {
            pace.after_tick(true);
        }
        assert_eq!(
            pace.period(),
            METER_PERIOD,
            "a falling bar keeps the full rate"
        );
        pace.after_tick(true);
        assert_eq!(pace.period(), METER_IDLE_PERIOD);
        for _ in 0..100 {
            pace.after_tick(true);
        }
        assert_eq!(pace.period(), METER_IDLE_PERIOD);
        pace.after_tick(false);
        assert_eq!(
            pace.period(),
            METER_PERIOD,
            "one level brings the full rate back"
        );
    }

    #[test]
    fn a_meter_rests_only_with_bar_and_peak_at_the_floor() {
        assert!(at_rest(&MeterView::SILENT));
        let clipped = MeterView {
            clipped: true,
            ..MeterView::SILENT
        };
        assert!(at_rest(&clipped), "a latched clip light does not move");
        let peak = MeterView {
            peak: 0.1,
            ..MeterView::SILENT
        };
        assert!(!at_rest(&peak), "a falling peak line still moves");
        let level = MeterView {
            level: 0.01,
            peak: 0.01,
            clipped: false,
        };
        assert!(!at_rest(&level));
    }
}
