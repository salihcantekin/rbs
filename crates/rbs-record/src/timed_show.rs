//! Timed-show cues (ADR-0105): host session state, not the scene document.
//!
//! The map is `ItemId` to a deadline on the studio clock. While it is empty, nothing
//! is scheduled and nothing walks items (P13). While it is not, one wake is the
//! soonest deadline. Tests drive a [`TestClock`](rbs_core::time::TestClock); nothing
//! here sleeps.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_scene::model::ItemId;
use rbs_scene::{MAX_SHOW_FOR_MS, show_for_is_valid};

/// Where a cue is (ADR-0252 decision 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CuePhase {
    /// Drawn until `deadline`; then it leaves with an `exit_ms` motion (0: at once).
    Shown {
        /// When the cue ends.
        deadline: Timestamp,
        /// Length of the Disappear motion that follows the deadline.
        exit_ms: u32,
    },
    /// Playing its Disappear motion until `end`. `from_eye` marks an exit started by
    /// closing the eye: drawn but not heard (decision 15).
    Leaving {
        /// When the exit motion ends and the item stops being drawn.
        end: Timestamp,
        /// The eye closed (not a timed cue's deadline).
        from_eye: bool,
    },
}

impl CuePhase {
    /// When the entry stops being drawn.
    fn end(self) -> Timestamp {
        match self {
            Self::Shown { deadline, exit_ms } => {
                deadline + Duration::from_millis(u64::from(exit_ms))
            }
            Self::Leaving { end, .. } => end,
        }
    }

    /// The next instant this entry changes phase or ends.
    fn next(self) -> Timestamp {
        match self {
            Self::Shown { deadline, .. } => deadline,
            Self::Leaving { end, .. } => end,
        }
    }

    fn shifted(self, old_now: Timestamp, new_now: Timestamp) -> Self {
        let move_to = |t: Timestamp| new_now + t.saturating_since(old_now);
        match self {
            // Past its deadline the cue is already leaving: keep its exit end.
            Self::Shown { deadline, .. } if deadline <= old_now => Self::Leaving {
                end: move_to(self.end()),
                from_eye: false,
            },
            Self::Shown { deadline, exit_ms } => Self::Shown {
                deadline: move_to(deadline),
                exit_ms,
            },
            Self::Leaving { end, from_eye } => Self::Leaving {
                end: move_to(end),
                from_eye,
            },
        }
    }
}

/// What a Show press did (ADR-0105, ADR-0252 decision 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowPress {
    /// Nothing: the item is visible, or it has no valid Show for.
    Ignored,
    /// A cue started (also on an item that was leaving).
    Started,
    /// A second press on a shown cue: it leaves now with its exit motion.
    Leaving,
    /// A second press on a shown cue with no exit motion: it ended at once.
    Ended,
}

/// Item ids that a Show press, or an eye-off exit, is drawing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShowCues {
    deadlines: BTreeMap<ItemId, CuePhase>,
}

impl ShowCues {
    /// No cues. No wake.
    pub fn new() -> Self {
        Self::default()
    }

    /// True when nothing is showing on a timer.
    pub fn is_empty(&self) -> bool {
        self.deadlines.is_empty()
    }

    /// The items drawn by a cue, leaving ones included. Empty when the map is empty.
    pub fn items(&self) -> BTreeSet<ItemId> {
        self.deadlines.keys().copied().collect()
    }

    /// The items drawn by an eye-off exit: drawn but not heard (ADR-0252 decision 15).
    pub fn silent_items(&self) -> BTreeSet<ItemId> {
        self.deadlines
            .iter()
            .filter(|(_, phase)| matches!(phase, CuePhase::Leaving { from_eye: true, .. }))
            .map(|(item, _)| *item)
            .collect()
    }

    /// The phase of `item`'s cue. `None` when it has none.
    pub fn phase(&self, item: ItemId) -> Option<CuePhase> {
        self.deadlines.get(&item).copied()
    }

    /// Starts a cue with no exit motion. Returns whether a cue started (see
    /// [`Self::press`]; a second press ends a shown cue).
    #[cfg(test)]
    pub fn show(
        &mut self,
        item: ItemId,
        visible: bool,
        show_for_ms: Option<u32>,
        now: Timestamp,
    ) -> bool {
        self.press(item, visible, show_for_ms, 0, now) == ShowPress::Started
    }

