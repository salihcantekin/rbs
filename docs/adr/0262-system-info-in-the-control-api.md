# ADR-0262: `system.info`, a short description of this computer in the control API

- Status: Accepted
- Date: 2026-12-16
- Deciders: Salih (owner)

## Context

The owner asked whether an AI agent connected over MCP (`rbs-mcp`, [ADR-0052](0052-ai-agent-control-through-mcp.md)) could pick good settings for the computer RBS runs on: encoder, size, frame rate, bitrate. Later an in-app AI helper could use the same facts. An agent could run commands on the machine itself, but many MCP hosts (Claude Desktop, for one) give the agent only MCP tools and no shell, and an agent on another machine reaches RBS only through the API.

What the API already gives an agent:

- `studio.get`: the video encoders this computer can open, best first, with their rate controls, H.264 profiles and B-frame limits, and `cannot_record`.
- `record.estimate`, `calibration.run` and `calibration.status` ([ADR-0087](0087-output-cost-estimate-and-hardware-limits.md)): whether a profile fits this computer next to what runs, measured by *Test this computer*. This is the reliable answer to "will these settings work here".
- `protection.status`: free disk and memory while a take runs. `source.targets`: the displays.

What is missing is the machine itself: which GPU RBS renders on and whether it is discrete, integrated or software, how many CPU cores there are, how much memory is installed, and which OS version runs. An independent need check (rule 21, 2026-12-16) found this narrow but real (first setup through MCP, hosts without a shell), with no competitor exposing hardware specs through its API, and gave the verdict **build smaller**: only the facts above, from data RBS mostly already holds; no encoders (in `studio.get`), no disk (`record.estimate`, `protection.status`), no displays (`source.targets`), no available memory (it changes all the time), no list of every adapter or video memory (no portable source), no driver strings and no CPU model (fingerprint and per-platform code for little gain).

## Decision

