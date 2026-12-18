//! A `keys` text source in a running studio (ADR-0266 decisions 4 and 5): the keys
//! subscription opens only while a visible `keys` item is on air, a shortcut reaches
//! the worker with no output running (the adapter's push unparks the control thread),
//! and it closes when the item is hidden. Skips without a GPU.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::support::*;
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::ContainerId;
use rbs_core::time::Clock;
use rbs_graph::node::NodeTypeId;
use rbs_input::{
    EventMask, InputBackend, InputError, InputEvent, InputMonitor, InputSink, KeyCode, Modifiers,
    RunningInput, TimedEvent, caps,
};
use rbs_record::{OutputSettings, Studio, StudioSettings};
use rbs_scene::model::{ItemContent, Layout, SettingValue, Settings};
use rbs_sources::types::{self, keys};
use rbs_text_test::FakeTextRenderer;

/// A keyboard that hands its sink to the test.
#[derive(Clone, Default)]
struct Keyboard(Arc<Mutex<Option<InputSink>>>);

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
        CapabilitySet::new().with(caps::KEYS, CapabilityValue::Flag(true))
    }
    fn start(&self, mask: EventMask, sink: InputSink) -> Result<Box<dyn RunningInput>, InputError> {
        assert_eq!(mask, EventMask::KEYS, "keys only, no mouse class");
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(sink);
        Ok(Box::new(Idle(self.clone())))
    }
}

impl Keyboard {
    fn push(&self, event: TimedEvent) {
        let sink = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        sink.as_ref()
            .expect("the keys subscription is open")
            .event(event);
    }
}

fn keys_settings() -> Settings {
    let mut s = Settings::new();
    s.insert(keys::WIDTH.into(), SettingValue::Int(64));
    s.insert(keys::HEIGHT.into(), SettingValue::Int(24));
    s.insert(keys::KIND.into(), SettingValue::Text("keys".into()));
    s.insert(keys::KEYS_HOLD_MS.into(), SettingValue::Int(500));
    s
}

#[test]
fn a_visible_keys_text_listens_and_a_shortcut_wakes_the_idle_loop() {
    let Some(gpu) = gpu() else { return };
    let mut r = rig();
    r.adapters
        .sources
        .register_text(Arc::new(FakeTextRenderer::new()));
    let keyboard = Keyboard::default();
    let monitor = InputMonitor::new(Box::new(keyboard.clone()));
    r.adapters.sources.set_input(monitor.clone());
    let (mut col, canvas) = scene();
    let (shortcuts, _) = col
        .add_source(
            "Shortcuts",
            NodeTypeId::new_static(types::TEXT_SOURCE),
            keys_settings(),
        )
        .unwrap();
    let live = col.canvases().next().unwrap().program.unwrap();
    let (item, _) = col
        .add_item(
            live,
            ItemContent::Source(shortcuts),
            Layout::new([0.0, 0.0], [64.0, 24.0]),
            None,
        )
        .unwrap();
    let (engine, clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    assert_eq!(studio.keys_refused(), None);
    // Listening from the on-air set alone, before any output runs.
    assert!(studio.keys_listening());
    assert!(monitor.is_running());
    // A recording schedules the program, so the text worker draws the source.
    let out = studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://keys", ContainerId::Matroska),
        )
        .unwrap();
    assert!(run_until(&mut studio, &clock, |s| s
        .picture_size(shortcuts)
        == Some((64, 24))));
    studio.bind_control_thread();
    studio.service();
    // Nothing pressed yet: the keys text asks for no wake-up of its own.
    assert_eq!(studio.control_extra(), None);

    // The push unparks the bound control thread, so its park returns at once (the
    // bound is only a hang guard): a loop parked with no timeout reads it.
    let now = clock.now();
    keyboard.push(TimedEvent {
        time: now,
        event: InputEvent::KeyDown {
            key: KeyCode(0x0E),
            mods: Modifiers::LEFT_CTRL,
            base: Some('k'),
        },
    });
    let parked = std::time::Instant::now();
    std::thread::park_timeout(Duration::from_secs(5));
    assert!(
        parked.elapsed() < Duration::from_secs(5),
        "the push woke the loop"
    );
    studio.service();
    // Shown: the worker wants the loop back at the 10 s stuck limit at most.
    let due = studio.control_extra().expect("a shortcut on screen");
    assert!(due <= Duration::from_secs(10), "{due:?}");
    keyboard.push(TimedEvent {
        time: now,
        event: InputEvent::KeyUp { key: KeyCode(0x0E) },
    });
    studio.service();
    let due = studio
        .control_extra()
        .expect("still on screen for its hold");
    assert!(due <= Duration::from_millis(500), "{due:?}");

    let report = studio.stop_output(out).unwrap();
    assert!(report.shutdown_errors.is_empty(), "{report:?}");

    // Hidden: the subscription closes and the listener stops (P13).
    col.set_item_visible(item, false).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(!studio.keys_listening());
    assert!(!monitor.is_running());
    // Shown again: listening again.
    col.set_item_visible(item, true).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(studio.keys_listening());
    // Another kind: closed.
    let mut clock_kind = keys_settings();
    clock_kind.insert(keys::KIND.into(), SettingValue::Text("clock".into()));
    col.set_source_settings(shortcuts, clock_kind).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(!studio.keys_listening());
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

/// Without a monitor that offers keys (Linux), nothing opens and the studio runs.
#[test]
fn without_keys_on_the_system_nothing_listens() {
    let Some(gpu) = gpu() else { return };
    let mut r = rig();
    r.adapters
        .sources
        .register_text(Arc::new(FakeTextRenderer::new()));
    let (mut col, canvas) = scene();
    let (shortcuts, _) = col
        .add_source(
            "Shortcuts",
            NodeTypeId::new_static(types::TEXT_SOURCE),
            keys_settings(),
        )
        .unwrap();
    let live = col.canvases().next().unwrap().program.unwrap();
    col.add_item(
        live,
        ItemContent::Source(shortcuts),
        Layout::new([0.0, 0.0], [64.0, 24.0]),
        None,
    )
    .unwrap();
    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    assert!(!studio.keys_listening());
    studio.service();
    assert_eq!(studio.control_extra(), None);
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}