    /// A Show press (ADR-0252 decision 13). A visible item, or `show_for_ms` absent
    /// or out of range, does nothing. A shown cue leaves now with `exit_ms` (or ends
    /// when 0). Otherwise, also on a leaving item, a cue starts until
    /// `now + show_for_ms`, followed by an `exit_ms` exit.
    pub fn press(
        &mut self,
        item: ItemId,
        visible: bool,
        show_for_ms: Option<u32>,
        exit_ms: u32,
        now: Timestamp,
    ) -> ShowPress {
        if visible || !show_for_is_valid(show_for_ms) {
            return ShowPress::Ignored;
        }
        let Some(ms) = show_for_ms else {
            return ShowPress::Ignored;
        };
        if ms == 0 || ms > MAX_SHOW_FOR_MS {
            return ShowPress::Ignored;
        }
        if let Some(CuePhase::Shown { .. }) = self.deadlines.get(&item) {
            if exit_ms == 0 {
                self.deadlines.remove(&item);
                return ShowPress::Ended;
            }
            self.leave(item, exit_ms, false, now);
            return ShowPress::Leaving;
        }
        let deadline = now + Duration::from_millis(u64::from(ms));
        self.deadlines
            .insert(item, CuePhase::Shown { deadline, exit_ms });
        ShowPress::Started
    }

    /// Puts `item` into its leaving phase for `exit_ms` from `now`, replacing any cue
    /// it had. An eye-off exit passes `from_eye` (ADR-0252 decision 5).
    pub fn leave(&mut self, item: ItemId, exit_ms: u32, from_eye: bool, now: Timestamp) {
        let end = now + Duration::from_millis(u64::from(exit_ms));
        self.deadlines
            .insert(item, CuePhase::Leaving { end, from_eye });
    }

    /// Keeps `item` leaving until `end` (ADR-0252 decision 7: its exit's layer list
    /// has not been taken yet). Only a leaving cue changes.
    pub fn leave_until(&mut self, item: ItemId, end: Timestamp, from_eye: bool) {
        if let Some(phase @ CuePhase::Leaving { .. }) = self.deadlines.get_mut(&item) {
            *phase = CuePhase::Leaving { end, from_eye };
        }
    }

    /// Captures unfinished cues under their held-copy item ids, phase included.
    ///
    /// Only ids in `items` are copied; later changes to the original cues do not
    /// affect the snapshot. Duplicate destination ids are rejected.
    pub fn snapshot_remapped(
        &self,
        items: &BTreeMap<ItemId, ItemId>,
        now: Timestamp,
    ) -> Result<Self, ItemId> {
        let mut destinations = BTreeSet::new();
        for &held in items.values() {
            if !destinations.insert(held) {
                return Err(held);
            }
        }
        let deadlines = items
            .iter()
            .filter_map(|(original, held)| {
                self.deadlines
                    .get(original)
                    .filter(|phase| phase.end() > now)
                    .map(|phase| (*held, *phase))
            })
            .collect();
        Ok(Self { deadlines })
    }

    /// Captures the currently drawn cue ids for a frozen outgoing snapshot.
    pub fn active_at(&self, now: Timestamp) -> BTreeSet<ItemId> {
        self.deadlines
            .iter()
            .filter(|(_, phase)| phase.end() > now)
            .map(|(item, _)| *item)
            .collect()
    }

    pub(crate) fn rebased(&self, old_now: Timestamp, new_now: Timestamp) -> Self {
        let deadlines = self
            .deadlines
            .iter()
            .filter(|(_, phase)| phase.end() > old_now)
            .map(|(item, phase)| (*item, phase.shifted(old_now, new_now)))
            .collect();
        Self { deadlines }
    }

    /// Drops the cue for `item` (the eye was opened, or the item left the document).
    /// Returns whether a cue was running.
    pub fn drop_item(&mut self, item: ItemId) -> bool {
        self.deadlines.remove(&item).is_some()
    }

    /// Drops every leaving cue (a scene change ends show motions, ADR-0252 decision 6).
    pub fn drop_leaving(&mut self) {
        self.deadlines
            .retain(|_, phase| matches!(phase, CuePhase::Shown { .. }));
    }

    /// Drops cues `keep` rejects. No work when the map is empty.
    pub fn retain(&mut self, mut keep: impl FnMut(ItemId) -> bool) {
        if self.deadlines.is_empty() {
            return;
        }
        self.deadlines.retain(|id, _| keep(*id));
    }

