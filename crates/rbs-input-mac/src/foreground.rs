//! The foreground watch on macOS (ADR-0200 decision 7, `docs/specs/input-port.md`,
//! "Foreground watch"): an observer of `NSWorkspaceDidActivateApplicationNotification`
//! on the workspace's notification center. AppKit posts it on the main thread, which
//! the app's own event loop already runs: no thread, timer or polling is added. The
//! observer is added and removed on the main queue too, so `start` never blocks.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace, NSWorkspaceApplicationKey,
    NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::NSNotification;
use rbs_input::{ForegroundSink, ForegroundWatch, InputError, RunningApp, Watch};

/// Adapter name reported by [`ForegroundWatch::name`].
pub const FOREGROUND_NAME: &str = "ns-workspace";

/// Foreground changes from `NSWorkspace`. Needs a process whose main thread runs
/// AppKit's event loop (the app); a process without one (`rbs-cli`) gets no reports,
/// so it should not offer the watch.
#[derive(Debug, Default)]
pub struct MacForeground;

impl MacForeground {
    /// The adapter. Constructing it registers nothing.
    pub fn new() -> Self {
        Self
    }
}

/// The observer token. Only touched on the main thread.
struct Observer(Retained<ProtocolObject<dyn NSObjectProtocol>>);

// SAFETY: the token is an opaque object only passed back to `removeObserver:`, on the
// main thread.
unsafe impl Send for Observer {}

/// What the control thread and the main thread share.
struct Shared {
    /// The watch was dropped: the block reports nothing more.
    stopped: AtomicBool,
    /// The sink, taken by the watch's drop on the dropping thread: no queued closure
    /// owns it, so it is gone when `drop` returns even if the main queue never runs.
    sink: Mutex<Option<ForegroundSink>>,
    /// The observer token, once the main thread registered it.
    token: Mutex<Option<Observer>>,
}

impl ForegroundWatch for MacForeground {
    fn name(&self) -> &'static str {
        FOREGROUND_NAME
    }

    /// Never blocks: registering an observer from another thread was measured at
    /// 2.5-6 s on macOS 26 (M4 Pro, a test process), so the main queue registers it,
    /// in the order of the starts and stops queued there.
    fn start(&self, sink: ForegroundSink) -> Result<Watch, InputError> {
        let shared = Arc::new(Shared {
            stopped: AtomicBool::new(false),
            sink: Mutex::new(Some(sink)),
            token: Mutex::new(None),
        });
        let on_main = Arc::clone(&shared);
        DispatchQueue::main().exec_async(move || register(on_main));
        Ok(Watch::new(move || {
            shared.stopped.store(true, Ordering::Release);
            // Waits at most for a report already running on the main thread.
            let sink = shared
                .sink
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            drop(sink);
            DispatchQueue::main().exec_async(move || {
                let token = shared
                    .token
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some(token) = token {
                    let center = NSWorkspace::sharedWorkspace().notificationCenter();
                    // SAFETY: removes the token `addObserverForName` returned.
                    unsafe { center.removeObserver(token.0.as_ref()) };
                }
            });
        }))
    }

    /// The running apps that have a Dock icon (`NSApplicationActivationPolicyRegular`)
    /// and a bundle id, by name. `runningApplications` is read on the calling thread:
    /// 7 ms for 60 processes from a test thread (macOS 26, M4 Pro); the app's main run
    /// loop keeps the list current. In its own autorelease pool: the calling thread
    /// (the host's control thread) lives as long as the app.
    fn running_apps(&self) -> Result<Vec<RunningApp>, InputError> {
        let out = objc2::rc::autoreleasepool(|_| list_apps());
        Ok(rbs_input::sorted_apps(out))
    }
}

/// The regular apps with a bundle id, RBS left out.
fn list_apps() -> Vec<RunningApp> {
    let own = std::process::id();
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    let mut out = Vec::new();
    for i in 0..apps.count() {
        let app = apps.objectAtIndex(i);
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular
            || u32::try_from(app.processIdentifier()).is_ok_and(|pid| pid == own)
        {
            continue;
        }
        let Some(id) = app.bundleIdentifier() else {
            continue;
        };
        let id = id.to_string();
        let name = app
            .localizedName()
            .map(|n| n.to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push(RunningApp { id, name });
    }
    out
}

/// Adds the observer (main thread).
fn register(shared: Arc<Shared>) {
    if shared.stopped.load(Ordering::Acquire) {
        return;
    }
    let own = std::process::id();
    let in_block = Arc::clone(&shared);
    let block = RcBlock::new(move |note: NonNull<NSNotification>| {
        if in_block.stopped.load(Ordering::Acquire) {
            return;
        }
        // Never unwind into AppKit.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: AppKit passes a valid notification for the block's call.
            let note = unsafe { note.as_ref() };
            let sink = in_block.sink.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(sink) = sink.as_ref() {
                report(note, own, sink);
            }
        }));
    });
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: the block reads the shared sink under its lock; with no queue it runs on
    // the posting thread (AppKit's main thread). The center copies the block.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidActivateApplicationNotification),
            None,
            None,
            &block,
        )
    };
    *shared.token.lock().unwrap_or_else(PoisonError::into_inner) = Some(Observer(token));
}

/// Reads the activated app from the notification and reports it, unless it is RBS.
fn report(note: &NSNotification, own: u32, sink: &ForegroundSink) {
    let app = note.userInfo().and_then(|info| {
        // SAFETY: `NSWorkspaceApplicationKey` is an immutable static string.
        let key = unsafe { NSWorkspaceApplicationKey };
        info.objectForKey(key)
            .and_then(|o| o.downcast::<NSRunningApplication>().ok())
    });
    let Some(app) = app else {
        sink(None);
        return;
    };
    if u32::try_from(app.processIdentifier()).is_ok_and(|pid| pid == own) {
        return;
    }
    match app.bundleIdentifier() {
        Some(id) => sink(Some(&id.to_string())),
        None => sink(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `start` and `drop` never block the control thread: a test process does not
    /// run the main queue, so neither the registration nor a report happens here
    /// (delivery is checked in the app).
    #[test]
    fn start_and_stop_never_block() {
        let t = std::time::Instant::now();
        let alive = Arc::new(());
        let held = Arc::clone(&alive);
        let watch = MacForeground::new().start(Box::new(move |_| {
            let _ = &held;
        }));
        assert!(watch.is_ok());
        drop(watch);
        // The sink (and what it holds, a channel sender in the host) is gone at once,
        // though the main queue never ran.
        assert_eq!(Arc::strong_count(&alive), 1);
        // A hang guard, not a timing claim (ADR-0032).
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
    }

    /// The list is read on the calling thread and leaves RBS out; a test process may
    /// see no apps at all (a build machine), so only the shape is checked.
    #[test]
    fn running_apps_are_read_on_the_calling_thread() {
        let t = std::time::Instant::now();
        let apps = MacForeground::new().running_apps();
        let Ok(apps) = apps else {
            panic!("the list is read")
        };
        assert!(apps.iter().all(|a| !a.id.is_empty()));
        // A hang guard, not a timing claim (ADR-0032).
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
    }
}
