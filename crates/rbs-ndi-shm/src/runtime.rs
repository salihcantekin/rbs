//! NDI runtime path lookup and permission checks (ADR-0229 decision 3).
//!
//! The studio calls [`runtime_exists`] at start to report capability `ndi.runtime` —
//! a path existence test only, never loading the library. The helper calls
//! [`find_runtime_library`] to resolve the absolute path to `libndi` from the fixed
//! default install locations first, then `NDI_RUNTIME_DIR_V6`, then `NDI_RUNTIME_DIR_V5`,
//! accepting an environment directory only when the library file is not writable by
//! other users.

use std::path::{Path, PathBuf};

/// Where a candidate runtime library was found (logged as a class, never a path,
/// ADR-0229 decision 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathClass {
    /// Fixed default system install folder.
    DefaultInstall,
    /// `NDI_RUNTIME_DIR_V6` environment variable.
    EnvV6,
    /// `NDI_RUNTIME_DIR_V5` environment variable.
    EnvV5,
}

impl PathClass {
    /// Short label safe for diagnostics logs (never a filesystem path).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DefaultInstall => "default_install",
            Self::EnvV6 => "env_v6",
            Self::EnvV5 => "env_v5",
        }
    }
}

/// A resolved NDI runtime library candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCandidate {
    /// Absolute path to the shared library.
    pub path: PathBuf,
    /// Which search rule found it (for safe logging).
    pub class: PathClass,
}

/// Returns `true` if a supported NDI runtime library file exists on this computer
/// (path test only; never opens or loads the library).
pub fn runtime_exists() -> bool {
    find_runtime_library().is_some()
}

/// Resolves the first existing NDI runtime library by absolute path:
/// default install folders first (plus Launch Services app-bundle lookup on macOS),
/// then `NDI_RUNTIME_DIR_V6`, then `NDI_RUNTIME_DIR_V5`.
/// Environment-specified and Launch Services libraries are accepted only when not
/// writable by other users.
pub fn find_runtime_library() -> Option<RuntimeCandidate> {
    for path in default_install_candidates() {
        if path.is_file() {
            return Some(RuntimeCandidate {
                path,
                class: PathClass::DefaultInstall,
            });
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(path) = macos_ls::find_bundle_library() {
        return Some(RuntimeCandidate {
            path,
            class: PathClass::DefaultInstall,
        });
    }
    for (var, class) in [
        ("NDI_RUNTIME_DIR_V6", PathClass::EnvV6),
        ("NDI_RUNTIME_DIR_V5", PathClass::EnvV5),
    ] {
        if let Some(dir) = std::env::var_os(var) {
            let dir = PathBuf::from(dir);
            if !dir.is_absolute() {
                continue;
            }
            for name in library_filenames() {
                let candidate = dir.join(name);
                if candidate.is_file() && is_safe_env_library(&candidate) {
                    return Some(RuntimeCandidate {
                        path: candidate,
                        class,
                    });
                }
            }
        }
    }
    None
}

fn default_install_candidates() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/usr/local/lib/libndi.dylib"),
            PathBuf::from("/Library/NDI SDK for Apple/lib/macOS/libndi.dylib"),
            PathBuf::from("/Applications/NDI Scan Converter.app/Contents/Frameworks/libndi.dylib"),
            PathBuf::from(
                "/Applications/NDI Video Monitor.app/Contents/Frameworks/libndi_advanced.dylib",
            ),
            PathBuf::from(
                "/Applications/NDI Virtual Input.app/Contents/Frameworks/libndi_advanced.dylib",
            ),
            PathBuf::from(
                "/Applications/NDI Discovery.app/Contents/Frameworks/libndi_advanced.dylib",
            ),
            PathBuf::from(
                "/Applications/NDI Test Patterns.app/Contents/Frameworks/libndi_advanced.dylib",
            ),
        ]
    }
    #[cfg(target_os = "windows")]
    {
        vec![
            PathBuf::from(r"C:\Program Files\NDI\NDI 6 Runtime\v6\Processing.NDI.Lib.x64.dll"),
            PathBuf::from(r"C:\Program Files\NDI\NDI 5 Runtime\v5\Processing.NDI.Lib.x64.dll"),
            PathBuf::from(r"C:\Program Files\NDI\NDI 6 Tools\Runtime\Processing.NDI.Lib.x64.dll"),
            PathBuf::from(r"C:\Program Files\NDI\NDI 5 Tools\Runtime\Processing.NDI.Lib.x64.dll"),
        ]
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        vec![
            PathBuf::from("/usr/local/lib/libndi.so.6"),
            PathBuf::from("/usr/local/lib/libndi.so.5"),
            PathBuf::from("/usr/local/lib/libndi.so"),
        ]
    }
}

fn library_filenames() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    {
        &["libndi.dylib", "libndi_advanced.dylib"]
    }
    #[cfg(target_os = "windows")]
    {
        &["Processing.NDI.Lib.x64.dll"]
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        &["libndi.so.6", "libndi.so.5", "libndi.so"]
    }
}

