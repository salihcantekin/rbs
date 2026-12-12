//! The helper's doorbell (ADR-0109 decision 8, perf finding G-09).
//!
//! The supervisor waits on the doorbell instead of polling the frame section at
//! twice the page rate. The helper rings it after it publishes a picture, so a still
//! page wakes the studio only for its heartbeat checks.
//!
//! - **Unix (Linux, macOS):** a pipe. The studio keeps the read end and gives the
//!   write end to the helper as its standard output; both ends are non-blocking, so
//!   neither side ever waits on a full pipe. A byte is a ring; its value means
//!   nothing.
//! - **Windows:** an auto-reset event named after the frame section
//!   (`<section>.bell`), created by the studio before the helper starts.
//!
//! Rings are coalesced through the doorbell word of the frame section (header
//! offset 28): the helper sets [`RINGS`] once its bell is open, and rings the OS
//! object only when its `fetch_or` of [`PENDING`] found the bit clear. The studio
//! clears [`PENDING`] before it reads the section, so each studio pass costs the
//! helper at most one ring, and a pipe never holds more than a byte from the helper.
//!
//! The helper is untrusted: a helper that rings too often only wakes its own
//! supervisor, which keeps a minimum gap between passes; one that never rings after
//! setting [`RINGS`] only delays its own page.

use std::io;
use std::sync::Arc;
use std::time::Duration;

/// Doorbell word bit: the helper rings the bell.
pub const RINGS: u32 = 1;
/// Doorbell word bit: a ring is outstanding; the studio has not read since.
pub const PENDING: u32 = 2;

/// The studio's end: waits for a ring. Owned by the supervisor's helper child.
pub struct Doorbell {
    os: os::Studio,
}

impl std::fmt::Debug for Doorbell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Doorbell").finish_non_exhaustive()
    }
}

impl Doorbell {
    /// Creates the bell for the frame section named `frames`, before the helper
    /// starts.
    pub fn create(frames: &str) -> io::Result<Self> {
        Ok(Self {
            os: os::Studio::create(frames)?,
        })
    }

    /// Unix: the end the helper gets as its standard output.
    #[cfg(unix)]
    pub fn child_stdout(&self) -> io::Result<std::process::Stdio> {
        self.os.child_end()
    }

    /// Waits up to `timeout` for a ring. True when it rang (or the studio pushed it);
    /// the ring is consumed. Control thread only.
    pub fn wait(&self, timeout: Duration) -> bool {
        self.os.wait(timeout)
    }

    /// A handle that rings this bell from the studio's own threads (a control
    /// message, a show, a stop).
    pub fn push(&self) -> BellPush {
        BellPush(Arc::clone(&self.os.push))
    }
}

/// Rings a studio's bell from another studio thread. Never waits.
#[derive(Clone)]
pub struct BellPush(Arc<os::Push>);

impl std::fmt::Debug for BellPush {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BellPush").finish_non_exhaustive()
    }
}

impl BellPush {
    /// Rings the bell. Never waits.
    pub fn ring(&self) {
        self.0.ring();
    }
}

/// The helper's end of the bell. Attach it to the frame section with
/// [`crate::FrameRing::attach_bell`].
#[derive(Clone)]
pub struct HelperBell(Ring);

#[derive(Clone)]
enum Ring {
    Os(Arc<os::Helper>),
    Push(BellPush),
}

impl std::fmt::Debug for HelperBell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HelperBell").finish_non_exhaustive()
    }
}

impl HelperBell {
    /// Opens the bell of the frame section named `frames`. `None` when the studio
    /// gave none (Unix: standard output is not a pipe), and then the studio polls.
    pub fn open(frames: &str) -> Option<Self> {
        os::Helper::open(frames).map(|helper| Self(Ring::Os(Arc::new(helper))))
    }

    /// A helper end in the studio's own process, ringing `bell` (tests).
    pub fn in_process(bell: &Doorbell) -> Self {
        Self(Ring::Push(bell.push()))
    }

    /// Rings once. Never waits or allocates.
    pub(crate) fn ring(&self) {
        match &self.0 {
            Ring::Os(helper) => helper.ring(),
            Ring::Push(push) => push.ring(),
        }
    }
}

