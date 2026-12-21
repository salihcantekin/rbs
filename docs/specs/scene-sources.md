# Spec: Scene source types

- Status: Draft
- Owner crate(s): `rbs-sources`
- Related ADRs: [0013](../adr/0013-zero-cost-when-unused.md), [0021](../adr/0021-scene-collection-model.md), [0037](../adr/0037-audio-graph.md), [0038](../adr/0038-io-graph-nodes.md), [0039](../adr/0039-scene-source-types.md), [0074](../adr/0074-still-image-and-colour-sources.md)
- Builds on: [scene model](scene-model.md) (binder), [capture port](capture-port.md), [audio input port](audio-io-port.md), [I/O nodes](io-nodes.md), [audio graph](audio-graph.md)

## Purpose

Maps the built-in scene source types (display, window, camera, microphone, system audio, application audio, image, colour) to graph nodes: which types are installed with the registered adapters, the descriptors the scene binder binds with, and the node instance for each bound source.

## Scope

In scope: source type ids and settings keys, the `SourceTypes` registry, default targets, instances, the compositor layer list.

Out of scope: plugin source types (plugin SDK), the settings schema per type, compositor and mixer instances (the composition root makes them with the canvas and audio configuration), encoders and outputs.

## Contract

```rust
// rbs_sources::types
pub const DISPLAY_SOURCE: &str = "org.rbs.source.display";           // capture, TargetKind::Display
pub const WINDOW_SOURCE: &str = "org.rbs.source.window";             // capture, TargetKind::Window
pub const APPLICATION_SOURCE: &str = "org.rbs.source.application";   // capture, TargetKind::Application (macOS, ADR-0212)
pub const CAMERA_SOURCE: &str = "org.rbs.source.camera";             // capture, TargetKind::Camera
pub const AUDIO_INPUT_SOURCE: &str = "org.rbs.source.audio-input";   // audio, EndpointKind::Input
pub const AUDIO_OUTPUT_SOURCE: &str = "org.rbs.source.audio-output"; // audio, EndpointKind::OutputLoopback
pub const APPLICATION_AUDIO_SOURCE: &str = "org.rbs.source.application-audio"; // EndpointKind::Application
pub const IMAGE_SOURCE: &str = "org.rbs.source.image";               // still, a PNG or JPEG file or a built-in sample (ADR-0074, ADR-0171)
pub const COLOR_SOURCE: &str = "org.rbs.source.color";               // still, a solid colour or a gradient (ADR-0074)
pub const NDI_SOURCE: &str = "org.rbs.source.ndi";                   // network receiver via helper process (ADR-0229)
pub const SRT_SOURCE: &str = "org.rbs.source.srt";                   // SRT receiver in process (ADR-0275)
pub const ALL: [&str; 16];   // every built-in id, in Add source's order
pub mod keys { ADAPTER, TARGET, CURSOR, WIDTH, HEIGHT, FPS, PATH, SAMPLE, COLOR, COLOR2, ANGLE, FILLED, MENU_BAR, WINDOW_SHADOWS, NDI_NAME, URL_ADDRESS, QUALITY, LATENCY, SOUND, ALPHA,
             MODE, ADDRESS, PORT, STREAM_ID, PASSPHRASE, KEY_LENGTH, HAS_STREAM_ID, HAS_PASSPHRASE, SECRET_REF }

// rbs_sources::type_registry (ADR-0221): one record per type; callers ask the record,
// never a family. `SourceClass` and `class_of` are crate-private: only the code that
// runs a built-in matches the family (ADR-0162 decision 8 exception, ratchet-bounded).
pub struct SourceType {
    pub id: NodeTypeId, pub name: Cow<'static, str>, pub category: Cow<'static, str>,
    pub schema: &'static TypeSchema,
    pub port: SourcePort,            // Capture(TargetKind) | Audio(EndpointKind) | None
    pub tracks: Tracks,              // PICTURE, SOUND or BOTH
    pub still: Stillness,            // Always | Never | BySettings (text)
    pub live_settings: bool, pub live_keys: LiveKeys, pub activity: ActivityTraits,
    pub network_keys: &'static [&'static str], // settings keys that reach the network (ADR-0275 decision 10); [] for most
    pub secret_keys: &'static [&'static str],  // write-only keys (TextHint::Secret); marker `secret_marker(key)`
    pub decode_sessions: bool,                 // counts toward the decode-session cap (guest, SRT)
}
impl SourceType { pub fn permission_for(&self, settings: &Settings) -> Option<PermissionKind>; } // of_type, or the settings' answer (SRT)
pub fn secret_marker(key: &str) -> Option<&'static str>; // "passphrase" -> "has_passphrase"
pub struct SourceTypeRegistry;      // with_builtins(), find(id), types(), len()
pub fn install(registry: SourceTypeRegistry) -> Result<(), SourceTypeRegistry>; // once per session
pub fn registry() -> &'static SourceTypeRegistry;    // the built-ins when none was installed
pub fn source_type(type_id: &NodeTypeId) -> Option<&'static SourceType>;

// rbs_sources
impl SourceTypes {
    pub fn new() -> Self;
    pub fn register_capture(&mut self, f: Arc<dyn CaptureFactory>) -> Result<(), DuplicateAdapter>;
    pub fn register_audio(&mut self, b: Arc<dyn AudioBackend>) -> Result<(), DuplicateAdapter>;
    pub fn capture_adapters(&mut self) -> &mut Registry<dyn CaptureFactory>; // preference, user choice
    pub fn audio_adapters(&mut self) -> &mut Registry<dyn AudioBackend>;
    pub fn probe(&mut self);
    pub fn is_installed(&self, type_id: &NodeTypeId) -> bool;
    pub fn installed(&self) -> Vec<NodeTypeId>;
    pub fn node_types(&self) -> NodeTypeTable;                 // impl NodeTypes, a snapshot
    pub fn targets(&self, type_id: &NodeTypeId) -> Result<Vec<SourceTarget>, SourceError>;
    pub fn pickers(&self, type_id: &NodeTypeId) -> Result<Vec<SourcePicker>, SourceError>;
    pub fn instantiate(&self, source: &Source, ctx: &InstanceContext)
        -> Result<SourceInstance, SourceError>;
    // Monitoring (ADR-0097): adapters with `audio.output`, best first.
    pub fn can_monitor(&self) -> bool;
    pub fn monitor_devices(&self) -> Vec<MonitorDevice>; // enumerates: only while a picker is open
    pub fn open_monitor(&self, target: Option<&str>)      // None: the OS default output
        -> Result<(Box<dyn AudioOutput>, AdapterId, EndpointId), SourceError>; // Standby; NoAdapter, NoTarget, Audio(EndpointNotFound)
}
pub struct MonitorDevice { adapter, target, name, is_default, device_key: Option<String> }
pub struct SourceTarget { adapter, target, name, is_default, size: Option<(u32, u32)>, scale: Option<DisplayScale>, app: Option<String> }  // size: displays and windows, when known (a display is the framebuffer in physical pixels); scale: that display's OS pixels per point, when known (ADR-0102; not applied to size); app: owning application of a window, when the OS tells it (grouping and labels only)
#[derive(Clone)] pub struct SourcePicker;  // Send; holds the adapter's factory only
impl SourcePicker {
    pub fn adapter(&self) -> AdapterId;
    pub fn adapter_name(&self) -> &str;
    pub fn pick(&self) -> Result<SourceTarget, SourceError>; // blocks while the OS dialog is up
}
pub struct InstanceContext { clock, audio: AudioGraphConfig, max_audio_offset, browser_budget, browser_tree, canvas: Option<(Size, FrameRate)>, mapping: Option<SourceMapping>, cursor_override: Option<bool> }  // new(), with_max_audio_offset(), with_browser(), with_canvas(), with_mapping(), with_cursor_override()
pub struct SourceMapping { pub switch: MappingSwitch, pub cell: MappingCell }  // ADR-0165 decision 5; new(); one per source entry, kept across instances
pub enum SourceInstance {
    Video(VideoSource { node: CaptureSourceNode, stats, adapter, target }),
    Audio(AudioSource { node: InputNode, offset: ParamSender<InputParams>, stats, adapter, endpoint }),
    Still(StillSource { node: StillSourceNode, stats }),   // render partition, no adapter (ADR-0074)
}

// rbs_sources::still: pixels of still sources, control thread only
pub fn parse_color(text: &str) -> Option<[u8; 4]>;                  // #rrggbb or #rrggbbaa
pub fn color_picture(w, h, first, second: Option<[u8; 4]>, angle: f32) -> Vec<u8>;
pub fn decode_png(path: &Path) -> Result<(u32, u32, Vec<u8>), String>;
pub const SAMPLES: [Sample; 17];                                     // { id, name, kind: Background | Frame }
pub fn sample_picture(id: &str, w: u32, h: u32) -> Option<Vec<u8>>;
pub fn sample_scroll(id: &str) -> Option<rbs_scene::Scroll>;         // default looping scroll for animated backgrounds
pub fn node_layers(
    compositor: &BoundCompositor,
    plan: &SchedulePlan,
    runs: &ScrollRuns,
) -> Vec<NodeLayer>;
```

