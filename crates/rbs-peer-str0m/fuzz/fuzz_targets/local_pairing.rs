//! Anyone on the local network can send a share discovery datagrams and pairing-run
//! bytes (ADR-0203 decision 1). None may panic, hang or allocate without bound, and a
//! run fed arbitrary bytes never yields an offer or an answer.

#![no_main]

use std::time::Instant;

use libfuzzer_sys::fuzz_target;
use rbs_peer_str0m::lan::discovery;
use rbs_peer_str0m::lan::pake::Run;

fuzz_target!(|data: &[u8]| {
    let _ = (discovery::is_query(data), discovery::read_answer(data));
    let now = Instant::now();
    let mut share = Run::share(123_456, [1; 8], b"offer".to_vec(), now);
    let mut host = Run::host(123_456, [1; 8], now);
    // In pieces, as a stream delivers them.
    for chunk in data.chunks(7) {
        let _ = share.receive(chunk, now);
        let _ = host.receive(chunk, now);
    }
    assert!(share.answer().is_none());
    assert!(host.offer().is_none());
});
