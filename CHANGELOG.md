# Changelog

All notable changes to RBS are listed here, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html). Before 1.0, a minor version (0.2, 0.3) may change behaviour; scene collections and settings saved by 0.1.0-beta.1 or later keep loading in every later version.

Every pull request that changes something a user can notice (a feature, a fix, a changed default, a dropped platform) adds one line under [Unreleased] in the same change, in plain user-facing English. At a release, [Unreleased] becomes the new version's section and the release workflow copies it into the release notes. RBS's Help › What's new in this version opens the release page of the running version.

## [Unreleased]

### Changed

- Windows: RBS takes less memory for the graphics card, about 120 to 175 MB less of the PC's memory in a scene with two cameras and a 4K picture.

### Fixed

- An MKV recording no longer ends when the video or audio encoder stalls for more than a second: the late pictures or sound are written at their own time and the recording goes on.
- An RTMP stream that loses its connection keeps trying when the server still holds the old connection and answers "already publishing", instead of ending. A refusal on the first connection still ends it at once.
- SRT streams and SRT sources in caller mode try every address of a host name, not only the first, so a server reachable over only one of IPv4 and IPv6 connects.
- Delayed streams: Back to program after a safe cut could be ignored, and the program then went out without its delay, when the encoder made two keyframes in a row at the cut.
- With preview and program shown separately, deleting a source out of a group of two no longer puts the changes waiting in preview on air.
- Windows: fixed crackles in microphone recordings and streams. When Windows timed a piece of the sound 1 to 5 milliseconds late, RBS cut the next 10 ms of good sound. When a sound input closes, the log now says how much of its sound was dropped.

## [0.2.0] - 2026-12

### Added

