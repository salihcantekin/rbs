# Spec: Automation rules

- Status: Draft (phases 1 and 2 built, the media-ended trigger built; the idle-input trigger later)
- Owner crate(s): `rbs-automation` (engine and registry); wiring in `rbs-studio-host`, `rbs-app`, `rbs-cli`
- Related ADRs: [0200](../adr/0200-automation-rules-and-scene-switcher.md), [0013](../adr/0013-zero-cost-when-unused.md), [0044](../adr/0044-control-api-protocol-and-security.md), [0162](../adr/0162-extension-ready-registries-and-plugin-order.md), [0163](../adr/0163-one-command-path-for-the-window-and-the-api.md)
- Related specs: [control-api.md](control-api.md), [user-data.md](user-data.md), [input-port.md](input-port.md), [diagnostics-log.md](diagnostics-log.md)

## Purpose

Rules that switch scenes and run other control API requests on their own: "switch to Game when the game is in front", "go to BRB after 10 s of silence", "when the stream starts, start recording", "at 20:00 switch to Intro". The engine is event driven and costs nothing while no rule needs it (ADR-0200 decisions 1 and 2).

## Scope

Phase 1 (ADR-0200 decision 13): the engine, the registry and the built-in types, the rule document, the `automation.*` control API namespace and tests. Phase 2: the rules panel and window titles. Later: the idle-input trigger, plugin types, rule export. The media-ended trigger is built (protocol 1.163, the `media.state` topic).

Implementation status (2026-12-03): the engine, registry, built-in types and their tests are in `rbs-automation`; the document in `rbs-user-data`; the `automation.*` API (protocol 1.129), the control thread's handling and the `automation` thread in `rbs-studio-host`. The shared level reader is in `rbs-studio-host` `levels.rs`. The foreground watch is the input port's `ForegroundWatch` (input-port.md, "Foreground watch"), started by the host only while an enabled `app-focus` rule runs; where a root sets none (`rbs-cli`), `app-focus` rules save but never fire.

Phase 2 (2026-12-03): the window side. The panel and the Rule window are on main, approved by the owner; Edit rule and Duplicate rule (protocol 1.131) and the status bar note are on main (protocol 1.131), and the running-apps list for the app trigger (protocol 1.132). The host publishes the rules as `Update::Automation` when they change. The **Automation panel** (`rbs.automation`, `rbs_app::automation_panel` model, `automation_page.rs`, `ui/automation_panel.slint`) lists each rule in its own small card: the name with an on/off Toggle, a one-line summary in words, the last run or problem, an edit (pencil) button and a more button, a Pause/Resume button and Add; a rule's menu (context `automation-rule`, target `id`) has Run now, Edit rule, Duplicate rule, Rule on and Remove rule (which asks first, since it cannot be undone), and Pause automation is a command for keys; the window's own are `ui.automation.edit` and `ui.automation.duplicate` (protocol 1.131), the rest `automation.*` calls. While automation is paused the status bar shows "Automation paused", which opens the panel. **Turned on in Settings** (owner, 2026-12-17): automation is a feature the user turns on in Settings › Automation ("Use automation rules", `app.toml` `automation`, default off). Off, the Automation panel is not listed in View › Panels (an open one closes), its commands are not in the RBS menu and are disabled in the menu bar, the status bar shows no "Automation paused", and the window pauses the rules of each collection it loads (`automation.pause`), so none runs; the rules are kept. Turning it on resumes them (`automation.resume`) and opens the panel once. The **Rule window** (`RuleWindow`, `ui/rule.slint`, `rbs_app::automation_draft`, `automation_rule.rs`) edits one rule in three cards, "When this happens" (the trigger), "Only if all of these are true" (conditions) and "Then do these, in order" (actions: curated choices such as Switch scene, Mute source, and Any command for any allowed method with its parameters as JSON), with Cooldown, Priority and Not while live under Advanced; Save sends `automation.set` and shows a refusal's message in the window. Trigger and condition settings are drawn from their `rbs-params` schemas by the shared settings fields (`SettingFieldView`, `rbs_app::setting_fields`; see ui-design-system.md). The app trigger's App setting offers the running apps (`automation.field_options`, protocol 1.132) in a list under the field; picking one fills it, typing stays possible. Not yet: the device tests of the foreground watch.

