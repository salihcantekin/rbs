//! Wake-ups of the supervisor thread (perf G-09, A-21): a measurement, not a check.
//! Run with `cargo test -p rbs-browser-runner --test wakeups -- --ignored --nocapture`
//! on Linux. Each case runs one helper alone and counts the context switches of the
//! `rbs-browser-supervisor` thread over two seconds.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use rbs_browser_ipc::Configure;
use rbs_browser_runner::{PageSound, Supervisor, spawn_helper};
use rbs_browser_shm::{OwnedSoundPacket, SlotLayout};

fn program() -> std::path::PathBuf {
    let mut path = std::env::current_exe().expect("test executable");
    path.pop();
    if path.file_name().is_some_and(|name| name == "deps") {
        path.pop();
    }
    path.push(format!(
        "rbs-browser-helper{}",
        std::env::consts::EXE_SUFFIX
    ));
    path
}

/// A sound sink whose blocks are due on a 10 ms grid, as the studio's feed with the
/// default audio graph (10 ms blocks).
struct Grid;

impl PageSound for Grid {
    fn observe(&mut self, _os_now: u64) {}
    fn packet(&mut self, packet: OwnedSoundPacket) -> Vec<f32> {
        packet.samples
    }
    fn pump(&mut self) {}
    fn next_due(&self) -> Option<Duration> {
        let block = 10_000_000u64;
        let now = rbs_browser_shm::os_monotonic_nanos();
        Some(Duration::from_nanos(block - now % block))
    }
}

fn supervisor_switches() -> Option<u64> {
    for task in std::fs::read_dir("/proc/self/task").ok()? {
        let path = task.ok()?.path();
        let comm = std::fs::read_to_string(path.join("comm")).unwrap_or_default();
        if comm.trim() != "rbs-browser-sup" {
            continue;
        }
        let status = std::fs::read_to_string(path.join("status")).ok()?;
        let count = |key: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(key))
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(0)
        };
        return Some(count("voluntary_ctxt_switches:") + count("nonvoluntary_ctxt_switches:"));
    }
    None
}

fn measure(name: &str, args: &[&str], fps: u32, sound: bool) {
    let config = Configure {
        url: "https://example.com/".into(),
        width: 64,
        height: 36,
        fps,
        transparent: false,
        frames: String::new(),
        sound: String::new(),
        sample_rate: if sound { 48_000 } else { 0 },
        popups: String::new(),
        page: rbs_browser_ipc::PageOptions::default(),
        gpu: None,
    };
    let child = spawn_helper(
        program().as_path(),
        args,
        &config,
        SlotLayout::Rgba8Straight,
    )
    .unwrap();
    let publish = |_: &mut Vec<u8>, _, _, _, _| {};
    let mut sup = if sound {
        Supervisor::start_with_sound(child, fps, publish, Box::new(Grid)).unwrap()
    } else {
        Supervisor::start(child, fps, publish).unwrap()
    };
    // Settle: the helper's start and first beat.
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let before = supervisor_switches().unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let after = supervisor_switches().unwrap();
    let secs = start.elapsed().as_secs_f64();
    assert!(!sup.exited(), "{name}: the helper exited");
    sup.stop();
    eprintln!(
        "{name:<34} {:>7.1} wake-ups/s",
        (after - before) as f64 / secs
    );
}

#[test]
#[ignore = "slow: a 15 s measurement of supervisor wake-ups"]
fn slow_supervisor_wake_ups() {
    measure("still page, 30 fps", &["--still"], 30, false);
    measure(
        "still page, 30 fps, no bell",
        &["--still", "--no-bell"],
        30,
        false,
    );
    measure("painting page, 30 fps", &["--hold"], 30, false);
    measure(
        "painting page, 30 fps, no bell",
        &["--hold", "--no-bell"],
        30,
        false,
    );
    measure(
        "painting page, 30 fps, sound",
        &["--hold", "--tone"],
        30,
        true,
    );
    measure(
        "painting page 30 fps sound no bell",
        &["--hold", "--tone", "--no-bell"],
        30,
        true,
    );
}
