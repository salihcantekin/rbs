//! What each RBS window needs from its own window events: tooltips that close when
//! Slint would not tell their control (ADR-0094), and on Windows a window that stays
//! drawn while Slint builds a native context menu (`win::redraw`).
//!
//! ## Tooltips
//!
//! A tooltip is a layer of its window (`OverlayHost`), opened and closed by the pointer
//! entering and leaving its control. Some ways out never reach the control, and the
//! tooltip stayed on screen:
//!
//! - another window opens over the pointer or takes the focus: the old window may
//!   never hear the pointer leave;
//! - the control goes away under the pointer (a page change, a list rebuilt);
//! - the pointer moves onto a control without a tooltip.
//!
//! Each window therefore reports to its own `Overlays`: its activation (losing it
//! closes the tooltip, and an inactive window shows none, as the system tooltips of
//! Windows and macOS do), where the pointer moves (`pointer-at` closes the tooltip off
//! its control), and a press, a scroll or the pointer leaving the window (closes it).
//!
//! The activation is Slint's own window state, read through `i-slint-core` at the exact
//! version `slint` is pinned to, and watched with a change tracker: nothing runs until
//! it changes (P13). The pointer events come from winit before Slint handles them; with
//! no tooltip open, `pointer-at` returns at once.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use i_slint_core::properties::ChangeTracker;
use i_slint_core::window::WindowInner;
use rbs_app_ui::Overlays;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, ModifiersState};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Global};

/// One watched window: its tracker lives while the window does.
struct Watch {
    alive: Box<dyn Fn() -> bool>,
    _tracker: ChangeTracker,
}

/// Decides a key press seen by any RBS window: `(text, ctrl, alt, shift, meta)` as the
/// window's own shortcut scope reads them (`ctrl` is Command on macOS); `true` takes it.
pub type KeyTaker = Rc<dyn Fn(&str, bool, bool, bool, bool) -> bool>;

thread_local! {
    static WATCHES: RefCell<Vec<Watch>> = const { RefCell::new(Vec::new()) };
    static KEY_TAKER: RefCell<Option<KeyTaker>> = const { RefCell::new(None) };
    static MODIFIERS: Cell<ModifiersState> = const { Cell::new(ModifiersState::empty()) };
    static PAGE_KEYS: Cell<bool> = const { Cell::new(false) };
}

/// A browser panel's page has the keyboard (ADR-0278 decision 10): no chord is taken
/// for the window then, so it reaches the page.
pub fn set_page_keys(on: bool) {
    PAGE_KEYS.set(on);
}

/// Sets who may take a chord from every RBS window before its own shortcut scope sees
/// it, so a chord that must work wherever the app is in front (the RBS menu's Ctrl or
/// Cmd+K) does not depend on which control of which window has the keyboard focus: a
/// popup that closed, or a window that opened and closed, leaves none.
pub fn set_key_taker(taker: KeyTaker) {
    KEY_TAKER.with(|t| *t.borrow_mut() = Some(taker));
}

/// A key press as the shortcut scope reads it: the key's text and `(ctrl, alt, shift,
/// meta)`, with Command as `ctrl` on macOS (`mac`). `None` for a key without text.
pub fn chord_of(key: &Key, m: ModifiersState, mac: bool) -> Option<(String, [bool; 4])> {
    let Key::Character(text) = key else {
        return None;
    };
    let (ctrl, meta) = if mac {
        (m.super_key(), m.control_key())
    } else {
        (m.control_key(), m.super_key())
    };
    Some((
        text.to_lowercase(),
        [ctrl, m.alt_key(), m.shift_key(), meta],
    ))
}

/// Offers a window event to the key taker; `true` when it took the press.
fn offer_key(event: &WindowEvent) -> bool {
    match event {
        WindowEvent::ModifiersChanged(m) => MODIFIERS.set(m.state()),
        WindowEvent::KeyboardInput { event, .. }
            if event.state == ElementState::Pressed && !event.repeat =>
        {
            let mac = std::env::consts::OS == "macos";
            let Some((text, [ctrl, alt, shift, meta])) =
                chord_of(&event.logical_key, MODIFIERS.get(), mac)
            else {
                return false;
            };
            // Only chords with a modifier: plain typing never comes here. A page with
            // the keyboard takes every chord itself.
            if !(ctrl || meta) || PAGE_KEYS.get() {
                return false;
            }
            let taker = KEY_TAKER.with(|t| t.borrow().clone());
            return taker.is_some_and(|t| t(&text, ctrl, alt, shift, meta));
        }
        _ => {}
    }
    false
}

/// Makes `component`'s tooltips close when Slint would not tell their control, and on
/// Windows keeps its window drawn while a native menu is built. Call once per window,
/// on the UI thread, right after the window is made. Watches of windows dropped since
/// are cleared here.
pub fn install<C>(component: &C)
where
    C: ComponentHandle + 'static,
    for<'a> Overlays<'a>: Global<'a, C>,
{
    install_with(component, |_, _| EventResult::Propagate);
}

