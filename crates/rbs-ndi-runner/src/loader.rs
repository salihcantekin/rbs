//! Dynamic loader for the user's installed NDI runtime (ADR-0229 decision 3).
//!
//! Opens `libndi` by absolute path from [`rbs_ndi_shm::find_runtime_library`], resolves
//! `NDIlib_v5_load`, and never searches the current working directory.

use std::ffi::{CStr, c_void};
use std::path::Path;

use rbs_ndi_ipc::{REASON_RUNTIME_MISSING, REASON_RUNTIME_TOO_OLD};
use rbs_ndi_shm::{PathClass, find_runtime_library};

use crate::ffi::{NdiLibV5, NdiLibV5LoadFn};

/// Why the NDI runtime could not be loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    /// No runtime library found on this computer.
    Missing,
    /// Library loaded, but `NDIlib_v5_load` symbol is absent or returned NULL.
    TooOld,
    /// OS loader failed to open the library file.
    OpenFailed,
}

impl LoadError {
    /// Machine-readable reason id for `HelperToStudio::Failed`.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Missing | Self::OpenFailed => REASON_RUNTIME_MISSING,
            Self::TooOld => REASON_RUNTIME_TOO_OLD,
        }
    }
}

/// Loaded NDI runtime handle and its v5 function table.
pub struct LoadedNdi {
    handle: *mut c_void,
    table: *const NdiLibV5,
    /// Path class that resolved the library (safe for logs; never logs the path).
    pub path_class: PathClass,
}

// SAFETY: `NdiLibV5` function table is immutable for the lifetime of the loaded library.
unsafe impl Send for LoadedNdi {}
// SAFETY: `NdiLibV5` calls are thread-safe per NDI SDK documentation.
unsafe impl Sync for LoadedNdi {}

impl LoadedNdi {
    /// Resolves and loads the user's NDI runtime by absolute path.
    pub fn load() -> Result<Self, LoadError> {
        let candidate = find_runtime_library().ok_or(LoadError::Missing)?;
        Self::load_from(&candidate.path, candidate.class)
    }

    /// Loads `libndi` from an explicit absolute `path`.
    pub fn load_from(path: &Path, path_class: PathClass) -> Result<Self, LoadError> {
        let handle = os::open_library(path).ok_or(LoadError::OpenFailed)?;
        let sym = os::symbol(handle, c"NDIlib_v5_load").ok_or_else(|| {
            os::close_library(handle);
            LoadError::TooOld
        })?;
        // SAFETY: `NDIlib_v5_load` has signature `extern "C" fn() -> *const NdiLibV5`.
        let load_fn: NdiLibV5LoadFn = unsafe { std::mem::transmute(sym) };
        // SAFETY: calling the resolved NDI dynamic-load entry point.
        let table = unsafe { load_fn() };
        if table.is_null() {
            os::close_library(handle);
            return Err(LoadError::TooOld);
        }
        Ok(Self {
            handle,
            table,
            path_class,
        })
    }

    /// Reference to the loaded `NDIlib_v5` function table.
    pub fn table(&self) -> &NdiLibV5 {
        // SAFETY: `self.table` is non-null and stays valid while `self.handle` is open.
        unsafe { &*self.table }
    }

    /// Runtime version string from `NDIlib_version()`, or `"unknown"`.
    pub fn runtime_version(&self) -> String {
        let Some(ver_fn) = self.table().version else {
            return "unknown".to_owned();
        };
        // SAFETY: `NDIlib_version` returns a static NUL-terminated C string.
        let ptr = unsafe { ver_fn() };
        if ptr.is_null() {
            return "unknown".to_owned();
        }
        // SAFETY: `ptr` is non-null and NUL-terminated per NDI SDK contract.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for LoadedNdi {
    fn drop(&mut self) {
        if let Some(destroy) = self.table().destroy {
            // SAFETY: paired with `initialize()` at helper start.
            unsafe {
                destroy();
            }
        }
        os::close_library(self.handle);
    }
}

#[cfg(unix)]
mod os {
    use std::ffi::{CStr, CString, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    pub(super) fn open_library(path: &Path) -> Option<*mut c_void> {
        let c = CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: `c` is NUL-terminated; `RTLD_LOCAL` avoids polluting process symbols.
        let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        (!handle.is_null()).then_some(handle)
    }

    pub(super) fn symbol(handle: *mut c_void, name: &CStr) -> Option<*mut c_void> {
        // SAFETY: `handle` came from `dlopen` and `name` is NUL-terminated.
        let sym = unsafe { libc::dlsym(handle, name.as_ptr()) };
        (!sym.is_null()).then_some(sym)
    }

    pub(super) fn close_library(handle: *mut c_void) {
        // SAFETY: `handle` came from `dlopen`.
        unsafe {
            libc::dlclose(handle);
        }
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::{CStr, OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };
    use windows::core::{PCSTR, PCWSTR};

    pub(super) fn open_library(path: &Path) -> Option<*mut c_void> {
        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated; flags search only the DLL's own folder and
        // System32, never the current working directory (ADR-0229 decision 3).
        let h = unsafe {
            LoadLibraryExW(
                PCWSTR(wide.as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .ok()?;
        Some(h.0)
    }

    pub(super) fn symbol(handle: *mut c_void, name: &CStr) -> Option<*mut c_void> {
        // SAFETY: `handle` came from `LoadLibraryExW`; `name` is NUL-terminated ASCII.
        let sym = unsafe { GetProcAddress(HMODULE(handle), PCSTR(name.as_ptr().cast())) }?;
        Some(sym as *mut c_void)
    }

    pub(super) fn close_library(handle: *mut c_void) {
        // SAFETY: `handle` came from `LoadLibraryExW`.
        unsafe {
            let _ = FreeLibrary(HMODULE(handle));
        }
    }
}