/// Checks that an environment-specified library file is not writable by other users
/// (ADR-0229 decision 3: owner and mode on Unix, DACL on Windows).
pub fn is_safe_env_library(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        // Reject world-writable or group-writable files, and files owned by neither root
        // nor the current effective user.
        let mode = meta.mode();
        if mode & 0o022 != 0 {
            return false;
        }
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        let uid = meta.uid();
        uid == 0 || uid == euid
    }
    #[cfg(windows)]
    {
        win_is_safe_env_library(path)
    }
}

#[cfg(windows)]
fn win_is_safe_env_library(path: &Path) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows::Win32::Security::DACL_SECURITY_INFORMATION;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut dacl = std::ptr::null_mut();
    let mut sd = windows::Win32::Security::PSECURITY_DESCRIPTOR::default();
    // SAFETY: `wide` is NUL-terminated; out pointers are valid stack locals.
    let status = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut dacl),
            None,
            &mut sd,
        )
    };
    if status.0 != 0 || dacl.is_null() {
        if !sd.0.is_null() {
            // SAFETY: `sd` was allocated by `GetNamedSecurityInfoW`.
            unsafe {
                let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(sd.0)));
            }
        }
        return false;
    }
    // SAFETY: `dacl` is non-null and valid while `sd` is alive.
    let result = unsafe { dacl_forbids_other_write(dacl) };
    if !sd.0.is_null() {
        // SAFETY: `sd` was allocated by `GetNamedSecurityInfoW`.
        unsafe {
            let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(sd.0)));
        }
    }
    result
}

