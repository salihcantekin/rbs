//! Windows: a Toolhelp thread snapshot filtered to this process, then
//! `GetThreadDescription` for each thread (Windows 10 1607 and later).

use windows::Win32::Foundation::{CloseHandle, HLOCAL, LocalFree};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
};

pub(super) fn names() -> Option<Vec<String>> {
    let mut names = Vec::new();
    // SAFETY: plain Win32 calls. THREADENTRY32 has its size set; the snapshot and each
    // thread handle are closed; the description string GetThreadDescription allocates
    // is read up to its NUL and freed with LocalFree, as its documentation asks. A
    // thread that ended since the snapshot fails OpenThread and is counted unnamed.
    unsafe {
        let pid = GetCurrentProcessId();
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).ok()?;
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut ok = Thread32First(snap, &mut entry).is_ok();
        while ok {
            if entry.th32OwnerProcessID == pid {
                names.push(describe(entry.th32ThreadID));
            }
            ok = Thread32Next(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    Some(names)
}

/// The description of thread `id`, or `?`.
///
/// # Safety
/// Plain Win32 calls; see [`names`].
unsafe fn describe(id: u32) -> String {
    // SAFETY: see `names`.
    unsafe {
        let Ok(thread) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) else {
            return "?".to_owned();
        };
        let name = match GetThreadDescription(thread) {
            Ok(text) if !text.is_null() => {
                let name = text.to_string().unwrap_or_default();
                let _ = LocalFree(Some(HLOCAL(text.0.cast())));
                name
            }
            _ => String::new(),
        };
        let _ = CloseHandle(thread);
        let name = name.trim().to_owned();
        if name.is_empty() {
            "?".to_owned()
        } else {
            name
        }
    }
}
