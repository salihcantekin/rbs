//! Camera return watches (`CaptureFactory::watch_return`, ADR-0264 decision 4): the
//! part that does not call AVFoundation, so it is tested on every system.
//!
//! One registry holds every camera watch of the process. The first watch starts one
//! OS arrival observer ([`Os::observe`]) and the last drop removes it, so nothing
//! exists while no watch is held (P13). An arrival starts a settle: the watched ids
//! are looked up ([`Os::present`], the lookup `open` uses) at the offsets of
//! [`settle_at`] after the event, and a watch wakes at the first check that finds its
//! device. The settle runs on a short-lived thread that exists only after an event
//! and ends after the last check, when every watched device was found, or when a
//! newer arrival or the drop of the last watch replaces it.
//!
//! Locks: `calls` is held while wakes run, and the drop of a watch takes it after
//! removing its entry, so no wake starts after the drop returns. `state` is never held
//! while a wake or an OS lookup runs. Order: `calls` before `state`; the drop takes
//! them one after the other, never both. A wake must not drop a watch (it would wait
//! for itself); the host's wake only posts a message.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rbs_capture::{CaptureError, ReturnWake, ReturnWatch, TargetKind};

/// Offsets after an arrival event at which the watched ids are checked (ADR-0264
/// decision 4).
const SETTLE: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(250),
    Duration::from_secs(1),
    Duration::from_secs(3),
];

/// Offset after the arrival event of settle check `step`; `None` after the last one.
pub(crate) fn settle_at(step: usize) -> Option<Duration> {
    SETTLE.get(step).copied()
}

/// The device unique id of a camera target id (`camera:<uniqueID>`). An id of another
/// kind is `Unsupported`; one that cannot be parsed is `TargetNotFound`.
pub(crate) fn camera_unique_id(target: &str) -> Result<&str, CaptureError> {
    let Some((kind, id)) = target.split_once(':') else {
        return Err(CaptureError::TargetNotFound);
    };
    if kind == TargetKind::Camera.as_str() {
        return if id.is_empty() {
            Err(CaptureError::TargetNotFound)
        } else {
            Ok(id)
        };
    }
    if TargetKind::ALL.iter().any(|k| k.as_str() == kind) {
        return Err(CaptureError::Unsupported("watch_return"));
    }
    Err(CaptureError::TargetNotFound)
}

/// What the registry needs from the system.
pub(crate) trait Os: Send + Sync + 'static {
    /// The token of the arrival observer.
    type Observer: Send;
    /// Starts observing device arrivals. Each arrival must reach [`Watches::arrived`].
    fn observe(&self) -> Self::Observer;
    /// Stops observing. May return while an arrival callback still runs.
    fn unobserve(&self, observer: Self::Observer);
    /// Whether the device `unique_id` can be opened now (the lookup `open` uses).
    fn present(&self, unique_id: &str) -> bool;
}

struct Entry {
    key: u64,
    unique_id: String,
    wake: ReturnWake,
    /// Woken for the device's current presence. Cleared when a check finds the device
    /// absent or an arrival names it, so each absent-to-present change wakes once.
    fired: bool,
    /// Not yet found by the running settle.
    waiting: bool,
}

struct State<O: Os> {
    entries: Vec<Entry>,
    next_key: u64,
    observer: Option<O::Observer>,
    /// Raised by every arrival and by the drop of the last watch; a settle of an older
    /// generation ends.
    generation: u64,
}

