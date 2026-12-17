//! Camera return watches (`CaptureFactory::watch_return`, ADR-0264 decision 4), the
//! platform-neutral half: parsing a camera id, the arrival settle schedule and the
//! registry of watches. The Windows half (`win/arrival.rs`) supplies the device
//! interface notification and the device list through [`Os`].
//!
//! Locks, in the order they may be nested: `setup`, then `calls`, then `state`.
//! - `setup` serialises taking and dropping watches, so a notification is registered
//!   once per interface class and removed with the last watch of that class. The OS
//!   callback never takes it, so `Os::unregister` (which waits for callbacks in flight)
//!   runs under it.
//! - `calls` is held while wakes run. Dropping a watch takes it after removing the
//!   entry, so a wake in progress ends before the drop returns and no later check sees
//!   the entry.
//! - `state` is held only for short updates, also by the OS callback; no OS call and no
//!   wake runs under it.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rbs_capture::{CaptureError, ReturnWake, TargetKind};

/// The prefix of this adapter's target ids (as in `win.rs`).
const CAMERA_PREFIX: &str = "camera:";

/// When the settle checks run, from the latest arrival event: a device interface can
/// be announced before Media Foundation lists it or can open it.
const SETTLE: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(250),
    Duration::from_secs(1),
    Duration::from_secs(3),
];

/// The time after an arrival event of settle check `check` (from 0); `None` after the
/// last one, when the settle ends and waits for the next event.
pub(crate) fn settle_offset(check: usize) -> Option<Duration> {
    SETTLE.get(check).copied()
}

/// The symbolic link and its device interface class (the last `{...}` part, as a
/// `u128` in the GUID's text order) of a camera id. An id of another kind is
/// `Unsupported`; one that cannot be parsed is `TargetNotFound`. The device need not
/// be connected.
pub(crate) fn parse_target(id: &str) -> Result<(&str, u128), CaptureError> {
    let Some(link) = id.strip_prefix(CAMERA_PREFIX) else {
        let other_kind = id
            .split_once(':')
            .is_some_and(|(kind, _)| TargetKind::ALL.iter().any(|k| k.as_str() == kind));
        return Err(if other_kind {
            CaptureError::Unsupported("Media Foundation watches cameras only")
        } else {
            CaptureError::TargetNotFound
        });
    };
    let class = interface_class(link).ok_or(CaptureError::TargetNotFound)?;
    Ok((link, class))
}

/// The interface class GUID of a device interface path such as
/// `\\?\usb#vid_046d&pid_0825&mi_00#...#{e5323777-f976-4f5b-9b55-b94699c46e44}\global`:
/// its last `{...}` part, in either case.
pub(crate) fn interface_class(link: &str) -> Option<u128> {
    let open = link.rfind('{')?;
    let rest = link.get(open + 1..)?;
    let text = rest.get(..rest.find('}')?)?;
    if text.len() != 36 {
        return None;
    }
    let mut value = 0u128;
    for (index, c) in text.char_indices() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if c != '-' {
                return None;
            }
            continue;
        }
        value = (value << 4) | u128::from(c.to_digit(16)?);
    }
    Some(value)
}

/// Whether a stored link and an event's UTF-16 link name the same interface. Device
/// interface paths are case-insensitive; the OS may report another case than Media
/// Foundation did.
fn same_link(stored: &str, event: &[u16]) -> bool {
    fn lower(unit: u16) -> u16 {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
            unit + 32
        } else {
            unit
        }
    }
    let mut units = stored.encode_utf16();
    for &unit in event {
        match units.next() {
            Some(s) if lower(s) == lower(unit) => {}
            _ => return false,
        }
    }
    units.next().is_none()
}

/// What the registry needs from the OS.
pub(crate) trait Os: Sync + 'static {
    /// A registration of interface notifications for one class.
    type Notification: Send;

    /// Registers for arrivals and removals of interfaces of `class`.
    fn register(&self, class: u128) -> Result<Self::Notification, CaptureError>;

    /// Ends a registration. Waits for callbacks in flight, so it is never called from
    /// the callback or with the `state` lock held.
    fn unregister(&self, notification: Self::Notification);

    /// The symbolic links the lookup of `open` finds now; `None` when listing failed.
    fn links(&self) -> Option<Vec<String>>;
}