## Rules

A rule (`rbs_automation::Rule`) holds:

| Field | Meaning |
| --- | --- |
| `id` | Unique in the collection's document. |
| `name` | The user's name for it; not empty. |
| `enabled` | Default `true`. A disabled rule is kept and never runs. |
| `trigger` | `{type, params}`: one registered trigger type. |
| `conditions` | Up to 8 `{type, params}`, all of which must hold. |
| `actions` | 1 to 32 `{method, params, delay_ms}`: control API requests, in order. `delay_ms` (up to one hour) is the wait after the previous action's answer, or after the trigger for the first. |
| `cooldown_ms` | Default 2000, at most one hour. After a run starts, the rule does not run again for this long. |
| `priority` | Default 0, from -100 to 100. When several rules fire on one input, the highest runs; a tie goes to the earlier rule in the list; the rest are skipped. |
| `not_while_live` | Skip while a stream or recording runs on the main canvas. |
| `author` | `"this_computer"` or `{"token": name}` (ADR-0200 decision 5). |

An action may call only a method whose scope is `read` or `control`, and never `ui.*`, `automation.*`, `events.*` or a session method; its parameters must be what the method accepts. This is checked when the rule is saved and again when it runs.

### Runs

When a rule's trigger fires, its guards are checked in this order, and the first that fails names why it did not run (`Skip`): not runnable (unknown type, refused settings or action, or a named scene or source that no longer exists); chain depth; its previous run is still going; cooldown; `not_while_live`; the manual hold; conditions; priority.

A run sends its actions one at a time and waits for each answer. When a scene-switching action (`scene.switch`, `scene.step`, `canvas.transition`) leaves a transition running on the main canvas, the next action also waits for that transition's end (`transition.state` `ended`), at most 10 s (`SETTLE_CAP`), so an action after it, such as `record.start`, begins on the new scene (owner, 2026-12-20). A cut has ended when the switch answers, so nothing waits. A failed action stops the run and is reported with its sentence; other rules go on. `automation.run` starts a run at once without the trigger, conditions, cooldown, priority or holds, but not while automation is paused or the rule cannot run.

Pending actions of a rule are dropped when the rule is changed, removed or disabled, when automation is paused, and when another collection's rules are loaded.

### Holds and limits

- **Manual hold:** after a scene change on the main canvas that automation did not cause, scene-switching rules (an action `scene.switch`, `scene.step` or `canvas.transition`) are skipped for the document's `manual_hold_ms` (default 10 000, 0 = off). A scene change is automation's when its event comes from an automation request, or when it puts on air the scene a scene-switching action asked for (any scene for `scene.step` and `canvas.transition`) within 30 s of that action.
- **Safe scene hold** (ADR-0250 decision 8): while the main canvas's stream runs undelayed after a cut to its live safe scene (`stream.state` `delay_state: "undelayed"`), scene-switching rules are skipped (`last_skip: "safe_scene"`), so a rule cannot switch straight back to the accident. The hold ends with Restore delay (the state leaves `undelayed`) or with a scene change the user makes.
- **Already on air:** a rule that fired but whose every action is a `scene.switch` to the scene on air on the main canvas is not run (owner, 2026-12-12): it starts no cooldown, reports no skip and is not tried again; its trigger stays fired, so a sound level rule fires next only after its source passes the reset level.
- **Chain:** an event caused by an automation request carries the run's depth; a rule it fires runs at that depth plus one, and is skipped at depth 3.
- **Action limit:** more than 20 actions in 10 s pauses automation, drops every pending run and reports the rules that ran in that window. `automation.resume` starts again.

## Trigger types