/// The camera watches of the process.
pub(crate) struct Watches<O: Os> {
    os: O,
    state: Mutex<State<O>>,
    /// Signalled when the generation changes, so a waiting settle ends at once.
    changed: Condvar,
    /// Held while wakes run; see the module docs.
    calls: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl<O: Os> Watches<O> {
    pub(crate) const fn new(os: O) -> Self {
        Self {
            os,
            state: Mutex::new(State {
                entries: Vec::new(),
                next_key: 0,
                observer: None,
                generation: 0,
            }),
            changed: Condvar::new(),
            calls: Mutex::new(()),
        }
    }

    /// Registers a watch for the device `unique_id`. Wakes once before it returns when
    /// the device is present now.
    pub(crate) fn watch(&'static self, unique_id: &str, wake: ReturnWake) -> ReturnWatch {
        let key = {
            let mut state = lock(&self.state);
            let key = state.next_key;
            state.next_key += 1;
            state.entries.push(Entry {
                key,
                unique_id: unique_id.to_owned(),
                wake: Arc::clone(&wake),
                fired: false,
                waiting: false,
            });
            if state.observer.is_none() {
                state.observer = Some(self.os.observe());
            }
            key
        };
        // The registration wake. A settle that found the device first already woke it.
        if self.os.present(unique_id) {
            let fire = lock(&self.state)
                .entries
                .iter_mut()
                .find(|e| e.key == key)
                .is_some_and(|e| !std::mem::replace(&mut e.fired, true));
            if fire {
                wake();
            }
        }
        ReturnWatch::new(move || self.unwatch(key))
    }

    fn unwatch(&self, key: u64) {
        let observer = {
            let mut state = lock(&self.state);
            state.entries.retain(|e| e.key != key);
            if state.entries.is_empty() {
                state.generation += 1;
                state.observer.take()
            } else {
                None
            }
        };
        self.changed.notify_all();
        // A wake in progress ends before the drop returns; later checks no longer see
        // the entry.
        drop(lock(&self.calls));
        if let Some(observer) = observer {
            self.os.unobserve(observer);
        }
    }

    /// An arrival event: settles on a new thread, which exists only after an event
    /// and ends within the schedule. Called from the OS callback, so it takes no lock.
    pub(crate) fn arrived(&'static self, unique_id: Option<String>) {
        let spawned = std::thread::Builder::new()
            .name("rbs-avf-return".into())
            .spawn(move || self.settle(unique_id.as_deref()));
        if spawned.is_err() {
            rbs_core::warn!(
                rbs_core::log::Area::Capture,
                "a camera arrived but its return check could not start"
            );
        }
    }

    /// Runs the settle of one arrival of `unique_id` (`None`: unknown device).
    fn settle(&self, unique_id: Option<&str>) {
        let Some(generation) = self.arrival(unique_id) else {
            return;
        };
        let start = Instant::now();
        let mut step = 0;
        while let Some(at) = settle_at(step) {
            if !self.wait_until(start + at, generation) || !self.check(generation) {
                return;
            }
            step += 1;
        }
    }

    /// Starts a settle generation and marks every watch to be checked; an arrival of
    /// a watched device makes it wake again even if a check never saw it absent.
    /// `None` when nothing is watched.
    fn arrival(&self, unique_id: Option<&str>) -> Option<u64> {
        let generation = {
            let mut state = lock(&self.state);
            if state.entries.is_empty() {
                return None;
            }
            state.generation += 1;
            for e in &mut state.entries {
                if unique_id.is_none_or(|id| id == e.unique_id) {
                    e.fired = false;
                }
                e.waiting = true;
            }
            state.generation
        };
        self.changed.notify_all();
        Some(generation)
    }

    /// Waits until `deadline`. `false` when `generation` was replaced first.
    fn wait_until(&self, deadline: Instant, generation: u64) -> bool {
        let mut state = lock(&self.state);
        loop {
            if state.generation != generation {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            state = match self.changed.wait_timeout(state, deadline - now) {
                Ok((guard, _)) => guard,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }

    /// One settle check: looks up the waiting watches and wakes those whose device is
    /// back. `true` while the settle should go on.
    fn check(&self, generation: u64) -> bool {
        let waiting: Vec<(u64, String)> = {
            let state = lock(&self.state);
            if state.generation != generation {
                return false;
            }
            state
                .entries
                .iter()
                .filter(|e| e.waiting)
                .map(|e| (e.key, e.unique_id.clone()))
                .collect()
        };
        if waiting.is_empty() {
            return false;
        }
        // OS lookups without a lock: a drop never waits for them.
        let found: Vec<(u64, bool)> = waiting
            .iter()
            .map(|(key, id)| (*key, self.os.present(id)))
            .collect();
        let calls = lock(&self.calls);
        let (wakes, more) = {
            let mut state = lock(&self.state);
            if state.generation != generation {
                return false;
            }
            let mut wakes = Vec::new();
            for (key, present) in found {
                // A watch dropped since the lookup is gone and never wakes.
                let Some(e) = state.entries.iter_mut().find(|e| e.key == key) else {
                    continue;
                };
                if present {
                    e.waiting = false;
                    if !e.fired {
                        e.fired = true;
                        wakes.push(Arc::clone(&e.wake));
                    }
                } else {
                    e.fired = false;
                }
            }
            (wakes, state.entries.iter().any(|e| e.waiting))
        };
        if !wakes.is_empty() {
            rbs_core::debug!(
                rbs_core::log::Area::Capture,
                "{} camera return watch(es) woken",
                wakes.len()
            );
        }
        for wake in wakes {
            // One wake that panics does not keep the others from running.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&*wake));
        }
        drop(calls);
        more
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    #[derive(Default)]
    struct FakeOs {
        present: Mutex<Vec<String>>,
        observes: AtomicUsize,
        live: AtomicUsize,
    }

    impl Os for FakeOs {
        type Observer = ();
        fn observe(&self) -> Self::Observer {
            self.observes.fetch_add(1, Ordering::SeqCst);
            self.live.fetch_add(1, Ordering::SeqCst);
        }
        fn unobserve(&self, _observer: ()) {
            self.live.fetch_sub(1, Ordering::SeqCst);
        }
        fn present(&self, unique_id: &str) -> bool {
            lock(&self.present).iter().any(|p| p == unique_id)
        }
    }

    impl FakeOs {
        fn plug(&self, id: &str) {
            lock(&self.present).push(id.to_owned());
        }
        fn unplug(&self, id: &str) {
            lock(&self.present).retain(|p| p != id);
        }
    }

    /// A registry that lives for the rest of the test run, as the adapter's static does.
    fn watches() -> &'static Watches<FakeOs> {
        Box::leak(Box::new(Watches::new(FakeOs::default())))
    }

    fn counter() -> (Arc<AtomicUsize>, ReturnWake) {
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        let wake: ReturnWake = Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        (count, wake)
    }

    fn n(count: &AtomicUsize) -> usize {
        count.load(Ordering::SeqCst)
    }

    #[test]
    fn the_settle_schedule_is_four_checks_within_three_seconds() {
        let steps: Vec<Duration> = (0..).map_while(settle_at).collect();
        assert_eq!(
            steps,
            [
                Duration::ZERO,
                Duration::from_millis(250),
                Duration::from_secs(1),
                Duration::from_secs(3)
            ]
        );
        assert_eq!(settle_at(4), None);
        assert!(steps.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn camera_ids_parse_and_other_kinds_are_unsupported() {
        assert_eq!(
            camera_unique_id("camera:0x1420000046d0825"),
            Ok("0x1420000046d0825")
        );
        // A unique id may itself hold a colon.
        assert_eq!(camera_unique_id("camera:a:b"), Ok("a:b"));
        assert_eq!(
            camera_unique_id("camera:"),
            Err(CaptureError::TargetNotFound)
        );
        assert_eq!(
            camera_unique_id("nonsense"),
            Err(CaptureError::TargetNotFound)
        );
        assert_eq!(camera_unique_id("app:x"), Err(CaptureError::TargetNotFound));
        for kind in ["display", "window", "application"] {
            assert_eq!(
                camera_unique_id(&format!("{kind}:1")),
                Err(CaptureError::Unsupported("watch_return"))
            );
        }
    }

    #[test]
    fn the_first_watch_starts_the_observer_and_the_last_drop_removes_it() {
        let w = watches();
        let (_, wake) = counter();
        let a = w.watch("a", Arc::clone(&wake));
        let b = w.watch("b", Arc::clone(&wake));
        assert_eq!(w.os.observes.load(Ordering::SeqCst), 1);
        assert_eq!(w.os.live.load(Ordering::SeqCst), 1);
        drop(a);
        assert_eq!(w.os.live.load(Ordering::SeqCst), 1);
        drop(b);
        assert_eq!(w.os.live.load(Ordering::SeqCst), 0);
        // Nothing watched: an arrival starts no settle.
        assert_eq!(w.arrival(None), None);
        let c = w.watch("c", wake);
        assert_eq!(w.os.observes.load(Ordering::SeqCst), 2);
        drop(c);
        assert_eq!(w.os.live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_present_camera_wakes_once_at_registration() {
        let w = watches();
        w.os.plug("a");
        let (count, wake) = counter();
        let _watch = w.watch("a", wake);
        assert_eq!(n(&count), 1);
        // Another camera arrives while this one stays: no second wake.
        w.os.plug("b");
        let generation = w.arrival(Some("b"));
        assert!(generation.is_some_and(|g| !w.check(g)));
        assert_eq!(n(&count), 1);
    }

    #[test]
    fn an_arrival_wakes_only_the_watches_of_a_device_that_is_back() {
        let w = watches();
        let (a_count, a_wake) = counter();
        let (b_count, b_wake) = counter();
        let _a = w.watch("a", a_wake);
        let _b = w.watch("b", b_wake);
        assert_eq!((n(&a_count), n(&b_count)), (0, 0));
        let Some(g) = w.arrival(Some("a")) else {
            panic!("watches are held")
        };
        // Announced but not yet usable: the settle goes on.
        assert!(w.check(g));
        assert_eq!(n(&a_count), 0);
        w.os.plug("a");
        // "b" is still away, so the settle goes on for it.
        assert!(w.check(g));
        assert_eq!((n(&a_count), n(&b_count)), (1, 0));
        assert!(w.check(g));
        assert_eq!(n(&a_count), 1, "one wake per return");
    }

    #[test]
    fn a_replugged_camera_wakes_again() {
        let w = watches();
        w.os.plug("a");
        let (count, wake) = counter();
        let _watch = w.watch("a", wake);
        assert_eq!(n(&count), 1);
        // Unplugged and plugged in again before any check saw it away: the arrival
        // names it, so it wakes again.
        w.os.unplug("a");
        w.os.plug("a");
        let Some(g) = w.arrival(Some("a")) else {
            panic!("a watch is held")
        };
        assert!(!w.check(g));
        assert_eq!(n(&count), 2);
    }

    #[test]
    fn no_wake_reaches_a_dropped_watch() {
        let w = watches();
        let (kept_count, kept_wake) = counter();
        let (dropped_count, dropped_wake) = counter();
        let kept = w.watch("a", kept_wake);
        let dropped = w.watch("a", dropped_wake);
        let Some(g) = w.arrival(Some("a")) else {
            panic!("watches are held")
        };
        drop(dropped);
        w.os.plug("a");
        assert!(!w.check(g));
        assert_eq!((n(&kept_count), n(&dropped_count)), (1, 0));

        // The last drop ends a settle that is still running.
        w.os.unplug("a");
        let Some(g) = w.arrival(Some("a")) else {
            panic!("a watch is held")
        };
        drop(kept);
        w.os.plug("a");
        assert!(!w.check(g));
        assert!(!w.wait_until(Instant::now() + Duration::from_secs(3600), g));
        assert_eq!(n(&kept_count), 1);
    }

    #[test]
    fn a_newer_arrival_replaces_the_running_settle() {
        let w = watches();
        let (count, wake) = counter();
        let _watch = w.watch("a", wake);
        let (Some(old), Some(new)) = (w.arrival(None), w.arrival(None)) else {
            panic!("a watch is held")
        };
        // The older settle ends without waiting (the hour is never waited for).
        assert!(!w.wait_until(Instant::now() + Duration::from_secs(3600), old));
        assert!(!w.check(old));
        w.os.plug("a");
        assert!(!w.check(new));
        assert_eq!(n(&count), 1);
    }

    #[test]
    fn a_settle_of_a_device_found_at_once_returns_without_waiting() {
        let w = watches();
        let (count, wake) = counter();
        let _watch = w.watch("a", wake);
        w.os.plug("a");
        // Check 0 is due at the event and finds the device, so nothing waits.
        w.settle(Some("a"));
        assert_eq!(n(&count), 1);
    }

    #[test]
    fn an_arrival_wakes_from_its_own_thread() {
        let w = watches();
        let (tx, rx) = mpsc::channel();
        let watch = w.watch(
            "a",
            Arc::new(move || {
                let _ = tx.send(());
            }),
        );
        w.os.plug("a");
        w.arrived(Some("a".to_owned()));
        // Check 0 runs at once; the timeout is only a hang guard.
        assert!(rx.recv_timeout(Duration::from_secs(30)).is_ok());
        drop(watch);
    }
}
