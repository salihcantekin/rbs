//! One step of a Properties slider drag with the studio at a time (Angle, Crop > Zoom),
//! as the picture panel's box drags already do (`PreviewEdit`'s request in flight).
//!
//! A slider reports every pointer move. Each step costs the control thread an apply and
//! the window an update; when a fast drag sends steps faster than that, they queued up,
//! and after the release the model walked through the whole backlog, so the slider
//! jumped back and crept forward to where it was let go (owner, 2026-12-16). Now a step
//! goes out only once the studio answered the one before it; meanwhile only the newest
//! value waits, so the last one always arrives and the backlog is never more than one.

use std::cell::RefCell;

use super::StudioUi;

thread_local! {
    /// The window's pace, on the UI thread only, as the guest window's and the Rule
    /// window's tickets are kept (`guest_page`, `automation_rule`).
    static PACE: RefCell<DragPace> = RefCell::new(DragPace::default());
}

/// Runs `f` on the UI thread's pace.
fn with_pace<T>(f: impl FnOnce(&mut DragPace) -> T) -> T {
    PACE.with(|p| f(&mut p.borrow_mut()))
}

/// The undo gesture of a UI drag number: 0 (or less) is none and never joins a step.
pub(super) fn ui_gesture(gesture: i32) -> u64 {
    if gesture > 0 {
        super::UI_GESTURE | gesture as u64
    } else {
        0
    }
}

/// What a paced step changes: steps with the same key replace each other while they wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StepKey {
    /// The scene item.
    pub(super) item: u32,
    /// Which slider: the method's name.
    pub(super) what: &'static str,
    /// The drag's undo gesture (never 0: a lone step is not paced).
    pub(super) gesture: u64,
}

/// The paced step with the studio, and the newest one waiting for it.
#[derive(Debug, Default)]
pub(super) struct DragPace {
    in_flight: Option<(u64, StepKey)>,
    waiting: Option<(StepKey, rbs_api::Command)>,
}

impl DragPace {
    /// A new step of a drag: the step to send now (asked by ticket, then [`Self::sent`]),
    /// or `None` while it waits for the one in flight. A step of another drag (or another
    /// slider) does not wait; the step that waited for the old one goes out first (the
    /// first value).
    pub(super) fn step(
        &mut self,
        key: StepKey,
        call: rbs_api::Command,
    ) -> (
        Option<rbs_api::Command>,
        Option<(StepKey, rbs_api::Command)>,
    ) {
        match self.in_flight {
            Some((_, k)) if k == key => {
                self.waiting = Some((key, call));
                (None, None)
            }
            _ => {
                let flush = self.waiting.take().map(|(_, c)| c);
                self.in_flight = None;
                (flush, Some((key, call)))
            }
        }
    }

    /// The step with `key` went out with `ticket`.
    pub(super) fn sent(&mut self, ticket: u64, key: StepKey) {
        self.in_flight = Some((ticket, key));
    }

    /// The studio answered `ticket`. `None` when it is not a paced step's; otherwise the
    /// waiting step to send now, if any.
    pub(super) fn answered(&mut self, ticket: u64) -> Option<Option<(StepKey, rbs_api::Command)>> {
        match self.in_flight {
            Some((t, _)) if t == ticket => {
                self.in_flight = None;
                Some(self.waiting.take())
            }
            _ => None,
        }
    }

    /// The studio restarted: an answer in flight never comes, so nothing waits for it.
    pub(super) fn reset(&mut self) -> Option<rbs_api::Command> {
        self.in_flight = None;
        self.waiting.take().map(|(_, c)| c)
    }
}

impl StudioUi {
    /// Sends one step of a slider drag through the pace: at once when nothing of that
    /// drag is with the studio, else as the newest waiting value. A step without a
    /// gesture (a click, a key, a reset) goes out at once as before.
    pub(super) fn call_paced(&mut self, key: StepKey, call: rbs_api::Command) {
        if key.gesture == 0 {
            self.call(call);
            return;
        }
        let (flush, go) = with_pace(|p| p.step(key, call));
        if let Some(c) = flush {
            self.call(c);
        }
        if let Some((key, call)) = go {
            let ticket = self.ask(call);
            with_pace(|p| p.sent(ticket, key));
        }
    }

    /// An answer to a paced step: sends the step that waited for it. `true` when the
    /// ticket was one (a refusal was already shown, as for any window call).
    pub(super) fn paced_answer(&mut self, ticket: u64) -> bool {
        let Some(next) = with_pace(|p| p.answered(ticket)) else {
            return false;
        };
        if let Some((key, call)) = next {
            let ticket = self.ask(call);
            with_pace(|p| p.sent(ticket, key));
        }
        true
    }

