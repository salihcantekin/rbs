use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rbs_core::time::TestClock;
use rbs_ingest::conformance::ItemChecker;
use rbs_ingest::{ConfigError, IngestMode, LossReason, RefusalReason, Secret};

use super::*;

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

struct Rig {
    fake: FakeIngest,
    control: FakeIngestControl,
    clock: Arc<TestClock>,
    rings: Arc<AtomicU32>,
}

impl Rig {
    fn new() -> Self {
        let fake = FakeIngest::new();
        let control = fake.control();
        Self {
            fake,
            control,
            clock: Arc::new(TestClock::new()),
            rings: Arc::new(AtomicU32::new(0)),
        }
    }

    fn config(&self, mode: IngestMode) -> IngestConfig {
        let rings = Arc::clone(&self.rings);
        let host = match mode {
            IngestMode::Caller => "relay.example",
            IngestMode::Listener => "",
        };
        IngestConfig::new(
            mode,
            host,
            9000,
            Arc::clone(&self.clock) as Arc<dyn Clock>,
            Arc::new(move || {
                rings.fetch_add(1, Ordering::Relaxed);
            }),
        )
    }

    fn session(&self, mode: IngestMode) -> Box<dyn IngestSession> {
        match self.fake.create(self.config(mode)) {
            Ok(session) => session,
            Err(e) => panic!("create failed: {e}"),
        }
    }

    fn at(&self, millis: u64) -> Timestamp {
        Timestamp::from_nanos(millis * 1_000_000)
    }
}

fn take(session: &mut Box<dyn IngestSession>) -> Vec<IngestItem> {
    let mut out = Vec::new();
    session.take(&mut out);
    out
}

#[test]
fn probe_declares_srt_and_mpegts() {
    let caps = FakeIngest::new().probe().unwrap_or_default();
    assert_eq!(
        caps.get(&caps::SCHEMES),
        Some(&CapabilityValue::Set(vec!["srt".to_owned()]))
    );
    assert_eq!(
        caps.get(&caps::CONTAINER),
        Some(&CapabilityValue::Set(vec!["container.mpegts".to_owned()]))
    );
}

#[test]
fn nothing_is_taken_before_start() {
    let rig = Rig::new();
    rig.control.state(IngestState::Listening);
    let mut session = rig.session(IngestMode::Listener);
    assert!(take(&mut session).is_empty());
    assert_eq!(rig.control.pump(), 0);
    assert!(session.start().is_ok());
    assert_eq!(
        take(&mut session),
        [IngestItem::State(IngestState::Listening)]
    );
}

#[test]
fn chunks_are_released_at_their_release_time_in_script_order() {
    let rig = Rig::new();
    let mut session = rig.session(IngestMode::Listener);
    assert!(session.start().is_ok());
    rig.control
        .state(IngestState::Listening)
        .state(IngestState::Connected)
        .chunk(Bytes::from_static(b"a"), rig.at(10))
        .chunk(Bytes::from_static(b"b"), rig.at(20))
        .state(IngestState::Lost(LossReason::PeerClosed));

    assert_eq!(rig.control.pump(), 2);
    assert_eq!(rig.rings.load(Ordering::Relaxed), 1);
    let mut checker = ItemChecker::new(IngestMode::Listener);
    let first = take(&mut session);
    assert_eq!(first.len(), 2);
    assert_eq!(checker.check_all(&first, rig.clock.now()), Ok(()));

    rig.clock.advance(ms(10));
    assert_eq!(rig.control.next_release(), Some(rig.at(10)));
    let second = take(&mut session);
    assert_eq!(rig.control.next_release(), Some(rig.at(20)));
    assert_eq!(
        second,
        [IngestItem::Chunk(IngestChunk::new(
            Bytes::from_static(b"a"),
            rig.at(10)
        ))]
    );
    assert_eq!(checker.check_all(&second, rig.clock.now()), Ok(()));

    // The state scripted after the second chunk waits for it.
    rig.clock.advance(ms(9));
    assert!(take(&mut session).is_empty());
    rig.clock.advance(ms(1));
    assert_eq!(rig.control.pump(), 2);
    let third = take(&mut session);
    assert_eq!(third.len(), 2);
    assert_eq!(checker.check_all(&third, rig.clock.now()), Ok(()));
    assert_eq!(rig.control.pending(), 0);
    assert_eq!(session.stats().bytes_released, 2);
    assert_eq!(session.stats().connections, 1);
}

#[test]
fn a_gap_is_marked_on_the_chunk_after_it() {
    let rig = Rig::new();
    let mut session = rig.session(IngestMode::Caller);
    assert!(session.start().is_ok());
    rig.control
        .state(IngestState::Connecting)
        .state(IngestState::Connected)
        .chunk_after_gap(Bytes::from_static(b"x"), rig.at(0));
    let items = take(&mut session);
    assert!(matches!(&items[2], IngestItem::Chunk(c) if c.after_gap));
}

