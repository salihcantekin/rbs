//! Application targets (ADR-0212 part B): the list of applications, the process-exit
//! watch of an Active capture, and the return watch.
//!
//! Threads: `rbs-sck-exit` runs only while an application capture is Active and
//! sleeps in `kevent` until a process of the app ends or the session stops;
//! `rbs-sck-return` runs only while a [`ReturnWatch`] is held and checks the running
//! processes every [`RETURN_PERIOD`] (P13). Neither needs a run loop, so both work in
//! `rbs-cli`.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use objc2::rc::Retained;
use objc2_core_foundation::{CFArray, CFRetained, CFString, CFURL};
use objc2_core_graphics::CGMainDisplayID;
use objc2_screen_capture_kit::{SCDisplay, SCShareableContent};

use rbs_capture::{
    CaptureError, CaptureTarget, ErrorDomain, Presence, ReturnWake, ReturnWatch, TargetId,
    TargetKind,
};

use super::{DISPLAY_PREFIX, display_framebuffer, lock, window_facts};
use crate::listing::{self, Rect};

/// How often the return watch looks for the application (ADR-0212 decision 9).
const RETURN_PERIOD: Duration = Duration::from_secs(2);

pub(super) fn rect(r: objc2_core_foundation::CGRect) -> Rect {
    Rect {
        x: r.origin.x,
        y: r.origin.y,
        width: r.size.width,
        height: r.size.height,
    }
}

/// `Shown` before `FullScreenElsewhere` before `NotShown`.
fn rank(p: Presence) -> u8 {
    match p {
        Presence::Shown => 0,
        Presence::FullScreenElsewhere => 1,
        _ => 2,
    }
}

/// One target per bundle id that has a listed window, apps with a window on the
/// current desktop first. RBS itself is left out: it would capture its own picture.
pub(super) fn enumerate(content: &SCShareableContent) -> Vec<CaptureTarget> {
    struct App {
        bundle: String,
        name: String,
        presence: Presence,
        /// Area and display index of the largest on-screen window.
        largest: Option<(f64, usize)>,
    }
    let own = std::process::id();
    // SAFETY: plain property reads of immutable shareable-content objects.
    unsafe {
        let displays: Vec<Retained<SCDisplay>> = content.displays().iter().collect();
        let rects: Vec<Rect> = displays.iter().map(|d| rect(d.frame())).collect();
        let mut apps: Vec<App> = Vec::new();
        for w in content.windows().iter() {
            let facts = window_facts(&w);
            if !listing::listed(facts) {
                continue;
            }
            let Some(owner) = w.owningApplication() else {
                continue;
            };
            if u32::try_from(owner.processID()).ok() == Some(own) {
                continue;
            }
            let bundle = owner.bundleIdentifier().to_string();
            if bundle.is_empty() {
                continue;
            }
            let frame = rect(w.frame());
            let presence = listing::presence(facts.on_screen, frame, &rects);
            let index = match apps.iter().position(|a| a.bundle == bundle) {
                Some(index) => index,
                None => {
                    apps.push(App {
                        bundle,
                        name: owner.applicationName().to_string(),
                        presence,
                        largest: None,
                    });
                    apps.len() - 1
                }
            };
            let app = &mut apps[index];
            if rank(presence) < rank(app.presence) {
                app.presence = presence;
            }
            if facts.on_screen
                && let Some(display) = listing::display_of(frame, &rects)
            {
                let area = frame.width * frame.height;
                if app.largest.is_none_or(|(largest, _)| area > largest) {
                    app.largest = Some((area, display));
                }
            }
        }
        apps.sort_by_key(|a| rank(a.presence));
        let main = CGMainDisplayID();
        let main_index = displays.iter().position(|d| d.displayID() == main);
        apps.into_iter()
            .filter_map(|app| {
                let display = &displays[app.largest.map(|(_, i)| i).or(main_index)?];
                let id = display.displayID();
                let ((w, h), scale) = display_framebuffer(display);
                let display_id = format!("{DISPLAY_PREFIX}{id}");
                let target = CaptureTarget::new(
                    TargetId::new(listing::app_id(&app.bundle, &display_id)),
                    TargetKind::Application,
                    app.name.clone(),
                )
                .with_size(w, h)
                .with_app(app.name)
                .with_presence(app.presence)
                .with_display(TargetId::new(display_id));
                Some(match scale {
                    Some(scale) => target.with_scale(scale),
                    None => target,
                })
            })
            .collect()
    }
}

fn os_error() -> CaptureError {
    CaptureError::Backend {
        domain: ErrorDomain::Errno,
        code: i64::from(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)),
        recoverable: true,
    }
}

fn event(ident: usize, filter: i16, flags: u16, fflags: u32) -> libc::kevent {
    libc::kevent {
        ident,
        filter,
        flags,
        fflags,
        data: 0,
        udata: std::ptr::null_mut(),
    }
}

