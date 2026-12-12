//! Waiting for a condition that another thread makes true (ADR-0032).
//!
//! A test never sleeps for timing: it waits for the state it needs (a counter, a tick
//! index, a flag) and yields between looks. The real-time limit is only a hang guard,
//! far above what the condition needs, so a slow machine never fails a correct test.

use std::time::{Duration, Instant};

/// A hang guard for conditions that hold within milliseconds on any machine.
pub const HANG_GUARD: Duration = Duration::from_secs(10);

/// Yields until `cond` holds or `limit` of real time passed, and returns whether it
/// held. For a test that reports the failure itself.
pub fn eventually(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if cond() {
            return true;
        }
        std::thread::yield_now();
    }
    cond()
}

/// Yields until `cond` holds; panics naming `what` when `limit` of real time passed
/// first (a hang guard, never a timing).
#[track_caller]
pub fn wait_until(what: &str, limit: Duration, cond: impl FnMut() -> bool) {
    if !eventually(limit, cond) {
        panic!("hang guard: timed out after {limit:?} waiting for {what}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_condition_set_by_another_thread_is_seen() {
        let flag = Arc::new(AtomicBool::new(false));
        let setter = Arc::clone(&flag);
        let thread = std::thread::spawn(move || setter.store(true, Ordering::SeqCst));
        wait_until("the flag", HANG_GUARD, || flag.load(Ordering::SeqCst));
        thread.join().ok();
    }

    #[test]
    fn a_condition_that_never_holds_ends_at_the_limit() {
        assert!(!eventually(Duration::ZERO, || false));
        assert!(
            eventually(Duration::ZERO, || true),
            "checked once more at the end"
        );
    }

    #[test]
    #[should_panic(expected = "waiting for nothing")]
    fn wait_until_names_what_it_waited_for() {
        wait_until("nothing", Duration::ZERO, || false);
    }
}
