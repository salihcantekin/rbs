//! The shared monitor: one OS listener per process, reference-counted by subscriptions
//! (`docs/specs/input-port.md`, invariants 1-3 and 7).

use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use rbs_core::capability::{CapabilityKey, CapabilitySet, CapabilityValue};
use rbs_core::time::Timestamp;

use crate::caps;
use crate::cursor::CursorShape;
use crate::error::InputError;
use crate::event::{EventMask, Permission, PointerSample, TimedEvent};
use crate::ring::{EventRing, PointerHistory};

/// Subscriptions one monitor holds at once.
pub const MAX_SUBSCRIPTIONS: usize = 8;
/// Distinct wakers one backend run keeps (ADR-0266 decision 5). A waker is kept until
/// the backend stops, so a consumer passes the same one every time.
pub const MAX_WAKERS: usize = 8;

/// Told by the adapter's listener thread that an event was pushed for a subscription
/// opened with [`InputMonitor::subscribe_waking`], so a consumer that sleeps with no
/// timeout reads it (ADR-0266 decision 5). Called on the listener thread after each
/// push into that subscription's ring: it must be wait-free (no allocation, lock, wait
/// or log).
pub trait InputWake: Send + Sync + 'static {
    /// An event is waiting.
    fn wake(&self);
}

/// An OS input API (the adapter).
pub trait InputBackend: Send + Sync + 'static {
    /// Short adapter name for diagnostics, for example `"raw-input"`.
    fn name(&self) -> &'static str;
    /// What the adapter can deliver (keys in [`caps`]).
    fn capabilities(&self) -> CapabilitySet;
    /// Starts the OS listener for `mask` (never empty, never a class the capabilities
    /// lack). Control thread; may start a thread and wait at most 500 ms for it. Events
    /// go to `sink` from the adapter's one listener thread.
    fn start(&self, mask: EventMask, sink: InputSink) -> Result<Box<dyn RunningInput>, InputError>;
    /// Whether the OS lets this process read input. Fast, never prompts, any thread.
    /// The default is `Granted`: no OS permission.
    fn permission(&self) -> Permission {
        Permission::Granted
    }
    /// Shows the OS prompt when the user was not asked yet and returns the answer
    /// known after it (an OS that applies a grant only after a restart may still say
    /// `Denied`). Blocks while the prompt shows: a worker or control thread, never the
    /// UI or a real-time thread. The default returns [`permission`](Self::permission).
    fn request_permission(&self) -> Permission {
        self.permission()
    }
    /// The system cursor's current image (ADR-0247 decision 7), for adapters that
    /// declare [`caps::CURSOR_SHAPE`]. Cold path: the cursor track's writer thread
    /// only, at most 30 times a second. The default is `None`.
    fn current_cursor(&self) -> Option<CursorShape> {
        None
    }
    /// The current shape's [`CursorShape::key`] without reading its image, so a known
    /// shape costs no copy. The default reads the whole shape.
    fn current_cursor_key(&self) -> Option<u64> {
        self.current_cursor().map(|shape| shape.key)
    }
    /// Whether the OS hides the cursor now, for adapters that declare
    /// [`caps::CURSOR_HIDDEN`]. Same thread rules as `current_cursor`. The default is
    /// `None` (not known).
    fn cursor_hidden(&self) -> Option<bool> {
        None
    }
}

/// A started OS listener.
pub trait RunningInput: Send {
    /// The union of the subscriptions' masks changed (control thread, never empty).
    fn set_mask(&mut self, mask: EventMask);
    /// Removes the OS listener and joins the adapter's thread (control thread). Called
    /// while the monitor's lock is held: neither this nor the listener thread may call
    /// back into the [`InputMonitor`], or it deadlocks.
    fn stop(self: Box<Self>);
}

struct Channel {
    ring: EventRing,
    /// The subscription's mask bits in the low byte and its generation above them;
    /// 0 while the channel is free or ending. Read by the producer as one value, so an
    /// event is always pushed with the generation of the mask that let it through.
    state: AtomicU32,
    /// Live handles: the `Subscription` and the `InputReader`. Free at 0.
    handles: AtomicU8,
    /// The subscription's waker: its generation above the low byte, the index into
    /// [`Shared::wakers`] plus one in it; 0 without a waker. Written before `state`, so
    /// the producer, which reads `state` first, sees the waker of the generation it
    /// pushed for, without a lock.
    wake: AtomicU32,
}