#[cfg(windows)]
unsafe fn dacl_forbids_other_write(dacl: *const windows::Win32::Security::ACL) -> bool {
    use windows::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL_SIZE_INFORMATION, AclSizeInformation, CreateWellKnownSid, EqualSid,
        GetAce, GetAclInformation, PSID, WinBuiltinUsersSid, WinWorldSid,
    };
    const WRITE_MASK: u32 =
        0x0002 | 0x0004 | 0x0010 | 0x0100 | 0x0004_0000 | 0x0008_0000 | 0x4000_0000 | 0x1000_0000;

    let mut info = ACL_SIZE_INFORMATION::default();
    // SAFETY: `dacl` is a valid ACL returned by `GetNamedSecurityInfoW`.
    if unsafe {
        GetAclInformation(
            dacl,
            (&raw mut info).cast(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    }
    .is_err()
    {
        return false;
    }
    let mut world = [0u8; 68];
    let mut world_len = world.len() as u32;
    let mut users = [0u8; 68];
    let mut users_len = users.len() as u32;
    // SAFETY: buffers are sized for well-known SIDs (`SECURITY_MAX_SID_SIZE`).
    let has_world = unsafe {
        CreateWellKnownSid(
            WinWorldSid,
            None,
            Some(PSID(world.as_mut_ptr().cast())),
            &mut world_len,
        )
        .is_ok()
    };
    // SAFETY: buffers are sized for well-known SIDs (`SECURITY_MAX_SID_SIZE`).
    let has_users = unsafe {
        CreateWellKnownSid(
            WinBuiltinUsersSid,
            None,
            Some(PSID(users.as_mut_ptr().cast())),
            &mut users_len,
        )
        .is_ok()
    };
    for i in 0..info.AceCount {
        let mut ace_ptr = std::ptr::null_mut();
        // SAFETY: `i < info.AceCount` for valid `dacl`.
        if unsafe { GetAce(dacl, i, &mut ace_ptr) }.is_err() || ace_ptr.is_null() {
            return false;
        }
        // SAFETY: `ACCESS_ALLOWED_ACE` starts with `ACE_HEADER`.
        let ace = unsafe { &*(ace_ptr as *const ACCESS_ALLOWED_ACE) };
        if ace.Header.AceType == 0 && (ace.Mask & WRITE_MASK) != 0 {
            let sid = PSID((&raw const ace.SidStart) as *mut _);
            // SAFETY: both `sid` and `world` are valid SIDs.
            let is_world =
                has_world && unsafe { EqualSid(sid, PSID(world.as_mut_ptr().cast())).is_ok() };
            // SAFETY: both `sid` and `users` are valid SIDs.
            let is_users =
                has_users && unsafe { EqualSid(sid, PSID(users.as_mut_ptr().cast())).is_ok() };
            if is_world || is_users {
                return false;
            }
        }
    }
    true
}

#[cfg(target_os = "macos")]
mod macos_ls {
    use std::ffi::{CStr, OsStr, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr;

    use super::is_safe_env_library;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    /// NDI Tools for Mac bundle identifiers and the runtime dylib each ships.
    const NDI_TOOL_BUNDLES: &[(&str, &str)] = &[
        (
            "com.newtek.Application-Mac-NDI-ScanConverter",
            "libndi.dylib",
        ),
        (
            "com.newtek.Application-Mac-NDI-StudioMonitor",
            "libndi_advanced.dylib",
        ),
        (
            "com.newtek.Application-Mac-NDI-VirtualInput",
            "libndi_advanced.dylib",
        ),
        ("com.newtek.ndidiscovery", "libndi_advanced.dylib"),
        ("com.newtek.Test-Patterns-Mac-", "libndi_advanced.dylib"),
    ];

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> *const c_void;
        fn CFArrayGetCount(the_array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: isize) -> *const c_void;
        fn CFURLGetFileSystemRepresentation(
            url: *const c_void,
            resolve_against_base: u8,
            buffer: *mut u8,
            max_buf_len: isize,
        ) -> u8;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSCopyApplicationURLsForBundleIdentifier(
            in_bundle_identifier: *const c_void,
            out_error: *mut *const c_void,
        ) -> *const c_void;
    }

    struct CfGuard(*const c_void);

    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned CoreFoundation object created or copied by us.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    /// Queries Launch Services for installed application bundle paths matching `bundle_id`.
    pub(super) fn bundle_urls(bundle_id: &str) -> Vec<PathBuf> {
        let Ok(len) = isize::try_from(bundle_id.len()) else {
            return Vec::new();
        };
        // SAFETY: `bundle_id` bytes remain valid for the duration of the call; `alloc` is NULL.
        let cf_id = unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                bundle_id.as_ptr(),
                len,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        if cf_id.is_null() {
            return Vec::new();
        }
        let _id_guard = CfGuard(cf_id);

        // SAFETY: `cf_id` is a valid `CFStringRef`; `out_error` is NULL so no error is retained.
        let cf_array = unsafe { LSCopyApplicationURLsForBundleIdentifier(cf_id, ptr::null_mut()) };
        if cf_array.is_null() {
            return Vec::new();
        }
        let _array_guard = CfGuard(cf_array);

        // SAFETY: `cf_array` is a valid `CFArrayRef` owned by `_array_guard`.
        let count = unsafe { CFArrayGetCount(cf_array) };
        let mut paths = Vec::new();
        let mut buf = [0u8; 4096];
        for idx in 0..count {
            // SAFETY: `0 <= idx < count` for valid `cf_array`; returned `CFURLRef` is borrowed.
            let url = unsafe { CFArrayGetValueAtIndex(cf_array, idx) };
            if url.is_null() {
                continue;
            }
            // SAFETY: `url` is a valid `CFURLRef` and `buf` has length `buf.len()`.
            let ok = unsafe {
                CFURLGetFileSystemRepresentation(url, 1, buf.as_mut_ptr(), buf.len() as isize)
            };
            if ok != 0 {
                // SAFETY: `CFURLGetFileSystemRepresentation` writes a NUL-terminated path on success.
                let cstr = unsafe { CStr::from_ptr(buf.as_ptr().cast()) };
                paths.push(PathBuf::from(OsStr::from_bytes(cstr.to_bytes())));
            }
        }
        paths
    }

    /// Resolves `libndi` inside any installed NDI Tools app bundle found via Launch Services,
    /// accepting only files owned by root or the current user and not group/world-writable.
    pub(super) fn find_bundle_library() -> Option<PathBuf> {
        for (bundle_id, dylib_name) in NDI_TOOL_BUNDLES {
            for app_path in bundle_urls(bundle_id) {
                let candidate = app_path
                    .join("Contents")
                    .join("Frameworks")
                    .join(dylib_name);
                if candidate.is_file() && is_safe_env_library(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn env_library_rejects_world_or_group_writable_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rbs-ndi-rt-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("libndi.so");
        std::fs::write(&file, b"stub").expect("write");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        assert!(is_safe_env_library(&file));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o664)).expect("chmod");
        assert!(!is_safe_env_library(&file));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o646)).expect("chmod");
        assert!(!is_safe_env_library(&file));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_default_candidates_include_ndi_tools_bundles() {
        let candidates = default_install_candidates();
        assert!(candidates.contains(&PathBuf::from("/usr/local/lib/libndi.dylib")));
        assert!(candidates.contains(&PathBuf::from(
            "/Applications/NDI Scan Converter.app/Contents/Frameworks/libndi.dylib"
        )));
        assert!(candidates.contains(&PathBuf::from(
            "/Applications/NDI Video Monitor.app/Contents/Frameworks/libndi_advanced.dylib"
        )));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_launch_services_unknown_bundle_returns_empty() {
        assert!(macos_ls::bundle_urls("org.rbs.nonexistent.bundle.test").is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_launch_services_finds_finder_bundle() {
        let urls = macos_ls::bundle_urls("com.apple.finder");
        assert!(!urls.is_empty(), "Launch Services should locate Finder.app");
        assert!(urls.iter().any(|p| p.exists()));
    }
}
