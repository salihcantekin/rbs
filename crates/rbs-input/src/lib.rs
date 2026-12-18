//! The input port of RBS: what the user does with the mouse anywhere on the desktop
//! (ADR-0165), and the shortcuts pressed on the keyboard (ADR-0266).
//!
//! Every OS input API is an adapter implementing [`InputBackend`]. The port owns the
//! shared [`InputMonitor`]: one OS listener per process, started by the first
//! [`InputMonitor::subscribe`] and stopped when the last [`Subscription`] is dropped.
//! Readers get events and the pointer history through an [`InputReader`], lock-free.
//! Contract: `docs/specs/input-port.md`.
//!
//! [`ForegroundWatch`] is a second, separate trait: which application is in the
//! foreground, for automation rules (ADR-0200 decision 7).
//!
//! This crate is a port: it depends only on `rbs-core` and never on an OS API or
//! adapter (principle P1).

#![forbid(unsafe_code)]

pub mod caps;
mod cursor;
mod error;
mod event;
mod foreground;
mod keys;
mod monitor;
mod ring;

pub use cursor::CursorShape;
pub use error::InputError;
pub use event::{
    Button, DesktopPoint, EventMask, InputEvent, Permission, PointerSample, TimedEvent,
};
pub use foreground::{ForegroundSink, ForegroundWatch, RunningApp, Watch, sorted_apps};
pub use keys::{
    KeyCode, KeyPress, KeyVerdict, Modifiers, ShortcutFilter, ShortcutPolicy, is_printable,
    is_shortcut,
};
pub use monitor::{
    InputBackend, InputMonitor, InputReader, InputSink, InputWake, MAX_SUBSCRIPTIONS, MAX_WAKERS,
    RunningInput, Subscription,
};
pub use ring::{EVENT_RING, POINTER_HISTORY};
