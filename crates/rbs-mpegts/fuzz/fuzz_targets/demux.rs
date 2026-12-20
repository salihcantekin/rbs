//! Arbitrary bytes into `Demuxer::feed` in chunks cut by the first input byte: never a
//! panic, every access unit within the cap.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rbs_mpegts::{Demuxer, Event, MAX_ACCESS_UNIT};

fuzz_target!(|data: &[u8]| {
    let Some((&cut, data)) = data.split_first() else {
        return;
    };
    let mut demuxer = Demuxer::new();
    for chunk in data.chunks(1 + usize::from(cut) * 7) {
        demuxer.feed(chunk);
        while let Some(event) = demuxer.poll() {
            if let Event::AccessUnit(unit) = event {
                assert!(unit.data.len() <= MAX_ACCESS_UNIT);
            }
        }
    }
    demuxer.flush();
    while demuxer.poll().is_some() {}
});