#[test]
fn a_stream_is_cut_into_srt_payloads() {
    let rig = Rig::new();
    let mut session = rig.session(IngestMode::Listener);
    assert!(session.start().is_ok());
    rig.control
        .state(IngestState::Listening)
        .state(IngestState::Connected);
    let stream = vec![0x47; SRT_TS_PAYLOAD * 2 + 188];
    let last = rig.control.stream(&stream, rig.at(5), ms(2));
    assert_eq!(last, rig.at(9));
    rig.clock.advance(ms(9));
    let items = take(&mut session);
    let sizes: Vec<usize> = items
        .iter()
        .filter_map(|i| match i {
            IngestItem::Chunk(c) => Some(c.data.len()),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [SRT_TS_PAYLOAD, SRT_TS_PAYLOAD, 188]);
    let mut checker = ItemChecker::new(IngestMode::Listener);
    assert_eq!(checker.check_all(&items, rig.clock.now()), Ok(()));
}

#[test]
fn stop_drops_everything_and_nothing_follows() {
    let rig = Rig::new();
    let mut session = rig.session(IngestMode::Listener);
    assert!(session.start().is_ok());
    rig.control
        .state(IngestState::Listening)
        .chunk(Bytes::from_static(b"late"), rig.at(100));
    assert_eq!(rig.control.pump(), 1);
    session.stop();
    session.stop();
    assert_eq!(rig.control.stops(), 1);
    assert!(!rig.control.running());
    assert_eq!(rig.control.untaken(), 0);
    assert_eq!(rig.control.pending(), 0);
    rig.clock.advance(ms(200));
    assert!(take(&mut session).is_empty());
    assert_eq!(session.start(), Err(StartError::AlreadyStarted));
}

#[test]
fn drop_stops_the_session() {
    let rig = Rig::new();
    {
        let mut session = rig.session(IngestMode::Listener);
        assert!(session.start().is_ok());
        assert!(rig.control.running());
    }
    assert!(!rig.control.running());
    assert_eq!(rig.control.stops(), 1);
}

#[test]
fn a_restart_reaches_the_new_session_only() {
    let rig = Rig::new();
    let mut old = rig.session(IngestMode::Listener);
    assert!(old.start().is_ok());
    old.stop();
    let mut new = rig.session(IngestMode::Listener);
    assert!(new.start().is_ok());
    rig.control.state(IngestState::Listening);
    assert!(take(&mut old).is_empty());
    assert_eq!(take(&mut new).len(), 1);
    assert_eq!(rig.control.starts(), 2);
}

#[test]
fn items_scripted_before_start_wait_for_it() {
    let rig = Rig::new();
    rig.control
        .state(IngestState::Connecting)
        .state(IngestState::Refused(RefusalReason::Passphrase));
    let mut session = rig.session(IngestMode::Caller);
    assert!(session.start().is_ok());
    let items = take(&mut session);
    let mut checker = ItemChecker::new(IngestMode::Caller);
    assert_eq!(checker.check_all(&items, rig.clock.now()), Ok(()));
    assert_eq!(items.len(), 2);
}

#[test]
fn create_records_the_configuration_and_validates_it() {
    let rig = Rig::new();
    let mut config = rig
        .config(IngestMode::Caller)
        .with_passphrase(Secret::new("0123456789"));
    assert!(rig.fake.create(config.clone()).is_ok());
    // A caller with no host breaks the port's rules.
    config.host = String::new();
    assert_eq!(
        rig.fake.create(config).err(),
        Some(CreateError::InvalidConfig(ConfigError::MissingHost))
    );
    let configs = rig.control.configs();
    assert_eq!(configs.len(), 1);
    assert_eq!(
        configs[0].passphrase().map(Secret::expose),
        Some("0123456789")
    );
}

#[test]
fn create_and_start_failures_are_scripted_once() {
    let rig = Rig::new();
    rig.control
        .fail_next_create(CreateError::Unsupported { what: "key length" });
    assert!(rig.fake.create(rig.config(IngestMode::Listener)).is_err());
    let mut session = rig.session(IngestMode::Listener);
    rig.control.fail_next_start(StartError::Spawn);
    assert_eq!(session.start(), Err(StartError::Spawn));
    assert!(!rig.control.running());
}

#[test]
fn stats_are_scripted() {
    let rig = Rig::new();
    let session = rig.session(IngestMode::Listener);
    let mut stats = IngestStats::default();
    stats.rtt = Some(ms(42));
    stats.packets_lost = 3;
    rig.control.set_stats(stats);
    assert_eq!(session.stats().rtt, Some(ms(42)));
    assert_eq!(session.stats().packets_lost, 3);
}
