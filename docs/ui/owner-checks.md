# Owner checks owed on the next device build

Everything merged that still needs the owner's eyes or hands on the Mac or SC-PC, in one list. Every device build of `main` takes its checklist from here (`device-test` skill), and the line is removed once the check is done (in the change that applies the owner's remarks, or on its own). A change that leaves a device check open adds its line here in the same commit; for an ADR, its `docs/adr/implementation.toml` line says the same.

## New UI to look at

New windows, dialogs, panels, Settings pages and cards are merged without the owner's approval and checked here ([ADR-0239](../adr/0239-new-ui-is-checked-by-the-owner-after-merge.md)).

| New UI | How to open it | Commit | Date |
| --- | --- | --- | --- |
| Test this computer card (ADR-0087 decision 4) | Settings › Recording, last card: Test runs up to a minute (step line, Cancel), then lists each encoder's count, the separate-file export time and the folder speed, with the date in the row | `claude/project-thread-t7lrq8` | 2026-12-18 |

## Other device checks

`cargo xtask device-check live` runs the recording, replay and browser source checks without hands (it starts its own RBS with an empty settings folder); the rest need the owner.

| Check | Machine | Steps | From |
| --- | --- | --- | --- |
| Preview zoom on Windows | SC-PC | Right-click the Program picture > Zoom > 200 %: the picture is clipped to the panel, selection marks and guides follow it, a floating window and a menu over it still cut it. Ctrl+wheel zooms around the pointer and lands on 100 % or Fit when it rests near one; a middle-button drag and the wheel move the picture until a quarter of the panel is left; "% · Back to Fit" returns to Fit | ADR-0228 |
| Preview zoom phase 2 on the Mac | Mac | Cmd+wheel and a trackpad pinch zoom around the pointer and land on 100 % or Fit near them; a middle-button drag pans; moving the window to a display with another scale keeps 100 % at one canvas pixel per screen pixel; switching collection returns to Fit | ADR-0228 |
| First-run sample switch | Mac, SC-PC | Start with an empty settings folder: the first-run page shows "Add sample scenes" on; Start adds the sample collections and profiles (dark look of the row) | ADR-0227 |
| Toolbar room | Mac, SC-PC | Area toggles after Workspace; gear last before minimize, Settings › General › Toolbar hides it; Record then hover Stop for its tooltip; Ctrl+, on SC-PC opens Settings | toolbar room PR (owner, 2026-12-16) |
| Off-air audio rule | Mac | A window-audio automation rule fires while its scene is off air | ADR-0231 |
| Zoom (Properties > Crop) | Mac | Camera or display source in a scene: Properties > Transform > Crop, drag Zoom to 2x: the picture zooms in around its centre and the box keeps its size; Reset button and Undo bring it back; Left/Right/Top/Bottom follow | ADR-0242 |
| Zoom (Source settings › Visible area) | Mac, SC-PC | Display source › Source settings › Use a region on, Applies to Everywhere: drag Zoom to 2x, the frame shrinks around its centre; drag the frame to move it; Apply: the picture shows that part in every scene and the item box keeps its size. Crop to window then Zoom keeps the window's shape | ADR-0242 |
| Crop to window on two displays | SC-PC (two displays, mixed scale), Mac | Display source › Source settings › Use a region › Crop to window › List windows: only that display's windows; pick one, Apply: the crop matches the window's frame | ADR-0210 |
| Fast slider drag | Mac, SC-PC | Properties of a camera: drag Crop › Zoom fast to about 3x and let go; the same with Transform › Angle: the slider stays where it was let go (no jump back, no creeping forward) and the picture reaches it at once; Undo undoes the whole drag | `claude/project-thread-mkt0dk` |
| Guest call under load | Mac + SC-PC | Pair a guest; record with NVENC on SC-PC for 1 min; picture and sound stay smooth; the minute log line shows `target_ms` near 60-150 and few `target_rises` | ADR-0243 d2, d3 |
| Return sound and picture under loss | Mac + SC-PC | Guest on Wi-Fi a room away: host voice has no long gaps, the return picture recovers within ~1 s after a freeze | `976ac8df`, `ddabe19f`, `2bbefe33` |
| Guest clock jump | Mac + SC-PC | Pause the guest Mac for a few seconds (sleep display / heavy load), resume: sound comes back in sync within ~3 s | ADR-0243 d4 |
| Guest picture limit and connection line | Mac + SC-PC | Host canvas 1280x720/30, guest canvas 1920x1080/60: pair; the guest's Host view strip says `Sending 1280×720 · 30 fps · … Mbit/s · host asks at most 1280×720, 30 fps`; the host's Guests panel row shows the same size and rate; Settings › Guests › Send at most 540p on the guest, share again: 960×540 | ADR-0244 |
| Background removal on the studio GPU | SC-PC | Camera › Background removal › High while the iGPU is listed first: Task Manager › Performance shows the matte work on the RTX 4090 (the GPU named in the log's `adapter` line), not on the AMD iGPU | `claude/project-thread-l0pmap` |
| Background removal guided edge | Mac (SC-PC fp16 and times done 2026-12-16) | Camera › Background removal › High: look at hair edges in Blur and Colour | `eaccb15` |
| Stream delay after Restore | Mac or SC-PC | Delayed stream (10 s) to a local test server: Cut to safe to the safe scene, Restore delay, wait 20 s, End stream: the destination's `dropped` stays 0 through the rebuild and the countdown, no "losing frames" warning, sound reaches the destination during the rebuild (no gap longer than about 0.3 s), the picture's timestamps do not jump, sound in sync after the rebuild (no lead over the picture), the state does not flap between filling and full; with "While on hold" a scene, Cut to safe (still) shows that scene's picture, not black | ADR-0250 (`claude/project-thread-n2d4mr`, Restore fixes `claude/project-thread-6enfp3`) |
| Test this computer on both machines | Mac, SC-PC | Settings › Recording › Test this computer › Test with nothing recording: the step line moves, it ends within about a minute with "Done" and the lines; Test while recording is greyed with "Stop recording and streaming first"; Cancel mid-test ends it with "Cancelled". Then mark 4+ sources Record separately and Record: if some files are left out, the recording note says how many and points to the card | ADR-0087 |
| Camera pacing in the app | SC-PC (Mac: dropped count) | Cam Link camera source at 30 fps, record 1 min at 30 fps: no repeated frames; after closing RBS the log has a `camera pacing (…: delay up to … ms, … frames over the cap)` line with a delay of a few ms; camera picture and mic sound stay in sync. Mac: a camera for 1 min, the stop report's dropped count is near the camera-rate minus render-rate difference | ADR-0265 |
| Adaptive stream bitrate | SC-PC (or Mac) | Settings › Stream › While live › "Lower bitrate when the network is slow" on (row in the dark look), CBR 6000 kbit/s on its own encoder: go live to a test server, then throttle the upload (for example NetLimiter or the router) below 4 Mbit/s: within about 15 s the log has `stream bitrate 4800 kbit/s of 6000 kbit/s` and one notice says it was lowered; `protection.status` shows `current_bps`; lift the limit: it climbs back to 6000 within about a minute. With Record started on the same settings: one notice says it does not follow the network | ADR-0090 d5 |