| Id | Settings | Fires |
| --- | --- | --- |
| `org.rbs.trigger.manual` | none | Only by `automation.run`. |
| `org.rbs.trigger.app-focus` | `app` (required; executable name on Windows, bundle id on macOS, compared without case), `when`: `gains` (default) or `loses` | When the foreground app becomes, or stops being, `app`. RBS itself is never reported. |
| `org.rbs.trigger.audio-level` | `source` (required; a source with sound, heard in the mix or listened to off air, ADR-0231), `when`: `above` (default) or `below`, `on_db`, `off_db`, `hold_ms` | When the loudest channel's RMS has stayed past `on_db` for `hold_ms`. A dip out of the level shorter than 300 ms does not restart the hold. It fires once and re-arms only after the level has stayed past `off_db` the other way for 300 ms (one silent reading, as when a source changes hands between the program mixer and its level tap, does not re-arm it). When a firing is skipped for a passing reason (cooldown, a hand-made scene change, a run still going) it re-arms at once and fires again after at least 1 s while the sound stays past `on_db`. The Rule window writes −30 dBFS, −40 dBFS and 400 ms into a new rule; a stored rule that leaves a value out gets `above` −30 / −40 dBFS, 0.4 s or `below` −40 / −30 dBFS, 10 s. Levels from −120 to 0 dBFS; the off level must be at or beyond the on level on the far side. A source not in the sample changes nothing (it drops out for a moment when it leaves the air); it is never read as silence. |
| `org.rbs.trigger.state` | `event` (required): `stream_started`, `stream_stopped`, `recording_started`, `recording_stopped`, `program_changed`, `transition_finished`; `scene` (optional, shown only for the last two; kept with another event it is ignored, protocol 1.173) | When a state event of the main canvas makes that change. The starting snapshot never fires. |
| `org.rbs.trigger.time` | `mode: "time_of_day"` with `at` (required in this mode; `HH:MM` or `HH:MM:SS`, local time) and `days` (`["mon", ..., "sun"]`, default every day); or `mode: "on_air_for"` with `duration_s` (required in this mode; 1 to 86 400) and `scene` (optional) | A time of day: once per local day on the chosen weekdays, skipped when the wake comes more than 60 s late. On air for: once each time the scene on air (or `scene`) has been on air that long. |
| `org.rbs.trigger.media-ended` | `source` (required; a media file or a slide show) | When that source plays to its end with Loop off: a `media.state` event (protocol 1.163) that says `ended` after one that did not, or the first one the engine sees for it. Played again (a restart, a new run) and ended again, it fires again. The same end published twice fires once. A source that loops never ends: the Rule window says "Loop is on, so this source never ends." under the source while the chosen source loops (its stored `loop`, else its type's default), with Turn off Loop (`source.set_settings` `loop: false`, one undo step). The end holds the last picture, so a firing skipped for a passing reason (the manual hold after a scene put on air by hand, a cooldown, a run still going) tries again each second while the source stays ended; it is dropped when the source plays again or leaves the air. The Rule window offers only sources that play to an end (`SourceType::plays_to_end`: media files and slide shows); every built-in trigger with a source field names the sources it can use (a guard test in `rbs-app` `automation_rule`). |

## Condition types

| Id | Settings | Holds when |
| --- | --- | --- |
| `org.rbs.condition.program-scene` | `scenes` (one to 64), `is` (default `true`) | The scene on air is one of `scenes` (`is: false`: none of them). |
| `org.rbs.condition.output` | `output`: `stream` or `recording`, `running` (default `true`) | That output on the main canvas runs (or not). |
| `org.rbs.condition.time-window` | `from`, `to` (both required, `HH:MM`, not equal), `days` | Local time is in `[from, to)`. A window with `to` before `from` runs past midnight and belongs to the weekday it started on. |

## Engine

`rbs_automation::Engine` is a state machine with no thread, clock or I/O. `handle(input, moment)` takes one `Input` and a `Moment` (the master clock and the local wall time, read together) and returns `Output`s; `next_deadline()` says when it next needs `Input::Tick`, or `None` to sleep until another input. While a rule needs the wall time the deadline is at most 15 minutes ahead, and every wake re-plans from the wall time (ADR-0200 decision 9).

Inputs: a new rule set, the starting snapshot (applied without firing), a state event with its automation origin depth, a level sample, a foreground change, a tick, `automation.run`, an action's answer, pause and resume. Outputs: a request (with its run id, rule, author and depth), a run started, finished, skipped with why, failed with why, and paused by the action limit.

`Engine::needs()` lists the inputs the enabled rules need (events, levels, foreground, deadline, wall time); the roots feed only those. `RuleSet::needs_thread()` is true when an enabled rule has a trigger other than `manual` or an action that waits (a delay, or any action after a scene-switching one, which waits for its transition): only then does the automation thread exist.

## Registry

`AutomationRegistry` holds trigger and condition types by id and starts with the built-ins. A type has an id, an English name, `fields()`, its settings as an `rbs-params` document schema ([params.md](params.md)), and `compile(values)`, which gets the values that schema checked and returns a trigger or condition that evaluates with no I/O. `add_trigger` and `add_condition` refuse a repeated id or a schema that `check_doc_fields` refuses. A rule's `params` (JSON) are checked by `registry::values` (no `null`, no unknown key, every value of its kind and in range, required fields given). A rule whose type is not registered loads, is not runnable, and is saved back unchanged (ADR-0162 decision 5).

## Errors

`rbs_automation::error` (code-health package C5, quality plan WP-10/WP-25): every refusal is a typed value whose English `Display` is the sentence shown before. A type's `compile` returns `SettingsError` (`Missing { field, ask }`, `Invalid { field, why }`: the field key lets a window point at the setting). `Action::command` and `rule::check_method` return `ActionError` (`UnknownMethod`, `NotAllowed`, `Params`). `Rule::check_shape`, `registry::values` and `CompiledRule::compile` return `RuleError` (shape limits, `Action`, `UnknownTrigger`, `UnknownCondition`, `WrongKind`, `Schema(DocError)`, `Settings`). `add_trigger`/`add_condition` return `RegisterError` (`Schema`, `Duplicate`). Why a rule cannot run is `NotRunnable` (`Unreadable`, `Rule`, `SceneGone`, `SourceGone`, `Token(TokenProblem)`, `NoSuchRule`), carried by `Skip::NotRunnable`; why a run stopped is `ActionFailed` (`Refused`, `Token`, `Api(ApiError)`, `RulesChanged`), carried by `Input::Done` and `Output::Failed`. The host turns them into text only at the edge: `RuleState::not_runnable`/`last_error`, `ApiError` messages, and the toast.

## On the control thread

`rbs-studio-host` (`studio_host/automation.rs`) owns the rules of the collection in use (ADR-0200 decision 3): it reads the document when the studio starts and after a collection switch, answers `automation.*` ([control-api.md](control-api.md), protocol 1.129), saves every change through the user data writer thread and publishes `automation.changed`.

- **Where the engine runs.** With no enabled rule, or while paused, nothing runs. With only manual rules without waits, the engine runs on the control thread inside `automation.run` (with a starting snapshot each time) and no thread exists. Otherwise the `automation` thread runs it; it is started with the rules and a starting snapshot (scene list, the main canvas's stream and recording state), and the control thread's event publisher feeds it `scene.changed`, `stream.state`, `record.state`, `transition.state` and `media.state` (protocol 1.163) as a second local subscriber, only while it exists.
- **Actions.** The thread sends what it wants run as one message on the control thread's command channel; a stopped thread's late messages are dropped. Each action is checked again (method allowed, the author's caller), runs through the same path as an API request, and what it changes is published before its origin is cleared, so those events carry the run's depth. The answer goes back to the engine.
- **Rules the engine gets.** Only rules that can be read and built and whose token can be checked and still exists; a scene or source that is gone (named by the trigger, a condition or an action's `scene` or `source` parameter) is the engine's own check at each run, since it can come back.
- **Rule changes.** Every rule set handed to the thread has an epoch; the thread tags each batch of outputs with the epoch of the rules it was computed with, and the control thread runs nothing of a batch from an older epoch (an action it drops ends its run with "The rules changed before this action ran.").
- **Who may run a rule.** A token may run (`automation.run`) or turn on (`automation.set_enabled`) only the rules it saved; the window and same-user IPC peers without a token may run any. So no caller borrows another author's rights (`not_permitted`).
- **Levels** (decision 8). `LevelFeed` (the meters of the heard sources and, off air, of the listened ones) has one reading path: whichever reader asks calls `LevelMeter::observe` once and folds the window into every reader's unread values, and each reader gets the highest peak and the mean power of the windows since its own last read. The control API's sampler and the automation thread are its readers. While an enabled `audio-level` rule runs, the thread reads at 10 Hz on the master clock, and the rule counts as a meter subscriber in `sync_meters`, which keeps the meters on and the audio branch awake (part of its Active cost). The audio thread does not change. **Listening (ADR-0231).** The sources an enabled `audio-level` rule names (`CompiledRule::listened`: its trigger's and conditions' sources that need levels, not its actions') are the host's listened set. The host gives it to the studio (`Studio::set_listened`) at every studio update. The binder keeps a listened source Active and warm whatever its `run` is (never drawn, no level delivered, no linger; Deactivate wins), and the studio adds a `LevelTapNode` for each one that is not in the program mixer, recording into the source's own meter before any fader. Sources that can be heard off air: audio input, audio output, application audio; media, browser, guest and NDI follow their own `run`. No rule, no tap and no cost.
- **Runnable.** A rule is listed as not runnable when it cannot be read, a type is unknown, its settings or an action are refused, a scene or source it names is gone, or its token is gone (or cannot be checked while remote control is off).
- **Action limit.** When the engine pauses at the limit, the control thread shows the toast "Automation paused: too many actions in a short time.", logs the rule ids at `warn` (`Area::Automation`) and stops the thread until `automation.resume`.

## Measured cost

ADR-0200 asks for idle wake-ups with and without rules. macOS (M4 Pro, macOS 26, `devrel` build, 2026-12-03), RBS idle with the preview drawing at 30 fps, `top -l 7 -s 5 -stats cpu,idlew,threads` over 30 s:

| State | CPU | Idle wake-ups | Threads |
| --- | --- | --- | --- |
| Automation off, no rule enabled | 18-20% | about 15 per second | 35-37 |
| One enabled `app-focus` rule | about 18% | about 11 per second | 37-38 |

An enabled rule adds the automation thread, which sleeps with no deadline, and the `NSWorkspace` observer, which runs only when an app comes to the front; the difference is within the noise of the preview's own drawing. Windows (SC-PC) is still to be measured.

## Tests

`crates/rbs-automation/tests/engine.rs`: every guard, priority and tie, ordered and delayed actions, failure, dropped runs, the manual hold and automation's own scene changes, the chain depth, the action limit, each trigger type, and the rule's JSON form. They use no thread and no sleep and run in milliseconds. `tests/describe.rs`: `automation.types` for every built-in type. `rbs-studio-host` `tests/studio/automation.rs`: refusals at save, the author, a manual run on the control thread, a state rule run by the thread, pause, resume, off and removal through the control API; a token's rules (saved with its name, refused actions it may not send, and it may not run or turn on this computer's rules). `levels.rs`: each reader gets the peak since its own last read.

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Automation rules and scene switcher** (from the status page, 2026-12-04): ADR-0200 Accepted 2026-11-27, spec `automation.md` (Draft). Built: `rbs-automation` (engine, registry, built-in triggers `manual`, `app-focus`, `audio-level`, `state`, `time`, `media-ended`, three conditions), the rule document in `rbs-user-data`, the `automation.*` API (protocol 1.129, 1.131 `ui.automation.edit` and `.duplicate`, 1.132 `automation.field_options`), the `automation` thread in `rbs-studio-host`, the input port's `ForegroundWatch` (macOS, Windows), and the window side: Automation panel, Rule window, pause switch and the "Automation paused" status bar note. The media-ended trigger and the `media.state` topic (protocol 1.163, `rbs-automation` `builtin/media_ended.rs`, `rbs-studio-host` `studio_host/media_events.rs`) since 2026-12-18. Not built: the idle-input trigger, plugin types, rule export. Where a root sets no foreground watch (`rbs-cli`) `app-focus` rules never fire
