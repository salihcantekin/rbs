//! The hub's job results reach only the slot the job was taken from.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use super::*;
use rbs_graph::runtime::param::channel;

fn attach(hub: &mut SlideshowHub, id: SourceId) {
    let (tx, _rx) = channel(None);
    let shared = Arc::new(SlideshowShared::default());
    hub.attach(id, read_settings(&Settings::new()), (8, 4), shared, tx);
}

fn listed(left_out: usize) -> Done {
    Done::Listed(Ok(Listing {
        entries: Vec::new(),
        left_out,
    }))
}

#[test]
fn a_job_of_a_replaced_slot_is_not_applied_to_its_replacement() {
    let mut hub = SlideshowHub::new();
    let id = SourceId::from_raw(3);
    attach(&mut hub, id);
    let old = lock(&hub.state).slots[&id].generation;
    // The node is replaced while the thread works on the old slot's job.
    hub.detach(id);
    attach(&mut hub, id);
    let job = || Job::List(PathBuf::from("pictures"));
    deliver(&mut lock(&hub.state), id, old, job(), listed(1));
    assert!(lock(&hub.state).slots[&id].listing.is_none());
    // The replacement's own job still lands.
    let new = lock(&hub.state).slots[&id].generation;
    assert_ne!(new, old);
    deliver(&mut lock(&hub.state), id, new, job(), listed(2));
    assert_eq!(
        lock(&hub.state).slots[&id]
            .listing
            .as_ref()
            .map(|l| l.left_out),
        Some(2)
    );
}

#[test]
fn a_job_of_a_detached_slot_is_dropped() {
    let mut hub = SlideshowHub::new();
    let id = SourceId::from_raw(4);
    attach(&mut hub, id);
    let generation = lock(&hub.state).slots[&id].generation;
    hub.detach(id);
    let job = Job::List(PathBuf::from("pictures"));
    deliver(&mut lock(&hub.state), id, generation, job, listed(1));
    assert!(lock(&hub.state).slots.is_empty());
}
