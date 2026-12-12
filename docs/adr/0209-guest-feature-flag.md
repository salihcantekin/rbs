# ADR-0209: The guest feature is off unless it is turned on

- Status: Accepted; decision 1 superseded in part by ADR-0245
- Date: 2026-11-29
- Deciders: Salih (owner)
- Supersedes: none. ADRs 0139 and 0201 to 0208 stay as they are; this one only decides when their feature is visible.

## Context

Guest sharing (ADR-0139, 0201 to 0208) is not finished: the Guests panel, the return feed and the echo canceller are still open. The owner wants to let other people try RBS soon and does not want them to meet an unfinished feature (2026-11-29). It must stay easy to switch on for local work.

## Decision

1. **Off by default, a run-time switch.** The feature is on only when the environment variable `RBS_GUESTS` is `1`, `true` or `on`, or, when the variable is not set, `experimental.toml` in the settings folder has `guests = true`. `RBS_GUESTS=0` turns it off even when the file says on. A broken file means off. One build serves testers and developers; no cargo feature.
2. **Read once.** `rbs_app::guest_feature::enabled()` reads the switch once per run. A change needs a restart. Nothing checks it per frame.
3. **Off means nothing of it exists.**
   - The studio host (`HostConfig::guests`) keeps no pairing adapter and refuses every `guest.*` method (`conflict`, "the guest feature is turned off"). The control API, MCP and Stream Deck clients get that answer; the method list is unchanged, so no protocol version changes.
   - The window starts no guest callbacks, timers or polling.
   - Hidden: Settings › Guests (navigation, page, search hits, and `settings.open` of that section), Output menu items Share and Add guest (native menu bar and the RBS menu), the command search results, and with them the status chip.
   - A guest source in an older collection stays in the file untouched and draws nothing useful; nothing can create one.
4. **Later.** When the feature is finished, a new ADR or a change here turns the default on. The Guests panel, when written, reads the same switch.

## Consequences

- Testers never see the feature. Developers set `RBS_GUESTS=1`.
- Tests of the host's guest code set `HostConfig::guests`.
- Existing guest data and protocol schemas are unchanged.