    /// The studio restarted or failed: a waiting step goes out without the pace.
    pub(super) fn reset_pace(&mut self) {
        if let Some(c) = with_pace(DragPace::reset) {
            self.call(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_api::request as rq;

    fn rotation(item: u32, degrees: f64, gesture: u64) -> rbs_api::Command {
        rbs_api::Command::ItemSetRotation(rq::SetItemRotation {
            item,
            degrees,
            canvas: rbs_api::types::OutputCanvas::Main,
            gesture,
        })
    }

    fn key(item: u32, gesture: u64) -> StepKey {
        StepKey {
            item,
            what: "item.set_rotation",
            gesture,
        }
    }

    /// A fast drag: sixty moves while the studio answers none, then the answers. Only
    /// the first and the newest value go out, and the newest is the last value dragged.
    #[test]
    fn a_fast_drag_keeps_one_step_with_the_studio_and_ends_on_the_last_value() {
        let mut pace = DragPace::default();
        let mut sent = Vec::new();
        let mut ticket = 0;
        for i in 0..60 {
            let (flush, go) = pace.step(key(7, 1), rotation(7, f64::from(i), 1));
            assert!(flush.is_none());
            if let Some((k, c)) = go {
                ticket += 1;
                sent.push(c);
                pace.sent(ticket, k);
            }
        }
        assert_eq!(sent, vec![rotation(7, 0.0, 1)], "one step in flight");
        // The studio answers the first: the newest waiting value goes, nothing else.
        let (k, c) = pace.answered(ticket).unwrap().unwrap();
        assert_eq!(c, rotation(7, 59.0, 1));
        ticket += 1;
        pace.sent(ticket, k);
        assert_eq!(
            pace.answered(ticket),
            Some(None),
            "nothing waits after the last"
        );
        assert_eq!(pace.answered(ticket), None, "a ticket is answered once");
    }

    #[test]
    fn another_drag_does_not_wait_and_the_old_drags_last_step_still_goes() {
        let mut pace = DragPace::default();
        let Some((k, _)) = pace.step(key(7, 1), rotation(7, 1.0, 1)).1 else {
            panic!("the first step goes at once");
        };
        pace.sent(1, k);
        assert_eq!(pace.step(key(7, 1), rotation(7, 2.0, 1)).1, None);
        // The next drag (a new gesture) starts before the answer came.
        let (flush, go) = pace.step(key(7, 2), rotation(7, 5.0, 2));
        assert_eq!(
            flush,
            Some(rotation(7, 2.0, 1)),
            "the old drag ends where it was let go"
        );
        assert_eq!(go, Some((key(7, 2), rotation(7, 5.0, 2))));
        // The old answer is no longer the pace's.
        pace.sent(2, key(7, 2));
        assert_eq!(pace.answered(1), None);
    }

    #[test]
    fn a_restart_lets_the_waiting_step_out_and_stops_waiting() {
        let mut pace = DragPace::default();
        pace.sent(1, key(7, 1));
        assert_eq!(pace.step(key(7, 1), rotation(7, 3.0, 1)).1, None);
        assert_eq!(pace.reset(), Some(rotation(7, 3.0, 1)));
        assert!(matches!(
            pace.step(key(7, 1), rotation(7, 4.0, 1)).1,
            Some(..)
        ));
    }

    /// Through the window: the studio's answer (here a refusal, which still lets the
    /// next step go) takes the waiting value out, and the drag ends with nothing waiting.
    #[test]
    fn the_windows_answer_sends_the_newest_waiting_step() {
        let (mut ui, d) = crate::studio_ui::tests::ui("drag-pace");
        for i in 0..60 {
            ui.call_paced(key(7, 1), rotation(7, f64::from(i), 1));
        }
        let first = with_pace(|p| p.in_flight)
            .expect("one step with the studio")
            .0;
        assert_eq!(
            with_pace(|p| p.waiting.as_ref().map(|(_, c)| c.clone())),
            Some(rotation(7, 59.0, 1))
        );
        let refused = || {
            Err(rbs_api::ApiError::new(
                rbs_api::ErrorKind::Internal,
                "refused",
            ))
        };
        ui.apply(rbs_app::studio_host::Update::ApiAnswer {
            ticket: first,
            result: refused(),
        });
        let second = with_pace(|p| p.in_flight).expect("the newest value went").0;
        assert_ne!(second, first);
        assert!(with_pace(|p| p.waiting.is_none()));
        ui.apply(rbs_app::studio_host::Update::ApiAnswer {
            ticket: second,
            result: refused(),
        });
        assert!(with_pace(|p| p.in_flight.is_none()), "the drag is over");
        // A step without a gesture (a click) is never paced.
        ui.call_paced(key(7, 0), rotation(7, 90.0, 0));
        assert!(with_pace(|p| p.in_flight.is_none()));
        let _ = std::fs::remove_dir_all(d);
    }
}
