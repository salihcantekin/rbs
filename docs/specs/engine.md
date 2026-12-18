# Spec: Engine loop

- Status: Draft
- Owner crate(s): `rbs-engine`
- Related ADRs: [0037](../adr/0037-audio-graph.md), [0013](../adr/0013-zero-cost-when-unused.md), [0020](../adr/0020-node-contract-and-schedule-swap.md), [0024](../adr/0024-node-restart-with-back-off.md), [0026](../adr/0026-partitions-and-queues.md), [0027](../adr/0027-engine-loop.md), [0029](../adr/0029-final-ticks-on-drain.md), [0030](../adr/0030-worker-thread-setup.md), [0193](../adr/0193-simple-group-show-and-scroll-resources.md)

## Purpose

Runs a logical media graph split into partitions, each partition's executor on its own worker thread, with the control loop that drives restarts and a shutdown in pipeline order. The composition roots (`rbs-app`, `rbs-cli`) supply runtimes and node instances; the engine names no adapter, GPU or UI crate.

## Scope

In scope: worker threads, pacing, applying lowered descriptions to partitions (including node moves), the restart control loop, shutdown, a non-blocking handle for UI threads.

Out of scope (later): CPU affinity, waitable high-resolution timers, the control API (`rbs-api`). Audio partitions are ordinary `Cadence` partitions at the block rate with `catch_up` (ADR-0037, [audio graph spec](audio-graph.md)).

## Contract

```rust
pub struct Engine;                  // control-thread API
impl Engine {
    pub fn new() -> Self;           // MonotonicClock, EngineConfig::default()
    pub fn with_clock(clock: Arc<dyn Clock>, config: EngineConfig) -> Self;
    pub fn add_partition<X: Runtime>(&mut self, id: PartitionId, shared: Arc<X::Shared>,
        local: X::Local, pacing: Pacing) -> Result<(), EngineError>;
    pub fn adopt<X: Runtime>(&mut self, p: PartitionId, id: NodeId, node: Box<dyn Node<X>>)
        -> Result<(), EngineError>;
    pub fn take<X: Runtime>(&mut self, p: PartitionId, id: NodeId)
        -> Result<Option<Box<dyn Node<X>>>, EngineError>;
    pub fn apply(&mut self, logical: &GraphDescription) -> Result<Applied, EngineError>;
    pub fn apply_draining(&mut self, logical: &GraphDescription) -> Result<Applied, EngineError>; // ADR-0041
    pub fn service(&mut self) -> Serviced;     // one round of the control loop
    pub fn shutdown(&mut self) -> Shutdown;    // idempotent; also on drop
    pub fn pipeline_order(&self) -> Vec<PartitionId>;
    pub fn crossings(&self) -> &[Crossing];
    pub fn retry(&mut self, id: NodeId) -> bool;
    pub fn fault(&self, id: NodeId) -> Option<FaultStatus>;
    pub fn set_restart_policy(&mut self, p: PartitionId, policy: RestartPolicy) -> Result<(), EngineError>;
    pub fn worker_stats(&self, p: PartitionId) -> Option<Arc<WorkerStats>>;
    pub fn has_worker(&self, p: PartitionId) -> bool;
    pub fn workers(&self) -> usize;
    pub fn wake(&self, p: PartitionId);
    pub fn set_packet_capacity(&mut self, packets: usize);
    pub fn set_thread_policy(&mut self, policy: Option<Arc<dyn ThreadPolicy>>); // ADR-0030
}

pub enum Pacing {
    Cadence { cadence: Cadence, offset: Duration, catch_up: u32 },  // render, encoders (catch_up 0); audio (Pacing::stream)
    Doorbell { timer: Duration },                    // outputs
}

pub struct EngineHandle;            // non-blocking, owns the engine on "rbs-control"
impl EngineHandle {
    pub fn new(engine: Engine, events: EventSink) -> Self;
    pub fn apply(&self, logical: GraphDescription) -> Result<(), EngineError>;
    pub fn run(&self, job: impl FnOnce(&mut Engine) + Send + 'static) -> Result<(), EngineError>;
    pub fn shutdown(&self) -> Result<(), EngineError>;
}
pub type EventSink = Box<dyn FnMut(EngineEvent) + Send>;
pub enum EngineEvent { Applied(Applied), ApplyFailed(EngineError),
    Runtime(PartitionId, RuntimeEvent), Error(EngineError), ShutDown(Shutdown) }
```

Invariants (tested in `crates/rbs-engine/tests/engine.rs` unless noted):

