//! Pressed shortcuts for `keys` text sources (ADR-0266 decisions 4 and 5): the input
//! subscription opens while a visible `keys` item is on air and closes when none is;
//! its events become the text worker's [`PressedShortcut`].

use rbs_input::{
    EventMask, InputEvent, InputMonitor, InputReader, InputWake, KeyCode, Subscription,
};
use rbs_sources::text::KEYS_HOLD_MS;
use rbs_sources::text_live::{PressedShortcut, ShortcutStyle, format_shortcut};

use super::*;

/// Unparks the control loop when a shortcut arrives, so a key press reaches the
/// worker with no output running (the loop then parks with no timeout).
struct Wake(Arc<ControlWake>);

impl InputWake for Wake {
    fn wake(&self) {
        self.0.unpark();
    }
}

/// The keys subscription and what it shows. Installed and Standby: no subscription.
#[derive(Default)]
pub(super) struct KeysFeed {
    /// The process's input monitor, from the source types at the last reconcile.
    monitor: Option<InputMonitor>,
    /// How shortcuts are written (the composition root's choice, from the source
    /// types).
    style: ShortcutStyle,
    /// Open while a visible `keys` item is on air.
    open: Option<(Subscription, InputReader)>,
    /// The waker passed every time, so the monitor keeps one.
    waker: Option<Arc<dyn InputWake>>,
    /// The key of the shown shortcut, for its key-up.
    shown: Option<KeyCode>,
    /// The last subscribe failed (no keys on this system, permission): not asked
    /// again until the on-air set or the monitor changes.
    refused: Option<rbs_input::InputError>,
}

impl Studio {
    /// Whether the keys subscription is open (a visible `keys` item is on air).
    pub fn keys_listening(&self) -> bool {
        self.keys.open.is_some()
    }

    /// Why the keys subscription could not open, if it could not (no `input.keys` on
    /// this system, or the OS refused input monitoring).
    pub fn keys_refused(&self) -> Option<rbs_input::InputError> {
        self.keys.refused
    }

    /// Takes the input monitor of `sources` for the keys subscription.
    pub(super) fn set_keys_input(&mut self, sources: &SourceTypes) {
        self.keys.style = sources.shortcut_style();
        let monitor = sources.input().cloned();
        if monitor.is_none() {
            self.keys.open = None;
        }
        if monitor.is_some() != self.keys.monitor.is_some() {
            self.keys.refused = None;
        }
        self.keys.monitor = monitor;
    }

    /// Opens or closes the keys subscription for the on-air set (control thread).
    pub(super) fn sync_keys(&mut self) {
        let holds = self.hold_scenes.values().map(|h| h.scene());
        let wanted = rbs_sources::text::keys_on_air(&self.collection, holds);
        if !wanted {
            if self.keys.open.take().is_some() {
                self.keys.shown = None;
                self.text_live.keys = None;
            }
            self.keys.refused = None;
            return;
        }
        if self.keys.open.is_some() || self.keys.refused.is_some() {
            return;
        }
        let Some(monitor) = self.keys.monitor.as_ref() else {
            return;
        };
        let waker = self
            .keys
            .waker
            .get_or_insert_with(|| Arc::new(Wake(self.engine.control_wake())))
            .clone();
        match monitor.subscribe_waking(EventMask::KEYS, waker) {
            Ok(open) => {
                self.keys.open = Some(open);
                self.keys.shown = None;
                self.text_live.keys = None;
            }
            Err(e) => {
                rbs_core::info!(
                    rbs_core::log::Area::Studio,
                    "pressed shortcuts are not shown: the input monitor refused keys ({e})"
                );
                self.keys.refused = Some(e);
            }
        }
    }

    /// Reads the shortcuts that arrived and drops one that no longer shows anywhere.
    /// Never logs a key (ADR-0266 decision 6).
    pub(super) fn service_keys(&mut self) {
        let Some((_, reader)) = self.keys.open.as_mut() else {
            return;
        };
        while let Some(timed) = reader.next_event() {
            match timed.event {
                InputEvent::KeyDown { key, mods, base } => {
                    self.keys.shown = Some(key);
                    self.text_live.keys = Some(PressedShortcut {
                        text: format_shortcut(self.keys.style, key, mods, base),
                        down_at: timed.time,
                        released_at: None,
                    });
                }
                InputEvent::KeyUp { key } if self.keys.shown == Some(key) => {
                    if let Some(p) = self.text_live.keys.as_mut() {
                        p.released_at = Some(timed.time);
                    }
                }
                _ => {}
            }
        }
        let now = self.engine.clock().now();
        let longest = Duration::from_millis(u64::from(KEYS_HOLD_MS.2));
        if self
            .text_live
            .keys
            .as_ref()
            .is_some_and(|p| p.until(longest) <= now)
        {
            self.text_live.keys = None;
            self.keys.shown = None;
        }
    }
}
