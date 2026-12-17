//! Keeping the PC awake while an output runs (ADR-0263): a power request
//! (`PowerCreateRequest`) set to `PowerRequestSystemRequired`, which keeps idle system
//! sleep away and leaves display sleep to the user's settings. A power request is a
//! handle, not a thread's execution state (`SetThreadExecutionState`), so it does not
//! depend on which thread made it; it lasts while the [`Request`] is held, and closing
//! the handle (or the process ending) ends it.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest,
};
use windows_sys::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
};

/// `POWER_REQUEST_CONTEXT_VERSION`, which `windows-sys` defines under
/// `Win32_System_SystemServices`, a feature this crate does not enable.
const CONTEXT_VERSION: u32 = 0;

/// A set power request; dropping it clears and closes it.
#[derive(Debug)]
pub struct Request {
    /// The power request handle, owned; never null or `INVALID_HANDLE_VALUE`.
    handle: HANDLE,
}

/// Creates and sets the power request with `reason` (what `powercfg /requests` shows).
/// The error says which call failed.
pub fn create(reason: &str) -> Result<Request, String> {
    let mut text: Vec<u16> = reason.encode_utf16().chain(std::iter::once(0)).collect();
    let context = REASON_CONTEXT {
        Version: CONTEXT_VERSION,
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 {
            SimpleReasonString: text.as_mut_ptr(),
        },
    };
    // SAFETY: `context` and the NUL-terminated UTF-16 text it points to live for the
    // call, and the system copies the text into the request. The returned handle is
    // owned here and closed once (below on failure, else in `Request::drop`).
    let handle = unsafe { PowerCreateRequest(&context) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(format!(
            "PowerCreateRequest failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `handle` is the live power request created above.
    if unsafe { PowerSetRequest(handle, PowerRequestSystemRequired) } == 0 {
        let why = std::io::Error::last_os_error();
        // SAFETY: `handle` is owned here and closed once; no `Request` holds it.
        unsafe { CloseHandle(handle) };
        return Err(format!("PowerSetRequest failed: {why}"));
    }
    Ok(Request { handle })
}

impl Drop for Request {
    fn drop(&mut self) {
        // SAFETY: `handle` is the live power request `create` set; it is cleared and
        // closed once, here, and never used again.
        unsafe {
            PowerClearRequest(self.handle, PowerRequestSystemRequired);
            CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_set_and_cleared() {
        let request = create("RBS test request");
        assert!(request.is_ok(), "{request:?}");
        drop(request);
    }
}
