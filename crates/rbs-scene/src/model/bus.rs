//! Buses and sends (ADR-0097 decision 9, ADR-0170 decision 1): named mixes of the main
//! canvas that outputs pick by name.

use std::collections::BTreeMap;

use super::{BusId, Filter, MAX_SOURCE_VOLUME, MasterAudio};

/// Most buses of one canvas, `main` included (ADR-0170 decision 1).
pub const MAX_BUSES: usize = 6;

/// The name of [`BusId::MAIN`], the canvas's master. No other bus may take it.
pub const MAIN_BUS_NAME: &str = "main";

impl BusId {
    /// The canvas's master mix. Always exists and is never stored as a [`Bus`].
    pub const MAIN: BusId = BusId(0);
}

/// A bus other than `main`: its own fader, mute and audio filters.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Bus {
    /// Its id, never [`BusId::MAIN`].
    pub id: BusId,
    /// Unique among the canvas's buses, not [`MAIN_BUS_NAME`]; outputs store it.
    pub name: String,
    /// Volume and mute, the last stage of the bus's mix (like a canvas master).
    pub level: MasterAudio,
    /// Audio filters after the bus's sum, in order (ADR-0082 `Filter` model).
    pub filters: Vec<Filter>,
}

impl Bus {
    /// A bus at full volume with no filters, for documents.
    pub fn new(id: BusId, name: &str) -> Self {
        Self {
            id,
            name: name.to_owned(),
            level: MasterAudio::default(),
            filters: Vec::new(),
        }
    }
}

/// Most device sends of one computer (ADR-0246 decision 1). Send `n` is `1..=` this.
pub const MAX_DEVICE_SENDS: usize = 2;

/// The device sends a source is left out of (ADR-0246 decision 7): bit `k` is send
/// `k + 1`. Empty: the source is in every send.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct LeftOut(u8);

impl LeftOut {
    /// In every send.
    pub const NONE: LeftOut = LeftOut(0);

    /// The mask of the given send numbers; a number outside `1..=`[`MAX_DEVICE_SENDS`]
    /// is `None`.
    pub fn of(sends: impl IntoIterator<Item = u8>) -> Option<Self> {
        let mut bits = 0u8;
        for n in sends {
            if n == 0 || usize::from(n) > MAX_DEVICE_SENDS {
                return None;
            }
            bits |= 1 << (n - 1);
        }
        Some(LeftOut(bits))
    }

    /// Whether send `n` (1-based) leaves the source out.
    pub fn contains(self, n: u8) -> bool {
        n >= 1 && usize::from(n) <= MAX_DEVICE_SENDS && self.0 & (1 << (n - 1)) != 0
    }

    /// The send numbers, lowest first.
    pub fn numbers(self) -> impl Iterator<Item = u8> {
        (1..=MAX_DEVICE_SENDS as u8).filter(move |n| self.contains(*n))
    }

    /// True when the source is in every send.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// This mask with send `n` set or cleared; a number out of range changes nothing.
    pub fn with(self, n: u8, left_out: bool) -> Self {
        if n == 0 || usize::from(n) > MAX_DEVICE_SENDS {
            return self;
        }
        let bit = 1 << (n - 1);
        LeftOut(if left_out {
            self.0 | bit
        } else {
            self.0 & !bit
        })
    }
}

/// One source's send levels (ADR-0097 decision 9): linear gain per bus, post-fader.
/// Only levels that differ from the default are stored: `main` 1.0, any other bus 0.
/// Also the device sends the source is left out of (ADR-0246 decision 7).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sends {
    levels: BTreeMap<BusId, f32>,
    left_out: LeftOut,
}

impl Sends {
    /// The default level of a send to `bus`.
    pub fn default_level(bus: BusId) -> f32 {
        if bus == BusId::MAIN {
            MAX_SOURCE_VOLUME
        } else {
            0.0
        }
    }

    /// The level of the send to `bus`.
    pub fn level(&self, bus: BusId) -> f32 {
        self.levels
            .get(&bus)
            .copied()
            .unwrap_or_else(|| Self::default_level(bus))
    }

    /// Sets the level of the send to `bus`; the default level removes the entry.
    pub fn set(&mut self, bus: BusId, level: f32) {
        if level == Self::default_level(bus) {
            self.levels.remove(&bus);
        } else {
            self.levels.insert(bus, level);
        }
    }

    /// Removes the send to `bus` (back to its default), returning the stored level.
    pub fn remove(&mut self, bus: BusId) -> Option<f32> {
        self.levels.remove(&bus)
    }

    /// True when every send has its default level and the source is in every device
    /// send.
    pub fn is_default(&self) -> bool {
        self.levels.is_empty() && self.left_out.is_empty()
    }

    /// The device sends the source is left out of (ADR-0246 decision 7).
    pub fn left_out(&self) -> LeftOut {
        self.left_out
    }

    /// Sets the device sends the source is left out of.
    pub fn set_left_out(&mut self, left_out: LeftOut) {
        self.left_out = left_out;
    }

    /// The stored (non-default) levels, by bus.
    pub fn stored(&self) -> impl Iterator<Item = (BusId, f32)> + '_ {
        self.levels.iter().map(|(b, l)| (*b, *l))
    }

    /// True if a level is finite and in `0.0..=`[`MAX_SOURCE_VOLUME`].
    pub fn level_is_valid(level: f32) -> bool {
        level.is_finite() && (0.0..=MAX_SOURCE_VOLUME).contains(&level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_levels_are_not_stored() {
        let mut s = Sends::default();
        let music = BusId::from_raw(1);
        assert_eq!(s.level(BusId::MAIN), 1.0);
        assert_eq!(s.level(music), 0.0);
        s.set(music, 0.5);
        s.set(BusId::MAIN, 0.0);
        assert_eq!(s.level(music), 0.5);
        assert_eq!(s.level(BusId::MAIN), 0.0);
        s.set(music, 0.0);
        s.set(BusId::MAIN, 1.0);
        assert!(s.is_default());
    }

    #[test]
    fn a_left_out_mask_is_stored_and_only_holds_known_sends() {
        let mut s = Sends::default();
        assert_eq!(LeftOut::of([3]), None);
        assert_eq!(LeftOut::of([0]), None);
        let m = LeftOut::of([2]).unwrap();
        assert!(m.contains(2) && !m.contains(1));
        s.set_left_out(m);
        assert!(!s.is_default());
        assert_eq!(s.left_out().numbers().collect::<Vec<_>>(), vec![2]);
        s.set_left_out(m.with(2, false));
        assert!(s.is_default());
    }
}
