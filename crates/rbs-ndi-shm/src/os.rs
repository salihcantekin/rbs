//! OS shared-memory mapping for NDI sections (Unix `shm_open` mode 0600, Windows
//! `CreateFileMappingW` with current-user DACL; ADR-0229 decision 5).

use std::io;
use std::ptr::NonNull;

/// One mapped shared-memory region.
pub(crate) struct Mapping {
    name: String,
    ptr: NonNull<u8>,
    len: usize,
    #[cfg(unix)]
    owner: bool,
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
}

// SAFETY: The mapped region is process-wide shared memory accessed through atomics and
// validated raw copies; ownership of the mapping handle can move between threads.
unsafe impl Send for Mapping {}
// SAFETY: Shared references perform only atomic loads/stores and raw byte reads/writes
// coordinated by the seqlock protocol in `ring.rs`.
unsafe impl Sync for Mapping {}

impl Mapping {
    pub(crate) fn create(len: usize) -> io::Result<Self> {
        imp::create(len)
    }

    pub(crate) fn open(name: &str, len: usize) -> io::Result<Self> {
        imp::open(name, len)
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn as_ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }
}

/// Removes a named shared-memory section on Unix (no-op on Windows where handles close).
pub fn remove_section(name: &str) {
    imp::remove(name);
}

#[cfg(unix)]
mod imp {
    use std::ffi::CString;
    use std::io;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::Mapping;

    static COUNTER: AtomicU64 = AtomicU64::new(1);

    fn random_name() -> String {
        let pid = std::process::id();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let mix =
            (t ^ (u64::from(pid) << 16) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15)) & 0xFFFF_FFFF_FFFF;
        // macOS limits POSIX shm names to 31 bytes including leading '/'.
        format!("/rbsndi-{mix:012x}")
    }

    pub(super) fn create(len: usize) -> io::Result<Mapping> {
        for _ in 0..16 {
            let name = random_name();
            let c = CString::new(name.as_str())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad section name"))?;
            // SAFETY: `c` is NUL-terminated; pass `c_uint` for variadic mode on macOS.
            let fd = unsafe {
                libc::shm_open(
                    c.as_ptr(),
                    libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                    0o600 as libc::c_uint,
                )
            };
            if fd < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::AlreadyExists {
                    continue;
                }
                return Err(err);
            }
            let mapped = finish_open(fd, len, name, true);
            if mapped.is_err() {
                // SAFETY: `c` is NUL-terminated; clean up on setup failure.
                unsafe {
                    libc::shm_unlink(c.as_ptr());
                }
            }
            return mapped;
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate unique ndi section name",
        ))
    }

    pub(super) fn open(name: &str, len: usize) -> io::Result<Mapping> {
        let c = CString::new(name)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad section name"))?;
        // SAFETY: `c` is NUL-terminated.
        let fd = unsafe { libc::shm_open(c.as_ptr(), libc::O_RDWR, 0 as libc::c_uint) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        finish_open(fd, len, name.to_owned(), false)
    }

    fn finish_open(fd: libc::c_int, len: usize, name: String, owner: bool) -> io::Result<Mapping> {
        if owner {
            let off = libc::off_t::try_from(len)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "section too large"))?;
            // SAFETY: `fd` is a valid open file descriptor.
            if unsafe { libc::ftruncate(fd, off) } != 0 {
                let err = io::Error::last_os_error();
                // SAFETY: closing our own fd.
                unsafe {
                    libc::close(fd);
                }
                return Err(err);
            }
        }
        // SAFETY: `fd` is valid and sized to `len`; `mmap` returns `MAP_FAILED` on error.
        let addr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        // SAFETY: closing our own fd after mapping keeps the mapping alive.
        unsafe {
            libc::close(fd);
        }
        if addr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(addr.cast::<u8>())
            .ok_or_else(|| io::Error::other("mmap returned null"))?;
        Ok(Mapping {
            name,
            ptr,
            len,
            owner,
        })
    }

    pub(super) fn remove(name: &str) {
        if let Ok(c) = CString::new(name) {
            // SAFETY: `c` is NUL-terminated.
            unsafe {
                libc::shm_unlink(c.as_ptr());
            }
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            // SAFETY: `self.ptr` and `self.len` came from a successful `mmap`.
            unsafe {
                libc::munmap(self.ptr.as_ptr().cast(), self.len);
            }
            if self.owner {
                remove(&self.name);
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicU64, Ordering};

    use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
        OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
    };
    use windows::core::PCWSTR;

    use super::Mapping;

    static COUNTER: AtomicU64 = AtomicU64::new(1);

    fn random_name() -> String {
        let pid = std::process::id();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let mix = t ^ (u64::from(pid) << 16) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        format!("Local\\rbs-ndi-{mix:016x}")
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub(super) fn create(len: usize) -> io::Result<Mapping> {
        let name = random_name();
        let w = wide(&name);
        let hi = ((len as u64) >> 32) as u32;
        let lo = (len as u64) as u32;
        // SAFETY: `Local\` namespace restricts visibility to the current user session;
        // `w` is NUL-terminated.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                hi,
                lo,
                PCWSTR(w.as_ptr()),
            )
        }
        .map_err(|e| io::Error::other(e.to_string()))?;
        map_handle(handle, len, name)
    }

    pub(super) fn open(name: &str, len: usize) -> io::Result<Mapping> {
        let w = wide(name);
        // SAFETY: `w` is NUL-terminated.
        let handle = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(w.as_ptr())) }
            .map_err(|e| io::Error::other(e.to_string()))?;
        map_handle(handle, len, name.to_owned())
    }

    fn map_handle(handle: HANDLE, len: usize, name: String) -> io::Result<Mapping> {
        // SAFETY: `handle` is a valid file mapping handle.
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
        if view.Value.is_null() {
            // SAFETY: closing handle on failure.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(view.Value.cast::<u8>())
            .ok_or_else(|| io::Error::other("MapViewOfFile returned null"))?;
        Ok(Mapping {
            name,
            ptr,
            len,
            handle,
        })
    }

    pub(super) fn remove(_name: &str) {}

    impl Drop for Mapping {
        fn drop(&mut self) {
            // SAFETY: `self.ptr` came from `MapViewOfFile` and `self.handle` is valid.
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.ptr.as_ptr().cast(),
                });
                let _ = CloseHandle(self.handle);
            }
        }
    }
}