#[cfg(unix)]
mod os {
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::sync::Arc;
    use std::time::Duration;

    pub struct Studio {
        read: std::io::PipeReader,
        pub push: Arc<Push>,
    }

    pub struct Push {
        write: std::io::PipeWriter,
    }

    pub struct Helper;

    fn set_nonblocking(fd: libc::c_int) -> io::Result<()> {
        // SAFETY: `fd` is an open descriptor owned by the caller; F_GETFL and F_SETFL
        // only read and set its status flags.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        // SAFETY: as above.
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    impl Studio {
        pub fn create(_frames: &str) -> io::Result<Self> {
            // Close-on-exec on both ends: only the child end given as stdout crosses.
            let (read, write) = std::io::pipe()?;
            set_nonblocking(read.as_raw_fd())?;
            // The write end's file status is shared with the helper's standard output
            // (one open file description): neither the studio nor the helper ever
            // waits on a full pipe.
            set_nonblocking(write.as_raw_fd())?;
            Ok(Self {
                read,
                push: Arc::new(Push { write }),
            })
        }

        pub fn child_end(&self) -> io::Result<std::process::Stdio> {
            Ok(self.push.write.try_clone()?.into())
        }

        pub fn wait(&self, timeout: Duration) -> bool {
            let millis = timeout.as_nanos().div_ceil(1_000_000);
            let millis = libc::c_int::try_from(millis).unwrap_or(libc::c_int::MAX);
            let mut fd = libc::pollfd {
                fd: self.read.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `fd` is one valid pollfd for an open descriptor we own.
            let ready = unsafe { libc::poll(&mut fd, 1, millis) };
            if ready <= 0 || fd.revents & libc::POLLIN == 0 {
                return false;
            }
            // Drain: the pipe is non-blocking, so this ends at `WouldBlock`. A tree
            // that prints to its standard output only costs extra wake-ups.
            let mut sink = [0u8; 64];
            let mut read = &self.read;
            while let Ok(n) = read.read(&mut sink) {
                if n < sink.len() {
                    break;
                }
            }
            true
        }
    }

    impl Push {
        pub fn ring(&self) {
            // `WouldBlock` (a full pipe) means a ring is already waiting.
            let _ = (&self.write).write(&[1]);
        }
    }

    impl Helper {
        pub fn open(_frames: &str) -> Option<Self> {
            // SAFETY: `stat` is plain data filled by `fstat`.
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: fd 1 and a valid out pointer; a closed fd 1 fails cleanly.
            let ok = unsafe { libc::fstat(libc::STDOUT_FILENO, &mut stat) } == 0;
            if !ok || stat.st_mode & libc::S_IFMT != libc::S_IFIFO {
                return None;
            }
            set_nonblocking(libc::STDOUT_FILENO).ok()?;
            Some(Helper)
        }

        pub fn ring(&self) {
            let byte = 1u8;
            // SAFETY: writes one byte from a valid local to fd 1, the non-blocking
            // pipe checked in `open`; an error (full pipe, studio gone) is ignored.
            let _ = unsafe { libc::write(libc::STDOUT_FILENO, (&raw const byte).cast(), 1) };
        }
    }
}

#[cfg(windows)]
mod os {
    use std::io;
    use std::sync::Arc;
    use std::time::Duration;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
    };
    use windows::core::HSTRING;

    fn name(frames: &str) -> HSTRING {
        HSTRING::from(format!("{frames}.bell"))
    }

    /// An event handle closed on drop.
    struct Event(HANDLE);

    // SAFETY: an event handle has no thread affinity; SetEvent and waits may come
    // from any thread.
    unsafe impl Send for Event {}
    // SAFETY: as above; `&Event` only signals or waits.
    unsafe impl Sync for Event {}

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: the handle is ours and closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    pub struct Studio {
        pub push: Arc<Push>,
    }

    pub struct Push {
        event: Event,
    }

    pub struct Helper {
        event: Event,
    }

    impl Studio {
        pub fn create(frames: &str) -> io::Result<Self> {
            // SAFETY: an unnamed-security, auto-reset, initially clear event with the
            // section's name plus `.bell`; default security limits it to this user's
            // session, like the section.
            let handle = unsafe { CreateEventW(None, false, false, &name(frames)) }
                .map_err(io::Error::other)?;
            Ok(Self {
                push: Arc::new(Push {
                    event: Event(handle),
                }),
            })
        }

        pub fn wait(&self, timeout: Duration) -> bool {
            let millis = timeout.as_nanos().div_ceil(1_000_000);
            let millis = u32::try_from(millis).unwrap_or(u32::MAX - 1);
            // SAFETY: waits on our own event handle, with a finite timeout.
            unsafe { WaitForSingleObject(self.push.event.0, millis) == WAIT_OBJECT_0 }
        }
    }

    impl Push {
        pub fn ring(&self) {
            // SAFETY: signals our own event handle.
            let _ = unsafe { SetEvent(self.event.0) };
        }
    }

    impl Helper {
        pub fn open(frames: &str) -> Option<Self> {
            // SAFETY: opens an existing named event with the right to signal it only.
            let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &name(frames)) }.ok()?;
            Some(Self {
                event: Event(handle),
            })
        }