/// [`install`], with `extra` seeing each window event first; its result is the event's
/// (the main window's frame takes presses in the title bar's flexible space, ADR-0180).
pub fn install_with<C, F>(component: &C, mut extra: F)
where
    C: ComponentHandle + 'static,
    for<'a> Overlays<'a>: Global<'a, C>,
    F: FnMut(&slint::Window, &WindowEvent) -> EventResult + 'static,
{
    follow_activation(component);
    let weak = component.as_weak();
    #[cfg(windows)]
    let mut subclassed = false;
    component
        .window()
        .on_winit_window_event(move |window, event| {
            // The Win32 window exists once it sends events; its handle is read on the
            // next turn, outside Slint's event handling. Again on each activation, in
            // case the window was made again (subclassing twice only replaces it).
            #[cfg(windows)]
            if !subclassed || matches!(event, WindowEvent::Focused(true)) {
                subclassed = true;
                keep_visible_soon(weak.clone());
            }
            let close = match event {
                WindowEvent::CursorMoved { position, .. } => {
                    let scale = f64::from(window.scale_factor());
                    if let Some(c) = weak.upgrade() {
                        c.global::<Overlays>().invoke_pointer_at(
                            (position.x / scale) as f32,
                            (position.y / scale) as f32,
                        );
                    }
                    false
                }
                WindowEvent::CursorLeft { .. } | WindowEvent::MouseWheel { .. } => true,
                WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
                _ => false,
            };
            if close && let Some(c) = weak.upgrade() {
                c.global::<Overlays>().invoke_tip_close();
            }
            if offer_key(event) {
                return EventResult::PreventDefault;
            }
            extra(window, event)
        });
}

/// Reports `component`'s window activation to its `Overlays` whenever it changes.
pub fn follow_activation<C>(component: &C)
where
    C: ComponentHandle + 'static,
    for<'a> Overlays<'a>: Global<'a, C>,
{
    let tracker = ChangeTracker::default();
    tracker.init(
        component.as_weak(),
        |weak| {
            weak.upgrade()
                .is_some_and(|c| WindowInner::from_pub(c.window()).active())
        },
        |weak, active| {
            if let Some(c) = weak.upgrade() {
                c.global::<Overlays>().invoke_window_activation(*active);
            }
        },
    );
    let weak = component.as_weak();
    WATCHES.with(|watches| {
        let mut watches = watches.borrow_mut();
        watches.retain(|w| (w.alive)());
        watches.push(Watch {
            alive: Box::new(move || weak.upgrade().is_some()),
            _tracker: tracker,
        });
    });
}

/// Subclasses `component`'s Win32 window (see `win::redraw`) on the next event loop
/// turn.
#[cfg(windows)]
fn keep_visible_soon<C: ComponentHandle + 'static>(weak: slint::Weak<C>) {
    // `entry::single_shot` lives in the binary, not this library; the body runs under
    // the same panic boundary through `rbs_crash::contain` (ADR-0055 decision 2).
    #[allow(clippy::disallowed_methods)]
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        let _ = rbs_crash::contain(|| {
            use raw_window_handle::HasWindowHandle;
            let Some(c) = weak.upgrade() else {
                return;
            };
            let handle = c.window().window_handle();
            let Ok(handle) = handle.window_handle() else {
                return;
            };
            let _ = crate::shell::current().keep_visible(handle);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::winit_030::winit::keyboard::SmolStr;

    fn k(c: &str) -> Key {
        Key::Character(SmolStr::new(c))
    }

    #[test]
    fn the_menu_chord_reads_the_same_as_the_shortcut_scope_does() {
        // Ctrl+K on Windows and Linux, Command+K on macOS: `ctrl` for the scope.
        assert_eq!(
            chord_of(&k("K"), ModifiersState::CONTROL, false),
            Some(("k".into(), [true, false, false, false]))
        );
        assert_eq!(
            chord_of(&k("k"), ModifiersState::SUPER, true),
            Some(("k".into(), [true, false, false, false]))
        );
        // Control on macOS is the scope's `meta`; a named key has no chord here.
        assert_eq!(
            chord_of(&k("k"), ModifiersState::CONTROL, true),
            Some(("k".into(), [false, false, false, true]))
        );
        assert_eq!(
            chord_of(
                &Key::Named(slint::winit_030::winit::keyboard::NamedKey::F10),
                ModifiersState::empty(),
                false
            ),
            None
        );
    }

    #[test]
    fn a_taken_chord_needs_no_focused_control() {
        // The taker sees the press whichever window and control has the focus: it is
        // offered from the window event itself.
        set_key_taker(Rc::new(|text, ctrl, _, _, _| text == "k" && ctrl));
        MODIFIERS.set(ModifiersState::CONTROL);
        let taker = KEY_TAKER.with(|t| t.borrow().clone()).unwrap();
        assert!(taker("k", true, false, false, false));
        assert!(!taker("j", true, false, false, false));
        MODIFIERS.set(ModifiersState::empty());
    }
}
