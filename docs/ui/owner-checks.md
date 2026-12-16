# Owner checks owed on the next device build

Everything merged that still needs the owner's eyes or hands on the Mac or SC-PC, in one list. Every device build of `main` takes its checklist from here (`device-test` skill), and the line is removed once the check is done (in the change that applies the owner's remarks, or on its own). A change that leaves a device check open adds its line here in the same commit; for an ADR, its `docs/adr/implementation.toml` line says the same.

## New UI to look at

New windows, dialogs, panels, Settings pages and cards are merged without the owner's approval and checked here ([ADR-0239](../adr/0239-new-ui-is-checked-by-the-owner-after-merge.md)).

| New UI | How to open it | Commit | Date |
| --- | --- | --- | --- |

## Other device checks

`cargo xtask device-check live` runs the recording, replay and browser source checks without hands (it starts its own RBS with an empty settings folder); the rest need the owner.

| Check | Machine | Steps | From |
| --- | --- | --- | --- |
| Every window fits its screen | Mac | Open Settings from the menu; scroll to the last card | `44251c5f` |
| Voice check | Mac (SC-PC done) | Settings › Audio › Voice check on the global microphone; Apply | ADR-0236 |
| Problem warnings | Mac, SC-PC | Record with a source that fails; the Program panel names it | ADR-0237 |
| Stinger sample | Mac, SC-PC | Add sample scenes › Starter show; switch scenes | ADR-0238 |
| Scenes grid pictures | Mac, SC-PC | Scenes panel › … › Scenes view › Grid; switch scenes: each tile gets its picture; move a box: the tile follows about half a second later; minimise RBS and switch from a hotkey: no picture, no source opens | ADR-0251 |
| Copy an access token | Mac, SC-PC | Settings › Remote control › copy a token; paste it | ADR-0235 |
| Off-air audio rule | Mac | A window-audio automation rule fires while its scene is off air | ADR-0231 |
| Zoom (Properties > Crop) | Mac | Camera or display source in a scene: Properties > Transform > Crop, drag Zoom to 2x: the picture zooms in around its centre and the box keeps its size; Reset button and Undo bring it back; Left/Right/Top/Bottom follow | ADR-0242 |
| Fast slider drag | Mac, SC-PC | Properties of a camera: drag Crop › Zoom fast to about 3x and let go; the same with Transform › Angle: the slider stays where it was let go (no jump back, no creeping forward) and the picture reaches it at once; Undo undoes the whole drag | `claude/project-thread-mkt0dk` |
| Properties search | Mac | Properties of a camera: type "shape" then, on the Filters tab, "radius": the tab switches, the section opens and scrolls into view; type "zzz": a "Nothing here matches" line shows | `507e36d8` |
| Guest call under load | Mac + SC-PC | Pair a guest; record with NVENC on SC-PC for 1 min; picture and sound stay smooth; the minute log line shows `target_ms` near 60-150 and few `target_rises` | ADR-0243 d2, d3 |
| Return sound and picture under loss | Mac + SC-PC | Guest on Wi-Fi a room away: host voice has no long gaps, the return picture recovers within ~1 s after a freeze | `976ac8df`, `ddabe19f`, `2bbefe33` |
| Guest clock jump | Mac + SC-PC | Pause the guest Mac for a few seconds (sleep display / heavy load), resume: sound comes back in sync within ~3 s | ADR-0243 d4 |
| Guest picture limit and connection line | Mac + SC-PC | Host canvas 1280x720/30, guest canvas 1920x1080/60: pair; the guest's Host view strip says `Sending 1280×720 · 30 fps · … Mbit/s · host asks at most 1280×720, 30 fps`; the host's Guests panel row shows the same size and rate; Settings › Guests › Send at most 540p on the guest, share again: 960×540 | ADR-0244 |
| Background removal fp16 RVM and guided edge | SC-PC (RTX 4090 and AMD iGPU), Mac for the edge | Put `rvm-mobilenetv3-fp16.onnx` (official RVM v1.0.0 `rvm_mobilenetv3_fp16.onnx`, renamed) in `%APPDATA%\RBS\models\person-mask`; camera › Background removal › High: the log has no fp16 fallback warning; measure High ms before/after on both GPUs; look at hair edges in Blur and Colour | `eaccb15` |
| Shortcuts Add hover, long list wheel | Mac, SC-PC | Settings › Shortcuts: hover Add on a row: the frame stays inside the row, centred like the key chips; click Add, open the long key list and scroll it with the wheel for a while: it never closes | `claude/project-thread-4dz55s` |
| Cursor as a separate track card | Mac, SC-PC | Settings › Recording › Cursor as a separate track: turn on, read the question, Turn on (Mac asks for Input Monitoring the first time): the pointer leaves the preview; record 10 s, stop: `.cursor.jsonl` beside the file; turn off: the pointer is back | ADR-0247, ADR-0249 |
| Stream delay | Mac or SC-PC | Settings › Stream › Stream delay: turn it on (10 s; memory line shows), pick a Safe scene; Go live to a test server: the live chip reads `LIVE · viewers see it in 0:10` counting down, then `LIVE · 10 s delay`; the shield button beside End stream cuts to the safe scene (chip `SAFE · no delay`, warning outline), press it again (Restore delay): `SAFE · rebuilding delay`, then back to `10 s delay`; End stream: chip counts `ends in 0:10` and the stream ends; Output › Stream delay lists the four commands, End stream now ends at once. Constant quality encoding: the card is off with its notice | ADR-0250, `claude/stream-delay-impl` |
