# ADR-0269: Quit does not ask about a recording that is already stopping

- Status: Accepted
- Date: 2026-12-18
- Deciders: Salih (owner, decision card 2026-12-18); independent review recorded below
- Supersedes: [ADR-0156](0156-ask-before-quitting-while-recording-and-stop-off-the-ui-thread.md) decision 1, the clause "a recording from its start until it has stopped", for the question only. The rest of ADR-0156 stays.

## Context

ADR-0156 decision 1 makes Quit ask "Stop recording and quit?" while a recording runs, counted from its start until it has stopped. "Until it has stopped" includes the stopping phase: the user pressed Stop and the host is closing the file (`rec_state::STOPPING`, `VerticalOut::Ending` for the vertical recording). A quit in that phase asks the user to confirm a stop they already chose. On SC-PC on 2026-12-18, a session closed RBS right after stopping a recording. The first close showed the question, which the automated session did not see, so RBS seemed to ignore it. The second close came after the stop had finished, and RBS quit.

Nothing is lost by quitting while a recording stops. The shutdown (ADR-0156 decision 5) drops the studio host on the `rbs-shutdown` thread. Its control thread handles every queued command first (a Stop sent just before Quit included), then waits for the recording's tail (`CLOSE_TAIL_GUARD`, 1 s) and closes the file and its markers on the same path as a normal Stop (`control_loop.rs`, `stop_recording`), within the studio step's 8 s budget.

## Decision

1. **Quit asks about a recording only while it starts or runs.** It asks while the main recording is starting or recording, or a vertical recording is starting or on. A main recording that is stopping, or a vertical one that is ending, does not ask; the quit goes on, and the shutdown finishes the stop. The question's words, the stream rules and Close with Keep RBS running stay as in ADR-0156.
2. **Only the question changes.** What keeps the computer awake (ADR-0263) still counts a stopping recording until it has stopped (`quit::outputs` keeps `live_state`).
3. **Tests.** `quit::tests` pin the rule: stopping and off do not ask; starting and running, main or vertical, do.

## Consequences

- Stopping a recording and then quitting takes one gesture, not two.
- A user who presses Stop by mistake and then Quit gets no second chance to keep recording. The stop itself already could not be undone, so the question did not offer one.
- A stream that is ending still asks, as before, and so does a vertical stream that is ending (`vertical_st`); only `rec_state` and `vertical_rec` are read for the recording. The owner's choice was about recordings only.
- With the cursor track on (ADR-0247), a quit while stopping ends RBS before the cursor layer is made: the layer is owed, as after "Quit anyway" (ADR-0247 decision 9), not lost. The layer question cannot show then, because the layer has not started.

## Alternatives considered

- Keep asking (ADR-0156 as written). Rejected by the owner: the question repeats a choice already made.
- Also skip the question for an ending stream. Not asked for; kept out of scope.

## Review

Independent review, 2026-12-18, by a fresh AI session that saw only this ADR, ADR-0156, `quit.rs` and the studio host and recorder code. Verdict: approve with changes.

- Checked: nothing is lost. `StudioHost::drop` joins the control thread, which reaches `Disconnected` only after draining its queue. `end_output` accepts an output that is already ending, and the tail wait (1 s guard) and `stop_recording` run as for a normal Stop. No race: `rec_state` becomes `STOPPING` only from `RECORDING`, and a refused stop republishes the state. The vertical stream is untouched. The keep-awake split is right.
- Findings and how they were resolved:
  1. The Review section was empty while Status said Accepted. Resolved: the review is recorded here. The owner chose this change on the thread's decision card (2026-12-18).
  2. `ui-design-system/outputs-and-live-controls.md` stated the old rule. Updated.
  3. The cursor layer was not mentioned. Added to Consequences.
  4. No CHANGELOG line. Added.
  5. The tests cover only `recording_asks`. Accepted: `quit_question` builds on `live_state` with one field replaced, and building `StudioUi` in a unit test is not cheap.
  6. Context should cite the shutdown path. Done.
