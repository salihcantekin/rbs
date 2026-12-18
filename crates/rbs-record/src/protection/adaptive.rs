//! A stream's bitrate following the network (ADR-0090 decision 5, stream only): the
//! pure controller. The composition root steps it once a second with the stream's
//! network losses (items its transport dropped) and sets what it answers with
//! [`crate::Studio::set_adaptive_bitrate`].
//!
//! Only the network counts: a stream that loses frames at the encoder or the GPU is
//! not helped by a lower bitrate, so those losses never lower it (decision 5). Lag uses
//! the guard's rule (decision 4): above `lag_limit` per second for `lag_seconds` in a
//! row.

use std::time::Duration;

use rbs_core::time::Timestamp;

use super::ProtectionSettings;
use super::guard::LagMeter;

/// The controller's steps (ADR-0090 decision 5). Named constants, not literals: the
/// saved settings card is parked, so these are the values every stream uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveSettings {
    /// One step down or up, in percent of the configured bitrate.
    pub step_percent: u64,
    /// The lowest bitrate, in percent of the configured one.
    pub floor_percent: u64,
    /// Time without lag before one step back up.
    pub recover: Duration,
    /// Shortest time between two changes.
    pub hold: Duration,
}

impl Default for AdaptiveSettings {
    fn default() -> Self {
        Self {
            step_percent: 20,
            floor_percent: 40,
            recover: Duration::from_secs(30),
            hold: Duration::from_secs(10),
        }
    }
}

/// The bitrate controller of one stream. Pure: time and counters come in with each
/// step, so tests drive it with explicit timestamps (ADR-0032).
#[derive(Debug, Clone)]
pub struct AdaptiveBitrate {
    settings: AdaptiveSettings,
    configured: u64,
    floor: u64,
    step: u64,
    current: u64,
    meter: LagMeter,
    last_change: Option<Timestamp>,
    calm_since: Option<Timestamp>,
}

impl AdaptiveBitrate {
    /// A controller for a stream configured at `configured_bps` that runs at
    /// `current_bps` now (clamped between the floor and the configured bitrate).
    pub fn new(configured_bps: u64, current_bps: u64, settings: AdaptiveSettings) -> Self {
        let configured = configured_bps.max(1);
        let part = |percent: u64| {
            u64::try_from(u128::from(configured) * u128::from(percent) / 100)
                .unwrap_or(configured)
                .max(1)
        };
        let floor = part(settings.floor_percent).min(configured);
        Self {
            settings,
            configured,
            floor,
            step: part(settings.step_percent),
            current: current_bps.clamp(floor, configured),
            meter: LagMeter::default(),
            last_change: None,
            calm_since: None,
        }
    }

    /// The bitrate in use.
    pub fn current(&self) -> u64 {
        self.current
    }

    /// The bitrate of the stream settings.
    pub fn configured(&self) -> u64 {
        self.configured
    }

    /// The lowest bitrate it goes to.
    pub fn floor(&self) -> u64 {
        self.floor
    }