    /// Moves cues past their deadline into their exit, and drops cues whose exit
    /// ended. Returns whether any changed. An empty map returns false without walking
    /// items.
    pub fn expire(&mut self, now: Timestamp) -> bool {
        self.expire_into(now, &mut Vec::new())
    }

    /// Like [`Self::expire`], and pushes each item that began its exit, with the
    /// instant it began (its deadline), onto `left`.
    pub fn expire_into(&mut self, now: Timestamp, left: &mut Vec<(ItemId, Timestamp)>) -> bool {
        if self.deadlines.is_empty() {
            return false;
        }
        let mut changed = false;
        self.deadlines.retain(|item, phase| {
            if phase.next() > now {
                return true;
            }
            changed = true;
            match *phase {
                CuePhase::Shown { deadline, exit_ms } if phase.end() > now => {
                    debug_assert!(exit_ms > 0);
                    *phase = CuePhase::Leaving {
                        end: phase.end(),
                        from_eye: false,
                    };
                    left.push((*item, deadline));
                    true
                }
                _ => false,
            }
        });
        changed
    }

    /// Time until the soonest deadline or exit end. `None` when the map is empty (do
    /// not arm a wake). `Some(0)` when one is already due.
    pub fn wait(&self, now: Timestamp) -> Option<Duration> {
        let due = self.deadlines.values().map(|phase| phase.next()).min()?;
        if now >= due {
            Some(Duration::ZERO)
        } else {
            Some(due.saturating_since(now))
        }
    }

    /// When `item`'s shown cue ends. `None` when it has none or is leaving.
    pub fn deadline(&self, item: ItemId) -> Option<Timestamp> {
        match self.deadlines.get(&item)? {
            CuePhase::Shown { deadline, .. } => Some(*deadline),
            CuePhase::Leaving { .. } => None,
        }
    }

