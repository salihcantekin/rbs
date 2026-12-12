//! `audio.levels` for the control API (control-api spec) and the levels automation
//! rules read (ADR-0200 decision 8).
//!
//! The studio's control thread publishes the [`LevelMeter`](rbs_audio::LevelMeter) of
//! each running audio source. The API thread samples them only while a client is
//! subscribed, the automation thread only while an `audio-level` rule needs them, and
//! neither takes the peaks the Mixer is reading. `LevelMeter::observe` resets its
//! slot, so one reader calls it and fans the values out: each reader gets the highest
//! peak and the mean power since its own last read.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, TryLockError};

use rbs_api::types::SourceLevels;
use rbs_api::{EventPayload, Sampler, Topic};
use rbs_audio::LevelMeter;

/// Silence on the wire. JSON has no non-finite numbers, and a true −∞ dBFS would
/// become `null`. −120 dBFS is the floor the noise gate already uses.
const SILENCE_DB: f32 = -120.0;

/// The meters a subscribed client can sample. Shared by the control thread, which
/// replaces the list when the running sources change, and the API thread, which only
/// reads it.
#[derive(Debug)]
pub struct LevelFeed {
    slots: RwLock<Vec<(u32, Arc<LevelMeter>)>>,
    /// What each reader has not read yet, per source.
    unread: Mutex<[HashMap<u32, Unread>; READERS]>,
}

/// Who reads a [`LevelFeed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelReader {
    /// The control API's `audio.levels` sampler, on the API thread.
    Api = 0,
    /// Automation's `audio-level` rules, on the automation thread.
    Automation = 1,
}

const READERS: usize = 2;

/// One source's levels since a reader's last read: the highest peak and the summed
/// power of each observed window, per channel.
#[derive(Debug, Default, Clone)]
struct Unread {
    peak: Vec<f32>,
    power: Vec<f32>,
    windows: u32,
}

impl LevelFeed {
    /// No sources yet.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            slots: RwLock::new(Vec::new()),
            unread: Mutex::new(Default::default()),
        })
    }

    /// Replaces the list when the meters are not already these, in this order.
    pub fn replace_if_changed(&self, next: Vec<(u32, Arc<LevelMeter>)>) {
        let mut guard = self.slots.write().unwrap_or_else(|p| p.into_inner());
        if same(&guard, &next) {
            return;
        }
        *guard = next;
    }

    /// Forgets what `reader` has not read: its next read starts from now.
    pub fn reset(&self, reader: LevelReader) {
        let mut unread = self.unread.lock().unwrap_or_else(|p| p.into_inner());
        unread[reader as usize].clear();
    }

    /// Each source's levels since `reader`'s last read; `None` when no source is
    /// listed or the list is being replaced. Silence is [`SILENCE_DB`].
    pub fn read(&self, reader: LevelReader) -> Option<Vec<SourceLevels>> {
        let guard = match self.slots.try_read() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return None,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
        };
        if guard.is_empty() {
            return None;
        }
        let mut unread = self.unread.lock().unwrap_or_else(|p| p.into_inner());
        // The one call of `observe` (decision 8): every reader gets this window.
        for (id, meter) in guard.iter() {
            let levels = meter.observe();
            for per_reader in unread.iter_mut() {
                let u = per_reader.entry(*id).or_default();
                let n = levels.channels();
                u.peak.resize(n, 0.0);
                u.power.resize(n, 0.0);
                for ch in 0..n {
                    u.peak[ch] = u.peak[ch].max(levels.peak(ch));
                    u.power[ch] += levels.rms(ch) * levels.rms(ch);
                }
                u.windows += 1;
            }
        }
        let mine = &mut unread[reader as usize];
        let rows = guard
            .iter()
            .map(|(id, _)| {
                let u = mine.remove(id).unwrap_or_default();
                let windows = u.windows.max(1) as f32;
                SourceLevels {
                    source: *id,
                    rms_db: u.power.iter().map(|p| db((p / windows).sqrt())).collect(),
                    peak_db: u.peak.iter().map(|p| db(*p)).collect(),
                }
            })
            .collect();
        // Sources no longer listed are forgotten by every reader.
        for per_reader in unread.iter_mut() {
            per_reader.retain(|id, _| guard.iter().any(|(s, _)| s == id));
        }
        Some(rows)
    }

    fn sample_levels(&self) -> Option<EventPayload> {
        self.read(LevelReader::Api).map(EventPayload::AudioLevels)
    }
}