    /// One step at `now`: `network_lost` is the stream's network losses so far (a
    /// cumulative counter). The new bitrate when it changes.
    pub fn step(
        &mut self,
        now: Timestamp,
        network_lost: u64,
        lag: &ProtectionSettings,
    ) -> Option<u64> {
        self.meter.step(now, network_lost, lag);
        let held = self
            .last_change
            .is_some_and(|t| now < t + self.settings.hold);
        let next = if self.meter.lagging() {
            self.calm_since = None;
            (!held && self.current > self.floor)
                .then(|| self.current.saturating_sub(self.step).max(self.floor))
        } else {
            let calm = *self.calm_since.get_or_insert(now);
            (!held && self.current < self.configured && now >= calm + self.settings.recover)
                .then(|| self.current.saturating_add(self.step).min(self.configured))
        }?;
        self.current = next;
        self.last_change = Some(now);
        if !self.meter.lagging() {
            // Each step up waits for its own calm time.
            self.calm_since = Some(now);
        }
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

    use super::*;

    const MBPS: u64 = 1_000_000;

    fn at(secs: u64) -> Timestamp {
        Timestamp::from_nanos(secs * 1_000_000_000)
    }

    /// Steps once a second from `from` to `to` (inclusive), losing `per_second` items
    /// each second; the changes with their times.
    fn run(
        c: &mut AdaptiveBitrate,
        lost: &mut u64,
        (from, to): (u64, u64),
        per_second: u64,
    ) -> Vec<(u64, u64)> {
        let lag = ProtectionSettings::default();
        let mut changes = Vec::new();
        for s in from..=to {
            *lost += per_second;
            if let Some(bps) = c.step(at(s), *lost, &lag) {
                changes.push((s, bps));
            }
        }
        changes
    }

    #[test]
    fn floor_and_step_are_parts_of_the_configured_bitrate() {
        let c = AdaptiveBitrate::new(6 * MBPS, 6 * MBPS, AdaptiveSettings::default());
        assert_eq!(c.floor(), 2_400_000);
        assert_eq!(c.current(), 6 * MBPS);
        assert_eq!(c.configured(), 6 * MBPS);
    }

    #[test]
    fn a_steady_network_never_changes_the_bitrate() {
        let mut c = AdaptiveBitrate::new(6 * MBPS, 6 * MBPS, AdaptiveSettings::default());
        let mut lost = 0;
        assert!(run(&mut c, &mut lost, (0, 120), 0).is_empty());
        // One loss a second is at the limit, not above it.
        assert!(run(&mut c, &mut lost, (121, 240), 1).is_empty());
    }

    #[test]
    fn lag_lowers_one_step_per_hold_down_to_the_floor() {
        let mut c = AdaptiveBitrate::new(6 * MBPS, 6 * MBPS, AdaptiveSettings::default());
        let mut lost = 0;
        run(&mut c, &mut lost, (0, 0), 0);
        let changes = run(&mut c, &mut lost, (1, 60), 5);
        // Lagging after three seconds above the limit, then one step per 10 s hold.
        assert_eq!(
            changes,
            vec![(3, 4_800_000), (13, 3_600_000), (23, 2_400_000),]
        );
        assert_eq!(c.current(), c.floor());
    }

    #[test]
    fn calm_raises_one_step_per_recover_time_up_to_the_configured_bitrate() {
        let mut c = AdaptiveBitrate::new(6 * MBPS, 6 * MBPS, AdaptiveSettings::default());
        let mut lost = 0;
        run(&mut c, &mut lost, (0, 0), 0);
        run(&mut c, &mut lost, (1, 3), 5);
        assert_eq!(c.current(), 4_800_000);
        run(&mut c, &mut lost, (4, 13), 5);
        assert_eq!(c.current(), 3_600_000);
        // The network recovers at 14 s: no longer lagging after 3 s, then 30 s calm.
        let changes = run(&mut c, &mut lost, (14, 120), 0);
        assert_eq!(changes, vec![(46, 4_800_000), (76, 6 * MBPS)]);
        assert!(run(&mut c, &mut lost, (121, 300), 0).is_empty());
    }

    #[test]
    fn lag_during_recovery_restarts_the_calm_time() {
        let mut c = AdaptiveBitrate::new(6 * MBPS, 4_800_000, AdaptiveSettings::default());
        let mut lost = 0;
        run(&mut c, &mut lost, (0, 20), 0);
        // Four seconds of losses at 21..=24 s: lagging from 23 s, one step down.
        let changes = run(&mut c, &mut lost, (21, 24), 5);
        assert_eq!(changes, vec![(23, 3_600_000)]);
        // Calm again from 25 s; lag clears at 27 s, the step up waits 30 s from there.
        let changes = run(&mut c, &mut lost, (25, 70), 0);
        assert_eq!(changes, vec![(57, 4_800_000)]);
    }

    #[test]
    fn a_controller_resumed_below_the_floor_starts_at_the_floor() {
        let c = AdaptiveBitrate::new(6 * MBPS, MBPS, AdaptiveSettings::default());
        assert_eq!(c.current(), c.floor());
        let c = AdaptiveBitrate::new(6 * MBPS, 9 * MBPS, AdaptiveSettings::default());
        assert_eq!(c.current(), 6 * MBPS);
    }
}
