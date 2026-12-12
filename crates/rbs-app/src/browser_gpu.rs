//! Windows browser pages' shared textures after their last use (ADR-0157): the slots
//! themselves are `rbs_browser_frames::PageSlots` (ADR-0222 decision 7); this keeps them
//! in a grave that the control thread and a short-lived sweeper thread drain, so the
//! last Direct3D release is not on the render thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub use rbs_browser_frames::PageSlots;

use crate::page_grave::Grave;

fn grave() -> &'static Mutex<Grave<PageSlots>> {
    static GRAVE: OnceLock<Mutex<Grave<PageSlots>>> = OnceLock::new();
    GRAVE.get_or_init(|| Mutex::new(Grave::default()))
}

/// Drops pages no frame has referenced for [`crate::page_grave::HANDLE_HOLD`], so no
/// importer can still match their handle values (ADR-0157 decision 13). Control thread.
pub fn sweep() {
    lock_grave().sweep(Instant::now());
}

/// The grave, also after a panic while it was held: its list stays sound, and a
/// poisoned lock must not keep a page's textures and handles forever (round-5
/// review).
fn lock_grave() -> std::sync::MutexGuard<'static, Grave<PageSlots>> {
    grave()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// True while the sweeper thread runs.
static SWEEPING: AtomicBool = AtomicBool::new(false);

/// How often the sweeper looks at the grave.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

/// Keeps `slots` until every frame has released it and the handle hold has passed;
/// [`sweep`] drops it then, here and not on the render thread. A sweeper thread runs
/// only while the grave holds a page, so a page that falls back to shared memory, or
/// the last page of a removed source, is still released on time (P13, capture-port
/// invariant 8, round-4 review).
pub fn bury(slots: Arc<PageSlots>) {
    lock_grave().bury(slots, Instant::now());
    if !SWEEPING.swap(true, Ordering::AcqRel) {
        let spawned = std::thread::Builder::new()
            .name("rbs-browser-grave".into())
            .spawn(sweep_until_empty);
        if spawned.is_err() {
            // The next start or bury sweeps instead.
            SWEEPING.store(false, Ordering::Release);
        }
    }
}

fn sweep_until_empty() {
    rbs_crash::report_panics_on_this_thread();
    loop {
        #[allow(clippy::disallowed_methods)] // Its own thread, between sweeps.
        std::thread::sleep(SWEEP_EVERY);
        let mut grave = lock_grave();
        grave.sweep(Instant::now());
        if grave.is_empty() {
            // Under the lock: a page buried after this starts a new sweeper.
            SWEEPING.store(false, Ordering::Release);
            return;
        }
    }
}