/// Watches the processes of an Active application capture end (ADR-0212 decision 9).
/// `lost` is set once all have ended, so `latest_frame` returns `TargetLost`.
pub(super) struct ExitWatch {
    kq: libc::c_int,
    thread: Option<JoinHandle<()>>,
}

impl ExitWatch {
    pub(super) fn start(pids: &[libc::pid_t], lost: Arc<AtomicBool>) -> Result<Self, CaptureError> {
        // SAFETY: plain system calls; every `kevent` points at a live, initialised
        // change list of the given length and passes no event list.
        unsafe {
            let kq = libc::kqueue();
            if kq < 0 {
                return Err(os_error());
            }
            let wake = event(0, libc::EVFILT_USER, libc::EV_ADD | libc::EV_CLEAR, 0);
            if libc::kevent(kq, &wake, 1, std::ptr::null_mut(), 0, std::ptr::null()) < 0 {
                let error = os_error();
                libc::close(kq);
                return Err(error);
            }
            let mut alive = 0usize;
            for &pid in pids {
                let Ok(ident) = usize::try_from(pid) else {
                    continue;
                };
                let exit = event(
                    ident,
                    libc::EVFILT_PROC,
                    libc::EV_ADD | libc::EV_ONESHOT,
                    libc::NOTE_EXIT,
                );
                // A process that has already ended (`ESRCH`) counts as ended.
                if libc::kevent(kq, &exit, 1, std::ptr::null_mut(), 0, std::ptr::null()) == 0 {
                    alive += 1;
                }
            }
            if alive == 0 {
                lost.store(true, Ordering::Release);
            }
            let thread = std::thread::Builder::new()
                .name("rbs-sck-exit".into())
                .spawn(move || exit_loop(kq, alive, &lost))
                .map_err(|_| {
                    libc::close(kq);
                    os_error()
                })?;
            Ok(Self {
                kq,
                thread: Some(thread),
            })
        }
    }
}

fn exit_loop(kq: libc::c_int, mut alive: usize, lost: &AtomicBool) {
    while alive > 0 {
        let mut out = event(0, 0, 0, 0);
        // SAFETY: `out` is a valid event list of length 1; no change list.
        let n = unsafe { libc::kevent(kq, std::ptr::null(), 0, &mut out, 1, std::ptr::null()) };
        if n < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return;
        }
        if n == 0 || out.filter == libc::EVFILT_USER {
            return;
        }
        if out.filter == libc::EVFILT_PROC && out.fflags & libc::NOTE_EXIT != 0 {
            alive -= 1;
        }
    }
    lost.store(true, Ordering::Release);
}

