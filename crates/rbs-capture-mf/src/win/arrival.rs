//! The Windows half of the camera return watch (ADR-0264 decision 4): a windowless
//! device interface notification (`CM_Register_Notification`) per interface class,
//! and the settle checks with the device list `open` uses.
//!
//! Threads and ownership:
//! - The registry is the static [`WATCHES`]. The notification callback gets no
//!   context pointer (null) and reads only that static, so nothing it uses is ever
//!   freed, before or after `CM_Unregister_Notification`.
//! - The callback runs on a system thread pool thread. It only takes the registry's
//!   short `state` lock: an arrival bumps a counter and, when no settle runs, starts
//!   one thread; a removal marks the matching watches absent.
//! - `CM_Unregister_Notification` waits for callbacks in flight. It runs only in
//!   `Watches::unwatch`, under the `setup` lock, which the callback never takes, and
//!   never on the callback thread (the callback drops no watch).
//! - The settle thread (`rbs-mf-arrival`) exists only after an arrival while a watch
//!   is held. It runs the four checks of `settle_offset` at most, each starting Media
//!   Foundation as `enumerate` does (`Runtime::start`), and exits.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
    CM_NOTIFY_FILTER_0, CM_NOTIFY_FILTER_0_0, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
    CM_Register_Notification, CM_Unregister_Notification, CR_SUCCESS, HCMNOTIFICATION,
};
use windows::core::GUID;

use rbs_capture::{CaptureError, ErrorDomain, ReturnWake, ReturnWatch, TargetId};

use super::{Runtime, devices};
use crate::arrival::{Os, Watches};

/// The adapter's camera return watches.
static WATCHES: Watches<MfOs> = Watches::new(MfOs);

/// `CaptureFactory::watch_return` for a camera target.
pub(super) fn watch_return(
    target: &TargetId,
    wake: ReturnWake,
) -> Result<ReturnWatch, CaptureError> {
    let key = WATCHES.watch(target.as_str(), wake)?;
    Ok(ReturnWatch::new(move || WATCHES.unwatch(key)))
}

/// A registered notification handle.
struct Notification(HCMNOTIFICATION);

// SAFETY: the handle is an opaque token of the configuration manager, not memory this
// process reads; `CM_Unregister_Notification` may be called with it from any thread.
unsafe impl Send for Notification {}

struct MfOs;

impl Os for MfOs {
    type Notification = Notification;

    fn register(&self, class: u128) -> Result<Notification, CaptureError> {
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
            Flags: 0,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            Reserved: 0,
            u: CM_NOTIFY_FILTER_0::default(),
        };
        // Writing a union field is safe; the rest of the union stays zeroed.
        filter.u.DeviceInterface = CM_NOTIFY_FILTER_0_0 {
            ClassGuid: GUID::from_u128(class),
        };
        let mut handle = HCMNOTIFICATION::default();
        // SAFETY: `filter` and `handle` are valid for the call. The context is null and
        // `on_notify` reads only statics, so nothing the callback uses can be freed
        // while the registration lives.
        let result =
            unsafe { CM_Register_Notification(&filter, None, Some(on_notify), &mut handle) };
        if result != CR_SUCCESS || handle.is_invalid() {
            return Err(CaptureError::Backend {
                domain: ErrorDomain::Library,
                code: i64::from(result.0),
                recoverable: false,
            });
        }
        Ok(Notification(handle))
    }

    fn unregister(&self, notification: Notification) {
        // SAFETY: a handle from `register`, unregistered exactly once (the registry
        // removed it from its list under the `setup` lock). The call waits for
        // callbacks in flight; the caller holds no lock the callback takes and is not
        // on the callback thread.
        let _ = unsafe { CM_Unregister_Notification(notification.0) };
    }

    fn links(&self) -> Option<Vec<String>> {
        // As `enumerate` and `open`: the process MTA and one `MFStartup` around the
        // listing.
        let _runtime = Runtime::start().ok()?;
        Some(devices().ok()?.into_iter().map(|d| d.link).collect())
    }
}

/// The configuration manager's callback, on a system thread pool thread. Keeps to
/// the registry's short `state` lock; a panic is caught here.
unsafe extern "system" fn on_notify(
    _notification: HCMNOTIFICATION,
    _context: *const c_void,
    action: CM_NOTIFY_ACTION,
    data: *const CM_NOTIFY_EVENT_DATA,
    size: u32,
) -> u32 {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL {
            if WATCHES.arrived() {
                start_settle();
            }
        } else if action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL {
            // SAFETY: the configuration manager passes `size` readable bytes of event
            // data at `data` for the duration of this call; the link is used before
            // the callback returns.
            if let Some(link) = unsafe { event_link(data, size) } {
                WATCHES.removed(link);
            }
        }
    }));
    // ERROR_SUCCESS.
    0
}

/// Starts the settle thread. It exists only after an arrival while a watch is held,
/// and exits after the last check of the schedule.
fn start_settle() {
    let started = std::thread::Builder::new()
        .name("rbs-mf-arrival".into())
        .spawn(|| {
            // A panicking wake must not leave the settle marked as running.
            if catch_unwind(AssertUnwindSafe(|| WATCHES.settle())).is_err() {
                WATCHES.settle_failed();
            }
        });
    if started.is_err() {
        WATCHES.settle_failed();
        rbs_core::warn!(
            rbs_core::log::Area::Capture,
            "camera arrival check thread could not start"
        );
    }
}

/// The symbolic link of a device interface event, without its NUL.
///
/// # Safety
///
/// `data` is null or points at `size` readable bytes that stay valid while the
/// returned slice is used.
unsafe fn event_link<'a>(data: *const CM_NOTIFY_EVENT_DATA, size: u32) -> Option<&'a [u16]> {
    if data.is_null() {
        return None;
    }
    // SAFETY: only computes the field's address inside the event, without reading.
    let first = unsafe { &raw const (*data).u.DeviceInterface.SymbolicLink }.cast::<u16>();
    let offset = (first as usize).checked_sub(data as usize)?;
    let bytes = (size as usize).checked_sub(offset)?;
    // SAFETY: `FilterType` lies before the link, inside the `size` bytes checked above.
    if unsafe { (*data).FilterType } != CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE {
        return None;
    }
    // SAFETY: the event holds `bytes` bytes from `first`, which is aligned for `u16`
    // like the structure; for a device interface event they are the link.
    let units = unsafe { std::slice::from_raw_parts(first, bytes / 2) };
    let len = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    units.get(..len)
}