        pub fn ring(&self) {
            // SAFETY: signals the event opened in `open`.
            let _ = unsafe { SetEvent(self.event.0) };
        }
    }
}

#[cfg(all(test, not(loom)))]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests fail by panicking.

    use super::*;
    use crate::{FrameRing, SlotLayout};

    const NOW: Duration = Duration::ZERO;
    /// A hang guard only: a ring is already there when the wait starts.
    const GUARD: Duration = Duration::from_secs(5);

    #[test]
    fn a_publish_rings_once_until_the_studio_rearms() {
        let studio = FrameRing::create(4, 4, SlotLayout::Rgba8Straight).unwrap();
        let bell = Doorbell::create(studio.name()).unwrap();
        let helper = FrameRing::open(studio.name(), 4, 4).unwrap();
        assert!(!studio.helper_rings());
        helper.attach_bell(&HelperBell::in_process(&bell));
        assert!(studio.helper_rings());
        let mut writer = helper.writer();
        helper.publish_with(&mut writer, |_| {});
        helper.publish_with(&mut writer, |_| {});
        assert!(bell.wait(GUARD));
        // The second publish found the ring pending: no second ring.
        assert!(!bell.wait(NOW));
        studio.rearm_bell();
        helper.publish_with(&mut writer, |_| {});
        assert!(bell.wait(GUARD));
        assert!(!bell.wait(NOW));
    }

    #[test]
    fn a_gpu_publish_rings_too() {
        let studio = FrameRing::create_with_gpu(4, 4, SlotLayout::Bgra8Premultiplied, 2).unwrap();
        let bell = Doorbell::create(studio.name()).unwrap();
        let helper = FrameRing::open(studio.name(), 4, 4).unwrap();
        helper.attach_bell(&HelperBell::in_process(&bell));
        let slot = helper.claim_gpu().unwrap();
        assert!(!bell.wait(NOW));
        helper.publish_gpu(slot, 1);
        assert!(bell.wait(GUARD));
    }

    #[test]
    fn a_helper_without_a_bell_leaves_the_studio_polling() {
        let studio = FrameRing::create(4, 4, SlotLayout::Rgba8Straight).unwrap();
        let bell = Doorbell::create(studio.name()).unwrap();
        let helper = FrameRing::open(studio.name(), 4, 4).unwrap();
        let mut writer = helper.writer();
        helper.publish_with(&mut writer, |_| {});
        assert!(!studio.helper_rings());
        assert!(!bell.wait(NOW));
    }

    #[test]
    fn the_studio_push_wakes_a_waiting_bell_from_another_thread() {
        let studio = FrameRing::create(4, 4, SlotLayout::Rgba8Straight).unwrap();
        let bell = Doorbell::create(studio.name()).unwrap();
        let push = bell.push();
        let pusher = std::thread::spawn(move || push.ring());
        assert!(bell.wait(GUARD));
        pusher.join().unwrap();
        // Many pushes with nobody waiting never block the pusher, and one wait
        // consumes them all.
        let push = bell.push();
        for _ in 0..100_000 {
            push.ring();
        }
        assert!(bell.wait(GUARD));
        assert!(!bell.wait(NOW));
    }
}
