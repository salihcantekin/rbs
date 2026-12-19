# Owner checks owed on the next device build

Everything merged that still needs the owner's eyes or hands on the Mac or SC-PC, in one list. Every device build of `main` takes its checklist from here (`device-test` skill), and the line is removed once the check is done (in the change that applies the owner's remarks, or on its own). A change that leaves a device check open adds its line here in the same commit; for an ADR, its `docs/adr/implementation.toml` line says the same.

## New UI to look at

New windows, dialogs, panels, Settings pages and cards are merged without the owner's approval and checked here ([ADR-0239](../adr/0239-new-ui-is-checked-by-the-owner-after-merge.md)).

| New UI | How to open it | Commit | Date |
| --- | --- | --- | --- |
| None owed | | | |

## Other device checks

`cargo xtask device-check live` runs the recording, replay and browser source checks without hands (it starts its own RBS with an empty settings folder); the rest need the owner.

| Check | Machine | Steps | From |
| --- | --- | --- | --- |
| First-run sample switch | Mac, SC-PC | Start with an empty settings folder: the first-run page shows "Add sample scenes" on; Start adds the sample collections and profiles (dark look of the row) | ADR-0227 |
| Toolbar room | Mac, SC-PC | Area toggles after Workspace; gear last before minimize, Settings › General › Toolbar hides it; Record then hover Stop for its tooltip; Ctrl+, on SC-PC opens Settings | toolbar room PR (owner, 2026-12-16) |
| Same camera added twice | SC-PC, Mac | A scene with a BRIO source: Add source › Camera › BRIO again: a notice says it was added again, the scene has two BRIO placements and the picture does not flicker; an older collection with two BRIO sources: one runs, the other's row says which source uses the camera | one camera source PR (owner, 2026-12-19) |
| Off-air audio rule | Mac | A window-audio automation rule fires while its scene is off air | ADR-0231 |
| Guest call under load | Mac + SC-PC | Pair a guest; record with NVENC on SC-PC for 1 min; picture and sound stay smooth; the minute log line shows `target_ms` near 60-150 and few `target_rises` | ADR-0243 d2, d3 |
| Return sound and picture under loss | Mac + SC-PC | Guest on Wi-Fi a room away: host voice has no long gaps, the return picture recovers within ~1 s after a freeze | `976ac8df`, `ddabe19f`, `2bbefe33` |
| Guest clock jump | Mac + SC-PC | Pause the guest Mac for a few seconds (sleep display / heavy load), resume: sound comes back in sync within ~3 s | ADR-0243 d4 |
| Guest picture limit and connection line | Mac + SC-PC | Host canvas 1280x720/30, guest canvas 1920x1080/60: pair; the guest's Host view strip says `Sending 1280×720 · 30 fps · … Mbit/s · host asks at most 1280×720, 30 fps`; the host's Guests panel row shows the same size and rate; Settings › Guests › Send at most 540p on the guest, share again: 960×540 | ADR-0244 |
| Stream delay after Restore | Mac or SC-PC | Delayed stream (10 s) to a local test server: Cut to safe to the safe scene, Restore delay, wait 20 s, End stream: the destination's `dropped` stays 0 through the rebuild and the countdown, no "losing frames" warning, sound reaches the destination during the rebuild (no gap longer than about 0.3 s), the picture's timestamps do not jump, sound in sync after the rebuild (no lead over the picture), the state does not flap between filling and full; with "While on hold" a scene, Cut to safe (still) shows that scene's picture, not black | ADR-0250 (`claude/project-thread-n2d4mr`, Restore fixes `claude/project-thread-6enfp3`) |
| Camera pacing in the app | SC-PC (Mac: dropped count) | Cam Link camera source at 30 fps, record 1 min at 30 fps: no repeated frames; after closing RBS the log has a `camera pacing (…: delay up to … ms, … frames over the cap)` line with a delay of a few ms; camera picture and mic sound stay in sync. Mac: a camera for 1 min, the stop report's dropped count is near the camera-rate minus render-rate difference | ADR-0265 |
| Group look and motion (ADR-0272) | Mac, SC-PC | Group a camera and a text, select the group: Properties shows eye, lock and Remove beside the name; Opacity 50 % fades both together; Rotate 90 twice turns them about the group centre; Show and hide › Appear Slide 400 ms, then eye off and on in Sources: both slide out and in as one block; a member selected alone shows its own Show and hide greyed out with a note | ADR-0272 |
| Adaptive stream bitrate | SC-PC (or Mac) | Settings › Stream › While live › "Lower bitrate when the network is slow" on (row in the dark look), CBR 6000 kbit/s on its own encoder: go live to a test server, then throttle the upload (for example NetLimiter or the router) below 4 Mbit/s: within about 15 s the log has `stream bitrate 4800 kbit/s of 6000 kbit/s` and one notice says it was lowered; `protection.status` shows `current_bps`; lift the limit: it climbs back to 6000 within about a minute. With Record started on the same settings: one notice says it does not follow the network | ADR-0090 d5 |
| Track and master Filters window | Mac, SC-PC | Advanced level, a track called Music with the microphone sent to it: right-click the Music strip > Filters… opens "Filters of Music"; Add filter > Compressor adds a row and opens its settings; a slider moves the sound at once; Close. Master strip menu > Filters… opens "Master filters"; a Limiter there shows "Adds 2 ms…" under its title and the window's delay line; Undo takes the last filter edit back; the window follows the dark and light themes | bus filter chains (PR 85) |
| Leveler on Master, by ear | Mac, SC-PC | Master strip menu > Filters… > Add filter > Leveler, then a Limiter after it; play quiet speech, then loud music: within a few seconds both sit near −14 LUFS on the master loudness readout without audible pumping, and `loudness.status` shows `leveler_gain` | ADR-0271 (PR 85) |
