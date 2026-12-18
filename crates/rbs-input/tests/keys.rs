//! Key events and wakers through the shared monitor (ADR-0266 decisions 3 and 5).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::time::Timestamp;
use rbs_input::{
    Button, DesktopPoint, EventMask, InputBackend, InputError, InputEvent, InputMonitor, InputSink,
    InputWake, KeyCode, MAX_WAKERS, Modifiers, RunningInput, TimedEvent, caps,
};

#[derive(Clone, Default)]
struct Keyboard(Arc<Mutex<Option<InputSink>>>);

impl Keyboard {
    fn push(&self, event: InputEvent) {
        let sink = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sink) = sink.as_ref() {
            sink.event(TimedEvent {
                time: Timestamp::from_nanos(1),
                event,
            });
        }
    }
}

struct Idle(Keyboard);

impl RunningInput for Idle {
    fn set_mask(&mut self, _: EventMask) {}
    fn stop(self: Box<Self>) {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl InputBackend for Keyboard {
    fn name(&self) -> &'static str {
        "keyboard"
    }
    fn capabilities(&self) -> CapabilitySet {
        CapabilitySet::new()
            .with(caps::BUTTONS, CapabilityValue::Flag(true))
            .with(caps::KEYS, CapabilityValue::Flag(true))
    }
    fn start(&self, _: EventMask, sink: InputSink) -> Result<Box<dyn RunningInput>, InputError> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(sink);
        Ok(Box::new(Idle(self.clone())))
    }
}

#[derive(Default)]
struct Count(AtomicUsize);

impl InputWake for Count {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

impl Count {
    fn get(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

fn shortcut() -> InputEvent {
    InputEvent::KeyDown {
        key: KeyCode(0x0E),
        mods: Modifiers::LEFT_CTRL,
        base: Some('k'),
    }
}

fn click() -> InputEvent {
    InputEvent::ButtonDown {
        button: Button::Left,
        at: DesktopPoint::new(0.0, 0.0),
    }
}

#[test]
fn keys_reach_a_keys_subscription_only() {
    let backend = Keyboard::default();
    let monitor = InputMonitor::new(Box::new(backend.clone()));
    let (_k, mut keys) = monitor.subscribe(EventMask::KEYS).expect("keys");
    let (_b, mut buttons) = monitor.subscribe(EventMask::BUTTONS).expect("buttons");
    backend.push(shortcut());
    backend.push(click());
    backend.push(InputEvent::KeyUp { key: KeyCode(0x0E) });
    assert_eq!(keys.next_event().map(|e| e.event), Some(shortcut()));
    assert!(matches!(
        keys.next_event().map(|e| e.event),
        Some(InputEvent::KeyUp { .. })
    ));
    assert_eq!(keys.next_event(), None);
    assert_eq!(buttons.next_event().map(|e| e.event), Some(click()));
    assert_eq!(buttons.next_event(), None);
}

/// The waker is told once per event pushed into its subscription, and never for an
/// event of another subscription or for a later subscription on the same channel.
#[test]
fn a_waker_is_told_after_each_push_into_its_subscription() {
    let backend = Keyboard::default();
    let monitor = InputMonitor::new(Box::new(backend.clone()));
    let count = Arc::new(Count::default());
    let waker: Arc<dyn InputWake> = count.clone();
    // Keeps the backend running, so the channel below is reused in the same run.
    let (_b, _buttons) = monitor.subscribe(EventMask::BUTTONS).expect("buttons");
    let (sub, reader) = monitor
        .subscribe_waking(EventMask::KEYS, Arc::clone(&waker))
        .expect("keys");
    backend.push(shortcut());
    backend.push(shortcut());
    backend.push(click());
    assert_eq!(count.get(), 2);
    drop((sub, reader));
    // The same channel, a new subscription without a waker: the old waker stays quiet.
    let (_plain, mut plain) = monitor.subscribe(EventMask::KEYS).expect("plain");
    backend.push(shortcut());
    assert_eq!(count.get(), 2);
    assert!(plain.next_event().is_some());
}

/// A key subscription with no event costs nothing: no wake without a push.
#[test]
fn no_event_no_wake() {
    let backend = Keyboard::default();
    let monitor = InputMonitor::new(Box::new(backend));
    let count = Arc::new(Count::default());
    let (_s, mut r) = monitor
        .subscribe_waking(EventMask::KEYS, count.clone())
        .expect("keys");
    assert_eq!(r.next_event(), None);
    assert_eq!(count.get(), 0);
}

/// The same waker passed again takes no new place; more distinct wakers than a run
/// keeps are `Busy`, and the backend's other subscriptions are untouched.
#[test]
fn wakers_are_kept_per_run_and_bounded() {
    let backend = Keyboard::default();
    let monitor = InputMonitor::new(Box::new(backend.clone()));
    let shared: Arc<dyn InputWake> = Arc::new(Count::default());
    for _ in 0..MAX_WAKERS + 2 {
        let open = monitor.subscribe_waking(EventMask::KEYS, Arc::clone(&shared));
        assert!(open.is_ok());
    }
    let (_hold, _r) = monitor.subscribe(EventMask::BUTTONS).expect("hold");
    let mut kept = Vec::new();
    for i in 1..MAX_WAKERS {
        let w: Arc<dyn InputWake> = Arc::new(Count::default());
        kept.push(
            monitor
                .subscribe_waking(EventMask::KEYS, w)
                .unwrap_or_else(|e| panic!("waker {i}: {e:?}")),
        );
    }
    let extra: Arc<dyn InputWake> = Arc::new(Count::default());
    assert!(matches!(
        monitor.subscribe_waking(EventMask::KEYS, extra),
        Err(InputError::Busy)
    ));
    assert!(monitor.is_running());
}
