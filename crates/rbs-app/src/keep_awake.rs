//! Keeping the computer awake while an output runs (ADR-0263): the system must not
//! sleep in the middle of an unattended recording or stream. The hold is taken through
//! the platform shell ([`rbs_shell::PlatformShell::keep_awake`]) on the change from
//! "nothing runs" to "an output runs", and dropped on the change back and at the end
//! of the shutdown. Nothing is asked of the system while nothing runs or nothing
//! changes (P13); the UI thread's sync only compares three flags.

use std::cell::RefCell;

use rbs_core::log::Area;
use rbs_shell::{Held, ShellError};

/// The text the system shows for the hold (`pmset -g assertions`, `powercfg /requests`).
pub const REASON: &str = "RBS is recording, streaming or sending the virtual camera";

/// The outputs that keep the computer awake (ADR-0263 decision 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outputs {
    /// A recording runs, main or vertical, from its start until it has stopped.
    pub recording: bool,
    /// A stream runs, main or vertical, from Go live until it has ended.
    pub streaming: bool,
    /// RBS sends the program to the virtual camera.
    pub camera: bool,
}

impl Outputs {
    /// Whether any of them runs.
    pub fn any(self) -> bool {
        self.recording || self.streaming || self.camera
    }
}

/// The hold and the state it follows.
#[derive(Debug, Default)]
pub struct KeepAwake {
    /// An output ran at the last [`sync`](Self::sync).
    on: bool,
    /// What the shell gave; dropping it lets the system sleep.
    held: Option<Held>,
}

impl KeepAwake {
    /// Follows `outputs`: on the change to "an output runs" calls `take` once and keeps
    /// what it gives; on the change back drops it. While nothing changes, `take` is not
    /// called, also after the shell refused (no retry until the outputs stop and start
    /// again).
    pub fn sync(&mut self, outputs: Outputs, take: impl FnOnce() -> Result<Held, ShellError>) {
        let on = outputs.any();
        if on == self.on {
            return;
        }
        self.on = on;
        if !on {
            if self.held.take().is_some() {
                rbs_core::info!(Area::App, "no output runs: the computer may sleep again");
            }
            return;
        }
        match take() {
            Ok(held) => {
                self.held = Some(held);
                rbs_core::info!(Area::App, "an output runs: keeping the computer awake");
            }
            // This system has no such hold (Linux): nothing to keep.
            Err(ShellError::NotYet) => {}
            Err(e) => {
                rbs_core::warn!(
                    Area::App,
                    "the computer may sleep while an output runs: {e}"
                );
            }
        }
    }

    /// Drops the hold, whatever runs (the end of the shutdown).
    pub fn release(&mut self) {
        self.on = false;
        self.held = None;
    }

    /// Whether the hold is kept now.
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }
}

thread_local! {
    /// The UI thread's hold.
    static UI: RefCell<KeepAwake> = RefCell::new(KeepAwake::default());
}

/// This thread's hold follows `outputs`, through this thread's shell
/// ([`crate::shell::current`]).
pub fn sync(outputs: Outputs) {
    UI.with(|k| {
        k.borrow_mut()
            .sync(outputs, || crate::shell::current().keep_awake(REASON));
    });
}

/// Drops this thread's hold: the shutdown has finished.
pub fn release() {
    UI.with(|k| k.borrow_mut().release());
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    /// A fake shell's `keep_awake`: counts the holds it gives and the ones dropped.
    #[derive(Default)]
    struct FakeShell {
        taken: Cell<u32>,
        released: Rc<Cell<u32>>,
        refuse: Cell<bool>,
    }

    /// A hold of [`FakeShell`]; dropping it counts a release.
    struct Hold(Rc<Cell<u32>>);

    impl Drop for Hold {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    impl FakeShell {
        fn keep_awake(&self) -> Result<Held, ShellError> {
            self.taken.set(self.taken.get() + 1);
            if self.refuse.get() {
                return Err(ShellError::Os("refused".into()));
            }
            Ok(Box::new(Hold(Rc::clone(&self.released))))
        }

        fn counts(&self) -> (u32, u32) {
            (self.taken.get(), self.released.get())
        }
    }

    const NOTHING: Outputs = Outputs {
        recording: false,
        streaming: false,
        camera: false,
    };

    #[test]
    fn the_hold_is_taken_once_kept_while_any_output_runs_and_dropped_after_the_last() {
        let shell = FakeShell::default();
        let mut k = KeepAwake::default();
        let sync = |k: &mut KeepAwake, o: Outputs| k.sync(o, || shell.keep_awake());

        // Nothing runs: no call at all.
        sync(&mut k, NOTHING);
        sync(&mut k, NOTHING);
        assert_eq!(shell.counts(), (0, 0));

        // The first output starts: taken exactly once.
        let rec = Outputs {
            recording: true,
            ..NOTHING
        };
        sync(&mut k, rec);
        sync(&mut k, rec);
        assert_eq!(shell.counts(), (1, 0));
        assert!(k.holds());

        // A second starts, then the first stops: kept, no new call.
        sync(
            &mut k,
            Outputs {
                streaming: true,
                ..rec
            },
        );
        let live = Outputs {
            streaming: true,
            ..NOTHING
        };
        sync(&mut k, live);
        assert_eq!(shell.counts(), (1, 0));
        assert!(k.holds());

        // The last stops: dropped once, and nothing more while nothing runs.
        sync(&mut k, NOTHING);
        sync(&mut k, NOTHING);
        assert_eq!(shell.counts(), (1, 1));
        assert!(!k.holds());
    }

    #[test]
    fn every_output_counts_and_the_shutdown_drops_the_hold() {
        for o in [
            Outputs {
                recording: true,
                ..NOTHING
            },
            Outputs {
                streaming: true,
                ..NOTHING
            },
            Outputs {
                camera: true,
                ..NOTHING
            },
        ] {
            assert!(o.any(), "{o:?}");
            let shell = FakeShell::default();
            let mut k = KeepAwake::default();
            k.sync(o, || shell.keep_awake());
            assert_eq!(shell.counts(), (1, 0));
            // Shutdown with the output still running.
            k.release();
            assert_eq!(shell.counts(), (1, 1));
            assert!(!k.holds());
            k.release();
            assert_eq!(shell.counts(), (1, 1));
        }
        assert!(!NOTHING.any());
    }

    #[test]
    fn a_refused_hold_is_not_asked_again_until_the_outputs_start_again() {
        let shell = FakeShell::default();
        shell.refuse.set(true);
        let mut k = KeepAwake::default();
        let rec = Outputs {
            recording: true,
            ..NOTHING
        };
        k.sync(rec, || shell.keep_awake());
        k.sync(rec, || shell.keep_awake());
        assert_eq!(shell.counts(), (1, 0));
        assert!(!k.holds());

        k.sync(NOTHING, || shell.keep_awake());
        shell.refuse.set(false);
        k.sync(rec, || shell.keep_awake());
        assert_eq!(shell.counts(), (2, 0));
        assert!(k.holds());
    }
}