struct Shared {
    channels: Box<[Channel]>,
    history: PointerHistory,
    /// Wakers of this backend run, set once each and released only when the run ends
    /// (the last `Arc<Shared>` drops), so the producer can call one without a lock.
    wakers: Box<[OnceLock<Arc<dyn InputWake>>]>,
}

impl Shared {
    fn new() -> Self {
        Self {
            channels: (0..MAX_SUBSCRIPTIONS)
                .map(|_| Channel {
                    ring: EventRing::new(),
                    state: AtomicU32::new(0),
                    handles: AtomicU8::new(0),
                    wake: AtomicU32::new(0),
                })
                .collect(),
            history: PointerHistory::new(),
            wakers: (0..MAX_WAKERS).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The index of `waker` in this run's table, adding it when it is new. Control
    /// thread under the monitor's lock. `None` when the table is full.
    fn waker_index(&self, waker: &Arc<dyn InputWake>) -> Option<usize> {
        for (i, slot) in self.wakers.iter().enumerate() {
            match slot.get() {
                Some(w) if Arc::ptr_eq(w, waker) => return Some(i),
                Some(_) => {}
                None => {
                    // Only the control thread sets slots, under the lock.
                    let _ = slot.set(Arc::clone(waker));
                    return Some(i);
                }
            }
        }
        None
    }
}

/// Where an adapter delivers input. `Send` but not `Sync`: the rings are
/// single-producer, so the adapter uses it from its one listener thread. Every method is
/// real-time safe (no allocation, lock or wait).
pub struct InputSink {
    shared: Arc<Shared>,
    _one_thread: PhantomData<Cell<()>>,
}

impl InputSink {
    /// Records a pointer position in the history.
    pub fn pointer(&self, sample: PointerSample) {
        self.shared.history.write(&sample);
    }

    /// Pushes an event to every subscription whose mask contains its class, and wakes
    /// the consumer of each one opened with a waker.
    pub fn event(&self, timed: TimedEvent) {
        let class = timed.event.class().bits();
        for channel in self.shared.channels.iter() {
            let state = channel.state.load(Ordering::Acquire);
            if state as u8 & class == 0 {
                continue;
            }
            let generation = state >> 8;
            if !channel.ring.push(&timed, generation) {
                continue;
            }
            let wake = channel.wake.load(Ordering::Acquire);
            let index = (wake & 0xff) as usize;
            if index != 0
                && wake >> 8 == generation
                && let Some(waker) = self.shared.wakers.get(index - 1).and_then(OnceLock::get)
            {
                waker.wake();
            }
        }
    }
}

struct State {
    running: Option<Box<dyn RunningInput>>,
    shared: Option<Arc<Shared>>,
    masks: [EventMask; MAX_SUBSCRIPTIONS],
    /// The last subscription generation handed out (24 bits, never 0).
    generation: u32,
}

impl State {
    fn next_generation(&mut self) -> u32 {
        self.generation = (self.generation % 0x00ff_ffff) + 1;
        self.generation
    }

    fn union(&self) -> EventMask {
        self.masks
            .iter()
            .fold(EventMask::NONE, |all, mask| all.union(*mask))
    }
}

struct Inner {
    backend: Box<dyn InputBackend>,
    state: Mutex<State>,
}

impl Inner {
    /// Control thread only, never contended by a real-time thread.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The shared monitor over one backend. Cheap to clone; clones share the listener.
#[derive(Clone)]
pub struct InputMonitor {
    inner: Arc<Inner>,
}

impl InputMonitor {
    /// A monitor over `backend`. Starts nothing (P13).
    pub fn new(backend: Box<dyn InputBackend>) -> Self {
        Self {
            inner: Arc::new(Inner {
                backend,
                state: Mutex::new(State {
                    running: None,
                    shared: None,
                    masks: [EventMask::NONE; MAX_SUBSCRIPTIONS],
                    generation: 0,
                }),
            }),
        }
    }

    /// The backend's capabilities.
    pub fn capabilities(&self) -> CapabilitySet {
        self.inner.backend.capabilities()
    }

    /// The backend's name.
    pub fn backend_name(&self) -> &'static str {
        self.inner.backend.name()
    }

    /// Whether the OS lets this process read input (fast, never prompts).
    pub fn permission(&self) -> Permission {
        self.inner.backend.permission()
    }

    /// Asks the OS for input access; blocks while its prompt shows (worker thread).
    /// Never takes the monitor's lock.
    pub fn request_permission(&self) -> Permission {
        self.inner.backend.request_permission()
    }

    /// The system cursor's current image, when the backend declares
    /// [`caps::CURSOR_SHAPE`] (ADR-0247). Cold path; never a real-time thread.
    pub fn current_cursor(&self) -> Option<CursorShape> {
        self.inner
            .backend
            .current_cursor()
            .filter(CursorShape::is_well_formed)
    }

    /// The current cursor shape's key, without its image (ADR-0247). Cold path.
    pub fn current_cursor_key(&self) -> Option<u64> {
        self.inner.backend.current_cursor_key()
    }

    /// Whether the OS hides the cursor now, when the backend declares
    /// [`caps::CURSOR_HIDDEN`] (ADR-0247). Cold path.
    pub fn cursor_hidden(&self) -> Option<bool> {
        self.inner.backend.cursor_hidden()
    }

    /// Whether the OS listener runs now.
    pub fn is_running(&self) -> bool {
        self.inner.lock().running.is_some()
    }

    /// Opens a subscription (control thread). The first one starts the backend; later
    /// ones widen its mask when they ask for more.
    pub fn subscribe(&self, mask: EventMask) -> Result<(Subscription, InputReader), InputError> {
        self.open(mask, None)
    }

    /// [`subscribe`](Self::subscribe), and `waker` is told after each event pushed for
    /// this subscription (ADR-0266 decision 5), for a consumer that sleeps with no
    /// timeout. Pass the same waker every time: a backend run keeps [`MAX_WAKERS`]
    /// distinct ones until it stops; more is `Busy`.
    pub fn subscribe_waking(
        &self,
        mask: EventMask,
        waker: Arc<dyn InputWake>,
    ) -> Result<(Subscription, InputReader), InputError> {
        self.open(mask, Some(waker))
    }

    fn open(
        &self,
        mask: EventMask,
        waker: Option<Arc<dyn InputWake>>,
    ) -> Result<(Subscription, InputReader), InputError> {
        if mask.is_empty() {
            return Err(InputError::Unsupported("an empty event mask"));
        }
        let offered = offered(&self.inner.backend.capabilities());
        if !offered.contains(mask) {
            return Err(InputError::Unsupported(
                "an event class this backend does not offer",
            ));
        }
        let mut state = self.inner.lock();
        let slot = (0..MAX_SUBSCRIPTIONS)
            .find(|&i| {
                state.masks[i].is_empty()
                    && state
                        .shared
                        .as_ref()
                        .is_none_or(|s| s.channels[i].handles.load(Ordering::Acquire) == 0)
            })
            .ok_or(InputError::Busy)?;
        let known_waker = match (&waker, state.shared.as_ref()) {
            (Some(w), Some(shared)) => Some(shared.waker_index(w).ok_or(InputError::Busy)?),
            _ => None,
        };
        let before = state.union();
        let existing = state.shared.clone();
        let shared = match (existing, state.running.as_mut()) {
            (Some(shared), Some(running)) => {
                let after = before.union(mask);
                if after != before {
                    running.set_mask(after);
                }
                shared
            }
            _ => {
                let shared = Arc::new(Shared::new());
                let sink = InputSink {
                    shared: Arc::clone(&shared),
                    _one_thread: PhantomData,
                };
                let running = self.inner.backend.start(mask, sink)?;
                state.running = Some(running);
                state.shared = Some(Arc::clone(&shared));
                shared
            }
        };
        // A fresh run's table is empty, so only a running one can be full.
        let waker = match (waker, known_waker) {
            (_, Some(i)) => Some(i),
            (Some(w), None) => shared.waker_index(&w),
            (None, None) => None,
        };
        let channel = &shared.channels[slot];
        // A push that read the previous subscription's state just before it ended can
        // still land after this reset; it carries that subscription's generation, and
        // the reader skips it (spec invariant 3).
        let generation = state.next_generation();
        channel.ring.reset();
        channel.handles.store(2, Ordering::Release);
        let wake = waker.map_or(0, |i| generation << 8 | (i as u32 + 1));
        channel.wake.store(wake, Ordering::Release);
        channel
            .state
            .store(u32::from(mask.bits()) | generation << 8, Ordering::Release);
        state.masks[slot] = mask;
        drop(state);
        Ok((
            Subscription {
                inner: Arc::clone(&self.inner),
                shared: Arc::clone(&shared),
                slot,
                mask,
            },
            InputReader {
                shared,
                slot,
                mask,
                generation,
            },
        ))
    }
}

/// The classes the capabilities offer.
fn offered(caps: &CapabilitySet) -> EventMask {
    let flag = |key: &CapabilityKey| matches!(caps.get(key), Some(CapabilityValue::Flag(true)));
    let mut mask = EventMask::NONE;
    if flag(&caps::POINTER) {
        mask = mask.union(EventMask::POINTER);
    }
    if flag(&caps::BUTTONS) {
        mask = mask.union(EventMask::BUTTONS);
    }
    if flag(&caps::WHEEL) {
        mask = mask.union(EventMask::WHEEL);
    }
    if flag(&caps::KEYS) {
        mask = mask.union(EventMask::KEYS);
    }
    mask
}

/// The control-side handle of a subscription. Dropping it ends the subscription; the
/// last one stops the backend and joins its thread, so drop it on the control thread.
pub struct Subscription {
    inner: Arc<Inner>,
    shared: Arc<Shared>,
    slot: usize,
    mask: EventMask,
}

impl Subscription {
    /// The classes this subscription receives.
    pub fn mask(&self) -> EventMask {
        self.mask
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let channel = &self.shared.channels[self.slot];
        channel.state.store(0, Ordering::Release);
        let mut state = self.inner.lock();
        let ours = state
            .shared
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &self.shared));
        if ours {
            let before = state.union();
            state.masks[self.slot] = EventMask::NONE;
            let union = state.union();
            if union.is_empty() {
                state.shared = None;
                if let Some(running) = state.running.take() {
                    running.stop();
                }
            } else if union != before {
                if let Some(running) = state.running.as_mut() {
                    running.set_mask(union);
                }
            }
        }
        drop(state);
        channel.handles.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The reader-side handle of a subscription, for the thread that consumes input.
/// Every method is real-time safe (no allocation, lock or wait).
pub struct InputReader {
    shared: Arc<Shared>,
    slot: usize,
    mask: EventMask,
    generation: u32,
}

impl InputReader {
    /// The classes this reader receives.
    pub fn mask(&self) -> EventMask {
        self.mask
    }

    /// The next event in arrival order, if any.
    pub fn next_event(&mut self) -> Option<TimedEvent> {
        self.shared.channels[self.slot]
            .ring
            .pop(self.generation, self.mask)
    }

    /// The newest pointer sample at or before `time`. `None` without the pointer class,
    /// or when every kept sample is newer.
    pub fn pointer_at(&self, time: Timestamp) -> Option<PointerSample> {
        if !self.mask.contains(EventMask::POINTER) {
            return None;
        }
        self.shared.history.at(Some(time))
    }

    /// The newest pointer sample. `None` without the pointer class or before the first.
    pub fn latest_pointer(&self) -> Option<PointerSample> {
        if !self.mask.contains(EventMask::POINTER) {
            return None;
        }
        self.shared.history.at(None)
    }

    /// Events dropped for this subscription because its ring was full.
    pub fn dropped(&self) -> u64 {
        self.shared.channels[self.slot].ring.dropped()
    }
}

impl Drop for InputReader {
    fn drop(&mut self) {
        self.shared.channels[self.slot]
            .handles
            .fetch_sub(1, Ordering::AcqRel);
    }
}
