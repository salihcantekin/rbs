//! Free space, volume and available memory from the operating system, for recording
//! protection (ADR-0090 decision 11, spec `docs/specs/recording-protection.md`).
//! Adapter support: it only reads OS information and never changes OS state.
//!
//! Every call may block (a network drive can take seconds or hang), so callers run
//! them on a worker thread, never on a real-time or control thread. A platform without
//! a reading answers [`ProbeError::Unsupported`], never a guess.
//!
//! - Windows: `GetVolumePathNameW`, `GetDiskFreeSpaceExW`, `GlobalMemoryStatusEx`.
//! - The OS version (`os_version`): `uname` on Unix, unsupported on Windows.
//! - This process's CPU time and peak resident memory (`process_cpu_time`,
//!   `peak_resident_memory`), read by benches and cost examples: `getrusage` on Unix,
//!   `GetProcessTimes` and `GetProcessMemoryInfo` on Windows.
//! - Which app holds the OS privacy grants (`app_identity`, ADR-0141): the parent
//!   process chain from `proc_pidinfo` / `proc_pidpath` on macOS and `/proc` on Linux.
//! - Windows camera and microphone privacy switches (`privacy_consent`, ADR-0141):
//!   `RegGetValueW`.
//! - macOS and other Unix: `statvfs` and the folder's device id; available memory is
//!   `MemAvailable` from `/proc/meminfo` on Linux and unsupported on macOS (free pages
//!   alone understate what macOS can give back).

use std::path::Path;

pub mod app_identity;
pub mod privacy_consent;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

/// Why there is no reading.
#[derive(Debug)]
pub enum ProbeError {
    /// The call failed (the folder is missing, the drive is gone, access denied).
    Failed(std::io::Error),
    /// This platform has no such reading.
    Unsupported,
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(e) => write!(f, "{e}"),
            Self::Unsupported => f.write_str("not available on this platform"),
        }
    }
}

impl std::error::Error for ProbeError {}

/// A folder's volume and its free space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    /// Identifies the volume: folders with the same value share free space. Opaque.
    pub volume: u64,
    /// Bytes the current user can still write there.
    pub free_bytes: u64,
}

/// The volume of `folder` and the bytes the current user can still write there.
pub fn volume_space(folder: &Path) -> Result<Space, ProbeError> {
    #[cfg(unix)]
    {
        unix::volume_space(folder)
    }
    #[cfg(windows)]
    {
        windows::volume_space(folder)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = folder;
        Err(ProbeError::Unsupported)
    }
}

/// Physical memory available to programs without swapping, in bytes.
pub fn available_memory() -> Result<u64, ProbeError> {
    #[cfg(target_os = "linux")]
    {
        unix::available_memory()
    }
    #[cfg(windows)]
    {
        windows::available_memory()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        Err(ProbeError::Unsupported)
    }
}

/// The operating system's name, release and build, as one opaque string that changes
/// when the system is updated (ADR-0087 step D2: export measurements are dropped after
/// an update). Unix: `uname`. Windows: unsupported (the GPU driver's version, which
/// Windows reports, covers what changes there).
pub fn os_version() -> Result<String, ProbeError> {
    #[cfg(unix)]
    {
        unix::os_version()
    }
    #[cfg(not(unix))]
    {
        Err(ProbeError::Unsupported)
    }
}

/// The operating system's own release, for people and AI agents choosing settings
/// (`system.info`, ADR-0262): `10.0.26100` on Windows (registry
/// `CurrentMajorVersionNumber`.`CurrentMinorVersionNumber`.`CurrentBuildNumber`),
/// `15.2` on macOS (`kern.osproductversion`), the kernel release on Linux
/// (`uname().release`). Unlike [`os_version`] it is not a calibration key.
pub fn os_release() -> Result<String, ProbeError> {
    #[cfg(target_os = "macos")]
    {
        unix::sysctl_string(c"kern.osproductversion")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        unix::kernel_release()
    }
    #[cfg(windows)]
    {
        windows::os_release()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(ProbeError::Unsupported)
    }
}

/// The physical memory the OS reports, in bytes (`system.info`, ADR-0262):
/// `hw.memsize` on macOS, `MemTotal` from `/proc/meminfo` on Linux,
/// `GlobalMemoryStatusEx.ullTotalPhys` on Windows. On Windows and Linux this is a
/// little less than what is installed (firmware and integrated-GPU reservations).
pub fn total_memory() -> Result<u64, ProbeError> {
    #[cfg(target_os = "macos")]
    {
        unix::sysctl_u64(c"hw.memsize")
    }
    #[cfg(target_os = "linux")]
    {
        unix::total_memory()
    }
    #[cfg(windows)]
    {
        windows::total_memory()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        Err(ProbeError::Unsupported)
    }
}

/// CPU time (user plus system) this process has used so far.
pub fn process_cpu_time() -> Result<std::time::Duration, ProbeError> {
    #[cfg(unix)]
    {
        unix::process_cpu_time()
    }
    #[cfg(windows)]
    {
        windows::process_cpu_time()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(ProbeError::Unsupported)
    }
}

/// The most physical memory this process has held at once, in bytes (peak resident
/// set on Unix, peak working set on Windows).
pub fn peak_resident_memory() -> Result<u64, ProbeError> {
    #[cfg(unix)]
    {
        unix::peak_resident_memory()
    }
    #[cfg(windows)]
    {
        windows::peak_resident_memory()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(ProbeError::Unsupported)
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn the_temp_folder_has_a_volume_and_some_free_space() {
        let dir = std::env::temp_dir();
        let a = volume_space(&dir).unwrap();
        let b = volume_space(&dir).unwrap();
        assert_eq!(a.volume, b.volume, "stable for one folder");
        assert!(a.free_bytes > 0);
    }

    #[test]
    fn this_computer_reports_its_memory_and_release() {
        // Every platform RBS builds for reads both (ADR-0262).
        let total = total_memory().unwrap();
        assert!(total > 0);
        if let Ok(free) = available_memory() {
            assert!(free <= total, "available {free} within total {total}");
        }
        let release = os_release().unwrap();
        assert!(!release.is_empty());
        assert!(
            !release.contains(' '),
            "one release, not the uname line: {release}"
        );
    }

    #[test]
    fn a_missing_folder_fails_instead_of_guessing() {
        let missing = std::env::temp_dir().join("rbs-system-probe-no-such-folder-7c1f");
        assert!(matches!(volume_space(&missing), Err(ProbeError::Failed(_))));
    }

    #[test]
    fn cpu_time_grows_and_peak_memory_is_held() {
        let before = process_cpu_time().unwrap();
        let mut x = 0u64;
        for i in 0..200_000u64 {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(i));
        }
        let after = process_cpu_time().unwrap();
        assert!(after >= before, "CPU time never goes back ({x})");
        assert!(peak_resident_memory().unwrap() > 0);
    }

    #[test]
    fn the_os_version_is_stable_or_unsupported() {
        match (os_version(), os_version()) {
            (Ok(a), Ok(b)) => {
                assert!(!a.trim().is_empty());
                assert_eq!(a, b);
            }
            (Err(ProbeError::Unsupported), _) => {}
            (a, b) => panic!("{a:?} {b:?}"),
        }
    }

    #[test]
    fn memory_is_read_or_unsupported() {
        match available_memory() {
            Ok(bytes) => assert!(bytes > 0),
            Err(ProbeError::Unsupported) => {}
            Err(e) => panic!("{e}"),
        }
    }
}
