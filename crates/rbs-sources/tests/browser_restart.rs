//! A browser page whose helper exits starts again on the ADR-0024 back-off, with no
//! node failure to drive it (the studio's control tick calls these methods).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use rbs_browser_ipc::Configure;
use rbs_core::time::Timestamp;
use rbs_scene::model::SourceId;
use rbs_sources::{
    BrowserBudget, BrowserClaim, BrowserSession, BrowserSettings, BrowserSourceNode, BrowserTree,
    RestartStep, ShowClass,
};

/// Sessions that end when the test sets `kill`.
struct Tree {
    starts: AtomicU32,
    kill: Arc<AtomicBool>,
}

struct Session {
    kill: Arc<AtomicBool>,
}

impl BrowserSession for Session {
    fn poll(&mut self) -> Option<i32> {
        self.kill.load(Ordering::Acquire).then_some(6)
    }
    fn stop(&mut self) {}
}

impl BrowserTree for Tree {
    fn start(
        &self,
        _config: &Configure,
        _sink: Arc<rbs_sources::BrowserFrameSink>,
        _sound: Option<Arc<rbs_sources::BrowserSound>>,
    ) -> Result<Box<dyn BrowserSession>, String> {
        self.starts.fetch_add(1, Ordering::Relaxed);
        // A new tree is alive again.
        self.kill.store(false, Ordering::Release);
        Ok(Box::new(Session {
            kill: Arc::clone(&self.kill),
        }))
    }
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

#[test]
fn an_exited_page_starts_again_after_the_back_off_and_the_back_off_grows() {
    let budget = BrowserBudget::shared();
    let source = SourceId::from_raw(9);
    let claim = [BrowserClaim {
        source,
        class: ShowClass::Program,
    }];
    budget.grant(&claim);
    let tree = Arc::new(Tree {
        starts: AtomicU32::new(0),
        kill: Arc::new(AtomicBool::new(false)),
    });
    let node = BrowserSourceNode::new(
        BrowserSettings::page("https://example.com/"),
        Arc::clone(&budget),
        source,
        Some(Arc::clone(&tree) as Arc<dyn BrowserTree>),
    );
    let control = node.control();
    control.start().unwrap();
    assert_eq!(tree.starts.load(Ordering::Relaxed), 1);
    assert_eq!(control.restart_step(at(0)), RestartStep::Wait);
    assert!(!control.restarting());

    // The helper dies: the tick notes it and waits 500 ms (first attempt).
    tree.kill.store(true, Ordering::Release);
    control.control_tick();
    assert!(!control.helper_running());
    assert_eq!(control.restart_step(at(1_000)), RestartStep::Wait);
    assert!(control.restarting(), "the source says it will run again");
    assert_eq!(control.restart_step(at(1_499)), RestartStep::Wait);
    assert_eq!(control.restart_step(at(1_500)), RestartStep::Start);

    // The studio grants slots again (an exit released the slot), then starts.
    assert!(!budget.holds(source));
    budget.grant(&claim);
    let result = control.start();
    control.restart_done(at(1_500), &result);
    assert!(result.is_ok());
    assert_eq!(tree.starts.load(Ordering::Relaxed), 2);
    assert!(!control.restarting());

    // A second exit soon after waits twice as long (1 s).
    tree.kill.store(true, Ordering::Release);
    control.control_tick();
    assert_eq!(control.restart_step(at(2_000)), RestartStep::Wait);
    assert_eq!(control.restart_step(at(2_999)), RestartStep::Wait);
    assert_eq!(control.restart_step(at(3_000)), RestartStep::Start);
    budget.grant(&claim);
    let result = control.start();
    control.restart_done(at(3_000), &result);
    assert_eq!(tree.starts.load(Ordering::Relaxed), 3);

    // A helper that ran long enough clears the back-off: the next exit waits 500 ms.
    assert_eq!(control.restart_step(at(14_000)), RestartStep::Wait);
    tree.kill.store(true, Ordering::Release);
    control.control_tick();
    let later = 14_000 + Duration::from_secs(1).as_millis() as u64;
    assert_eq!(control.restart_step(at(later)), RestartStep::Wait);
    assert_eq!(control.restart_step(at(later + 500)), RestartStep::Start);
}

#[test]
fn a_page_nothing_shows_is_not_restarted() {
    let budget = BrowserBudget::shared();
    let source = SourceId::from_raw(10);
    budget.grant(&[BrowserClaim {
        source,
        class: ShowClass::Program,
    }]);
    let tree = Arc::new(Tree {
        starts: AtomicU32::new(0),
        kill: Arc::new(AtomicBool::new(false)),
    });
    let node = BrowserSourceNode::new(
        BrowserSettings::page("https://example.com/"),
        Arc::clone(&budget),
        source,
        Some(Arc::clone(&tree) as Arc<dyn BrowserTree>),
    );
    let control = node.control();
    control.start().unwrap();
    control.set_shown(false);
    tree.kill.store(true, Ordering::Release);
    control.control_tick();
    assert_eq!(control.restart_step(at(0)), RestartStep::Wait);
    assert_eq!(control.restart_step(at(5_000)), RestartStep::Wait);
    assert!(
        !control.restarting(),
        "its node starts it when a scene shows it"
    );
}