A capture source instantiated with a `mapping` passes its switch to `CaptureRequest::with_mapping` and its cell to `CaptureSourceNode::with_mapping_cell` ([capture port](capture-port.md#picture-mapping) rule 6). The studio creates one `SourceMapping` per source entry and lends it to every instance of that entry; the switch stays off until the pointer filters (ADR-0165 decision 3) turn it on.

### Settings

Every built-in type (capture, audio, image, colour, media, browser, text, slide show, guest) declares its keys as an `rbs-params` document schema in `rbs_sources::schema`, except the identity keys (`adapter` and `target` of a device, `path` and `sample` of a still, `adapter` and `path` of a media or audio file, `url` and `profile_id` of a page), which stay text outside it (ADR-0213 decisions 1 to 4; values and stored keys unchanged). A media file's rules the schema cannot say (a required local `path`, `end_ms` after `start_ms`) are checked beside it. `validate_settings` checks a whole settings map against it, and an edit (`source.set_settings`) checks only the keys it touches (`schema::check_edit`). Loading is lenient: when the source is opened, a stored value the schema refuses (an `fps` of 0, a `width` without `height`, an unknown colour) is read as Automatic and logged as a warning, so an older or hand-edited document still opens (a colour with an unreadable `color` is black, a media file with `end_ms` before `start_ms` plays to its end). The window's colour lists and the option keys (ADR-0133) come from the same schema.

| Key | Value | Types | Meaning |
| --- | --- | --- | --- |
| `adapter` | Text | all | Adapter id. Missing: the best probed adapter for the kind (registry order: user choice, preference, hardware, registration) |
| `target` | Text | all | Capture target id or audio endpoint id. Ids are adapter-defined, so a stored target is stored with its adapter |
| `cursor` | Bool | display, window, application | Draw the cursor; default true. While the cursor track feature is on, `InstanceContext::cursor_override` (`Some(false)`) wins over the saved value of every type whose schema has this key (`schema::has_cursor`); the saved value is never written, and the studio replaces those sources once when the override changes (ADR-0249) |
| `menu_bar` | Bool | application | Include the system menu bar (`CaptureOptions::menu_bar`, ADR-0212); default false. The menu bar belongs to the frontmost app, so it can show another one. Honoured where the adapter declares `capture.option.menu_bar` for applications, ignored otherwise; a change opens the capture again |
| `window_shadows` | Bool | application | Draw window shadows (`CaptureOptions::window_shadows`); default true. Same rules with `capture.option.window_shadows` |
| `width`, `height` | Int > 0 | display, window, camera, color | Requested size; both or neither. For `color` it is the picture size, default 1920 x 1080, at most 8192. A camera without them asks for the context's canvas size (the nearest mode, not the largest; audit C-21); a display or window keeps its own size |
| `fps` | Int > 0 | display, window, camera | Requested frame rate. With a canvas in the `InstanceContext` (the studio passes the main canvas), a capture never runs faster than the canvas rate, and without `fps` it runs at the canvas rate (audit C-02) |
| `color_matrix`, `color_range` | Text | camera | The colour of its Y'CbCr frames instead of what the device reports (ADR-0175): `bt709` or `bt601`, and `limited` or `full`; absent is Automatic. Other values are refused. Honoured where the capture adapter declares `capture.color.override`, ignored otherwise. Option keys: Reset source removes them (Automatic) and Paste attributes copies them; `option_defaults` leaves them out. A change opens the camera again, like a mode change. `source.set_settings` sets them (`null` removes); no new method |
| `path` | Text | image | A PNG or JPEG file, told apart by its first bytes (ADR-0171 decision 3; straight alpha, any colour type; a JPEG is turned upright by its EXIF orientation; a side over 8192 pixels or a decoder buffer over 128 MiB is refused; gamma and colour profiles are ignored, pixels are sRGB). Wins over `sample` |
| `sample` | Text | image | A built-in sample picture id (below) at 1920 x 1080 |
| `color` | Text | color | `#rrggbb` or `#rrggbbaa`; default `#000000` |
| `color2` | Text | color | Second colour; present makes a linear gradient from `color` |
| `angle` | Int | color | Gradient direction in degrees, 0 = top to bottom, 90 = left to right, -360 to 360; default 0 |
| `box_width`, `box_height` | Int > 0 | color | The item size Reset transform (and Reset source › Transform) gives the source, in canvas pixels; both or neither. A Library shape stores the box it was added with and a plain frame (`frame-thin`, `frame-thick`) the canvas size, because their picture is a 2 x 2 fill the item's box stretches. With them Reset transform needs no picture size, and Paste attributes › Transform takes their aspect. Without them a picture of at most 2 x 2 pixels keeps the item's size (shapes saved earlier); any other picture resets to its visible size |
| `filled` | Bool | color | Draw the fill. Absent or true fills the shape. False leaves the inside empty: the stored `color` stays and its alpha is not drawn, so turning the fill back on restores it |

**A camera set to another mode** (`source.set_settings` changes `width` or `height`; owner, 2026-12-15) keeps every placement's box, on all canvases. A mode of another shape crops the picture to the box's shape instead of stretching it, centred where the old crop was and as far zoomed in; a mode of the same shape scales the crop to the new pixels. The crop is part of the settings change's undo step. Automatic is taken as the canvas size. Retargeting to another camera and Paste attributes do not refit. Pure rule: `Layout::refit_to_picture` (`rbs-scene`).

Built-in samples (generated in code, original to this repository, ADR-0074 decision 6): still backgrounds `aurora`, `sunset`, `slate`, `dots`, `midnight`, `studio-warm`, `forest`, `blueprint`; animated backgrounds (seamless along their scroll axis, added with their default GPU `Scroll` from `sample_scroll`, ADR-0150) `drift-aurora`, `moving-grid`, `starfield`, `flowing-waves`, `floating-bokeh`; frames (transparent in the middle) `frame-thin`, `frame-thick`, `frame-neon`, `lower-third`. Adding `frame-thin` or `frame-thick` from the Library or `source.add_sample` creates a transparent colour source with that border (width 4 or 28, corner radius 6 or 40) instead of the generated picture, so the thickness stays the item's border. The pictures are still generated, for the Library's thumbnails and for an image source whose `sample` is that id. The Library does not list `lower-third`: the words are part of the picture. `source.add_sample` still accepts it, and an image source whose `sample` is that id still draws it.

Unknown keys are ignored. A wrong value type or value is `InvalidSetting`.

### Invariants

0. Still types (`image`, `color`) are installed always, with no adapter and no probe. `node_types()` holds `rbs_nodes::still_descriptor` for them. `instantiate` decodes or generates the pixels on the control thread and returns `Still`; a missing, unreadable or oversized picture is `Image`, a missing `path` and `sample`, an unknown sample or a bad colour is `InvalidSetting`. A settings edit replaces the node. The node uploads once and costs nothing per frame.

1. A type is installed exactly when a probed adapter declares its kind: `capture.target.kinds` includes the `TargetKind`, or `audio.input.kinds` includes the `EndpointKind`. Nothing is installed before `probe`.
2. `node_types()` holds the compositor (`rbs_gpu::node::compositor_descriptor`), the mixer (`rbs_audio::mixer_descriptor`) and each installed source type: capture types with `rbs_nodes::capture_descriptor`, audio types with `rbs_audio::input_descriptor`. An instance's descriptor equals its type's descriptor in the table, which the controller requires. So graph nodes carry the node crates' type ids (`org.rbs.capture`, `org.rbs.audio.input`), not the scene source type id; the binder maps sources to nodes. `rbs_scene::binder::COMPOSITOR_TYPE` and `MIXER_TYPE` equal the node crates' ids (test).
3. A `target` without `adapter` goes to the first adapter, best first, that lists it, else to the best adapter (picker-only ids are never listed). Default target, when `target` is missing: the first display or camera an adapter lists; the audio endpoint marked default, else the first one; windows have none (`NoTarget`). Without `adapter`, candidates are tried best first until one lists a default; with `adapter`, only that one.
4. A `Video` instance opens nothing until `prepare` (ADR-0038). An `Audio` instance holds a stream opened in Standby: the port guarantees no device activity before `start` (audio input port spec).
5. `instantiate` and `targets` run on the control thread and may enumerate (up to 100 ms per adapter); they never prompt.
6. `pickers` returns, best first, the probed capture adapters whose `capture.target.picker` includes the type's kind (none for audio types). `SourcePicker::pick` calls the port's `pick` and returns the choice as a `SourceTarget` (`is_default` false) to store like a listed one; a closed dialog is `Capture(Cancelled)`. Some systems offer displays and windows only this way (the PipeWire screen-cast portal lists nothing), so hosts show a "choose" entry per picker next to the listed targets, and a headless host with no listed display picks one. `pick` blocks while the dialog is up: hosts call it off the threads that must keep running (a picker is `Send` and holds no resources).
7. `node_layers` returns the bound layers whose producer `plan` schedules, bottom first, each with the index of its link among the compositor's scheduled links (scene model spec, `resolve`), the transform, crop and opacity unchanged. A layer with `scroll` gets `NodeLayer::scroll` from its `Scroll` and the run of its `scroll_key` in `runs` (ADR-0150); a scrolling layer whose key has no run is left out (a host bug: a debug assertion). `glide_layers` takes `node_layers`' output, so its layers keep their scroll.

### How the composition root uses it

1. Register the platform's capture and audio adapters, `probe`.
2. `SceneBinder::new(types.node_types()).with_audio(AUDIO)`; `sync`. `node_types` also installs the descriptor of every built-in video filter type (`rbs_filters::catalogue`, [video-filters.md](video-filters.md)); filter settings convert with `filter_values` (edits, strict) and `filter_values_lenient` (documents).
3. For each `report.created_sources`, `instantiate` and adopt the instance into the node's partition (`Video`, `Still`, `Media` and `Browser` into the render partition, `Audio` into the audio partition; the sound node of `Media` and `Browser` into the audio partition at the binder's sound node).
4. Create the compositor (`node_layers`) and mixer instances, attach each canvas's encoders to `compositor(canvas, Program)` and `mixer(canvas)`. Mixer strips are kept per `SourceId` and rebuilt from `report.mixers[canvas].inputs` after every sync.
4a. For each scheduled filter node without an instance, create a `FilterNode` of its type with the source's known picture size and adopt it into the render partition; send new values on `report.changed_filters` (ADR-0062). Each filter in `report.turned_on_filters` gets its turned-on flag set just before the apply, and every flag is cleared once the apply returns (ADR-0199, video filters spec).
5. Apply and collect. Only then take back the instances of `retired_sources` and `retired_filters`: `Controller::take` returns idle instances only.
6. Break-before-make for `report.replaced_sources`: an exclusive device (most cameras) cannot start the new instance while the old one runs. Apply first a copy of the graph with each replacing node moved to Standby, collect (the old instance is released), then apply the graph itself.

### OS permissions (ADR-0141)

`rbs_sources::permissions` maps the five kinds a user gives permission for (Camera, Microphone, Screen and windows, System and app sound, and Input monitoring, which is the input monitor's own answer, ADR-0165 decision 7) to port kinds and folds every serving adapter's `permission` answer and permission capabilities into one `PermissionInfo` (status, whether **Allow** can prompt, whether a grant applies after a restart). The fold is pure; its precedence is Managed, Blocked, Not asked, Unknown, Asked each time, Allowed, No permission needed, and no serving adapter is Unavailable.

- `SourceTypes::permission(kind)`: calls `permission` only; fast, never prompts.
- `SourceTypes::request_permission(kind)`: calls `request_permission` on each serving adapter that says `NotDetermined` and declares the kind's `.prompt` capability, then reads again. It blocks while a prompt is shown, so the composition root calls it from a worker thread, one request per kind at a time.
- `PermissionKind::of_type(type_id)`: the kind a source type needs, if any.

Nothing is cached, polled or started.

## Errors and failure behaviour

`SourceError` (non-exhaustive): `UnknownType`, `Image(String)` (a still's picture), `NoAdapter`, `AdapterUnavailable(id)`, `NoTarget`, `InvalidSetting { key, expected }`, `Capture(CaptureError)`, `Audio(AudioIoError)`. A capture target that is gone is found by the node's `prepare` (permanent `TargetNotFound`, ADR-0038); an audio endpoint that is gone fails `instantiate` with `Audio`. The source then waits for the user's Reload, unless its adapter declares the kind in `capture.target.return_event`: the host then holds a return watch once the back-off stopped retrying and reloads the source when the target is back (ADR-0212 decision 9, ADR-0264 decision 5; host rule in the [control API spec](control-api/sources.md), "Automatic return").

## Performance requirements

Control thread only, user-paced; nothing here runs per frame or per block.

## Conformance tests

`crates/rbs-sources/tests/sources.rs` (still types need no adapter, make a still node and refuse bad settings; the unit tests in `src/still.rs` cover colours, gradients, every sample and PNG decoding; `src/jpeg.rs` covers JPEG decoding and the EXIF orientation reader's limits; `src/slideshow_files.rs` covers slide show folder listing, natural order, shuffle and fitting), with the reference adapters `rbs-capture-test` and `rbs-audio-io-test`: installed types follow probed kinds; an empty registry has the compositor and mixer; instance descriptors equal table descriptors for every installed type; default targets; windows need a target; stored targets are used as given; bad settings, adapters and types are refused; targets for pickers; pickers only for kinds an adapter declares, picking on another thread, a cancelled pick, a picked target instantiated by its adapter; a bound scene instantiates into the partitions the binder chose, and `node_layers` keeps the transform, crop, opacity and link order.

Hardware (manual): `cargo run -p rbs-platform --example scene_sources --release -- 15` on Windows (WGC, Media Foundation camera, WASAPI microphone and system audio through the binder, the compositor and the mixer on the engine workers).

Windows result (SC-PC, RTX 4090, 2026-11-03), PASS: every type installed with WGC, Media Foundation and WASAPI (2 displays, 7 windows, 2 cameras, 3 inputs, 2 loopbacks, 6 applications listed). Over 15 s: display 825 frames, all imported zero copy; Cam Link 4K 871 frames, all uploaded; Shure MV7+ microphone and system loopback 722,400 frames each with 0 resyncs and drift correction within -17..+33 ppm; canvas 904 frames, mix 1505 blocks; 0 GPU errors, 0 invalid or unknown mixer inputs.

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Picture and sound on one source** (from the status page, 2026-12-04): ADR-0106 Accepted (2026-11-16): a picture node and a sound node fed by one producer. Built in the binder (`NodeTypes::sound_type`, `BindReport::picture_sound` as `(source, picture, sound)`, the crossing and `assign_queue_readers` removed), for media files and for browser pages (`org.rbs.browser.sound`, fed through a shared-memory sound section; the picture is not stamped yet, so the ADR-0109 lip-sync check is still open). The media and browser sound paths each have a per-source strip meter, so the Mixer shows their fader and level
- **Temporal sources sleep when hidden** (from the status page, 2026-12-04): ADR-0107 Accepted (2026-11-16). Media and browser are Active only while a shown scene draws them (or a timed-show cue). Capture and stills stay wanted while placed by default. The on-air set and the media cued state are in. ADR-0152 phase 4 (capture): the capture node opens on its own thread (`prepare` never waits; 15 s start limit; `warm_up` counter), so a display, window or camera may run only while shown or on air through `source.set_activity` or Properties › Source › Runs, whose hint shows the last warm-up (owner approval 2026-11-21; Mac M4 Pro, macOS 26.7.1, `rbs-app` example `warm_up`: a display reopens in 118 to 155 ms, median 136 ms over 5 wakes; the built-in camera in 315 to 601 ms, median 327 ms, the first wake slowest. SC-PC, Windows, RTX 4090: a display reopens in 69 to 77 ms, median 73 ms). Phase 3: `linger_s` keeps a source Active and warm for its seconds after it leaves the screen, on the engine clock, with one control-loop wake for the soonest end (scene model spec), and `source.list` rows carry `warm_up_ms` (protocol 1.98). Lingers go on across a studio restart. Properties › Keep running for (Off, 5 s, 10 s, 30 s, 1 min, 5 min) sets it for media, browser and capture sources. Still pending: the async image load, the `activity` state in `source.list`. Media and scroll `continue` are in (phase 5, protocol 1.99, scene format 28; Properties: media "Continue as if it kept playing", the scroll's "When it comes back")

## Open questions

- A settings schema per type (with the plugin SDK and control API): which keys apply live without a new node.
- Plugin source types: descriptor and factory from the plugin manifest, added to the table.
- Sources with picture and sound are two nodes ([ADR-0106](../adr/0106-picture-and-sound-on-one-source.md), implemented for media files and browser pages): `NodeTypeTable::insert_sound` names the sound node type, and the binder links the mixer from the sound node. A camera's microphone stays an [ADR-0096](../adr/0096-capture-audio-companions-and-camera-microphone.md) companion. A browser page's sound node is `org.rbs.browser.sound` (audio graph spec, "Browser sound node").
- Audio that does not depend on the scene (a global microphone or system audio in every scene).
- Restore tokens for picker-only targets (PipeWire portal): the application stores `CaptureSession::target_to_store` back into the `target` setting, which today makes a new node.

## Scrolling layers (ADR-0150)

`rbs_sources::scroll` holds the control side of scrolling. `ScrollRuns` maps each `rbs_scene::ScrollKey` to an `rbs_gpu::scroll::ScrollRun`:

- `keep(keys, now)` keeps exactly the runs of `keys`: a new key starts a run at `now`, at the key's speed, from its start (`ScrollRun::start`, held until its anchor); a run whose key is not listed ends, and a key seen again starts over. Returns whether a run started or ended. `keep_placed(keys, placed, now)` is the same, except that a run whose key `continues()` (`on_return: continue`, ADR-0152 decision 6, phase 5) and is not listed goes on while `placed(source)` is true and no other key of its canvas and source is listed, so drawn again it is where it would be; an edited scroll is a new key, so its old run ends once the new one is drawn. The studio passes "the binder's level of the source is not `Unplaced`". Two items of one source on one canvas with different scrolls share that rule: drawing one ends the other's kept run.
- `moved(old_now, new_now)` moves every run to another clock (a studio restart; either sign).
- `change_speed(key, now, speed, ramp)` and `restart(key, now)` act on one run (the live calls of ADR-0150 decision 11 build on them). Both return false for a key without a run.
- `layer_scroll(scroll, run)` is the node's `LayerScroll` for a layer.

`rbs-record`'s `Studio` owns the runs. Before it sends lists it calls `keep_placed` with the keys of every list it draws (program and further canvases, the studio-mode preview, hold scenes, a transition's outgoing picture and incoming compositor) and `scroll_keys_cued` of each canvas's program scene and, in studio mode, the preview scene, so an item faded to 0 keeps its run. Every compositor the studio builds has a scroll channel (`CompositorNode::with_scroll`); its port sends a `ScrollBinding` (which builds the device's wrap pipelines on first use) before the first list with a scrolling layer, and never otherwise, so a device on which nothing scrolls builds nothing (P13). `Studio::scroll_runs` reads the runs; `Studio::scroll_handover` takes them with the engine time, and `StudioSettings::scroll_runs` gives them to the studio that replaces it, which moves them to its clock before its first lists, so a ticker goes on where it was. A restart that changes the canvas size changes the keys (lengths are canvas pixels), so those runs start again.

Tests: `src/scroll.rs` (runs start and end with their keys, a pause is continuous and a restart starts over, runs move to a new clock either way), `tests/sources.rs` (a scrolling layer moves by its key's run; one without a run is left out), `rbs-record/tests/all/scroll.rs` (one run across a scene change, kept while faded to 0, ended when no list draws it, carried across a restart; no wrap pipelines until something scrolls).

## Identity and option keys (ADR-0133 decision 2)

`rbs_sources::option_keys(type_id)` lists the settings Reset source and Paste attributes may change; every other key a type uses is an identity key and is never pasted or reset.

| Class | Identity keys | Option keys |
| --- | --- | --- |
| Camera capture | `adapter`, `target` | `width`, `height`, `fps`, `color_matrix`, `color_range` |
| Display and window capture | `adapter`, `target` | `cursor`, `width`, `height`, `fps` |
| Application capture (ADR-0212) | `adapter`, `target` | `cursor`, `width`, `height`, `fps`, `menu_bar`, `window_shadows` |
| Output loopback audio | `adapter`, `target` | `exclude_own_process` (never written on a companion) |
| Audio input, application audio | `adapter`, `target` | none |
| Image, colour | all keys | none |
| Media file | `adapter`, `path` | `loop`, `start_ms`, `end_ms` (`restart_when_shown` is the deprecated spelling of the activity policy's `on_return`, ADR-0152 decision 10: the document upgrade and the host move it there, and a node never reads it) |
| Browser | `url` | `width`, `height`, `fps`, `transparent` |
| SRT (ADR-0275) | `mode`, `address`, `port` | `latency`, `key_length`, `sound` (the secrets and their markers are neither: never pasted or reset; Duplicate re-keys them) |
| Plugin types | all keys | none |

Option defaults depend on the canvas and are computed in `rbs-app` (`option_defaults`): a display or window gets the canvas frame rate as `fps`, a camera `1280 x 720` and no `fps` (it runs at the canvas rate; "Same as canvas" in Source settings, which says under Frame rate what the camera runs at when it does not run at the chosen rate: no such rate at that size, or a choice above the canvas rate), a browser page the canvas size capped at 1920 x 1080; other option keys are left out (the type's own default). The Add source path uses the same values.

## One running source per camera (ADR-0133 decision 3)

A camera takes one client at a time: on Windows (Media Foundation) a second open of the same device preempts the first (`MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED`, mapped to the recoverable `DeviceBusy`), the first node is restarted (ADR-0024) and preempts the second in turn, so both pictures flicker. The source type record carries `one_source_per_target` (true for `org.rbs.source.camera` only), and `rbs_sources::exclusive_device(type_id, adapter, target)` / `exclusive_device_of(type_id, settings)` name the device (`None` for every other type, so two display or window sources of one target, for example with two regions, are unaffected). The host applies the rule only where the source's capture adapter declares `capture.one_session` for cameras (Media Foundation): on macOS AVFoundation serves several sessions of one camera, so two sources of one camera both run there, nothing rests and Add source adds a new source as before (`Host::exclusive_device_of`, which also fills `SourceEntry::device`).

- **Two sources of one device rest one.** Among the active (not standby), placed sources of one device, the host (`one_device.rs`) lets one run: the one drawn in the main canvas's program scene, else one already running, else the lowest id. Each apply puts the others in standby in the collection the studio runs, never in the stored one, so the binder never opens them; their `source.list` status is `failed` with the reason "<name> uses this camera. Use Add existing source to show one camera twice." This is the "one of the two shows as unavailable" of ADR-0133 decision 3, without the retry loop. A collection with no two sources of one device makes no copy. Deleting, deactivating or retargeting the running source lets the next one run.
- **Add source places it again.** The window's Add source, for a camera that a source of the collection already captures (`SourceEntry::device`, host only), places that source in the scene (`item.add`, as Add existing source) and says so in a notice, instead of adding a second source. `source.add` from a control API client still adds a second source, which then rests as above. Duplicate source keeps its standby copy.
- One source per device is not a shared capture: a second source of one camera with its own filters ("same camera, two looks") is the follow-up named in ADR-0133 and needs its own ADR.

## Source region and display chrome (ADR-0103, ADR-0104)

`region` and `chrome` live on `rbs_scene::Source`, not in settings. The binder compares settings only, so editing them does not replace the capture node. Chrome is refused on every type except `org.rbs.source.display`. Applying chrome writes the four insets into `region`. Cover and fit place the item box; they are not a compositor scale. `work_rect` is copied from `SourceTarget` when Reset runs, and Reset does nothing when that field is absent.

The settings Region section's preview is the capture port's `region_grab` (long side at most 960, not `thumbnail`). Where the adapter answers `Unsupported` (cameras) it is one frame of the running source from the studio instead (ADR-0176); a source in standby gets none. The add-source region step is not in the desktop UI yet (rule 16).

[Media file](scene-sources/media.md) describes the media file source, its sound-only sibling the audio file source (`org.rbs.source.audio-file`, ADR-0277), and their playback control handle.

[Browser](scene-sources/browser.md) describes the browser source.

[Text](scene-sources/text.md) describes the text source, its live kinds and its worker.

## Guest (`org.rbs.source.guest`, ADR-0139)

Picture and sound from another RBS's guest share; the contract is `guest-source.md`. Its `SourceType` record has picture and sound (`Tracks::BOTH`) and the capture activity traits (warm while placed). Two nodes: the picture node (render partition, one video pin, `guest_descriptor`) and the sound node `org.rbs.source.guest.sound` (the browser sound node's descriptor, `NodeTypeTable::insert_sound`). Installed only when the composition root registers a live video decoder and an Opus decoder (`SourceTypes::guest_decoding`). `instantiate` makes `SourceInstance::Guest` in Standby: no thread, socket or decoder; the host starts the worker through the instance's `GuestControl` when a pairing connects.

Settings (`guest/settings.rs`, an `rbs-params` schema): `jitter_ms` (40 to 1000, default 150), `check_phrase` (default true), `local_only` (default false), and `name` (text, at most 64 characters). The run-time `FIELDS` drive the Source tab; the document schema `SCHEMA` adds `name` (ADR-0213 step e), and a name too long in a saved document is cut to 64 characters when read. The option keys are the three run-time keys; the name is identity. A pairing is never stored. Its `SourceType` record sets `carries_peer_program` (2026-12-08), which the guest share's return-feed check reads instead of the type id (`guest-source.md`).

## Categories (ADR-0195, ADR-0275)

`rbs_sources::SOURCE_CATEGORIES` are the stable ids of the Sources list filter, in its order; a type declares its category in its registry record, and a type nobody registered is `other`. ADR-0275 (owner, 2026-12-20) adds `network`, listed before `other`, for sources that receive a stream from another computer: NDI (`org.rbs.source.ndi`, which moves there from `other`) and SRT. The guest source stays in `other`. A saved filter that named `other` to show NDI sources now hides them until `network` is ticked; the filter is a view setting, so nothing is lost Implemented with the SRT record (2026-12-20).

## SRT (`org.rbs.source.srt`, ADR-0275)

Picture and sound from an SRT sender, received in process; the contract is [srt-source.md](srt-source.md). Record: `SourcePort::Network` with no targets, category `network`, `Tracks::BOTH`, never still, the capture activity traits, live key `sound`, and three new record fields: its network keys (for the control API's network check), a per-source Local Network permission question (a listener, or a caller whose resolved address is loopback, link-local or private), and that it counts toward the decode-session cap. Two nodes: `SrtSourceNode` (render partition, reads `GuestPictures`) and the sound node `org.rbs.source.srt.sound` (the browser sound node with its own type id). Settings (`srt/settings.rs`, an `rbs-params` schema): `mode`, `address`, `port`, `stream_id` and `passphrase` (`TextHint::Secret`, write-only, in the credential store; the settings hold `has_stream_id`, `has_passphrase` and a random `secret_ref`, stored outside the schema and written by the host only), `key_length`, `latency`, `sound`. Built in `rbs-sources` (2026-12-20, package B1): the record, schema, URL paste, listener overlap rule, per-source permission question, worker, nodes and worker tests; the host side (secrets, network check, decode-cap arbiter) and the window are separate packages. The permission question reads an IP literal exactly and a host name without resolving it (see srt-source.md, Implementation status).