1. **A new method `system.info {}`** (protocol 1.154), scope `control`, effect `read`, answering (a Windows example):

   ```json
   {
     "os": {"family": "windows", "version": "10.0.26100"},
     "cpu": {"logical_cores": 32, "arch": "x86_64"},
     "memory": {"total_bytes": 68719476736},
     "gpu": {"name": "NVIDIA GeForce RTX 4090", "vendor_id": 4318, "device_id": 9860,
             "kind": "discrete", "backend": "d3d12"}
   }
   ```

   - `os.family`: `windows`, `macos` or `linux`, from `std::env::consts::OS`. `os.version`: the OS's own release (`CurrentMajorVersionNumber`.`CurrentMinorVersionNumber`.`CurrentBuildNumber` from the registry on Windows, the last one a string value; `kern.osproductversion` on macOS; `uname().release` alone on Linux).
   - `cpu.logical_cores`: `std::thread::available_parallelism`. `cpu.arch`: `std::env::consts::ARCH`.
   - `memory.total_bytes`: the physical memory the OS reports (on Windows and Linux slightly less than installed, after firmware and integrated-GPU reservations; the spec says so).
   - `gpu`: the adapter the studio renders on, read from the live `GpuContext` when the method is called: `name` (display text only), `vendor_id` and `device_id` (PCI ids where the platform reports them; 0 where it does not, which is always the case on Metal), `kind` (`discrete`, `integrated`, `virtual`, `software`, `unknown`, from wgpu's device type), `backend` (`d3d12`, `vulkan`, `metal`).
   - Enum members a client does not know (`os.family`, `gpu.kind`, `gpu.backend`) read as `other`; an unlisted wgpu backend (GL and others) is sent as `other`.
   - A member the platform cannot read is left out, never guessed (`ProbeError::Unsupported`, as for every probe). The call never fails because a member is missing. A `read` token gets `scope_denied`. While the studio has stopped (a failed start, `HostStartError::Gpu` included), the method answers like every other method then: the studio-stopped refusal. Answering OS facts in that state is a possible follow-up, not part of this decision.
2. **Facts, not decisions (P3).** RBS never branches on these values. The spec says `name` is display text, that `kind` and the numeric ids are what a client compares, and that `record.estimate` after *Test this computer* is the check of whether settings fit; `system.info` is a starting point for a suggestion.
3. **Privacy.** No host name, user name, serial number, MAC address, path, driver version or display name. Scope `control` (like `source.targets`), so a `read` token (a stream overlay, a Stream Deck page) never sees the device fingerprint. The answer is never written to the diagnostics log.
4. **Where it is read.**
   - OS facts: `rbs-system-probe` gains `os_release()` (separate from `os_version()`, which stays the opaque `uname` string of ADR-0087 step D2's measurement key, unchanged and still unsupported on Windows) and `total_memory()` (`GlobalMemoryStatusEx.ullTotalPhys` on Windows, `/proc/meminfo` `MemTotal` on Linux, `sysctlbyname("hw.memsize")` on macOS). macOS uses `libc::sysctlbyname`; Windows reuses the registry feature the crate already enables. No new dependency or `windows-sys` feature.
   - The studio host may not depend on `rbs-system-probe` (`check-layers`). As with `HostConfig::os_version` today, the composition root (`rbs-app`) reads these values before the studio starts and passes them in a new `HostConfig` field whose default leaves every member out, so other callers that build a `HostConfig` need no change; the studio host only copies them into the answer.
   - GPU facts: a new `GpuContext::adapter_facts()` in `rbs-gpu` copies `AdapterInfo` into a plain struct when called. `rbs-api` gets its own wire types and depends on neither crate.
   - The studio host answers on its control thread from these values; nothing is read, cached or polled while nobody asks (P13).
5. **Spec and MCP.** The method gets a row in `docs/specs/control-api/clients.md` (its purpose cell, which `rbs-mcp` uses as the tool description, points agents to `studio.get` for encoders and to `record.estimate` for fit), a protocol 1.154 bullet there, and the comment beside `PROTOCOL_VERSION`. `rbs-mcp` exposes it like every generated method; `studio_summary` does not grow.

## Consequences

- An MCP agent can propose settings for this computer from one call plus `studio.get`, and check them with `record.estimate`, without a shell. A future in-app helper reads the same method.
- An AI tools token set to View only does not see the tool (scope `control`). That is acceptable: applying a suggestion needs `control` anyway. Any program of the same user could read these facts from the OS; the scope only keeps them from remote panel tokens (ADR-0134's threat model).
- One more method to keep: protocol bump, schema snapshot, spec section, a JSON case and host tests. The only new `unsafe` is macOS `sysctlbyname` (two calls, with `// SAFETY:` comments); Windows reuses the crate's existing registry and memory calls.
- Clients see a device fingerprint (GPU model, core count, memory, OS). Keeping it at `control` and leaving out identifying strings limits that; a later field that identifies the machine or person needs a new decision.

## Need check (rule 21, 2026-12-16)

An independent reviewer judged the idea before this ADR. Users: an AI agent over MCP setting up RBS on a new or changed computer (once per machine, an important moment), later an in-app helper; people already see encoders and *Test this computer*. Evidence: no comparable tool exposes hardware specs (OBS's wizard keeps them internal, obs-websocket `GetVersion`/`GetStats` give OS strings and live load, vMix gives state); MCP hosts often have no shell. Covered already: encoders (`studio.get`), fit (`record.estimate`, `calibration.*`), disk and memory during a take (`protection.status`), displays (`source.targets`). Verdict: **build smaller**, at low priority, with the field set of decision 1; park if the owner prefers to wait for real MCP users.

## Alternatives considered

- **Do nothing; agents run commands.** Fails for MCP hosts without a shell and for agents on another machine, and every agent would parse OS-specific output.
- **Put the facts in `studio.get`.** `studio.get` is `read` scope and polled by simple clients; it would hand the fingerprint to every overlay token.
- **The full list (every adapter, video memory, driver, CPU model, available memory, disks, displays).** Duplicates `studio.get`, `record.estimate`, `protection.status` and `source.targets`, needs DXGI and Metal code for video memory, and widens the fingerprint for little gain (need check).
- **Live load (CPU %, render lag) like obs-websocket `GetStats`.** A different need (tuning while live); it gets its own need check if asked for.

## Review

- Independent AI session, 2026-12-16, round 1: changes requested. (1) blocking: the studio host may not depend on `rbs-system-probe`; resolved, the root reads the facts into `HostConfig` (decision 4). (2) blocking: changing `os_version()` would drop ADR-0087 D2 measurements; resolved, a separate `os_release()`. (3) the Metal example ids were wrong; resolved, Windows example and the Metal 0 rule. (4) no `rbs-cli` engine case exists; resolved, the stopped-studio case is named. (5) unknown enum values and errors; resolved in decision 1. (6) View only AI tokens; added to Consequences. (7) GPU facts read on call; decision 4. (8) spec place and need check record; decision 5 and the Need check section. (9) protocol number from `cargo xtask next protocol` (1.154, checked 2026-12-16). (10) index row added. (11) FFI count corrected.
- Independent AI session, 2026-12-16, round 2: approve with nits. All round-1 resolutions verified against the tree. Nits applied: memory is what the OS reports, not installed; the new `unsafe` is macOS only; `os.family` from `std::env::consts::OS`; Linux uses `uname().release`; the `HostConfig` field defaults to empty.
- Owner (Salih), 2026-12-16 21:32 UTC: accepted, the small version (decision 1's fields).
