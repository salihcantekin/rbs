//! The render thread's side of the guest picture hand-off neither allocates nor frees
//! (`hot-paths.md`, P6): `take_due` and `give_back` move pictures between slots, and
//! the pictures' bytes are freed by the worker's next `publish`. Only this thread's
//! allocations and frees are counted.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use rbs_core::media::{
    Bytes, ColorSpace, PixelFormat, PlaneLayout, Size, SystemFrame, VideoFormat, VideoFrame,
};
use rbs_core::time::Timestamp;
use rbs_sources::guest::GuestPictures;

struct Counting;

thread_local! {
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

fn calls() -> u64 {
    CALLS.with(Cell::get)
}

// SAFETY: forwards every call unchanged to the system allocator; only counts calls.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: same contract as the caller's, forwarded to `System`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = CALLS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: `ptr` came from `System.alloc` with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn frame(at_ms: u64) -> VideoFrame {
    let format = VideoFormat::new(Size::new(2, 2), PixelFormat::Rgba8, ColorSpace::SRGB);
    let planes = [PlaneLayout {
        offset: 0,
        stride: 8,
    }];
    let f = SystemFrame::new(format, Bytes::from(vec![0u8; 16]), &planes).unwrap();
    VideoFrame::system(Timestamp::from_nanos(at_ms * 1_000_000), f, None)
}

#[test]
fn take_due_and_give_back_neither_allocate_nor_free() {
    let q = GuestPictures::new();
    let now = Timestamp::from_nanos(1_000 * 1_000_000);
    for round in 0..50 {
        // Worker side: three pictures, two of them due.
        let pictures = [frame(round * 3), frame(round * 3 + 1), frame(2_000)];
        for p in pictures {
            q.publish(p);
        }
        let before = calls();
        // Render side: the idle path, the newest due picture (the older one goes to
        // a return slot), and giving it back.
        let taken = q.take_due(now).unwrap();
        assert!(q.take_due(now).is_none(), "only the future picture waits");
        q.give_back(taken).unwrap();
        assert_eq!(
            calls(),
            before,
            "round {round}: the render side allocated or freed"
        );
        q.clear();
    }
}