1. **Zero cost when unused.** A partition has a worker thread exactly while its running schedule has nodes. An engine whose partitions run nothing has no thread, and `service().wait` is `None` when nothing runs and no restart is due. A running worker does not by itself bound the wait (ADR-0154). A bypass unparks the control thread; the caller binds that thread, loads the bypass counter, and only then parks, with no park between the load and its own park. The caller sleeps until the next command or that unpark, and does not substitute an idle poll. A disconnect is a wake too: a caller that parks without a deadline keeps its channel's only `Sender` in one owner that unparks after every send and, once it has disconnected, when it is dropped (`EngineHandle`; `rbs-app` `ControlOut`, whose last reference can drop on a worker thread). `wait` is still capped by `control_interval` while a swap is in flight, a part is dirty, a move is waiting, or a retired endpoint remains. An `EngineHandle` starts its control thread on the first command.
2. **Cadence.** Tick `i` of a `Cadence` worker runs no earlier than `cadence.time_of(i) + offset` on the engine clock and carries `Tick::of(&cadence, i)`. Tick indices never repeat, also across worker restarts. A late worker at most `catch_up` ticks behind runs the next tick, so it runs every due tick in order and counts each one run behind time in `WorkerStats::caught_up` (audio partitions, where a skipped tick is a lost block; `Pacing::stream(cadence, catch_up)`); further behind, or with `catch_up` 0 (video: `Pacing::cadence`, `cadence_after`), it runs only the newest due tick and `WorkerStats::late` grows by the number skipped (`worker.rs` tests `a_stream_worker_*`).
3. **Doorbell.** A `Doorbell` worker ticks after each ring and after `timer` without one (also when nothing ever rings). With a long timer, every tick follows a ring (at most two wake-ups per ring).
4. **Swaps.** After `Engine::apply` returns without `SwapTimeout`, each touched partition runs its new schedule. A cadence worker swaps on wake-up between ticks (`Executor::swap_pending`) and never runs an extra tick to do so (`rbs-graph` test `swap_pending_swaps_between_ticks_without_running_a_tick`).
3a. **Only changed parts are sent** (perf G-01). A partition is touched by an `apply` only if its part differs from the one it runs (other nodes, states, descriptors or links; the id counter a part carries does not count), or if something since its last successful apply could change what its controller does with the same part: an `adopt`, `take` or `retry` on it, a move into or out of it, a `set_restart_policy`, a failed apply or settle, a part still unsent, a swap still in flight (the apply collects it first and reports `SwapTimeout` again if it is still stuck), a drain still pending, or a restart that is due. An untouched partition gets no apply, no new schedule and no wait; `Applied::reports` repeats its last report without events, so a node that still cannot join is reported on every apply as before (tests `an_edit_sends_only_the_partitions_whose_part_changed`, `an_unchanged_part_is_sent_again_after_its_partition_gets_an_instance`, `a_swap_still_in_flight_is_reported_again_by_an_unchanged_apply`).
4a. **Consumers start first.** A plain `apply` sends the parts of phase 2 (every touched partition after the moves of invariant 5) in reverse pipeline order, in waves (perf G-07): each part of a wave is applied and its worker woken, then every swap of the wave is settled. A partition that feeds a partition of the current wave over a queue starts the next wave, so it is sent only after that consumer settled: its new nodes are prepared on the control thread (a device open may block there), a worker it lacks is started, and the swap is collected. A partition that already has a worker swaps its new schedule on its next wake-up, before `settle`, so this order is what keeps a producer from writing into a new queue whose reader does not run yet: a slow prepare downstream (an encoder session) or upstream (a cold microphone or camera) never leaves frames to be replaced in a queue before anyone takes them. A consumer that starts first reads an empty queue until its producer swaps. Partitions with no queue between them swap together, so an edit waits about as long as the slowest swap of a wave, not the sum. `apply_draining` keeps pipeline order and settles one partition at a time (8c), and phase 1 sends the partitions moved nodes leave first, as before (tests `an_apply_starts_consumers_before_the_partitions_feeding_them`, `a_branch_added_to_a_running_render_starts_downstream_first`, `partitions_with_no_queue_between_them_swap_together`).
5. **Moves** follow ADR-0026 Decision 6 in two phases; a partition that gains a moved instance is sent its part again after the move, also when it lost a node in the same edit. The moved instance runs in its new partition; a move to another runtime keeps it in the old one (`MoveWrongRuntime`). A move whose old partition has not swapped in time waits and is finished by `service`.
6. **Retired endpoints** are dropped once idle, on the control thread, also when their swap timed out (then by `service`).
6a. **Unsent parts.** A part not sent because a swap was still in flight is sent by a later `service`; `service().wait` stays bounded while such work is pending.
7. **Restarts.** A node bypassed on a worker is reported (`RuntimeEvent::Failed`) by a later `service` and, after its back-off, prepared again (`Restarted`) without any edit.
8. **Shutdown order.** Partitions drain in pipeline order (topological along queues, ties and cycles by id): every node of a producer partition is released before any node of the partitions it feeds. All workers are joined afterwards; later calls return `EngineError::ShutDown`.
8a. **Final ticks.** Before its empty schedule is swapped in, each running partition runs its final tick(s) on its own worker, on the old schedule: a `Cadence` worker one tick at once (the next free index, which may be up to one period ahead of its time), so an encoder encodes the last frame render wrote; a `Doorbell` worker one tick, then one more for each ring a `PacketReader` left because packets were still queued (at most `MAX_DRAIN_TICKS` = 4096), so every packet in the queue when the output drains is passed on (best effort in a cycle of partitions); an audio queue reader rings after every block it passes on a final tick, so its partition's last final tick passes none (ADR-0045). Final ticks carry `Tick::draining = true` (ADR-0043), and only they do: it tells nodes that this is the end of their streams, so an encoder flushes what it holds back. It is set when the tick is built in the drain branch; the run path is unchanged. Afterwards the worker runs no tick; the empty schedule is swapped (and nodes cooled) on the same worker thread. If the final ticks miss `swap_timeout`, the worker is joined instead and the partition drained on the control thread.
8c. **Draining apply** (ADR-0041). `apply_draining` is `apply`, except that each partition that has a worker and whose new part is empty runs its final tick(s) first, exactly as in 8a, and then gets the empty part (its worker then stops, invariant 1). Parts are sent in pipeline order over the union of the queues before and after the edit, so a partition drains after the partitions that fed it, even though the edit retires the queues between them. A part left unsent by a `SwapTimeout` (an earlier swap of that partition still in flight) keeps its drain: `service` runs the final ticks right before it sends the part, unless a later `apply` gave the partition nodes again (test `a_drain_held_up_by_a_swap_timeout_runs_when_the_control_loop_sends_the_part`). A drain that misses `swap_timeout` is `DrainTimeout`; the worker is joined and the part swapped on the control thread. Partitions that keep nodes are not drained and do not stop. A drained partition takes a schedule again like any idle one (a new worker; tick indices continue, so the index its final tick used ahead of time is skipped). `apply` never runs a final tick (test `apply_without_draining_runs_no_final_tick`; `a_branch_removed_with_apply_draining_drains_while_render_keeps_running`).
8b. **Thread setup** (ADR-0030). With a `ThreadPolicy` set, each worker calls `enter` on its own thread before its first tick (`Periodic { period }` for `Cadence`, `Responsive` for `Doorbell`) and drops the guard on that thread after its last tick; an error or panic leaves the worker at the default class (`WorkerStats::policy_errors`, `thread_grant() == None`). Without a policy nothing is called. A third class, `Background` (granted as `ThreadGrant::Lowered`), is for cold work outside the engine that should yield to everything else, such as the cursor layer render (ADR-0247 decision 9): Windows below-normal priority, macOS QoS utility, Linux nice 10, CPU priority only, so the three platforms agree (set back best effort, since raising priority again may need privilege: enter it only on a thread that ends with its work, and hold no lock a hot thread waits on); engine workers never ask for it. Every thread that ticks or swaps an executor calls `Executor::attach` first and `Executor::detach` before the executor leaves it (workers, and the control thread around a swap without a worker); a dropped partition retires its parked executor on the control thread (`Executor::retire`: attach, cool, detach, drop).
9. **Runtime types** are checked: typed calls on a partition of another runtime return `WrongRuntime`.
10. **Observable stops and tick indices.** `WorkerStats::stops` counts the times the control thread asked a worker of the partition to stop, counted before it joins the worker. `WorkerStats::next_index` is the index of the next tick the partition's worker runs: every lower index ran, was skipped late, or passed while no worker ran (a drained worker's final tick taken ahead of its time counts as run). It is `ticks + late` plus a base the worker stores once when it starts, so the tick loop does no extra work. Tests use these (with `starts`, `ticks` and the tick indices a runtime sees in `begin_tick`/`end_tick`) to react to engine steps instead of timing them (ADR-0032).
11. **Tick times.** A cadence worker reads the clock again after each tick it runs (not the final tick of a drain) and notes how long the tick took in `WorkerStats::tick_times` (`TickTimes`: count, last, longest, sum, and how many ticks took under 25, 50, 75 and 100 % of the cadence period, or more). It is one clock read and five relaxed atomics per tick, no allocation (`worker.rs` test `tick_times_count_how_long_each_tick_ran`). `Studio::render_tick_times` reads the render partition's. The same reading goes into the next tick as `Tick::previous_busy`, so the ISO exports judge lateness from the previous tick's time (ADR-0086 decision 9) and the `iso_cost` example prints them for step 3's measurements (P15).