impl Drop for ExitWatch {
    fn drop(&mut self) {
        let trigger = event(0, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER);
        // SAFETY: a valid one-entry change list on our own kqueue.
        unsafe {
            libc::kevent(
                self.kq,
                &trigger,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // SAFETY: the thread that used it has ended; closed once.
        unsafe { libc::close(self.kq) };
    }
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSCopyApplicationURLsForBundleIdentifier(
        bundle: &CFString,
        error: *mut *mut c_void,
    ) -> Option<NonNull<CFArray>>;
}

/// The paths of the installed application bundles with this bundle id.
fn bundle_paths(bundle: &str) -> Vec<String> {
    let bundle = CFString::from_str(bundle);
    // SAFETY: a valid string and no error out-parameter; the returned array follows
    // the Copy rule, so it is ours to release.
    let Some(urls) =
        (unsafe { LSCopyApplicationURLsForBundleIdentifier(&bundle, std::ptr::null_mut()) })
    else {
        return Vec::new();
    };
    // SAFETY: a +1 array from a Copy function.
    let urls: CFRetained<CFArray> = unsafe { CFRetained::from_raw(urls) };
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    (0..urls.count())
        .filter_map(|i| {
            // SAFETY: the array holds CFURLs; `i` is in range; `buffer` is writable
            // for its length.
            unsafe {
                let url = urls.value_at_index(i).cast::<CFURL>().as_ref()?;
                if !url.file_system_representation(true, buffer.as_mut_ptr(), buffer.len() as isize)
                {
                    return None;
                }
            }
            let end = buffer.iter().position(|b| *b == 0)?;
            Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
        })
        .collect()
}

/// The executable paths of all running processes (libproc, no run loop).
fn running_paths() -> Vec<String> {
    // SAFETY: a null buffer asks for the count only.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for processes started between the two calls.
    let mut pids = vec![0 as libc::pid_t; count + 64];
    let bytes = libc::c_int::try_from(std::mem::size_of_val(pids.as_slice())).unwrap_or(0);
    // SAFETY: `pids` is writable for `bytes`.
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(usize::try_from(got).unwrap_or(0).min(pids.len()));
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    pids.into_iter()
        .filter(|pid| *pid > 0)
        .filter_map(|pid| {
            // SAFETY: `buffer` is writable for its length.
            let len =
                unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
            let len = usize::try_from(len).ok().filter(|l| *l > 0)?;
            Some(String::from_utf8_lossy(&buffer[..len.min(buffer.len())]).into_owned())
        })
        .collect()
}

struct Entry {
    key: u64,
    bundle_paths: Vec<String>,
    wake: ReturnWake,
    /// The wake fired for the current run of the app.
    fired: bool,
    /// Checks in a row that found the app running.
    seen: u32,
    /// No check has run for this entry yet.
    first: bool,
}

/// Whether a check fires the wake, and updates the entry. An app already running at
/// registration fires on the first check; one that starts later fires on the second
/// check that finds it, so its windows exist when the host reloads (a launch is seen
/// within two periods).
fn check(e: &mut Entry, running: bool) -> bool {
    if running {
        e.seen = e.seen.saturating_add(1);
    } else {
        e.seen = 0;
        e.fired = false;
    }
    let fire = !e.fired && (e.seen >= 2 || (e.first && e.seen == 1));
    e.first = false;
    e.fired |= fire;
    fire
}

#[derive(Default)]
struct Returns {
    entries: Vec<Entry>,
    next_key: u64,
    /// The check thread and its own stop flag.
    thread: Option<(JoinHandle<()>, Arc<AtomicBool>)>,
}

static RETURNS: Mutex<Returns> = Mutex::new(Returns {
    entries: Vec::new(),
    next_key: 0,
    thread: None,
});
/// Signalled on a new registration (check now) and on stop.
static CHANGED: Condvar = Condvar::new();
/// Held by the check thread while it calls wakes, so a dropped watch can wait for a
/// call in progress.
static CALLS: Mutex<()> = Mutex::new(());

/// `CaptureFactory::watch_return` for an application target (ADR-0212 decision 9).
pub(super) fn watch_return(bundle: &str, wake: ReturnWake) -> Result<ReturnWatch, CaptureError> {
    let bundle_paths = bundle_paths(bundle);
    let key = {
        let mut returns = lock(&RETURNS);
        let key = returns.next_key;
        returns.next_key += 1;
        returns.entries.push(Entry {
            key,
            bundle_paths,
            wake,
            fired: false,
            seen: 0,
            first: true,
        });
        if returns.thread.is_none() {
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let thread = std::thread::Builder::new()
                .name("rbs-sck-return".into())
                .spawn(move || return_loop(&flag))
                .map_err(|_| {
                    returns.entries.retain(|e| e.key != key);
                    os_error()
                })?;
            returns.thread = Some((thread, stop));
        }
        key
    };
    CHANGED.notify_all();
    Ok(ReturnWatch::new(move || {
        let ended = {
            let mut returns = lock(&RETURNS);
            returns.entries.retain(|e| e.key != key);
            if returns.entries.is_empty() {
                // Set under the lock the thread checks before it waits, so the
                // notification below cannot be missed.
                returns
                    .thread
                    .take()
                    .inspect(|(_, stop)| stop.store(true, Ordering::SeqCst))
            } else {
                None
            }
        };
        // A wake call in progress ends before the drop returns; later checks no
        // longer see the entry.
        drop(lock(&CALLS));
        if let Some((thread, _)) = ended {
            CHANGED.notify_all();
            let _ = thread.join();
        }
    }))
}

fn return_loop(stop: &AtomicBool) {
    loop {
        let paths = running_paths();
        {
            let calls = lock(&CALLS);
            let wakes: Vec<ReturnWake> = {
                let mut returns = lock(&RETURNS);
                returns
                    .entries
                    .iter_mut()
                    .filter_map(|e| {
                        let now = e
                            .bundle_paths
                            .iter()
                            .any(|b| paths.iter().any(|p| listing::is_main_executable(p, b)));
                        check(e, now).then(|| Arc::clone(&e.wake))
                    })
                    .collect()
            };
            for wake in wakes {
                wake();
            }
            drop(calls);
        }
        let returns = lock(&RETURNS);
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let _ = CHANGED.wait_timeout(returns, RETURN_PERIOD);
        if stop.load(Ordering::SeqCst) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry {
            key: 0,
            bundle_paths: Vec::new(),
            wake: Arc::new(|| {}),
            fired: false,
            seen: 0,
            first: true,
        }
    }

    #[test]
    fn an_app_running_at_registration_fires_once_at_once() {
        let mut e = entry();
        assert!(check(&mut e, true));
        assert!(!check(&mut e, true));
        assert!(!check(&mut e, true));
    }

    #[test]
    fn a_started_app_fires_on_the_second_check_and_again_after_a_restart() {
        let mut e = entry();
        assert!(!check(&mut e, false));
        assert!(
            !check(&mut e, true),
            "just started: windows may not exist yet"
        );
        assert!(check(&mut e, true));
        assert!(!check(&mut e, true));
        assert!(!check(&mut e, false), "quit");
        assert!(!check(&mut e, true));
        assert!(check(&mut e, true), "started again");
    }
}
