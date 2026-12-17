//! `CaptureFactory::watch_return` for cameras (ADR-0264 decision 4): one process-wide
//! observer of `AVCaptureDeviceWasConnectedNotification` shared by every camera watch,
//! added with the first watch and removed with the last. The registry, the settle
//! schedule and the "no wake after the drop" rule are in [`crate::returns`].
//!
//! AVFoundation posts device notifications on the main thread, so they arrive only
//! while the host runs its main run loop (`rbs-app` does). The block passes the
//! arrived device's unique id on and returns; it takes no lock and settles nothing.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_av_foundation::{AVCaptureDevice, AVCaptureDeviceWasConnectedNotification};
use objc2_foundation::{NSNotification, NSNotificationCenter};

use rbs_capture::{CaptureError, ReturnWake, ReturnWatch, TargetId};

use super::{Sendable, catch_callback, device};
use crate::returns::{Os, Watches, camera_unique_id};

/// The AVFoundation side of the camera watches.
struct Avf;

/// Every camera watch of the process.
static RETURNS: Watches<Avf> = Watches::new(Avf);

/// `CaptureFactory::watch_return`: watches a `camera:<uniqueID>` target, present or
/// not.
pub(super) fn watch_return(
    target: &TargetId,
    wake: ReturnWake,
) -> Result<ReturnWatch, CaptureError> {
    let unique_id = camera_unique_id(target.as_str())?;
    Ok(RETURNS.watch(unique_id, wake))
}

impl Os for Avf {
    type Observer = Sendable<Retained<ProtocolObject<dyn NSObjectProtocol>>>;

    fn observe(&self) -> Self::Observer {
        let block = arrival_block();
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: a framework constant. The block only reads the notification it is
        // given and calls into the `'static` registry, which is thread-safe, so it may
        // run on any thread (no queue: it runs on the posting thread); the center
        // copies it. No object filter: the device does not exist yet.
        Sendable(unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(AVCaptureDeviceWasConnectedNotification),
                None,
                None,
                &block,
            )
        })
    }

    fn unobserve(&self, observer: Self::Observer) {
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: removes an observer token returned by `addObserverForName`. A block
        // still running only reaches the `'static` registry, which finds no watch.
        unsafe { center.removeObserver(observer.0.as_ref()) };
    }

    fn present(&self, unique_id: &str) -> bool {
        // The lookup of `open` plus the connected check of `start`.
        autoreleasepool(|_| {
            let Some(device) = device(unique_id) else {
                return false;
            };
            // SAFETY: a property read of a device the framework just returned.
            unsafe { device.isConnected() }
        })
    }
}

/// The block of the connect observer. A panic stays in the block.
fn arrival_block() -> RcBlock<dyn Fn(NonNull<NSNotification>)> {
    RcBlock::new(|note: NonNull<NSNotification>| {
        catch_callback(|| {
            // SAFETY: the center passes a valid notification for the call's duration.
            let note = unsafe { note.as_ref() };
            let arrived = autoreleasepool(|_| arrived_id(note));
            RETURNS.arrived(arrived);
        });
    })
}

/// The unique id of the device a connect notification names, if it names one.
fn arrived_id(note: &NSNotification) -> Option<String> {
    let object = note.object()?;
    let device = object.downcast_ref::<AVCaptureDevice>()?;
    // SAFETY: a property read of the device the notification names.
    Some(unsafe { device.uniqueID() }.to_string())
}

#[cfg(test)]
mod tests {
    use rbs_capture::TargetKind;

    use super::super::CAMERA_PREFIX;

    #[test]
    fn the_watch_parses_the_ids_the_adapter_lists() {
        assert_eq!(CAMERA_PREFIX, format!("{}:", TargetKind::Camera.as_str()));
    }
}
