//! This process's CPU time and peak memory, for benches and the `*_cost` examples
//! (feature `bench`). A platform without a reading gives zero, which the printed
//! results show plainly.

use std::time::Duration;

/// CPU time (user plus system) this process has used so far; zero without a reading.
pub fn cpu_time() -> Duration {
    rbs_system_probe::process_cpu_time().unwrap_or(Duration::ZERO)
}

/// The most physical memory this process has held at once, in MiB; zero without a
/// reading.
pub fn peak_rss_mib() -> f64 {
    rbs_system_probe::peak_resident_memory().map_or(0.0, |bytes| bytes as f64 / (1024.0 * 1024.0))
}