struct Entry {
    key: u64,
    link: String,
    class: u128,
    wake: ReturnWake,
    /// The last applied check (or removal event) found the link listed.
    present: bool,
    /// The removal count when a removal event last marked this entry absent.
    removed_at: u64,
}

struct State<N> {
    entries: Vec<Entry>,
    /// One registration per interface class that has a watch.
    notifications: Vec<(u128, N)>,
    next_key: u64,
    /// Removal events seen.
    removals: u64,
    /// Arrival events seen; a new one restarts the settle.
    arrivals: u64,
    /// Checks started; a check whose listing is older than the last applied one is
    /// not applied.
    tickets: u64,
    applied: u64,
    /// A settle thread runs.
    settling: bool,
}

/// The camera return watches of the adapter.
pub(crate) struct Watches<O: Os> {
    os: O,
    setup: Mutex<()>,
    state: Mutex<State<O::Notification>>,
    /// Signalled on an arrival and when the last watch goes, for the settle thread.
    changed: Condvar,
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
            setup: Mutex::new(()),
            state: Mutex::new(State {
                entries: Vec::new(),
                notifications: Vec::new(),
                next_key: 0,
                removals: 0,
                arrivals: 0,
                tickets: 0,
                applied: 0,
                settling: false,
            }),
            changed: Condvar::new(),
            calls: Mutex::new(()),
        }
    }

    /// Registers a watch of camera `id` and returns its key for [`Self::unwatch`].
    /// The first watch of an interface class registers its notification. Wakes once
    /// before it returns when the camera is listed now.
    pub(crate) fn watch(&self, id: &str, wake: ReturnWake) -> Result<u64, CaptureError> {
        let (link, class) = parse_target(id)?;
        let key = {
            let _setup = lock(&self.setup);
            let registered = lock(&self.state)
                .notifications
                .iter()
                .any(|(c, _)| *c == class);
            let notification = if registered {
                None
            } else {
                Some(self.os.register(class)?)
            };
            let mut state = lock(&self.state);
            if let Some(notification) = notification {
                state.notifications.push((class, notification));
            }
            let key = state.next_key;
            state.next_key += 1;
            let removed_at = state.removals;
            state.entries.push(Entry {
                key,
                link: link.to_owned(),
                class,
                wake,
                present: false,
                removed_at,
            });
            key
        };
        // The registration wake, with the same check an arrival runs.
        self.check();
        Ok(key)
    }

    /// Removes watch `key`. Returns after a wake in progress ended; no wake of it
    /// starts afterwards. The last watch of a class removes its notification, outside
    /// the `state` lock the OS callback takes.
    pub(crate) fn unwatch(&self, key: u64) {
        let _setup = lock(&self.setup);
        let (ended, last) = {
            let mut state = lock(&self.state);
            let class = state.entries.iter().find(|e| e.key == key).map(|e| e.class);
            state.entries.retain(|e| e.key != key);
            let ended = class
                .filter(|class| !state.entries.iter().any(|e| e.class == *class))
                .and_then(|class| state.notifications.iter().position(|(c, _)| *c == class))
                .map(|at| state.notifications.swap_remove(at).1);
            (ended, state.entries.is_empty())
        };
        drop(lock(&self.calls));
        if last {
            // A settle thread ends at once instead of after its schedule.
            self.changed.notify_all();
        }
        if let Some(notification) = ended {
            self.os.unregister(notification);
        }
    }

    /// One check with the lookup `open` uses: wakes each watch whose link is listed
    /// now and was not before, and marks the others absent. Returns `true` when every
    /// watched link is listed, so the settle can stop.
    pub(crate) fn check(&self) -> bool {
        let (ticket, removals) = {
            let mut state = lock(&self.state);
            state.tickets += 1;
            (state.tickets, state.removals)
        };
        let Some(links) = self.os.links() else {
            return false;
        };
        let _calls = lock(&self.calls);
        let (wakes, done) = {
            let mut state = lock(&self.state);
            let mut wakes: Vec<ReturnWake> = Vec::new();
            if ticket > state.applied {
                state.applied = ticket;
                for entry in &mut state.entries {
                    // Removed after this listing was taken: the listing is stale for it.
                    if entry.removed_at > removals {
                        continue;
                    }
                    let listed = links.contains(&entry.link);
                    if listed && !entry.present {
                        wakes.push(Arc::clone(&entry.wake));
                    }
                    entry.present = listed;
                }
            }
            (wakes, state.entries.iter().all(|e| e.present))
        };
        for wake in &wakes {
            wake();
        }
        done
    }

    /// A removal event of the interface `link` (UTF-16, without its NUL): its watches
    /// count as absent, so the next check that lists it wakes them. Called on the OS
    /// callback thread; does not allocate or block beyond the `state` lock.
    pub(crate) fn removed(&self, link: &[u16]) {
        let mut state = lock(&self.state);
        state.removals += 1;
        let at = state.removals;
        for entry in state
            .entries
            .iter_mut()
            .filter(|e| same_link(&e.link, link))
        {
            entry.present = false;
            entry.removed_at = at;
        }
    }

    /// An arrival event: restarts a running settle. Returns `true` when watches exist
    /// and no settle thread runs, so the caller starts one ([`Self::settle`], or
    /// [`Self::settle_failed`] when it cannot). Called on the OS callback thread.
    pub(crate) fn arrived(&self) -> bool {
        let start = {
            let mut state = lock(&self.state);
            state.arrivals += 1;
            let start = !state.settling && !state.entries.is_empty();
            state.settling |= start;
            start
        };
        self.changed.notify_all();
        start
    }

    /// The settle thread could not start.
    pub(crate) fn settle_failed(&self) {
        lock(&self.state).settling = false;
    }

    /// The settle after an arrival (ADR-0264 decision 4), on its own short-lived
    /// thread: checks at each [`settle_offset`] from the latest arrival, stops at the
    /// first check that lists every watched link, and ends after the last offset or
    /// when the last watch goes. A new arrival restarts the schedule.
    pub(crate) fn settle(&self) {
        let mut state = lock(&self.state);
        'restart: loop {
            let arrival = state.arrivals;
            let start = Instant::now();
            let mut step = 0;
            while let Some(offset) = settle_offset(step) {
                step += 1;
                let due = start + offset;
                loop {
                    if state.entries.is_empty() {
                        state.settling = false;
                        return;
                    }
                    if state.arrivals != arrival {
                        continue 'restart;
                    }
                    let now = Instant::now();
                    if now >= due {
                        break;
                    }
                    state = match self.changed.wait_timeout(state, due - now) {
                        Ok((guard, _)) => guard,
                        Err(poisoned) => poisoned.into_inner().0,
                    };
                }
                drop(state);
                let done = self.check();
                state = lock(&self.state);
                if done && state.arrivals == arrival {
                    state.settling = false;
                    return;
                }
            }
            if state.arrivals == arrival {
                state.settling = false;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const CAMERA_CLASS: u128 = 0xe5323777_f976_4f5b_9b55_b94699c46e44;
    const CAPTURE_CLASS: u128 = 0x65e8773d_8f56_11d0_a3b9_00a0c9223196;
    const A: &str = r"\\?\usb#vid_046d&pid_0825&mi_00#7&1a2b&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global";
    const B: &str = r"\\?\usb#vid_0c45&pid_6366&mi_00#7&3c4d&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global";
    const C: &str =
        r"\\?\pci#ven_1cd7&dev_0010#5&9e8f&0&0000#{65E8773D-8F56-11D0-A3B9-00A0C9223196}\global";

    #[derive(Default)]
    struct Fake {
        listed: Mutex<Vec<String>>,
        registered: Mutex<Vec<u128>>,
        unregistered: Mutex<Vec<u128>>,
    }

    impl Os for Fake {
        type Notification = u128;

        fn register(&self, class: u128) -> Result<u128, CaptureError> {
            lock(&self.registered).push(class);
            Ok(class)
        }

        fn unregister(&self, notification: u128) {
            lock(&self.unregistered).push(notification);
        }

        fn links(&self) -> Option<Vec<String>> {
            Some(lock(&self.listed).clone())
        }
    }

    fn set_listed(watches: &Watches<Fake>, links: &[&str]) {
        *lock(&watches.os.listed) = links.iter().map(|l| (*l).to_owned()).collect();
    }

    fn counter() -> (Arc<AtomicUsize>, ReturnWake) {
        let count = Arc::new(AtomicUsize::new(0));
        let inner = Arc::clone(&count);
        let wake: ReturnWake = Arc::new(move || {
            inner.fetch_add(1, Ordering::SeqCst);
        });
        (count, wake)
    }

    fn id(link: &str) -> String {
        format!("{CAMERA_PREFIX}{link}")
    }

    fn watch(watches: &Watches<Fake>, link: &str, wake: &ReturnWake) -> u64 {
        match watches.watch(&id(link), Arc::clone(wake)) {
            Ok(key) => key,
            Err(e) => panic!("watch failed: {e:?}"),
        }
    }

    #[test]
    fn the_settle_schedule_is_four_bounded_checks() {
        let offsets: Vec<Duration> = (0..).map_while(settle_offset).collect();
        assert_eq!(
            offsets,
            [
                Duration::ZERO,
                Duration::from_millis(250),
                Duration::from_secs(1),
                Duration::from_secs(3),
            ]
        );
        assert!(offsets.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(settle_offset(4), None);
        assert_eq!(settle_offset(usize::MAX), None);
    }

    #[test]
    fn the_interface_class_is_the_last_braced_part_of_the_link() {
        assert_eq!(interface_class(A), Some(CAMERA_CLASS));
        assert_eq!(interface_class(C), Some(CAPTURE_CLASS));
        assert_eq!(interface_class(r"\\?\usb#{bad}\global"), None);
        assert_eq!(
            interface_class(r"\\?\usb#{e5323777xf976-4f5b-9b55-b94699c46e44}"),
            None
        );
        assert_eq!(
            interface_class(r"\\?\usb#{e5323777-f976-4f5b-9b55-b94699c46e4g}"),
            None
        );
        assert_eq!(
            interface_class(r"\\?\usb#{e5323777-f976-4f5b-9b55-b94699c46e44"),
            None
        );
        assert_eq!(interface_class(""), None);
    }

    #[test]
    fn ids_are_parsed_by_kind() {
        let camera = id(A);
        let Ok((link, class)) = parse_target(&camera) else {
            panic!("a camera id parses");
        };
        assert_eq!((link, class), (A, CAMERA_CLASS));
        assert_eq!(
            parse_target("camera:no-class").err(),
            Some(CaptureError::TargetNotFound)
        );
        assert_eq!(
            parse_target("nonsense").err(),
            Some(CaptureError::TargetNotFound)
        );
        assert!(matches!(
            parse_target("display:1"),
            Err(CaptureError::Unsupported(_))
        ));
        assert!(matches!(
            parse_target("application:com.example"),
            Err(CaptureError::Unsupported(_))
        ));
    }

    #[test]
    fn event_links_match_in_any_case() {
        let event: Vec<u16> = A.to_uppercase().encode_utf16().collect();
        assert!(same_link(A, &event));
        assert!(!same_link(A, &event[..event.len() - 1]));
        let other: Vec<u16> = B.encode_utf16().collect();
        assert!(!same_link(A, &other));
    }

    #[test]
    fn a_class_is_registered_with_its_first_watch_and_removed_with_its_last() {
        let watches = Watches::new(Fake::default());
        let (_, wake) = counter();
        let a = watch(&watches, A, &wake);
        let b = watch(&watches, B, &wake);
        let c = watch(&watches, C, &wake);
        assert_eq!(*lock(&watches.os.registered), [CAMERA_CLASS, CAPTURE_CLASS]);
        watches.unwatch(a);
        assert!(lock(&watches.os.unregistered).is_empty());
        watches.unwatch(c);
        assert_eq!(*lock(&watches.os.unregistered), [CAPTURE_CLASS]);
        watches.unwatch(b);
        assert_eq!(
            *lock(&watches.os.unregistered),
            [CAPTURE_CLASS, CAMERA_CLASS]
        );
        assert!(lock(&watches.state).entries.is_empty());
        assert!(lock(&watches.state).notifications.is_empty());
        // Unknown keys and ids change nothing.
        watches.unwatch(a);
        assert!(watches.watch("camera:no-class", wake).is_err());
        assert_eq!(lock(&watches.os.registered).len(), 2);
    }

    #[test]
    fn a_wake_reaches_only_watches_whose_camera_is_listed_and_none_after_the_drop() {
        let watches = Watches::new(Fake::default());
        set_listed(&watches, &[B]);
        let (a_wakes, a_wake) = counter();
        let (b_wakes, b_wake) = counter();
        let a = watch(&watches, A, &a_wake);
        // B is listed at registration: one wake.
        let _b = watch(&watches, B, &b_wake);
        assert_eq!(a_wakes.load(Ordering::SeqCst), 0);
        assert_eq!(b_wakes.load(Ordering::SeqCst), 1);

        // An arrival of something else: no wake, and the settle goes on.
        assert!(!watches.check());
        assert_eq!(
            (
                a_wakes.load(Ordering::SeqCst),
                b_wakes.load(Ordering::SeqCst)
            ),
            (0, 1)
        );

        // A is listed: one wake of A only; the settle may stop.
        set_listed(&watches, &[A, B]);
        assert!(watches.check());
        assert!(watches.check());
        assert_eq!(
            (
                a_wakes.load(Ordering::SeqCst),
                b_wakes.load(Ordering::SeqCst)
            ),
            (1, 1)
        );

        // A goes away (seen by a check) and comes back: one more wake.
        set_listed(&watches, &[B]);
        assert!(!watches.check());
        set_listed(&watches, &[A, B]);
        assert!(watches.check());
        assert_eq!(a_wakes.load(Ordering::SeqCst), 2);

        // After the drop, A coming back wakes nothing.
        watches.unwatch(a);
        set_listed(&watches, &[B]);
        watches.check();
        set_listed(&watches, &[A, B]);
        watches.check();
        assert_eq!(
            (
                a_wakes.load(Ordering::SeqCst),
                b_wakes.load(Ordering::SeqCst)
            ),
            (2, 1)
        );
    }

    #[test]
    fn a_removal_event_lets_the_next_listing_wake_again() {
        let watches = Watches::new(Fake::default());
        set_listed(&watches, &[A]);
        let (wakes, wake) = counter();
        let _a = watch(&watches, A, &wake);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        // Unplugged and plugged in again before any check ran: still one wake.
        let event: Vec<u16> = A.to_uppercase().encode_utf16().collect();
        watches.removed(&event);
        assert!(watches.check());
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
        // A removal of another interface changes nothing.
        let other: Vec<u16> = B.encode_utf16().collect();
        watches.removed(&other);
        assert!(watches.check());
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_arrival_asks_for_one_settle_thread_only_while_watches_exist() {
        let watches = Watches::new(Fake::default());
        assert!(!watches.arrived());
        let (_, wake) = counter();
        let a = watch(&watches, A, &wake);
        assert!(watches.arrived());
        // A settle runs: the next arrival restarts it instead.
        assert!(!watches.arrived());
        watches.settle_failed();
        assert!(watches.arrived());
        // The settle ends at once when no watch is left.
        watches.unwatch(a);
        watches.settle();
        assert!(!lock(&watches.state).settling);
    }
}
