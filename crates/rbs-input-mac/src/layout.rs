//! The keyboard layout cache of the key tap (ADR-0266 decision 3, "Layout reads stay
//! off the callback's slow paths").
//!
//! Text Input Sources must be read on the main thread, so the main queue reads the
//! current layout (`TISCopyCurrentKeyboardLayoutInputSource`, its `UCKeyTranslate`
//! data) when keys are first wanted and again on every
//! `kTISNotifySelectedKeyboardInputSourceChanged`, and hands it to the tap thread
//! through an atomic pointer swap. The tap only calls `UCKeyTranslate` on that cached
//! data. Until the first layout arrives the tap pushes nothing (fails closed). A
//! replaced layout is kept, never freed, until the adapter stops, because the tap may
//! still be reading it: at most one copy per layout change.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use dispatch2::DispatchQueue;

/// `kUCKeyActionDisplay`: the character a key shows, no dead-key state change.
const ACTION_DISPLAY: u16 = 3;
/// `kUCKeyTranslateNoDeadKeysMask`: a dead key gives its accent.
const NO_DEAD_KEYS: u32 = 1;
/// `CFNotificationSuspensionBehaviorDeliverImmediately`.
const DELIVER_IMMEDIATELY: isize = 4;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    static kTISNotifySelectedKeyboardInputSourceChanged: *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const c_void,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_key_state: *mut u32,
        max_length: usize,
        actual_length: *mut usize,
        chars: *mut u16,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFNotificationCenterGetDistributedCenter() -> *const c_void;
    fn CFNotificationCenterAddObserver(
        center: *const c_void,
        observer: *const c_void,
        callback: unsafe extern "C" fn(
            *const c_void,
            *mut c_void,
            *const c_void,
            *const c_void,
            *const c_void,
        ),
        name: *const c_void,
        object: *const c_void,
        behavior: isize,
    );
    fn CFNotificationCenterRemoveObserver(
        center: *const c_void,
        observer: *const c_void,
        name: *const c_void,
        object: *const c_void,
    );
}

/// One layout as read on the main thread.
struct Layout {
    /// The retained input source; it owns the layout data below.
    source: *const c_void,
    /// The `UCKeyboardLayout` bytes inside the source's `CFData`.
    data: *const u8,
    keyboard_type: u32,
}

impl Drop for Layout {
    fn drop(&mut self) {
        // SAFETY: `source` was returned retained by a Copy function and is released
        // once, here; `CFRelease` is thread-safe.
        unsafe { CFRelease(self.source) };
    }
}

/// The cache shared by the main thread (writer) and the tap thread (reader).
pub(crate) struct Layouts {
    current: AtomicPtr<Layout>,
    /// Replaced layouts, freed only when the cache drops (the adapter stopped).
    retired: Mutex<Vec<Layout>>,
    /// The main queue registered the change observer.
    watching: AtomicBool,
}

// SAFETY: the raw pointers are to Core Foundation objects that are immutable once
// read (layout data) and retained until the cache drops; `current` is swapped
// atomically, `retired` is behind a mutex, and nothing is freed while a reader can
// hold it (see the module docs).
unsafe impl Send for Layouts {}
// SAFETY: as for `Send`.
unsafe impl Sync for Layouts {}

impl Default for Layouts {
    fn default() -> Self {
        Self {
            current: AtomicPtr::new(ptr::null_mut()),
            retired: Mutex::new(Vec::new()),
            watching: AtomicBool::new(false),
        }
    }
}

impl Drop for Layouts {
    fn drop(&mut self) {
        let current = self.current.swap(ptr::null_mut(), Ordering::AcqRel);
        if !current.is_null() {
            // SAFETY: the pointer came from `Box::into_raw` in `refresh`, and no
            // reader is left (the cache drops only after the tap thread ended).
            drop(unsafe { Box::from_raw(current) });
        }
    }
}