    /// Milliseconds left before `item`'s shown cue ends. `None` when it has none or
    /// is leaving (ADR-0252 decision 4: only the shown phase counts).
    pub fn remaining_ms(&self, item: ItemId, now: Timestamp) -> Option<u32> {
        let deadline = self.deadline(item)?;
        let left = if now >= deadline {
            0
        } else {
            u32::try_from(deadline.saturating_since(now).as_millis()).unwrap_or(u32::MAX)
        };
        Some(left)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::Duration;

    use rbs_core::time::{Clock, TestClock, Timestamp};
    use rbs_scene::model::ItemId;

    use super::{CuePhase, ShowCues, ShowPress};

    fn item(id: u32) -> ItemId {
        ItemId::from_raw(id)
    }

    #[test]
    fn held_snapshot_keeps_original_deadline_after_preview_cue_changes() {
        let clock = TestClock::new();
        let mut preview = ShowCues::new();
        let a = item(1);
        let b = item(2);
        let held_a = item(101);
        assert!(preview.show(a, false, Some(2_000), clock.now()));
        let mut held = preview
            .snapshot_remapped(&BTreeMap::from([(a, held_a)]), clock.now())
            .unwrap();

        clock.advance(Duration::from_millis(500));
        // A second press would end the cue (ADR-0252 decision 13): start it afresh.
        assert!(preview.drop_item(a));
        assert!(preview.show(a, false, Some(3_000), clock.now()));
        assert!(preview.show(b, false, Some(3_000), clock.now()));
        assert!(preview.drop_item(a));
        assert_eq!(held.remaining_ms(held_a, clock.now()), Some(1_500));
        clock.advance(Duration::from_millis(1_500));
        assert!(held.expire(clock.now()));
        assert!(held.is_empty());
        assert!(preview.active_at(clock.now()).contains(&b));
    }

    #[test]
    fn snapshots_exclude_expired_cues_and_frozen_draw_state_does_not_change() {
        let mut cues = ShowCues::new();
        let a = item(1);
        let b = item(2);
        assert!(cues.show(a, false, Some(1_000), Timestamp::ZERO));
        assert!(cues.show(b, false, Some(2_000), Timestamp::ZERO));
        let now = Timestamp::ZERO + Duration::from_secs(1);
        let frozen = cues.active_at(now);
        let held = cues
            .snapshot_remapped(&BTreeMap::from([(a, item(11)), (b, item(12))]), now)
            .unwrap();
        assert_eq!(frozen, BTreeSet::from([b]));
        assert_eq!(held.items(), BTreeSet::from([item(12)]));
        assert!(cues.drop_item(b));
        assert_eq!(frozen, BTreeSet::from([b]));
    }

    #[test]
    fn held_snapshot_refuses_duplicate_copy_ids() {
        let cues = ShowCues::new();
        let duplicate = item(11);
        assert_eq!(
            cues.snapshot_remapped(
                &BTreeMap::from([(item(1), duplicate), (item(2), duplicate)]),
                Timestamp::ZERO
            ),
            Err(duplicate)
        );
    }

    #[test]
    fn held_snapshot_retains_nested_item_ids_without_following_preview() {
        let nested = item(8);
        let mut preview = ShowCues::new();
        assert!(preview.show(nested, false, Some(1_000), Timestamp::ZERO));
        let held = preview
            .snapshot_remapped(&BTreeMap::from([(nested, nested)]), Timestamp::ZERO)
            .unwrap();
        assert!(preview.drop_item(nested));
        assert_eq!(held.active_at(Timestamp::ZERO), BTreeSet::from([nested]));
    }

    #[test]
    fn an_empty_map_schedules_nothing() {
        let cues = ShowCues::new();
        let now = Timestamp::ZERO;
        assert!(cues.is_empty());
        assert!(cues.wait(now).is_none());
        assert!(!cues.clone().expire(now));
        assert!(cues.items().is_empty());
    }

    #[test]
    fn show_on_a_visible_item_does_nothing_and_a_second_press_ends_the_cue() {
        let clock = TestClock::new();
        let mut cues = ShowCues::new();
        let logo = item(7);
        assert!(!cues.show(logo, true, Some(2_000), clock.now()));
        assert!(cues.is_empty());
        assert!(!cues.show(logo, false, None, clock.now()));
        assert!(!cues.show(logo, false, Some(0), clock.now()));
        assert!(cues.show(logo, false, Some(2_000), clock.now()));
        assert_eq!(cues.wait(clock.now()), Some(Duration::from_millis(2_000)));
        clock.advance(Duration::from_millis(500));
        // ADR-0252 decision 13: a second press ends the cue (no exit motion here).
        assert!(!cues.show(logo, false, Some(2_000), clock.now()));
        assert!(cues.is_empty());
        assert!(cues.show(logo, false, Some(2_000), clock.now()));
        assert!(!cues.expire(clock.now()));
        clock.advance(Duration::from_millis(2_000));
        assert!(cues.expire(clock.now()));
        assert!(cues.is_empty());
        assert!(cues.wait(clock.now()).is_none());
    }

    #[test]
    fn a_deadline_with_an_exit_motion_leaves_then_ends() {
        let clock = TestClock::new();
        let mut cues = ShowCues::new();
        let logo = item(7);
        assert_eq!(
            cues.press(logo, false, Some(1_000), 300, clock.now()),
            ShowPress::Started
        );
        clock.advance(Duration::from_millis(1_000));
        let mut left = Vec::new();
        assert!(cues.expire_into(clock.now(), &mut left));
        assert_eq!(left, vec![(logo, clock.now())]);
        assert!(matches!(
            cues.phase(logo),
            Some(CuePhase::Leaving {
                from_eye: false,
                ..
            })
        ));
        // Only the shown phase counts down; the leaving item is still drawn and heard.
        assert_eq!(cues.remaining_ms(logo, clock.now()), None);
        assert_eq!(cues.items(), BTreeSet::from([logo]));
        assert!(cues.silent_items().is_empty());
        assert_eq!(cues.wait(clock.now()), Some(Duration::from_millis(300)));
        clock.advance(Duration::from_millis(300));
        assert!(cues.expire(clock.now()));
        assert!(cues.is_empty());
    }

    #[test]
    fn a_second_press_plays_the_exit_and_a_press_while_leaving_starts_again() {
        let clock = TestClock::new();
        let mut cues = ShowCues::new();
        let logo = item(7);
        assert_eq!(
            cues.press(logo, false, Some(5_000), 400, clock.now()),
            ShowPress::Started
        );
        clock.advance(Duration::from_millis(100));
        assert_eq!(
            cues.press(logo, false, Some(5_000), 400, clock.now()),
            ShowPress::Leaving
        );
        assert_eq!(cues.wait(clock.now()), Some(Duration::from_millis(400)));
        clock.advance(Duration::from_millis(100));
        assert_eq!(
            cues.press(logo, false, Some(5_000), 400, clock.now()),
            ShowPress::Started
        );
        assert_eq!(cues.remaining_ms(logo, clock.now()), Some(5_000));
    }

    #[test]
    fn a_leaving_cue_can_be_kept_until_its_list_is_taken() {
        let clock = TestClock::new();
        let mut cues = ShowCues::new();
        let (logo, shown) = (item(5), item(6));
        cues.leave(logo, 300, false, clock.now());
        assert!(cues.show(shown, false, Some(5_000), clock.now()));
        clock.advance(Duration::from_millis(300));
        let later = clock.now() + Duration::from_millis(20);
        cues.leave_until(logo, later, false);
        // A shown cue is not turned into a leaving one.
        cues.leave_until(shown, later, false);
        assert_eq!(
            cues.deadline(shown),
            Some(Timestamp::ZERO + Duration::from_secs(5))
        );
        assert!(!cues.expire(clock.now()), "still drawn");
        assert_eq!(cues.wait(clock.now()), Some(Duration::from_millis(20)));
        clock.advance(Duration::from_millis(20));
        assert!(cues.expire(clock.now()));
        assert_eq!(cues.items(), BTreeSet::from([shown]));
    }

    #[test]
    fn an_eye_off_exit_is_silent_and_counts_no_time() {
        let clock = TestClock::new();
        let mut cues = ShowCues::new();
        let logo = item(4);
        cues.leave(logo, 250, true, clock.now());
        assert_eq!(cues.silent_items(), BTreeSet::from([logo]));
        assert_eq!(cues.remaining_ms(logo, clock.now()), None);
        assert_eq!(cues.active_at(clock.now()), BTreeSet::from([logo]));
        clock.advance(Duration::from_millis(250));
        assert!(cues.expire(clock.now()));
        assert!(cues.is_empty());
    }

    #[test]
    fn a_held_snapshot_keeps_the_phase_and_rebasing_moves_the_exit() {
        let mut cues = ShowCues::new();
        let a = item(1);
        assert_eq!(
            cues.press(a, false, Some(1_000), 500, Timestamp::ZERO),
            ShowPress::Started
        );
        // Past the deadline but inside the exit: still captured.
        let now = Timestamp::ZERO + Duration::from_millis(1_200);
        let held = cues
            .snapshot_remapped(&BTreeMap::from([(a, item(9))]), now)
            .unwrap();
        assert_eq!(held.items(), BTreeSet::from([item(9)]));
        let moved = cues.rebased(now, Timestamp::ZERO);
        assert_eq!(
            moved.wait(Timestamp::ZERO),
            Some(Duration::from_millis(300))
        );
        assert_eq!(
            moved.active_at(Timestamp::ZERO + Duration::from_millis(299)),
            BTreeSet::from([a])
        );
        assert!(
            moved
                .active_at(Timestamp::ZERO + Duration::from_millis(300))
                .is_empty()
        );
    }

    #[test]
    fn opening_the_eye_drops_the_cue_and_the_soonest_deadline_is_the_only_wake() {
        let clock = TestClock::new();
        let mut cues = ShowCues::new();
        let a = item(1);
        let b = item(2);
        assert!(cues.show(a, false, Some(1_000), clock.now()));
        assert!(cues.show(b, false, Some(5_000), clock.now()));
        assert_eq!(cues.wait(clock.now()), Some(Duration::from_millis(1_000)));
        assert!(cues.drop_item(a));
        assert_eq!(cues.wait(clock.now()), Some(Duration::from_millis(5_000)));
        assert!(!cues.drop_item(a));
        clock.advance(Duration::from_millis(5_000));
        assert!(cues.expire(clock.now()));
        assert!(cues.wait(Timestamp::from_nanos(1)).is_none());
    }

    #[test]
    fn removing_an_item_drops_its_cue_and_a_move_keeps_it() {
        let mut cues = ShowCues::new();
        let logo = item(3);
        assert!(cues.show(logo, false, Some(3_000), Timestamp::ZERO));
        cues.retain(|id| id == logo);
        assert!(!cues.is_empty());
        cues.retain(|_| false);
        assert!(cues.is_empty());
        assert!(cues.wait(Timestamp::ZERO).is_none());
    }
}