- Transparent videos: MOV files made with the QuickTime Animation or PNG codec (the usual alpha export of After Effects and Premiere) now play with their transparent background on Windows and macOS, and on macOS ProRes 4444 and HEVC files with alpha now play transparent in scenes instead of on black. A ProRes file on Windows now says how to export it so it plays.
- Audio file source (Windows and macOS): play music and sound effects from mp3, wav, m4a, aac and flac files (aiff too on macOS), with the same Loop, play range and playback controls as a video file. Find it under the audio types in Add source. A sound file added as a video file now says to add it as an Audio file, and an OBS Media Source that plays a sound file imports as one.
- Browser panels (Windows and macOS): Window › Browser panels › Add browser panel… opens a web page, such as a live chat, in its own dockable panel next to the others, where you can read and type. It can keep you signed in, its pop-ups open in your browser, and its menu reloads, edits, signs out or removes it. One browser panel runs at a time.
- A floating browser panel now shows its page in its own window, so chat can sit on a second screen.
- SRT source (Windows and macOS): receive a stream from a phone app, a hardware or software encoder or another computer over SRT, as listener (default) or caller, with an optional passphrase and stream id kept in the system's password store and a status line with round trip, loss and bit rate, which control API clients read as `srt` on `source.list` rows. NDI and SRT sources now sit under a new Network filter in Sources and in a Network submenu of the Add source menu.
- Command reference: every control API command (also usable from MCP tools, Stream Deck and the Any command action of automation rules) with what it does, its parameters, the permission it needs and an example request, in `docs/reference/control-api-commands.md` and as a searchable page on the RBS site. It is generated from the code, so it always matches the build. In the Rule window, the link button next to an Any command action's Command opens that command's entry.
- Background in an item's Style card for every source: a solid or gradient fill under the picture, inside its shape, with the same Motion as the border. It stays in the box, so a scrolling text (ticker) keeps one unbroken band, also in the gap between copies.
- Settings › Add-ons › Check for languages: download more languages for RBS's windows from the RBS repository, update or remove them; installed languages appear in Settings › General › Language at once, and Choose language… leads there.
- Settings › General › Language: choose the language of RBS's windows, or follow the system language (English when RBS does not have it). The change applies at once, without a restart.
- Keys pressed, a new Kind of Text source (Windows and macOS): shows the shortcut you press, such as Ctrl+Shift+S or ⌘K, for a set time after you let go, for tutorials and demos. Plain typing is never shown or kept.
- Cursor layers: a Cursor size choice in Settings › Recording › Cursor as a separate track; the status bar shows how far a cursor layer is (and that it waits while you record or stream), offers to make layers that were not made (after Quit anyway or a crash), and layers asked for while one is made now wait their turn. Also `recording.render_cursor` in the control API. The layer is made at a low thread priority.
- Group Properties: Show/Hide, Lock and Remove for the whole group, an Opacity slider that fades every member together, Flip and Rotate by 90 degrees about the group's centre, and a Show and hide section so a group (such as a lower third) slides, fades or zooms in and out as one. Also `set_opacity`, `rotate` and `set_show_style` in `group.apply`.
- Automation: a Media ended trigger runs a rule when a media file or slide show plays to its end (Loop off), for example to switch to the next scene after an intro video. Also the `media.state` event in the control API.
- Zoom in Source settings › Visible area: with Use a region on, a slider zooms the region 1x to 8x around the frame's centre and keeps its shape; drag the frame on the preview to choose the centre. Applies on Apply, to every scene.
- AI tools can build a whole scene in one step (`scene_build` in `rbs-mcp`): a scene with its sources, settings and boxes, undone with one Undo, and nothing changes if any part is refused. Also `edit.apply` in the control API.
- Lower bitrate when the network is slow (Settings › Stream › While live, off by default): a CBR stream lowers its video bitrate while the connection loses data and raises it back when the connection recovers. It stays at its bitrate while the recording shares its encoder.
- Filters on audio tracks and on the master mix (Advanced level: Filters… in a track's or Master's menu in the Mixer): a compressor, limiter, EQ or other audio filter on one track changes only that track's recording and stream, and one on the master changes everything that hears the main mix. Also `filter.add` with `bus` in the control API.
- Send levels… in a source's Mixer menu (Advanced level, with a track): one slider each for Master and every track, so music can be quieter in one track than in the stream. Send to tracks shows a partial level, as "Music · 50 %".
- Leveler audio filter: put it on Master (Filters… in its Mixer menu) to keep the mix near a loudness target such as −14 LUFS, slowly and without pumping; add a Limiter after it to guard the peaks. `loudness.status` shows its gain as `leveler_gain`.
- Import from OBS brings OBS's audio tracks: every track the OBS recording or stream used becomes an RBS track with OBS's name, each source goes to the tracks it was on in OBS, and the recording and stream use the same tracks.
- Test this computer (Settings › Recording): measures how many recordings and separate files this computer's encoders and graphics card can take at once and how fast the recording folder writes, so separate files use real numbers instead of a fixed guess.
- A source placed twice in one scene is selected and edited per placement: position, size, crop, rotation, opacity, shape, lock, eye and layer order change only the picked row or picture, while settings, filters and sound stay shared. Also an optional `item` on `item.set_box`, `look.apply`, `source.duplicate`, `source.copy_attributes`, `source.reset` and `source.fit_chrome` in the control API.
- Opacity in Properties (Transform tab, under Position and size): make a source see-through, from 0 to 100 %. A locked source's Opacity is greyed out like its other rows. Also `item.set_opacity` in the control API.
- The log now shows how many frames a camera delivered against the rate RBS asked for when it stops, and warns when it sent fewer than 90 % of them.
- `permissions.status` in the control API and for AI tools: whether RBS may use the camera, microphone, screen, system sound, input monitoring and local network, so an AI agent can tell why a source shows nothing.
- `system.info` in the control API and for AI tools: the OS and its release, CPU cores, memory and the GPU RBS renders on, so an AI agent can suggest settings for this computer.
- Stream delay: viewers see the stream a set time later, while recording, replay and previews stay live. A safe cut drops what viewers have not seen yet and puts a safe scene or a still on air; Restore delay builds the delay up again.
- Scenes panel grid view with a remembered picture of each scene (in studio mode too) and a tile size slider.
- Double-click a scene in the Scenes panel to put it on air, in the list view as well as the grid.
- Preview zoom with the pointer: Ctrl+wheel (Cmd+wheel on macOS) zooms around the pointer, a trackpad pinch zooms around its centre, and a middle-button drag moves the zoomed picture. A zoom close to Fit, 50, 100 or 200 % snaps to it.
- Help › What's new in this version opens the release notes of the RBS version you run.
- Show and hide: Appear and Disappear (cut, fade, slide, zoom) for an item's eye button and its timed show, in a Show and hide section of the Properties Transform tab. Both start as Cut, and setting a timed show no longer turns on a fade by itself.
- Cursor as a separate track (Settings › Recording): the main recording is made without the cursor, and a cursor layer video with transparency is made when the recording stops, for an editor to place over it. A take with more than one file gets its own folder.
- Send to a device (Settings › Audio): plays a bus on a playback device such as VB-Cable or BlackHole for calls, with chosen sources left out (mix-minus) and an optional mono mix.
- The Windows taskbar button shows REC, LIVE or a pause sign while RBS records or streams, like the Dock badge on macOS.