/// [`Sampler`] over a [`LevelFeed`]. The API thread owns the box; the control thread
/// keeps the `Arc`.
pub struct LevelSampler(pub Arc<LevelFeed>);

impl Sampler for LevelSampler {
    fn sample(&mut self, topic: Topic) -> Option<EventPayload> {
        if topic == Topic::AudioLevels {
            self.0.sample_levels()
        } else {
            None
        }
    }
}

fn same(current: &[(u32, Arc<LevelMeter>)], next: &[(u32, Arc<LevelMeter>)]) -> bool {
    current.len() == next.len()
        && current
            .iter()
            .zip(next)
            .all(|(a, b)| a.0 == b.0 && Arc::ptr_eq(&a.1, &b.1))
}

fn db(peak: f32) -> f32 {
    if peak > 0.0 {
        (20.0 * peak.log10()).max(SILENCE_DB)
    } else {
        SILENCE_DB
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subscribed_sample_reads_peaks_without_clearing_the_ui_take() {
        let meter = Arc::new(LevelMeter::new(2));
        meter.record_block(0, 0.5, 0.25, 1);
        meter.record_block(1, 0.25, 0.01, 1);
        let feed = LevelFeed::new();
        feed.replace_if_changed(vec![(7, Arc::clone(&meter))]);
        let Some(EventPayload::AudioLevels(rows)) =
            LevelSampler(Arc::clone(&feed)).sample(Topic::AudioLevels)
        else {
            panic!("expected levels");
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, 7);
        assert!((rows[0].peak_db[0] + 6.0206).abs() < 1e-3);
        assert!((rows[0].rms_db[0] + 6.0206).abs() < 1e-3);
        assert!(rows[0].rms_db[1] < rows[0].peak_db[1]);
        assert_eq!(meter.take().peak(0), 0.5);
        assert!(LevelSampler(feed).sample(Topic::RecordState).is_none());
    }

    #[test]
    fn each_reader_gets_the_peak_since_its_own_last_read() {
        let meter = Arc::new(LevelMeter::new(1));
        let feed = LevelFeed::new();
        feed.replace_if_changed(vec![(3, Arc::clone(&meter))]);
        meter.record_block(0, 0.5, 0.5, 1);
        // The API reads first; the automation reader still gets that peak.
        let api = feed.read(LevelReader::Api).unwrap();
        assert!((api[0].peak_db[0] + 6.0206).abs() < 1e-3);
        meter.record_block(0, 0.25, 0.25, 1);
        let auto = feed.read(LevelReader::Automation).unwrap();
        assert!((auto[0].peak_db[0] + 6.0206).abs() < 1e-3, "{auto:?}");
        // Mean power of the two windows (sums of squares of one frame each).
        let expected = 20.0 * ((0.5f32 + 0.25) / 2.0).sqrt().log10();
        assert!((auto[0].rms_db[0] - expected).abs() < 1e-3, "{auto:?}");
        let api = feed.read(LevelReader::Api).unwrap();
        assert!((api[0].peak_db[0] + 12.0412).abs() < 1e-3, "{api:?}");
        feed.reset(LevelReader::Automation);
        let auto = feed.read(LevelReader::Automation).unwrap();
        assert_eq!(auto[0].peak_db, vec![SILENCE_DB]);
    }

    #[test]
    fn silence_is_a_finite_floor_and_an_empty_feed_sends_nothing() {
        let meter = Arc::new(LevelMeter::new(1));
        let feed = LevelFeed::new();
        assert!(
            LevelSampler(Arc::clone(&feed))
                .sample(Topic::AudioLevels)
                .is_none()
        );
        feed.replace_if_changed(vec![(1, meter)]);
        let Some(EventPayload::AudioLevels(rows)) = LevelSampler(feed).sample(Topic::AudioLevels)
        else {
            panic!("expected levels");
        };
        assert_eq!(rows[0].peak_db, vec![SILENCE_DB]);
        assert_eq!(rows[0].rms_db, vec![SILENCE_DB]);
    }
}
