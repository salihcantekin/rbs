//! Which application is in the foreground (ADR-0200 decision 7,
//! `docs/specs/input-port.md`, "Foreground watch").
//!
//! A second, small trait beside [`InputBackend`](crate::InputBackend): it needs no
//! Input Monitoring and shares nothing with the mouse monitor. A [`Watch`] reports
//! changes only while it lives; dropping it removes the OS hook.

use crate::error::InputError;

/// Receives the id of the application that became the foreground one: the program
/// file name on Windows (`game.exe`), the bundle id on macOS (`com.example.game`),
/// `None` when the OS does not say. RBS itself is never reported. Called on the
/// adapter's delivery thread (the watch thread on Windows, the main thread on macOS),
/// so it must return quickly and never block.
pub type ForegroundSink = Box<dyn Fn(Option<&str>) + Send + Sync + 'static>;

/// An OS API that tells when the foreground application changes.
pub trait ForegroundWatch: Send + Sync + std::fmt::Debug + 'static {
    /// Short adapter name for diagnostics, for example `"win-event-hook"`.
    fn name(&self) -> &'static str;
    /// Starts reporting changes to `sink`. Control thread; may start a thread and wait
    /// at most 500 ms for it. The app in the foreground when it starts is not reported:
    /// only a change is. No polling: the adapter waits on an OS notification.
    fn start(&self, sink: ForegroundSink) -> Result<Watch, InputError>;
    /// The applications that could come to the front now, for a picker of the
    /// `app-focus` trigger: each with the id the sink reports for it. RBS itself is left
    /// out. Control thread, on request only: a snapshot read when asked, with no watch
    /// running and nothing kept. The default lists none.
    fn running_apps(&self) -> Result<Vec<RunningApp>, InputError> {
        Ok(Vec::new())
    }
}

/// An application [`ForegroundWatch::running_apps`] lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    /// What the sink reports when it comes to the front: the program file name on
    /// Windows, the bundle id on macOS.
    pub id: String,
    /// Its name for people: the app's own name on macOS, the title of its first window
    /// on Windows; `id` when there is none.
    pub name: String,
}

/// A running foreground watch. Dropping it stops the reports: after `drop` returns no
/// new sink call starts and the sink has been dropped, so whatever it holds (a channel
/// sender, for example) is released.
#[must_use = "the watch stops when it is dropped"]
pub struct Watch {
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl Watch {
    /// A watch that runs `stop` when it is dropped. After `stop` returns, no new sink
    /// call may start and the sink must have been dropped.
    pub fn new(stop: impl FnOnce() + Send + 'static) -> Self {
        Self {
            stop: Some(Box::new(stop)),
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Watch")
    }
}

/// `apps` for a picker: one entry per id (the first kept), by name without case, then
/// by id.
pub fn sorted_apps(mut apps: Vec<RunningApp>) -> Vec<RunningApp> {
    let mut seen = std::collections::HashSet::new();
    apps.retain(|a| seen.insert(a.id.to_lowercase()));
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    apps
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn dropping_a_watch_runs_its_stop_once() {
        let stops = Arc::new(AtomicUsize::new(0));
        let watch = Watch::new({
            let stops = Arc::clone(&stops);
            move || {
                stops.fetch_add(1, Ordering::SeqCst);
            }
        });
        assert_eq!(stops.load(Ordering::SeqCst), 0);
        drop(watch);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
    }

    fn app(id: &str, name: &str) -> RunningApp {
        RunningApp {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn apps_are_listed_once_by_name() {
        let apps = sorted_apps(vec![
            app("zoom.exe", "Zoom Meeting"),
            app("obs64.exe", "obs"),
            app("ZOOM.EXE", "Zoom"),
            app("code.exe", "Visual Studio Code"),
        ]);
        let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["obs64.exe", "code.exe", "zoom.exe"]);
    }
}