### Changed

- A microphone or other sound-only source now shows its audio filters on a Filters tab in Properties, as every other source does, instead of at the bottom of the Audio tab.
- Add source menu is shorter: similar types sit in submenus (Capture, Audio, Media, Network) in every Add source menu, the Colour source is now called Shape, and Media file is now Video file with its own film icon. Saved scenes and the control API are unchanged.
- A new camera source runs at the canvas's frame rate instead of 30 fps; cameras already in a scene keep their rate.
- A Text source's background colour moved to the item's Style card (Background); saved scenes move it there by themselves. The Text tab keeps Padding.
- When a recording leaves separate video files out because this computer cannot take them all, the recording note now says so and points to Test this computer; the matching control API refusals say in plain words what to change.
- Go live and Record keep one width whether they rest or run, and the REC/LIVE chip now shows just before Go live, so starting, pausing or stopping a recording or stream no longer moves the toolbar buttons or the search box.
- Settings pages list the most used cards first: Recording and Stream show Encoding near the top, General starts with Scene changes, Audio with Monitor and Voice check, Advanced with Bug report.
- Turning a filter off in Properties' Filters tab closes its open settings; turning it on opens them.
- Automation rules are now a feature you turn on in Settings › Automation (off by default). While off, the Automation panel, its commands and the "Automation paused" note stay out of sight and no rule runs; your rules are kept.
- The status bar shows its notes in one order (errors first, then information, then buttons) and folds what does not fit under "+N"; a red error note has a Dismiss button, the "+N" list marks the rows you can click with an arrow, and a note does not leave while the pointer is over the bar.
- After a recording, the status bar names the saved file by its name alone, cut short when long; a click shows it in its folder, and its tooltip has the whole path.
- The Timed show and Source options headers in Properties look and work like the other section headers: a click anywhere on the header opens or closes the section.
- RBS runs on macOS 12.3 (Monterey) and later; it needed macOS 13 before. Reported and first tried on an Intel Mac with macOS 12.7 by @sametcelikbicak (#13). Features that need a newer macOS stay off there as before: source thumbnails need macOS 14, application sound needs macOS 14.4, and the video encoder uses an average bit rate with a 1 s cap instead of true constant bit rate on macOS 12.
- More room on the toolbar: the area buttons follow the workspace picker, Settings is last, and only End or Stop shows while a recording or stream runs. The search pill stays centred and shrinks with the groups beside it.
- The status bar folds notes that do not fit under a +N button, most important first; short notes such as "Saved" go away after a while when the bar is full.
- Blur with a large radius is much faster; background removal is faster on the GPU and has a cleaner edge.
- Scaling the output to a size that is not a whole fraction of the canvas keeps thin lines and text sharper.
- An inactive scene can still be selected and previewed, but it no longer goes on air: Transition, the T-bar and a double-click refuse it. Removing the scene on air switches to the nearest active scene.
- In studio mode a workspace saved without the Preview and Program pictures or the Transition panel gets one of them, so a transition can always be started.
- Removing a scene also removes the sources that no other scene uses; Undo brings them back. A stinger video, a guest in a call and what a held program in studio mode still shows are kept.

### Fixed

- Video and audio files: a seek through the control API or a Stream Deck answers with the new position instead of the time before the seek, and a Play or seek sent while a slow file is still opening starts from where it was asked once the file is open, instead of jumping ahead by the time the open took.
- When one camera source changes its mode and another source of the same camera gets a picture of another shape, that source now crops to keep its box, as the changed one does, instead of showing the picture stretched.
- Changing the language now also changes the text the windows had already shown: a source's type and filter names in Properties, the Mixer rows, the Add source list and the choice lists of floating panels and tool windows no longer keep the old language until the next change.
- Video file: the file picker no longer offers sound-only files (mp3, wav, flac, aac); the new Audio file source plays them.
- SRT source: a damaged frame no longer freezes the picture until the sender's next keyframe (often 8 seconds or more); decoding goes on and the damage clears at the next keyframe, as in OBS and vMix.
- Words still shown in English in Turkish now follow the language: the log area names in Settings › Advanced, the profile rows of the OBS import check, the cursor track's refusals and the warning for Shift with a punctuation key in shortcuts.
- Automation: an action after Switch scene now waits until the transition has finished, so a rule that switches to an intro scene and then starts recording no longer records the old scene first.
- Automation: a rule with the Start recording action can be saved again; the action starts the saved recording settings, as the Record button does (it was refused with "missing field `profile`").
- Automation rule window: a Studio event rule shows its Scene filter only for Scene on air changed and Transition finished, and a scene list that may be left empty starts with Any scene, so a chosen scene can be cleared. A scene kept from another event no longer stops the rule from saving.
- A media file set to restart when shown now plays the first time its scene goes on air after RBS starts, instead of waiting on its first picture until Play was pressed once. A file you add while RBS runs still waits for Play.
- Turkish: text that still showed in English now shows in Turkish: the right-click submenus (Transform, Arrange, Source, Attributes) and other menu groups, the Add source list and picker, the Outputs card summaries (encoder, video rate, kbit/s), Library looks, attribute groups, loudness presets, automation triggers and conditions, default names of new scenes, sources and groups, meter and volume text, guest share sizes, file dialog filters and OBS import notes.
- A group whose members all have a show duration (Timed show) now shows an hourglass on its row in Sources instead of the eye; showing the group from there starts every member's timer, as Show now in its Properties does.
- The command palette (Ctrl/⌘K) and the Settings search show setting and card names in the window language instead of English (such as "Ayarlar: Genel › Deneyim › Dil"), and a search also finds settings by their translated names.
- In Turkish (and other languages with a decimal comma), the countdown ring around a notice's Dismiss button drew nothing and the log filled with path errors.
- Adding a camera that a source already uses no longer makes both pictures flicker on Windows: Add source places the existing source again and says so, and a second source of the same camera in an older scene collection rests and names the source that uses the camera.
- On macOS, two sources of one camera both run again: the one-source-per-camera rule now applies only where the camera cannot be shared (Windows), so a camera no longer goes dark after switching scenes.
- Source settings says under a camera's Frame rate what the camera really runs at when that is not the chosen rate: a camera without 50 fps on a 50 fps canvas runs at 60, but the list only said "Same as canvas (50 fps)".
- A camera's Frame rate list starts with Same as canvas, so it can follow the canvas again after a rate was picked; a camera at 30 fps on a 50 fps canvas could flicker under 50 Hz room lights. Changing the camera's Mode no longer switches to another frame rate by itself.
- Turkish: theme colour names, Background removal settings, encoder presets, remote access levels and device send fields are translated; numbers show a decimal comma; Settings › Recording is "Kayıt".
- Voice check window: it shows the loudness goal, background noise and speech settings the suggestion aims at before Start (changeable there), and then one step at a time in large type; the text to read aloud appears only when it is time to read.
- Turkish: panel titles, toolbar buttons, menus, command names, built-in workspace names, option lists, Add-ons rows and the remaining window texts no longer stay in English.
- A source's Disappear no longer jumps back or vanishes when another source comes up at the same moment, and its Sources row says "Leaving" while it disappears.
- Add source › Existing source also lists a source the scene already shows, so it can be placed a second time with its own position and size.
- Automation: a Media ended rule now runs when the video ends within 10 seconds of switching to its scene by hand (it waits for the hold to pass), the rule's Source list shows only media files and slide shows, and the Rule window warns when the chosen source has Loop on (which never ends) with a Turn off Loop button.
- `filter.types` in the control API (used by AI tools and Stream Deck) now lists Background removal on computers that can run it, as Add filter does.
- A source whose type this computer lacks (a macOS Application source opened on Windows, or an NDI source with no NDI Runtime) now says so in the Sources panel instead of looking idle, and a transition whose kind is not installed shows "Not installed, plays as a Cut" on the rail, in the scene's transition card and in Scene › Transition. Choosing any transition there, Cut included, replaces it.
- Cameras no longer repeat one frame and skip the next when their frames arrive close to the render tick (seen on a Cam Link and a Logitech BRIO at 30 fps): each tick now shows the frame due by its timestamp, as OBS does.
- Stream delay: after Restore delay viewers now hear the safe sound while the delay builds up instead of nothing, the picture no longer jumps when the keyframe comes late, sound no longer runs slightly ahead of the picture after a safe cut, and the state no longer flickers between filling and full.
- A media file on a slow, sleeping or network drive no longer freezes RBS while it opens: the file opens in the background and its picture appears when it is ready. A file that cannot be opened shows why on the source and is tried again by itself.
- Windows: a camera with its own sound (a USB capture card such as Cam Link 4K and its HDMI audio, or a webcam's microphone) can now be added with its sound in one step. Cameras without their own sound no longer offer it.
- `rbs --help` and `rbs --version` print their answer and exit instead of starting RBS.
- Quitting right after pressing Stop no longer asks "Stop recording and quit?": the recording still finishes and is saved.
- On a first start, the main window fits the screen it opens on: on a laptop with display scaling (such as 1920 x 1080 at 150 %) it opened at its full size toward the lower right, with its bottom under the taskbar.
- Windows: Show in folder (the Saved note, replay clips, bug report files) opens the file's own folder with the file selected; a path with a space opened Documents instead.
- A hovered chip in the status bar, such as Automation paused, keeps its whole hover outline instead of having it cut off at the edges.
- Clicking the Timed show or Source options header in Properties opens and closes it, like the other sections; before, only its arrow did.
- Display capture shows a live picture on macOS 12 instead of staying black. RBS's own windows are left out of a display capture there. Cause found and fix measured on macOS 12.7.6 by @sametcelikbicak (#14).
- Changing a camera to a mode of another shape crops the picture to the item's box instead of stretching it.
- Scene pictures in the Scenes grid show the scene's final layout, not a moment of the glide into it.
- Add source › Existing source lists only sources a scene still uses, so it no longer offers windows that closed long ago.
- Properties › Source no longer shows a large empty gap under the window list's Search field.
- A Disappear slide leaves towards the direction it is set to.
- Properties sliders (zoom, angle) no longer jump back after a fast drag.
- On Windows with two GPUs (for example an integrated and a discrete one), background removal runs on the GPU RBS draws with instead of whichever one Windows lists first.
- A stream whose connection dies silently (a pulled cable, a dropped Wi-Fi) reconnects after 10 seconds without data instead of hanging for minutes.
- A recording to a disk that stops taking data ends with a clear error after holding at most 256 MiB, instead of filling the computer's memory.
- Saving a long replay clip to a slow disk no longer fails after 30 seconds while the disk is still writing.
- A scene collection or setting that could not be saved (a full or briefly missing disk) is tried again by itself, not only at the next change.
- A device's sound no longer repeats a moment of old audio after its stream had a gap, and stays in sync after hours and after the computer slept.
- An error from the graphics driver no longer closes RBS; it is written to the log.
- Recording HEVC (H.265) from an NVIDIA, AMD or Intel encoder to MP4, MOV or MKV works; it failed at the start before.
- The computer no longer goes to sleep while RBS records, streams or sends the virtual camera. The display can still turn off.
- A camera or capture card that was unplugged comes back by itself when it is plugged into the same port again, on macOS and Windows. An application source that returned no longer keeps showing as failed.

## [0.1.0-beta.2] - 2026-12

Fixes for the first beta. Same systems and downloads as 0.1.0-beta.1.

### Fixed

- Browser pages load after switching to a scene collection that has them, on the first start, without restarting RBS.
- The noise gate's meter no longer draws over another source.
- Visible area learns the real capture size the first time it is turned on for a display, so the first save crops at the right scale.
- Background removal keeps a still picture's matte after the picture's aspect ratio changes.
- Arrow shapes draw on Windows machines that use software rendering.

### Changed

- Build and CI warnings cleaned up; pull request checks run faster.

## [0.1.0-beta.1] - 2026-12

The first public beta, for Windows 10/11 (x64) and macOS 13 or later (Apple silicon; Intel builds are provided but untested). Downloads are not code-signed yet.

### Studio

- Scenes with sources you move, resize, rotate, crop and group, with undo for every change.
- Smart alignment guides snap a dragged source to other sources' edges, centres and sizes; the selection frame follows rotation.
- Studio mode (Preview and Program) with configurable transitions, glide moves and a stinger sample.
- Preview zoom, safe-area and grid guides, and a projector window with size presets.
- A vertical second canvas from the same sources, recorded and streamed together with the main one.
- Command search (Ctrl/Cmd+K) for every studio, scene, source and settings action.
- Sample scenes and output profiles to start from, and an OBS import wizard for scene collections, profiles and hotkeys.

### Sources

- Display, window and camera capture on both systems; one application's windows as one source on macOS.
- Media files, images, slide shows, text with live clocks, countdowns and fields, browser pages (browser engine downloaded in Settings › Add-ons), and NDI receive with the NDI Runtime installed.
- Visible area with crop, region and zoom, searchable Properties, and camera background removal (Apple Vision on macOS; ONNX Runtime with DirectML on Windows, model files placed by hand).
- Pointer effects: click rings, halo and pointer zoom.

### Audio

- Mixer with gate, noise suppression, compressor, EQ, limiter and ducker per source, and an EBU R128 loudness meter.
- Voice check: records your microphone briefly and suggests voice filters proved on that recording.
- Six buses and multi-track recording.

### Recording and streaming

- Hardware encoding through NVENC, AMF, Quick Sync and VideoToolbox, with B-frames on NVENC and AMF H.264.
- Fragmented MP4 and MOV recordings that survive a crash, separate files per source, markers, and export to Final Cut Pro and DaVinci Resolve projects.
- RTMP, RTMPS and SRT streaming to several destinations from one encode, a replay buffer, and recording and streaming at the same time.
- Problem warnings name the cause when a recording or stream drops frames, runs out of disk or loses its connection.

### Control

- Control API over WebSocket, an MCP server for AI tools (Claude, Cursor, VS Code and others) with its own tokens, and a Stream Deck plugin.
- Automation rules switch scenes and run commands on triggers such as the app in front, sound level, stream or recording state and time of day.

### Known limitations

- Remote guests are not part of download builds yet ([ADR-0245](docs/adr/0245-download-builds-compile-the-guest-feature-off.md)).
- No Linux download; Linux builds from source are incomplete.
- No plugin loader yet, and no update check: watch the repository's releases.
- See [docs/known-issues.md](docs/known-issues.md).