impl Layouts {
    /// Starts the main-queue watch once: reads the current layout, then follows the
    /// system's input-source changes. Never waits.
    pub(crate) fn watch(self: &Arc<Self>) {
        if self.watching.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::clone(self);
        DispatchQueue::main().exec_async(move || {
            this.refresh();
            let observer = Arc::into_raw(Arc::clone(&this));
            // SAFETY: on the main thread. The observer pointer is a strong reference
            // the callback borrows; `unwatch` removes the observer before it releases
            // that reference, both on the main queue, so the callback never sees a
            // freed cache. The name is a constant CFString of the framework.
            unsafe {
                CFNotificationCenterAddObserver(
                    CFNotificationCenterGetDistributedCenter(),
                    observer.cast(),
                    on_change,
                    kTISNotifySelectedKeyboardInputSourceChanged,
                    ptr::null(),
                    DELIVER_IMMEDIATELY,
                );
            }
        });
    }

    /// Ends the watch started by [`Layouts::watch`], on the main queue after it, and
    /// frees the cached layouts there once no tap reads them. Never waits.
    pub(crate) fn unwatch(self: &Arc<Self>) {
        if !self.watching.load(Ordering::Acquire) {
            return;
        }
        let this = Arc::clone(self);
        DispatchQueue::main().exec_async(move || {
            let observer = Arc::as_ptr(&this);
            // SAFETY: on the main thread, after the block of `watch` (the main queue
            // is serial): removes the observer it added and releases the strong
            // reference it gave the center.
            unsafe {
                CFNotificationCenterRemoveObserver(
                    CFNotificationCenterGetDistributedCenter(),
                    observer.cast(),
                    kTISNotifySelectedKeyboardInputSourceChanged,
                    ptr::null(),
                );
                drop(Arc::from_raw(observer));
            }
        });
    }

    /// Reads the current layout and makes it the one the tap uses. Main thread only.
    fn refresh(&self) {
        // SAFETY: Text Input Source calls on the main thread; the source is returned
        // retained (+1) and owned by the `Layout` from here, the property is borrowed
        // from it and lives as long as the source.
        let layout = unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return;
            }
            let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            if data.is_null() {
                CFRelease(source);
                return;
            }
            Layout {
                source,
                data: CFDataGetBytePtr(data),
                keyboard_type: u32::from(LMGetKbdType()),
            }
        };
        let new = Box::into_raw(Box::new(layout));
        let old = self.current.swap(new, Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: from `Box::into_raw` above in an earlier call; kept (not freed)
            // because the tap may still read it.
            let old = unsafe { Box::from_raw(old) };
            self.retired
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(*old);
        }
    }

    /// Whether a layout is cached: until then the tap pushes nothing.
    pub(crate) fn ready(&self) -> bool {
        !self.current.load(Ordering::Acquire).is_null()
    }

    /// The character the cached layout shows for `code` without modifiers, on the
    /// tap thread. No allocation, lock or log: one `UCKeyTranslate` into a stack
    /// buffer.
    pub(crate) fn base(&self, code: u16) -> Option<char> {
        let layout = self.current.load(Ordering::Acquire);
        // SAFETY: a non-null pointer is a live `Layout`: replaced ones are kept
        // until the cache drops, which is after the tap thread ended.
        let layout = unsafe { layout.as_ref() }?;
        let mut dead = 0u32;
        let mut buffer = [0u16; 4];
        let mut length = 0usize;
        // SAFETY: the layout data is a `UCKeyboardLayout` owned by the retained source;
        // the out pointers are valid and the buffer holds `buffer.len()` units.
        let status = unsafe {
            UCKeyTranslate(
                layout.data.cast(),
                code,
                ACTION_DISPLAY,
                0,
                layout.keyboard_type,
                NO_DEAD_KEYS,
                &mut dead,
                buffer.len(),
                &mut length,
                buffer.as_mut_ptr(),
            )
        };
        if status != 0 || length == 0 {
            return None;
        }
        char::decode_utf16([buffer[0]]).next().and_then(Result::ok)
    }
}

/// The input-source change notification, on the main thread.
unsafe extern "C" fn on_change(
    _center: *const c_void,
    observer: *mut c_void,
    _name: *const c_void,
    _object: *const c_void,
    _info: *const c_void,
) {
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: `observer` is the strong reference `watch` gave the center, released
        // only after the observer is removed.
        let layouts = unsafe { &*observer.cast_const().cast::<Layouts>() };
        layouts.refresh();
    });
}
