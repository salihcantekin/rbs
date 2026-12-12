//! Fault injection: the disk fills while a recording runs (spec `recording.md`,
//! recording protection ADR-0090 for the planned stop before this happens). The
//! destination's transport takes a few chunks and then fails every write with "No space
//! left on device", as `rbs-transport-file` does on `ENOSPC`.
//!
//! What must hold: the recording output stops with that reason and nothing panics; the
//! studio, its picture and a live stream next to the recording go on; the failed
//! output stops cleanly with its reason in the report; and once space is back a new
//! recording starts and writes.
//!
//! Reference adapters on a `TestClock`, as in `outputs.rs`; tests wait for counts, never
//! for a duration (ADR-0032). Needs a GPU adapter (software is fine), skipped without one
//! unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::support::*;
use rbs_core::capability::CapabilitySet;
use rbs_core::media::{ContainerId, StreamDescriptor};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::TestClock;
use rbs_record::{OutputSettings, RecordSettings, Recording, Studio, StudioSettings};
use rbs_transport::{
    SendOutcome, Transport, TransportConfig, TransportError, TransportEvent, TransportFactory,
    TransportItem, TransportStats, caps as transport_caps,
};

/// What the file transport reports on `ENOSPC`.
const NO_SPACE: &str = "No space left on device (os error 28)";

/// Chunks written by every session, and the writes refused.
#[derive(Default)]
struct Disk {
    written: AtomicU64,
    refused: AtomicU64,
    finished: AtomicU64,
}

/// `disk://full-after/<n>`: takes `n` chunks, then fails every write.
struct FullDiskFactory(Arc<Disk>);

impl AdapterFactory for FullDiskFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new("org.rbs.test.full-disk")
    }
    fn display_name(&self) -> &str {
        "full disk"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new()
            .with(transport_caps::SCHEMES, set(&["disk"]))
            .with(
                transport_caps::INPUT,
                set(&[ContainerId::Matroska.transport_input()]),
            ))
    }
}

impl TransportFactory for FullDiskFactory {
    fn create(
        &self,
        config: &TransportConfig,
    ) -> Result<Box<dyn Transport>, rbs_transport::CreateError> {
        let room = config
            .url
            .strip_prefix("disk://full-after/")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| rbs_transport::CreateError::InvalidConfig("bad test url".into()))?;
        Ok(Box::new(FullDisk {
            disk: Arc::clone(&self.0),
            room,
            failed: false,
        }))
    }
}

struct FullDisk {
    disk: Arc<Disk>,
    room: u64,
    failed: bool,
}

impl Transport for FullDisk {
    fn start(&mut self, _: &[StreamDescriptor]) -> Result<(), TransportError> {
        Ok(())
    }
    fn send(&mut self, item: TransportItem<'_>) -> Result<SendOutcome, TransportError> {
        if !matches!(item, TransportItem::Chunk(_)) {
            return Err(TransportError::InvalidInput("chunks only".into()));
        }
        if self.room == 0 {
            self.failed = true;
            self.disk.refused.fetch_add(1, Ordering::Relaxed);
            return Err(TransportError::Io(NO_SPACE.into()));
        }
        self.room -= 1;
        self.disk.written.fetch_add(1, Ordering::Relaxed);
        Ok(SendOutcome::Queued)
    }
    fn poll_events(&mut self, _: &mut Vec<TransportEvent>) {}
    fn stats(&self) -> TransportStats {
        TransportStats::default()
    }
    fn finish(&mut self, _: Duration) -> Result<(), TransportError> {
        self.disk.finished.fetch_add(1, Ordering::Relaxed);
        if self.failed {
            Err(TransportError::Io(NO_SPACE.into()))
        } else {
            Ok(())
        }
    }
}

/// The reference rig plus the full disk.
fn rig_with_disk() -> (Rig, Arc<Disk>) {
    let mut r = rig();
    let disk = Arc::new(Disk::default());
    r.adapters
        .transports
        .register(Arc::new(FullDiskFactory(Arc::clone(&disk))))
        .unwrap();
    r.adapters.probe();
    (r, disk)
}

fn studio(r: &Rig) -> (Studio, TestClock) {
    let (col, canvas) = scene();
    let (engine, clock) = engine_at_start();
    let studio = Studio::start(
        engine,
        gpu().unwrap(),
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    (studio, clock)
}

#[test]
fn a_full_disk_stops_the_recording_and_the_stream_and_studio_go_on() {
    if gpu().is_none() {
        return;
    }
    let (r, disk) = rig_with_disk();
    let (mut studio, clock) = studio(&r);
    let rec = studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("disk://full-after/6", ContainerId::Matroska),
        )
        .unwrap();
    let live = studio
        .start_output(&r.adapters, &OutputSettings::packets("stream://live/app"))
        .unwrap();

    // The disk fills: the recording output reports why it stopped.
    let failed = run_until_failing(&mut studio, &clock, |s| s.output_failure(rec).is_some());
    assert!(failed, "no failure: {:?}", studio.output_progress(rec));
    let why = studio.output_failure(rec).unwrap();
    assert!(why.contains("No space left"), "{why}");
    assert_eq!(disk.written.load(Ordering::Relaxed), 6);
    assert!(disk.refused.load(Ordering::Relaxed) >= 1);
    assert_eq!(studio.failure(), None, "the studio itself did not fail");
    assert_eq!(studio.output_failure(live), None, "the stream did not fail");

    // The stream and the picture go on; the failed recording takes no more writes.
    let refused = disk.refused.load(Ordering::Relaxed);
    let before = r.stream_log.count(0);
    let reached = run_until_failing(&mut studio, &clock, |_| r.stream_log.count(0) >= before + 8);
    assert!(reached, "the stream stopped with the recording");
    assert_eq!(disk.written.load(Ordering::Relaxed), 6);
    assert!(
        disk.refused.load(Ordering::Relaxed) <= refused + 1,
        "the failed output kept writing"
    );

    // Stopping the failed output is clean and reports the reason once.
    let report = studio.stop_output(rec).unwrap();
    assert!(
        report
            .failure
            .as_deref()
            .is_some_and(|f| f.contains("No space left")),
        "{report:?}"
    );
    assert_eq!(studio.outputs(), [live]);
    assert_eq!(studio.failure(), None);

    // Space is back: a new recording starts and writes, next to the same stream.
    let again = studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://rec", ContainerId::Matroska),
        )
        .unwrap();
    let reached = run_until(&mut studio, &clock, |_| r.log.count(0) >= 8);
    assert!(reached, "{:?}", studio.output_progress(again));
    let report = studio.stop_output(again).unwrap();
    assert_eq!(report.failure, None, "{report:?}");
    let report = studio.stop_output(live).unwrap();
    assert_eq!(report.failure, None, "{report:?}");
}

#[test]
fn a_disk_full_before_the_first_write_refuses_the_start_without_a_panic() {
    let Some(gpu) = gpu() else { return };
    let (r, disk) = rig_with_disk();
    let (col, canvas) = scene();
    let (engine, _clock) = engine_at_start();
    let settings = RecordSettings::new(canvas, "disk://full-after/0", ContainerId::Matroska);
    // The header cannot be written, so the start fails as a whole with a typed error
    // that carries the disk's own reason, and nothing is left running.
    let Err(e) = Recording::start(engine, gpu, &col, &r.adapters, &settings) else {
        panic!("a recording started on a full disk");
    };
    assert!(e.to_string().contains("No space left"), "{e}");
    assert_eq!(disk.written.load(Ordering::Relaxed), 0);
    assert!(disk.refused.load(Ordering::Relaxed) >= 1);
}
