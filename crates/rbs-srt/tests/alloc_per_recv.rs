//! Heap allocations on the SRT ingest receive path per packet in steady state
//! (ADR-0275 decision 12, hot-path rules): the receiver stores, releases and hands
//! each payload to the driver without allocating; the driver copies payloads into
//! one batch buffer and splits it into the owner's chunks by reference count. The
//! only allocations left are the batch buffer's: at most two per `BATCH_ROOM`
//! (64 packets of 1316 bytes) of released payload, when a full buffer is replaced
//! while the owner's chunks still hold it. One test in this binary: the counter is
//! global.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rbs_srt::bench::IngestBench;

struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards every call unchanged to the system allocator; only counts calls.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: same contract as the caller's, forwarded to `System`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `ptr` came from `System.alloc` with this `layout`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Packets per batch buffer (`driver::BATCH_ROOM` / 1316).
const PACKETS_PER_BUFFER: u64 = 64;

/// Feeds `warm_up` packets, then `measured` packets 1 ms apart (about 5 per 5 ms
/// publish, as a 10 Mbit/s stream); returns the allocations of the measured part.
fn allocations(encrypted: bool, hold: usize, warm_up: usize, measured: usize) -> u64 {
    let mut bench = IngestBench::new(encrypted, warm_up + measured, hold).unwrap();
    let spacing = Duration::from_millis(1);
    for _ in 0..warm_up {
        bench.step(spacing);
    }
    let before = ALLOCS.load(Ordering::Relaxed);
    let mut taken = 0;
    while bench.remaining() > 0 {
        taken += bench.step(spacing);
    }
    let allocs = ALLOCS.load(Ordering::Relaxed) - before;
    assert_eq!(taken, measured * 1316, "every payload reached the owner");
    allocs
}

#[test]
fn receive_path_allocates_at_most_two_per_batch_buffer() {
    let measured = 1_280;
    for encrypted in [false, true] {
        // An owner that drops each chunk once taken: the buffer is reclaimed in place.
        let allocs = allocations(encrypted, 0, 200, measured);
        assert_eq!(allocs, 0, "encrypted {encrypted}, prompt owner");
        // An owner that holds a whole buffer's chunks: each full buffer is replaced.
        let allocs = allocations(encrypted, 2 * PACKETS_PER_BUFFER as usize, 200, measured);
        let bound = 2 * (measured as u64).div_ceil(PACKETS_PER_BUFFER);
        assert!(
            allocs <= bound,
            "encrypted {encrypted}: {allocs} allocations for {measured} packets (bound {bound})"
        );
    }
}
