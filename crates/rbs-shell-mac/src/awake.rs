//! Keeping the Mac awake while an output runs (ADR-0263): an `NSProcessInfo` activity
//! with `NSActivityUserInitiated`, which keeps idle system sleep away and App Nap off,
//! and leaves display sleep to the user's settings. It lasts while the [`Activity`] is
//! held; dropping it ends the activity.

use std::ffi::CStr;

use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use crate::background::ns_string;

/// `NSActivityUserInitiated`: user-initiated work, which includes
/// `NSActivityIdleSystemSleepDisabled` (bit 20) and keeps App Nap away. Not
/// `NSActivityIdleDisplaySleepDisabled` (bit 40): the display may sleep.
const USER_INITIATED: u64 = 0x00FF_FFFF | (1 << 20);

/// A running activity; dropping it ends the activity. Not `Send` (a raw pointer):
/// begun and ended on the thread that holds it.
#[derive(Debug)]
pub struct Activity {
    /// The activity token, retained by [`begin`] and released in `drop`; never null.
    token: *mut AnyObject,
}

/// Begins the activity with `reason` (what `pmset -g assertions` shows); `None` when
/// Foundation gave no token. `NSProcessInfo` may be used from any thread; the call
/// drains its own autorelease pool.
pub fn begin(reason: &CStr) -> Option<Activity> {
    objc2::rc::autoreleasepool(|_| {
        let reason = ns_string(reason);
        if reason.is_null() {
            return None;
        }
        // SAFETY: `processInfo` is a plain class getter. `beginActivityWithOptions:reason:`
        // takes an `NSActivityOptions` (uint64_t) mask and an `NSString`, and returns
        // an autoreleased token object or nil; the token is retained here so it
        // outlives the pool, and released once in `Activity::drop`.
        unsafe {
            let process: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
            if process.is_null() {
                return None;
            }
            let token: *mut AnyObject =
                msg_send![process, beginActivityWithOptions: USER_INITIATED, reason: reason];
            if token.is_null() {
                return None;
            }
            let _: *mut AnyObject = msg_send![token, retain];
            Some(Activity { token })
        }
    })
}

impl Drop for Activity {
    fn drop(&mut self) {
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: `token` is the non-null token `begin` retained; `endActivity:`
            // takes that token and returns nothing, and it is ended once, here. The
            // retain from `begin` is released after it, once.
            unsafe {
                let process: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
                if !process.is_null() {
                    let _: () = msg_send![process, endActivity: self.token];
                }
                let _: () = msg_send![self.token, release];
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_activity_begins_and_ends() {
        let activity = begin(c"RBS test activity");
        assert!(activity.is_some());
        drop(activity);
    }
}
