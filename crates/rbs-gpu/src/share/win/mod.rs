//! Windows backend of the cross-process preview (ADR-0036): shared D3D12 textures whose NT
//! handles the engine duplicates into the UI process, the same four messages as on macOS
//! over a message-mode named pipe, and the UI-side layer on the composition swapchain.

#[cfg(feature = "preview-layer")]
mod layer;
mod pipe;
mod publisher;
#[cfg(feature = "preview-layer")]
mod solid;
mod subscriber;

#[cfg(feature = "preview-layer")]
pub use layer::{LayerRect, PreviewLayer};
pub use publisher::PreviewPublisher;
#[cfg(feature = "preview-layer")]
pub use solid::{Solid, SolidGroup, SolidLayer};
pub use subscriber::{
    PREVIEW_TEXTURE_FORMAT, PREVIEW_TEXTURE_USAGE, PreviewFrame, PreviewSubscriber,
};

/// The hwnd of `window`, if it is a Win32 window owned by the calling thread
/// (ADR-0222 decision 6: the attach methods prove their thread instead of trusting the
/// caller).
#[cfg(feature = "preview-layer")]
fn owned_window(
    window: raw_window_handle::WindowHandle<'_>,
) -> Result<std::num::NonZeroIsize, crate::error::GpuError> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let raw_window_handle::RawWindowHandle::Win32(win32) = window.as_raw() else {
        return Err(crate::error::GpuError::Unsupported("not a Win32 window"));
    };
    let hwnd = win32.hwnd;
    // SAFETY: plain queries; a handle that is not a window answers thread 0, which never
    // equals the calling thread's id. No pointer is written (the process id is not asked).
    let (owner, me) = unsafe {
        (
            GetWindowThreadProcessId(HWND(hwnd.get() as *mut core::ffi::c_void), None),
            GetCurrentThreadId(),
        )
    };
    if owner == me {
        Ok(hwnd)
    } else {
        Err(crate::error::GpuError::WrongThread)
    }
}