Thread rules: every `Engine` method runs on the control thread and may block up to `EngineConfig::swap_timeout` per wait for a worker (`shutdown` waits up to twice per partition: final ticks, then the swap), plus as long as a node hung in `process` takes to return. `EngineHandle` methods never block (they queue a command); its `EventSink` runs on the control thread and must not block. Dropping an `EngineHandle` shuts down and joins.

## Errors and failure behaviour

- `EngineError` reports per-partition problems inside `Applied::errors`, `Serviced::errors` and `Shutdown::errors`; one partition's failure does not stop the others. `Engine::apply` returns `Err` only for `UnknownPartition` (nothing applied) and `ShutDown`.
- Final ticks that do not finish within `swap_timeout` are reported (`DrainTimeout`); the worker is joined (waiting for a node still in `process`) and the partition is drained on the control thread.
- A swap that does not complete within `swap_timeout` is reported (`SwapTimeout`); `service` collects it and finishes what waited for it (unsent parts, moves, retired endpoints). A worker thread that cannot start is reported (`Spawn`) and tried again on the next apply. A drain that times out at shutdown is finished after the worker is joined: the nodes are cooled on the control thread and released.
- `EngineHandle`: a panicking `run` job is reported (`EngineError::JobPanicked`) and the engine keeps running; a panicking `EventSink` ends the control thread. A node hung in `process` blocks shutdown (and so `EngineHandle`'s drop) until it returns.
- `X::Local` and node instances move to a new OS thread whenever a partition's worker is stopped and started again (ADR-0013). A runtime that needs a thread-bound context (COM apartment, CUDA current context) binds it in `Runtime::attach` and unbinds it in `Runtime::detach`, which run on each thread before it ticks or swaps and before the executor leaves it (ADR-0030). Node instances themselves must not be thread-affine.
- Node failures are contained by the executor and controller (ADR-0020, ADR-0024); the worker loop itself never panics on node errors.

## Group Show and group Scroll (ADR-0193)

[ADR-0193](../adr/0193-simple-group-show-and-scroll-resources.md) supersedes
ADR-0190, ADR-0191 and ADR-0192 in full: there is no executor service mailbox,
quiesce path, incremental release or staged Show commit. Group Show starts
cues on the control thread like `item.show`, and the studio reconciles the
graph through ordinary `apply`; group Scroll intermediates follow the ordinary
node lifecycle (`prepare`, `warm`, `process`, `cool`, `release`) on the
compositor's own executor ([gpu-compositor](gpu-compositor/scrolling.md#scrolling-groups-adr-0185-adr-0188-adr-0193)).
Nothing here changes the engine contract above. Not implemented yet.

## Performance requirements

- The worker loop (hot path) does per iteration: one atomic load of the worker's mode (run, drain, held, stop; two on a doorbell worker, before and after its wait), clock reads, a `park_timeout` or `Doorbell::wait`, `Executor::swap_pending` (one `try_recv` when nothing is pending) and `run_tick`. No allocation or I/O. Cadence workers take no lock; `Doorbell::wait` takes the doorbell's registration lock, contended at most by a ringer's `try_lock` around one `unpark` (output workers only). `ring` and `wait` each have a `SeqCst` fence between their atomic and the lock, so a ring is never lost to a ringer that finds the lock taken while the worker misses the flag (store/load reordering on weakly ordered CPUs).
- Measured with `cargo bench -p rbs-engine --bench cross_thread` (numbers in ADR-0027): packet hand-off encoder to output across threads p50 36 us; render to output at 60 fps with a quarter-frame encoder offset mean 4.4 ms.

## Conformance tests

`crates/rbs-engine/tests/engine.rs`; the allocation guard for the worker loop (both pacings, run on the test thread) in `crates/rbs-engine/src/worker.rs`; the lowering property `crates/rbs-graph/tests/partition_plan.rs` (the parts' plans together equal the logical plan over random graphs and edits).

## Open questions

- A move overtaken by a second move of the same node before its first finished (A to B pending after a timeout, then B to C) is dropped and the second reports `MoveNotIdle`; the node is applied again on the next edit that touches it. Tracking where each instance actually is would close this.
- A non-blocking `apply` state machine if a control-thread caller ever cannot wait.
