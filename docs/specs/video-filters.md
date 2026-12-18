# Spec: Video filters

- Status: Draft
- Owner crate(s): `rbs-filters` (filter type trait, filter node, registry and built-in types, conformance suite); `rbs-sources` (scene settings to filter values, node types); `rbs-record` (filter instances in the studio)
- Related ADRs: ADR-0053 (decisions 6 to 9), ADR-0062, ADR-0013, ADR-0020, ADR-0023

## Purpose

Built-in GPU video filters for sources: colour correction, chroma key, blur and sharpen, run as `VideoFilter` nodes between a source and every compositor that draws it. This spec fixes how a filter type is defined, how its settings are checked and reach the running node, how the node renders without allocating, and what happens when its input changes size.

## Scope

In scope: the `FilterType` trait, field schema and values, the `FilterNode`, the first catalogue, the conformance suite, how the scene binder and the studio use them, and where the user edits filters.

Out of scope: audio filters; filters that need resources (LUT, image mask; a later version sends resource handles through the channel); background removal beyond the node described under "Background removal" (own port, ADR-0053 decision 6, ADR-0179); the drop shadow (an item style, ADR-0053 decision 5); looks (ADR-0053 decision 9); plugin filters (they will implement the same trait through the plugin SDK).

## Contract

### Filter types (`rbs_filters::FilterType`)

```rust
pub trait FilterType: Send + Sync + 'static {
    /// `org.rbs.filter.<name>`; well-formed (`NodeTypeId::is_well_formed`).
    fn type_id(&self) -> NodeTypeId;
    /// English display name, for example "Colour correction". Like the fields and
    /// passes, borrowed from the type (ADR-0162 step 1).
    fn name(&self) -> &str;
    /// The settings schema, in display order. At most `MAX_FIELDS` (8).
    fn fields(&self) -> &[Field];
    /// The passes, in order: 1 to `MAX_PASSES` (4 since ADR-0256, for the blur's decode
    /// pass; 3 since ADR-0224, for its upsample pass; 2 before 2026-12-04).
    fn passes(&self) -> &[Pass];
    /// The target scale of pass `pass` for `values`, for a type whose working size
    /// follows its settings (blur: quarter size from radius 40). Ignored for the last
    /// pass. Pure; the node calls it only when the values or the input size change.
    /// Default: the pass's own `target` (ADR-0256 decision 4).
    fn target(&self, values: &Values, pass: usize) -> Scale {
        let _ = values;
        self.passes().get(pass).map_or(Scale::Full, |p| p.target)
    }
    /// Fills one uniform block per pass from validated `values` and the input's size
    /// in pixels. Pure: no I/O, no allocation; called on the render thread when the
    /// values or the size change.
    fn uniforms(&self, values: &Values, input: [u32; 2], out: &mut [Uniforms]);
}

pub struct Field { pub key: Text, pub label: Text, pub kind: FieldKind }
#[non_exhaustive] pub enum FieldKind {
    /// A number in `min..=max`; `step` is the UI's increment, `unit` is shown after the value.
    Number { min: f32, max: f32, default: f32, step: f32, unit: Text },
    /// An sRGB colour with straight alpha.
    Color { default: [u8; 4] },
}
#[non_exhaustive] pub enum Value { Number(f32), Color([u8; 4]) }
pub struct Pass {
    /// WGSL with `@fragment fn fs_main(in: FilterIn) -> @location(0) vec4<f32>`, using
    /// the prelude's bindings (below). `Text` is `Cow<'static, str>`: borrowed for a
    /// compiled-in type, owned for one read at run time (ADR-0162 step 1).
    pub shader: Text,
    /// Size of the pass's target: `Full` (the input's size), `Half` or `Quarter` (each
    /// side rounded up). The last pass is always `Full`: it writes the published
    /// texture. `FilterType::target` may give another scale for the current values.
    /// (`Quarter` was added by ADR-0256: a plugin matching `Scale` exhaustively breaks.)
    pub target: Scale,
    /// What the pass samples: `Input` (the node's input) or `Previous` (the previous
    /// pass's target).
    pub source: PassSource,
}
/// 16 `vec4<f32>` (256 bytes), the uniform block of one pass.
pub struct Uniforms(pub [[f32; 4]; 16]);
```

Invariants (conformance tests): the type id is well-formed and starts with `org.rbs.filter.`; field keys are unique, lowercase ASCII with `_`; for numbers `min < max`, `default` and `step > 0` are finite and `default` is in range; there are 1 to `MAX_PASSES` (4) passes, the first samples `Input`, the last targets `Full`; `uniforms` of the default values returns finite numbers.

### Values (`rbs_params::Values`, re-exported as `rbs_filters::Values`)

The schema types (`Field`, `FieldKind`, `Value`, `Values`, `ParamError`, `MAX_FIELDS` = 12) live in the dependency-free crate `rbs-params` (ADR-0082), so audio filters share them without depending on the GPU crate. `rbs-filters` re-exports them and keeps its own limit of 8 fields per video filter type (`rbs_filters::MAX_FIELDS`), checked by the conformance suite. `Field`, `FieldKind` and `Value` are `#[non_exhaustive]`; fields are built with `Field::number`, `Field::color`, `Field::toggle`, `Field::choice`, `.with_help` and `.log`. `FieldKind` also has `Toggle` and `Choice`, `Number` has a `curve` (`Linear` or `Log`), and every field has a `help` sentence; the built-in video filters use numbers and colours only. `Values::defaults`, `from_pairs`, `with` and `to_pairs` take anything that is a `Schema` (a filter type or a field list). A `Toggle` is stored in settings as `Bool`, a `Choice` as the option's key (`Text`); a wrong kind or an unknown option is refused, and lenient loading falls back to the default.

`Values` holds one `Value` per field, in field order, always valid for its type. `Values::defaults(ty)` holds every field's default. `Values::from_pairs(ty, pairs: impl IntoIterator<Item = (&str, Value)>) -> Result<Values, ParamError>` starts from the defaults and replaces the given keys; `Values::with(&self, ty, pairs)` does the same from existing values (a patch). Refusals (`ParamError`): `UnknownKey(key)`, `WrongKind(key)` (a colour for a number or the reverse), `OutOfRange(key)` (outside `min..=max`, or not finite). Values never hold a value the type refused, so `process` never validates.

`Values::to_pairs(ty)` gives `(key, Value)` pairs for saving. Colours are written as `#rrggbb` when opaque, else `#rrggbbaa`.

In the scene model a filter's `Settings` map holds numbers as `SettingValue::Float` (an `Int` is read as a number) and colours as `SettingValue::Text` in `#rrggbb` or `#rrggbbaa`. `rbs_sources::filter_values(ty, &Settings) -> Result<Values, ParamError>` converts (any other text or a `Bool` is `WrongKind`) and `rbs_sources::filter_settings(ty, &Values) -> Settings` converts back, widening each number to the shortest decimal that reads back as the same `f32` (as documents write floats), so 0.1 is stored as 0.1. Whether an edit changes anything is decided on `Values`, not on stored settings. Missing keys take their defaults, so a document saved by a build whose type had fewer fields still loads. `rbs_sources::filter_values_lenient(ty, &Settings) -> (Values, Vec<String>)` is for settings read from a document (ADR-0062 decision 8): unknown keys are ignored, numbers clamped into range, wrong kinds and non-finite numbers replaced by the default, and the keys it adjusted are returned so the studio reports `FilterSettingsAdjusted { filter, key }`. Edits from the app and the API always use the strict check, on top of what is on air: the base of a patch, the Filters tab's fields and the API's `settings` rows are the lenient values the node runs, never the raw stored map. Every edit writes the full set (`filter_settings` of the patched `Values`), so the first edit repairs the stored settings, drops keys the type does not have and clears that filter's `FilterSettingsAdjusted`; a patch is refused only for keys it sends. A filter whose type is unknown keeps its stored settings untouched: it can be moved, enabled, disabled and removed, and an edit of its settings is refused.

The trait evolves only by methods with default bodies; `FieldKind` and `Value` are `#[non_exhaustive]`. Identifiers and API values spell `color`; UI text says "colour".

### Shader prelude

`rbs-filters` prepends to every pass:

```wgsl
struct FilterIn { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@group(0) @binding(0) var<uniform> u: array<vec4<f32>, 16>;
@group(1) @binding(0) var src: texture_2d<f32>;
@group(1) @binding(1) var src_sampler: sampler;
// The sample at `uv` in linear light, premultiplied (decoded when the input is
// sRGB-encoded; the node sets `decode` in the last vector of `u`, `u[15].w`).
fn sample_linear(uv: vec2<f32>) -> vec4<f32>;
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32>;
fn linear_to_srgb(c: vec3<f32>) -> vec3<f32>;
```

`u[15]` is reserved for the node: `xy` the source texel size (`1 / source width`, `1 / source height`), `z` unused, `w` 1.0 when the pass samples an sRGB-encoded input, else 0.0. Types fill `u[0]` to `u[14]`. The vertex stage draws one full-target triangle; `uv` is 0..1 over the target. `src_sampler` is the context's linear, clamp-to-edge sampler.

### Filter node (`rbs_filters::FilterNode`)

```rust
impl FilterNode {
    /// A node of `ty` with `values`; `size` is the input size when known (warms at it).
    pub fn new(ty: Arc<dyn FilterType>, values: Values, size: Option<[u32; 2]>)
        -> (FilterNode, ParamSender<Values>, Arc<FilterStats>);
}
pub fn descriptor(ty: &dyn FilterType) -> NodeDescriptor; // kind VideoFilter, in "in", out "out", video
pub struct FilterStats { /* atomics */ }
impl FilterStats {
    pub fn warm_size(&self) -> Option<[u32; 2]>;  // the size its textures are for
    pub fn resizes(&self) -> u64;                  // size changes handled in process
    pub fn frames(&self) -> u64;                   // frames published
}
```

- `prepare`: one render pipeline per pass (target format `CANVAS_FORMAT`, no blending), one uniform buffer per pass (256 bytes) and its bind group (group 0). Group 1 is the context's sampled-texture layout (`GpuContext::sampled_layout`), so pool textures bind with their own `PooledTexture::sampled_bind_group`.
- `warm`: when a size is known (from `new`), acquires and releases two `TextureDesc::canvas(w, h)` outputs and one intermediate per non-final pass at its scale, so `process` reuses them from the pool's free list. Without a known size it acquires nothing. Two outputs suffice: the frame published last tick stays leased in the output slot while the next is drawn, and filter outputs are read only within the render tick (never queued).
- `cool` (leaving the schedule: disabled, removed, or after a failed `warm`): gives back what the node kept for its size, as on a size change (step 2 of `process`): `forget_texture` on the output it published last and `forget` for its spare output and intermediates. So its memory goes at once even when the compositor acquires the same description every tick (a source as large as the canvas).
- `process` (hot path):
  1. `values.update()`; no input frame, or an input whose texture is gone or not sampleable: output nothing, `Ok`.
  2. Input size differs from the size of its textures (or none is known yet): give back the old size's textures (`TexturePool::forget_texture` on the output published last, `TexturePool::forget` for the spare output and each intermediate), store the new size and count it in `resizes`, then go on: step 4 acquires textures of the new size, which the pool creates on that first frame (the one allocation `process` may make, once per size change, as `CompositorNode` does on a pool miss; ADR-0062 decision 5). Never publishes the input or a texture of another size, except colour correction whose uniforms are the identity grade on an input that is already linear `Rgba16Float`: that frame is published and the pass does not run (an sRGB-encoded input still runs, so it is decoded).
  2a. The input frame (texture id and time), the values, the size and the decode flag are those of the frame published last: the output slot still holds that frame (video slots keep their frame), so `touch` each target description and return `Ok` without recording anything.
  3. Values or size or decode flag changed since the last write: `uniforms` into a fixed array, then one `write_buffer` per pass.
  4. Acquire the output (and intermediates), record each pass (one draw of three vertices), submit, publish the output with the input's timestamp, `PixelFormat::Rgba16Float`, `ColorSpace::LINEAR_BT709`, release the textures to the pool (the frame's lease keeps the output alive, as the compositor's canvas).
  It does not block, lock or read back. At a steady size it makes no allocation of its own; the wgpu calls it shares with the compositor are checked as `alloc_per_frame` does (the count per frame is bounded and does not grow). A failing `acquire` (pool full, size above the device limit) publishes nothing and returns `NodeError::Backend`, an ordinary failure with restart and back-off (ADR-0024). `release` drops the pipelines and buffers.
- **Freeing memory.** `TexturePool::trim_idle(idle_ticks)` (rbs-gpu), called by `GpuRuntime::end_tick` once per tick with `POOL_IDLE_TICKS` (120), advances the pool's own clock and drops the free textures of each description nobody acquired or touched in the last `idle_ticks` calls; descriptions acquired every tick, or touched by a filter whose input is unchanged, are never dropped. A full pool evicts the least recently used free textures before refusing (`gpu-compositor.md`, invariant 9). Dropping textures on the render thread is the P6 exception of ADR-0062 decision 5. A source whose first frame comes more than `POOL_IDLE_TICKS` after `warm` allocates once on that frame (accepted). So the textures of a removed or disabled filter, or of a size no input has any more, are freed within about two seconds at 60 fps, on the render thread (P13).

### Host service: pointer (ADR-0165 decision 3)

A filter type may declare that it needs the pointer. It then gets, every render tick while it is Active, a read-only view of where the pointer is on its input picture and of the recent clicks, and it draws live effects (click rings, a halo) from a small per-frame effect buffer. The service is the same for built-in and plugin types (rule 19): the node decides from `needs()`, never from a type id.

```rust
pub struct Needs(u8);   // Needs::NONE, Needs::POINTER; contains(other)
pub const MAX_EFFECTS: usize = 16;
pub const MAX_CLICKS: usize = 16;

pub trait FilterType {
    // ...the methods above...
    /// Host services the type uses. Default `Needs::NONE`.
    fn needs(&self) -> Needs { Needs::NONE }
    /// Pointer types: the live effects of this tick into `out` (at most MAX_EFFECTS;
    /// pushes past that are refused). Pure: no I/O, no allocation; render thread, every
    /// tick while Active. Default: none.
    fn effects(&self, values: &Values, view: &PointerView<'_>, out: &mut Effects) {}
    /// `effects` for a type that keeps motion between ticks (ADR-0202 decision 4a):
    /// `state` is owned by the node, zeroed in `prepare` and `cool`, and kept across an
    /// input size change (the type clamps to the new size). Default: calls `effects`.
    fn effects_with_state(&self, values: &Values, view: &PointerView<'_>,
                          state: &mut EffectState, out: &mut Effects) {}
    /// The type moves or scales the picture's pixels (Pointer zoom); pointer types that
    /// draw go before it (rule 6). Default false.
    fn moves_pixels(&self) -> bool { false }
}
pub type EffectState = [f32; 16];

pub struct PointerView<'a> {
    pub now: Timestamp,              // the tick's time (animations age on it)
    pub frame_time: Timestamp,       // the input frame's timestamp
    pub size: [u32; 2],              // the input picture's size in pixels
    pub pointer: Option<[f32; 2]>,   // picture pixels at frame_time; None when unknown,
                                     // outside the picture or over a covering window
    pub nearest: Option<[f32; 2]>,   // like `pointer`, but the nearest picture-edge point
                                     // while outside; None when unknown or covered
    pub visible: [f32; 4],           // [x, y, w, h]: the source's region (ADR-0103) with
                                     // the program item's crop, else the whole picture; `nearest` is held onto it (ADR-0202)
    pub clicks: &'a [Click],         // button-downs over the picture, oldest first
    pub dt: f32,                     // seconds since this node's previous tick, clamped
                                     // to 0..0.1; 0 on the first tick (ADR-0202)
}
// `#[non_exhaustive]`: built with `PointerView::new(..)`, `.with_dt(dt)`, `.with_nearest(..)` and `.with_visible(..)` (`new` sets `nearest` to `pointer` and `visible` to the whole picture).
pub struct Click { pub time: Timestamp, pub at: [f32; 2], pub button: Button }   // rbs_input::Button
/// Two `vec4<f32>` per effect; the type decides what they mean.
pub struct Effect(pub [[f32; 4]; 2]);
pub struct Effects;   // push(Effect) -> bool, len, is_empty, clear

/// What the host lends a pointer type's node: the shared input monitor and the source's
/// mapping cell (capture-port "Picture mapping" rule 6).
pub struct PointerFeed { pub monitor: InputMonitor, pub cell: MappingCell }
impl FilterNode { pub fn with_pointer(self, feed: PointerFeed) -> Self; }
```

Prelude, for pointer types only, after the bindings above:

```wgsl
// rbs_fx[0].x: the number of live effects; effect i is rbs_fx[1 + 2i] and rbs_fx[2 + 2i].
@group(2) @binding(0) var<uniform> rbs_fx: array<vec4<f32>, 33>;
fn effect_count() -> u32;
fn effect(i: u32, half: u32) -> vec4<f32>;
```

Rules:

1. **Lifecycle (P13, ADR-0165 decision 2).** `prepare` (control thread) subscribes to the feed's monitor for `EventMask::POINTER | BUTTONS` (never keys: the mask comes from `needs()`, not from the type) and creates the effect buffer (528 bytes) and its bind group; `release` drops the subscription and the buffer. A node without a feed, or whose subscription fails (`Unsupported`, `Busy`, a backend error), has no input and shows no effects; the failure is counted in `FilterStats::pointer_faults` and the node runs on (pass-through). Installed and Standby nodes hold nothing. The host turns the source's mapping switch on while any pointer filter of the source is scheduled (`rbs_record::Studio`, below).
2. **Per tick (hot path).** The node reads the mapping cell (a `None` read keeps the last mapping, capture-port rule 6), drains the subscription's events (button-downs only; at most `EVENT_RING` a tick), keeps the newest `MAX_CLICKS` that fall inside the picture in a fixed ring, converted to picture pixels with the mapping (`Cover::Covered` drops them: the window rule of ADR-0165 decision 6), looks up the pointer at the frame's time (`InputReader::pointer_at`; the newest sample, `latest_pointer`, when the frame is more than `STILL` = 50 ms older than the tick, since a still screen sends no frames, or when the history no longer holds that time), and calls `effects`. Events that arrive before the first mapping are dropped, not kept for a later one. No allocation, lock or wait.
3. **Idle: pass-through.** With no live effect the node publishes its input itself (`VideoFrame::share`, a new generation as its sequence), with no pass and no buffer write, and `touch`es its target descriptions so `trim_idle` keeps them. The published format is then the input's (for a capture frame `Bgra8` sRGB); a 4:2:0 input goes out as its decoded RGB frame (`YuvToRgb`, cached by frame, so no second decode). This is the named exception to items 4 and 6 below (conformance checks 4 and 6) for types that declare `Needs::POINTER`. An unchanged input while idle is not published again (as step 2a).
4. **Drawing.** With at least one live effect the node writes the effect buffer (one `write_buffer` per drawn frame, the second exception, still bounded by check 7) and draws its passes as any filter does, so a ring animates on a still screen. The output is linear `Rgba16Float`. Downstream nodes follow the format switch (the compositor reads the frame's transfer every frame). **Unchanged effects keep the output (ADR-0202 decision 4b):** inside the drawing branch the node skips the `write_buffer` and the pass when the values did not change, the input frame is the one last published, and the packed effect bytes equal `last_drawn` (528 bytes in the node's pointer state, set only after a successful publish, cleared in `prepare`, `cool`, on a size change and on a failed publish). Click rings still animate on a still screen, because their bytes change every tick; Pointer halo and a settled Pointer zoom on a still pointer reach zero passes.
5. **The last frame.** After the last effect dies the node publishes the input once more (rule 3), so the final ring never stays on a still screen; if that publish fails it is tried again next tick.
6. **Order (ADR-0165 decision 3, ADR-0202 decision 4c).** The host keeps a source's chain in three parts, decided from declared properties and never from a type id: pointer types that draw (`needs()` has `Needs::POINTER`, `moves_pixels()` false), then at most one pointer type that moves pixels (`moves_pixels()` true: Pointer zoom), then every other filter. `filter.add` of a drawing pointer type goes after the last drawing one (before the zoom), of the zoom after the drawing ones; the add and the move are one undo step, and an add of any other type stays at the end and moves nothing. `filter.add` of a second pixel-moving pointer type is refused with "A source can have one Pointer zoom." (the type's name). `filter.move` keeps each filter inside its part: a drawing pointer filter at most at the number of other drawing ones, the zoom exactly after them, another filter at least after the pointer parts; a move that would only cross a line is refused with "Pointer filters stay before the other filters.", "Pointer zoom stays after the other pointer filters." or "This filter stays after the pointer filters.". A filter paste puts each pasted filter in its part, and a second pixel-moving one is dropped. A stored chain is run as stored.
7. **Privacy.** The view holds positions and buttons only; the node never logs them (ADR-0158) and nothing of it leaves the render thread.

### Registry (ADR-0162 step 1)

Every filter type is registered in a `rbs_filters::FilterRegistry` and found by its type id; no code outside the registry keeps a list of the built-in types.

- `FilterRegistry::with_builtins()` holds the types below, in the order the UI lists them; `register(Arc<dyn FilterType>)` adds a type after them and refuses a taken id (`RegisterError::Duplicate`) or a type that breaks the checks a registry can make without a GPU (`RegisterError::Invalid`: the field checks of `rbs_params::check_fields` with at most `MAX_FIELDS`, 1 to `MAX_PASSES` passes, the first sampling `Input`, the last targeting `Full`). The conformance suite checks the rest by running the type.
- `find(id) -> Option<&dyn FilterType>`, `get(id) -> Option<&Arc<dyn FilterType>>` (what a `FilterNode` holds), `types()` (every type, in order) and `offered(serves: Needs)` (below).
- The session has one registry. The composition root builds it at start-up (`rbs-app`: the built-ins plus background removal from `rbs-filters-segment`, ADR-0179) and hands it to `rbs_filters::install`; `rbs_filters::registry()` returns it for the rest of the process, or the built-ins when nothing was installed before the first read (tools, tests). A second `install`, or one after the first read, hands the registry back unchanged. The registry is never changed after start-up, so a borrow from it lives for the session (the studio host keeps `&'static dyn FilterType`).
- `FilterType::name`, `fields` and `passes` return data borrowed from the type, so a type read at run time (a plugin's manifest) owns its strings and shaders without leaking. `FilterNode::process` calls `passes()` every frame exactly as before: a borrow, no refcount and no allocation.
- `rbs_sources::SourceTypes::node_types` reads the registry on every rebuild, so a registered type is never lost.
- One registry per process, fixed at start-up: a type added later (a plugin installed while RBS runs) is used after a restart. Registration does not yet refuse the reserved `org.rbs.*` prefix or an id taken in the audio registry; the plugin host (ADR-0162 step 3) must refuse both for third-party types.

### Built-in types

| Type id | Name | Fields (key: range, default) | Passes |
| --- | --- | --- | --- |
| `org.rbs.filter.color-correction` | Colour correction | `brightness` −1..1, 0; `contrast` −1..1, 0; `saturation` 0..3, 1; `gamma` 0.1..4, 1; `hue` −180..180 °, 0 | 1 |
| `org.rbs.filter.chroma-key` | Chroma key | `key_color` color, `#00ff00`; `similarity` 0..1, 0.4; `smoothness` 0..1, 0.08; `spill` 0..1, 0.1 | 1 |
| `org.rbs.filter.blur` | Blur | `radius` 0..64 px, 8 | 4: decode once at the working size (half; a quarter from radius 40), horizontal and vertical there (taps paired), bilinear upsample to full size |
| `org.rbs.filter.sharpen` | Sharpen | `amount` 0..2, 0.3 | 1 |

Pointer types (`rbs_filters::pointer_types`, "Host service: pointer"; ADR-0165 decision 3). They are registered after the four above. Every list that offers filter types to a user (the app's Add filter, `filter.types`) offers only the types whose `needs()` the host serves: `rbs_filters::registry().offered(serves: Needs)` yields the registered types with `serves.contains(ty.needs())`, and `SourceTypes::serves()` is `Needs::POINTER` when an input monitor is set whose backend has `input.pointer` and `input.buttons`, else `Needs::NONE`, plus what the composition root added with `SourceTypes::add_serves` (the app adds `Needs::PERSON_MASK` when `rbs_filters_segment::available()`, ADR-0179 decision 7). The app's Add filter and `filter.types` both read this one value, so they list the same types. So the lists never offer a filter that cannot draw; a collection that already holds one, or a `filter.add` or look that names one, is accepted and bound as usual, and the filter passes its input through. `filter.add` (and the app's Add filter, which sends it) refuses a pointer type on a source that does not publish a picture mapping (`SourceTypes::publishes_mapping(type_id)`: a capture type one of whose adapters declares `capture.mapping` for its target kind), with "<name> needs a Screen capture or Window capture that can follow the pointer."; a paste or a stored collection is not checked, and the filter then passes its input through. Open until the platform input adapters land: the app's Add filter menu lists the served types for every picture source, and the refusal is what a user sees on the others.

| Type id | Name | Fields (key: range, default) | Passes |
| --- | --- | --- | --- |
| `org.rbs.filter.click-rings` | Click rings | `left_color` color, `#ffc400`; `right_color` color, `#00a0ff`; `middle_color` color (middle, back and forward buttons), `#be5aff`; `width` 1..16 px, 4 (ring size: line width); `radius` 4..200 px, 36 (how far it grows); `duration` 0.1..3 s, 0.6; `buttons` choice `all` / `left_right` / `left`, `all` | 1 |
| `org.rbs.filter.pointer-zoom` | Pointer zoom | `zoomed` live toggle, off; `zoom` 1.25..4 ×, 2; `follow_time` 0.05..2 s, 0.35; `dead_zone` 0..80 %, 30; `zoom_time` 0..2 s, 0.4 | 1 |
| `org.rbs.filter.pointer-halo` | Pointer halo | `size` 8..200 px, 40 (radius); `color` color, `#ffdc0060`; `spotlight` toggle, off; `dim` 0..1, 0.5; `spot_radius` 20..600 px, 160; `style` choice `halo` / `laser` (Look), `halo` | 1 |

- **Click rings**: one effect per live click, newest 16. A click starts when its time is at or before the input frame's, or when the frame is more than `STILL` (50 ms) older than the tick (ADR-0165, "Time"); clicks with a time after the tick wait. At age `t` (0..1 of `duration`; age is counted from the click's time, so a ring that starts with a late frame is already a little grown) the ring's radius is `radius * (1 - (1 - t)^2)`, at least half the line width, and its alpha is the colour's alpha times `1 - t`; at `t >= 1` it is gone. The ring is an antialiased line `width` px wide, composited over the input (premultiplied "over").
- **Pointer zoom** (ADR-0202): zooms in on the picture and the view glides after the pointer. Motion in picture pixels, pure maths in `ZoomMotion::step` on the render thread with the step `dt`: a progress `p` moves towards 1 while `zoomed` is on and towards 0 while it is off at `dt / zoom_time` per tick (at once for 0), and is set exactly at its ends; `s = 1 + (zoom - 1) * smoothstep(p)` (exactly `zoom` at `p` = 1). The view is the picture divided by `s` around the centre `c`; when `p` leaves 0, `c` and the target `t` are set to the pointer (the picture's centre when unknown). The free area is a box of `dead_zone` of the view around `t`; `t` moves only as far as needed to bring the pointer back to the box edge, and is clamped to the centres whose view lies inside the picture. `c` follows `t` with a critically damped spring, `ω = 1 / follow_time`, in the exact closed form; under 1/64 px and 1/64 px/s it snaps to `t`, so a still pointer ends in bytes that no longer change (rule 4). Without a pointer view the state stays. While `s` is 1 no effect is pushed and the node passes its input through. One effect: `[x, y, w, h]` of the view in input pixels and the scale; the one pass samples it with Catmull-Rom (nine bilinear taps), each pixel clamped to 0..alpha (premultiplied) after the filter. Whatever is drawn before it (the captured cursor, rings, halo) is zoomed with it. `zoomed` is a live toggle (`Field::toggle(..).live()`): its value is stored in `rbs_scene::Filter::live`, not in the settings, is no undo step, and is changed with `filter.flip_live` (a key press, `shortcuts.md`). The filter's panel shows "Stays sharp up to N× here." under Zoom, N the source's picture size over the largest size the source is drawn at in the current scene, computed on the control thread when the panel opens or the item changes.
- **Pointer halo**: one effect while the view has a pointer, none otherwise (the node then passes the input through). A disc of radius `size` in `color` (alpha included), antialiased over 2 px, composited over the input. With `spotlight` on, the picture outside `spot_radius` is multiplied by `1 - dim`, with a 4 px soft edge. With `style` `laser` (owner, 2026-11-22: the cursor looks like a laser pointer in the recording and the stream, the user's own cursor is unchanged) the disc is a red dot of radius `max(size / 6, 2)` px with a white-hot centre and a soft red glow to three times that radius, and `color` is not used; the same one effect, one pass. Hiding the captured cursor is the source's own **Show the cursor** setting (`cursor`, every capture adapter declares `capture.cursor`), which the Look help names. The filter's settings also show that source setting as a **Show the cursor** switch after its own fields, on a screen or window capture (owner, 2026-11-22): the same stored value, changed through `source.set_settings` (one undo step), so the filter itself still does not change its source and no filter value or contract is added. A short fading trail would need the pointer history in `PointerView` (a host-service change with its own review) and is not built.

Maths, on un-premultiplied colour `c` (alpha `a`), premultiplied again at the end:

- **Colour correction**, in sRGB-encoded values `e = linear_to_srgb(c)`: `e = (e - 0.5) * (1 + contrast) + 0.5 + brightness` (contrast below 0 flattens, at −1 grey), saturation mixes with the Rec. 709 luma (`luma + (e - luma) * saturation`), hue rotates around the grey axis by `hue` degrees, gamma: `e = pow(max(e, 0), 1 / gamma)`; clamped to 0..1 and decoded. The defaults give the input back (within 1/1000 per channel).
- **Chroma key**, in sRGB-encoded values: distance `d` between the pixel's and the key's chroma (BT.709 Cb, Cr). Alpha is multiplied by `smoothstep(similarity, similarity + smoothness, d)` (`smoothness` is floored at 0.0001, because `smoothstep` with equal edges is undefined in WGSL; at 0 the edge is hard). Spill: the key's dominant channel is limited towards the average of the other two by `spill` times how close the pixel is to the key. A pixel of exactly the key colour becomes transparent at `similarity > 0`.
- **Blur**: Gaussian with `sigma = radius / 2` source pixels, run at a working size: half below radius 40, a quarter from 40 (`BLUR_QUARTER_FROM`, [ADR-0256](../adr/0256-blur-decodes-once-and-works-at-quarter-size-for-large-radii.md)). Pass 1 samples the input once per working-size texel and decodes it to linear light: at half size one bilinear fetch (the 2x2 input pixels under the texel), at quarter size four fetches one input pixel off its centre (the 4x4 under it). So an sRGB input is decoded once per fetch here, not once per tap. Passes 2 and 3 run along x and then y on pass 1's texels, with the taps merged in pairs (`2j-1`, `2j`) into one bilinear fetch at the offset that splits the pair in its weights' ratio: exact up to bilinear filter precision, because the fetches land on a texture of the taps' own spacing. Pass 4 is the bilinear upsample to full size (the normalise shader). At half size sigma is `radius / 4` texels (at most 30 taps on each side); at quarter size `sqrt((radius / 2)^2 - 3) / 4` texels (at most 24), which gives back the extra spread of the 4x4 averaging and the coarser upsample so the look is continuous at 40; neither is cut by the 31-tap limit (`MAX_BLUR_TAPS`). Taps beyond the picture repeat the working-size edge texel. Work per 1080p frame: radius 8, 9.8 million fetches and 0.52 million decodes (ADR-0224: 12.4 and 6.7 million); radius 64, 9.1 and 0.52 million (51.8 and 32.7 million, with a cut kernel). The node holds three intermediates at the working size: about 12.4 MB at 1080p at half size (ADR-0224: two, 8.3 MB), 3.1 MB at quarter size (perf audit R-14, ADR-0224, ADR-0256). A changed working size (same input size) gives back only the intermediates that changed; the outputs stay. `radius` 0 uses one tap per pass; the half-size intermediate still softens the picture by about one source pixel, so the smallest blur is not the identity (remove the filter or turn it off for none). Weights are normalised to 1; premultiplied colours are blurred, so transparent edges do not darken. Golden tests: `blur_spreads_the_same_along_x_and_y` (a square dot spreads the same both ways), `blur_looks_the_same_as_the_reference_blur` (the ADR-0224 blur, kept as a test-only type, against this one on an 8-bit sRGB picture: within 0.4 % at half size; at radius 40 within 1.5 % at 96x64 and 100x60 and 3 % at 102x62, where the quarter-size texels are 3.9 input pixels apart), `blur_switching_working_size_keeps_the_output_and_its_memory`.
- **Sharpen**: `c + amount * (4c - n - s - e - w)` on the four neighbours one source pixel away, clamped to 0..1 per channel and to `a`.

### Binding and the studio

- `rbs_sources::SourceTypes::node_types` installs `descriptor(ty)` for every registered type; the binder then binds filters as the scene model spec says.
- `SceneCollection::set_filter_settings(source, filter, settings) -> Result<Undo, SceneError>` replaces a filter's settings (one undo step; `UnknownSource`, `UnknownFilter`, `InvalidSetting` for a non-finite float). The model stores what it is given; callers validate with `filter_values` first.
- The binder keeps each bound filter's settings and reports `BindReport::changed_filters: Vec<(FilterId, NodeId)>` for a kept node whose filter's settings changed.
- `rbs_record::Studio` makes a `FilterNode` (render partition) for every scheduled filter node without an instance, with the source's picture size when it knows it (every filter of the chain gets it); keeps its `ParamSender<Values>`; sends values on `changed_filters`; takes instances back when retired; and `Studio::preview_filter(filter, values) -> bool` sends values to a running filter without changing the collection (slider drags); `Studio::restore_filter(filter) -> bool` sends the collection's values again (a cancelled drag); `Studio::filter_stats(filter)` gives a running instance's `FilterStats`. Values come from `filter_values_lenient`; its adjustments are listed in `Studio::filter_problems()`.
- **Turned on (ADR-0199).** A type built as a custom node (`rbs_filters::CustomNode`, `#[non_exhaustive]`, made with `CustomNode::new(node, values, stats)`) may add `with_turned_on(flag)`, an `Arc<AtomicBool>` the studio keeps with the instance. The studio sets it on each filter in `BindReport::turned_on_filters` just before the reconcile's apply and clears every flag right after that apply returns, `Ok` or `Err` (`Studio::send_marked`); the node reads it first thing in `prepare`. Both sides run on the control thread, so the flag needs no parameter channel (ADR-0023). Background removal uses it to keep its input until the first mask (person mask port spec, rule 3).
- For a filter type with `Needs::POINTER`, when `SourceTypes::input()` is set, the instance is `FilterNode::with_pointer(PointerFeed { monitor, cell })` with the cell of the filter's source entry (`SourceMapping`, ADR-0165 decision 5); without a monitor it is made without a feed (pass-through). After each reconcile the studio sets every source entry's `SourceMapping::switch` to "a scheduled filter of this source was lent the pointer" (so without a monitor it stays off, P13; control thread; `MappingSwitch::set` does nothing when the state is unchanged).

### Where the user edits filters

The Filters tab of the Properties panel (ADR-0062 decision 9; `ui-design-system.md`, Properties). The control API's `filter.*` methods (`control-api.md`, protocol 1.8).

### Background removal (`rbs-filters-segment`, ADR-0179)

`org.rbs.filter.background-removal` is a video filter whose node, `BackgroundRemovalNode`, lives in the engine crate `rbs-filters-segment` (it needs the port `rbs-segment`, which `rbs-filters` must not depend on). Its settings schema is Threshold, Edge softness, Edge shift, Quality, Picture and mask, Background (a dropdown), Blur strength (shown for Blur) and Background colour (shown for Colour) (`rbs_filters_segment::fields()`); *method* and *quality* are not settings values: they choose the session (`SessionRequest`) the node's factory opens, so changing them builds a new node on the control thread. Contract of the node:

- **Session lifecycle (P13).** The node is built with a `SessionFactory` and the session's small picture size. `warm` (control thread) opens the session and calls its `warm`; `cool` and `release` close it. A disabled filter is out of the schedule, so it holds no model, no worker and no texture. `process` never opens or drops a session.
- **Small picture, the named readback exception (ADR-0179 decision 3).** On a new input picture, when one of `RING` (3) staging buffers is idle, the node draws the input at the session's small size (sRGB, straight, opaque, BGRA in memory), copies it into the staging buffer and maps it without waiting. A finished readback becomes a `PixelFormat::Bgra8` system frame lent to `submit`; older finished readbacks are dropped; a full ring skips the picture (counted `ring_full`); a busy session drops it (`dropped_busy`). The full-size picture never leaves the GPU; the readback is the only one and is at most about 0.3 MB.
- **Matte.** The newest matte of `latest` is uploaded to a one-channel texture of the matte's own size, made once per session and level. A GPU matte is released unused and counted `bad_mattes` (not read yet).
- **Matte edge.** The matte is smaller than the picture. A fast guided filter (He and Sun, 2015; colour guide) refines it at the matte's size in three small passes each time a picture is drawn: the picture drawn down to the matte's size (the guide, sRGB-encoded, straight colour), a per-texel linear model `matte = dot(a, guide) + b` over a 5x5 window with regulariser 0.01, and that model averaged over the same window (two `Rgba16Float` textures of the matte's size, taken from the pool for the draw). The composite pass samples the model bilinearly and applies it to the pixel's own colour, so the edge follows the picture's own edges instead of showing the matte's blocks: one picture read and one model read per full-size pixel. It replaced a 3x3 joint bilateral upsample (nine picture reads with an sRGB decode and nine matte reads per pixel) on 2026-12-15; the owner approved the look from before/after shots on his clips. SC-PC (RTX 4090, 1080p, 200 ticks that each redraw the composite): main 0.171 ms mean per tick, guided 0.194 ms: the three extra passes cost about 0.02 ms on that GPU, where the old pass was not limited by its texel reads; the gain is the edge, not speed.
- **Background.** The `background` setting chooses what shows where the person is not: *Transparent* (default, the layer below shows), *Blur* (the room, blurred) or *Colour* (`background_colour`). Blur is drawn in three small passes at 1/8 size (an 8x8 average weighted by how much of each pixel is background, so the person's colours do not bleed into the blur, then a 17-tap Gaussian along x and along y; sigma is half the radius) that the composite pass reads with a bilinear sampler, so it is smooth; it needs no extra session. The two small textures are taken from the pool for one draw. It draws from the picture being drawn (the one the matte was made from, so nothing ghosts); its radius follows `blur` (0.5 to 8 percent of the picture height). One session serves all three, which is why they are one filter's setting and not separate filters (a second filter would need a second session and a second readback).
- **Schema hints (additive, `rbs-params` `Field`).** `as_dropdown()` shows a choice as a dropdown even with three options or fewer; `shown_when(key, option)` shows the field only while the choice field `key` holds that option (hidden fields keep their values). Both need an independent review before this branch merges (public settings contract).
- **Picture and mask (ADR-0183).** *Exact* (default) draws a matte on the picture it was made from: the node keeps leases on its last four input pictures, finds the one whose timestamp equals the matte's, and publishes it with that timestamp (the picture is late by the mask's time; the output rate is the matte rate). *Fast* draws the newest picture with the newest matte. The kept pictures are the source's own, so a 4:2:0 camera picture (the Mac camera delivers NV12) is decoded to RGB again when its matte arrives; the shared decode texture holds one picture. The setting is `sync`. The filter has no smoothing setting: blending the matte before it brings the trail back.
- **Composite.** One pass: the input times `smoothstep(low, high, matte)`, the matte sampled bilinearly, `low` and `high` from Threshold, Edge softness and Edge shift. Output: linear light, premultiplied, `Rgba16Float`, the input's timestamp.
- **Nothing before the first matte.** Until a matte exists the node publishes nothing (ADR-0053 decision 6); the unfiltered picture is never shown. A session that fails in `latest` publishes nothing and returns `NodeError::Backend`, which the graph's restart and back-off handle (ADR-0024).
- **Size changes (person-mask-port rule 5).** The small size is fixed, so a size change keeps the session and the matte while the aspect ratio stays within 2 percent: the picture is drawn at the new size at once with the matte it has. A larger aspect change calls `reset`, drops the matte and publishes nothing until a new matte arrives; the host then builds a new node for the new aspect (control thread; not wired yet).
- **Not built yet:** pairing the matte to the frame by timestamp and the stale-matte limits (person-mask-port rule 3: "mask late", nothing after 1 s), GPU mattes, replace or blur backgrounds, the studio binder, the Filters panel and the glossary term. Until those are done the node is reachable only from tests.

## Errors and failure behaviour

- Invalid values: refused with `ParamError` before any model edit; the app says so in plain words in the error bar, the API answers `invalid_params`.
- Unknown filter type in a collection: binder problem `UnknownFilterType`; the source is drawn without that filter; the app lists the problem.
- `prepare` failing (shader rejected by the driver): the node stays out of the schedule and is restarted with back-off; the layer is not drawn (P7) rather than drawn unfiltered.
- Input resized: the frame of the new size is filtered and drawn; the textures for it are created on that frame and the old size's are given back at once, so a window resized every frame holds one size's textures plus at most one frame still being read.
- Settings for a filter whose type is unknown: `filter.set_settings` answers `invalid_params`; the Filters tab offers only Remove.

## Performance requirements

- At a steady size, the allocations per frame are bounded and do not grow (allocation-counting test, as `rbs-gpu`'s `alloc_per_frame`); a size change allocates on that frame only.
- `TexturePool::trim_idle` adds one pass over the retired list and one comparison per description per tick; the compositor benchmark is run before and after. The benchmark also measures a tick that creates the textures of a new size and a tick that drops them.
- An unchanged input costs no pass: one `touch` per target.
- `benches/filters.rs` in `rbs-filters`: each registered built-in type at 1920x1080 on `Rgba16Float` input, `record_submit` (CPU time to record and submit) and `frame` (submit and wait). Numbers go in the PR; regressions follow the performance budgets spec.
- A source without filters, and a disabled filter, cost nothing per frame (binder test: no node in the plan).

## Conformance tests

Pointer types (`Needs::POINTER`) also pass `tests/pointer.rs` in `rbs-filters`, with a scripted input backend and a mapping cell: idle pass-through and its format, a click drawing a ring in `Rgba16Float`, animation on a still input, the one pass-through frame after the last effect, a covered or outside click dropped, the subscription opened in `prepare` and closed in `release`, and no allocation per tick while idle or drawing.


`rbs_filters::conformance::check_type(&dyn FilterType)` (pure, no GPU) and `check_on_gpu(&dyn FilterType, &GpuContext)` (needs an adapter; software Vulkan in CI):

1. Schema invariants of "Filter types" above, and every pass compiled with the prelude through naga (`wgpu::naga`), without a GPU.
2. `Values::from_pairs` refuses unknown keys, wrong kinds, out-of-range and non-finite numbers, and fills defaults; `to_pairs` round-trips.
3. `uniforms` gives finite numbers for the defaults, every field at its `min` and at its `max`.
4. Output size equals input size; output is `Rgba16Float`, linear, timestamped like the input, with a new generation as its sequence (item 12). A type with `Needs::POINTER` and no live effect publishes its input instead ("Host service: pointer" rule 3).
5. A fully transparent input stays fully transparent (no colour where alpha is 0).
6. The input is never published, except by a pointer type with no live effect (rule 3 of the host service) and colour correction at the identity uniforms, which publishes its linear `Rgba16Float` input: on a size change the node publishes a frame of the new size at once and counts the resize.
7. Allocations per frame at a steady size are bounded and do not grow (counting allocator, own test binary).
8. An sRGB-encoded input (`Rgba8UnormSrgb` content in an `Rgba8Unorm` texture tagged sRGB) is decoded; a partly transparent input keeps its alpha where the type does not change it.
9. Odd input sizes (7x3) give an output of that size (half-size intermediates round up).
10. A chain of two filters: both publish at the input's size, also after a size change, with no frame missing.
11. Memory: after a filter is disabled, `TexturePool::allocated` drops by its textures within a few ticks, also while another node acquires the same description every tick; during a 120-frame resize sweep (a new size every frame) under a chain of two filters, it stays within the steady set plus 4 textures and no frame fails.
12. An unchanged input (same frame, same values) is not filtered again and the output stays; new values filter it again, and that frame's `(timestamp, sequence)` key differs from the one before (ADR-0117 decision 4: every render takes its sequence from `rbs_core::media::next_generation()`, so a still input's new picture is seen though its timestamp stays). A type with `Needs::POINTER` checked without a feed is idle ("Host service: pointer" rule 3): new values change nothing it publishes, so the second half of this check does not apply; `tests/pointer.rs` checks its drawing path.

Outside this crate: the scene model tests `set_filter_settings` (undo, `UnknownFilter`) and that `set_source_volume` / `set_source_muted` keep `sync_offset_ms`; the binder tests `changed_filters` and that a disabled-then-enabled filter keeps its settings and node; the user-data tests a format 3 document loading as format 4 and the offset round trip; `rbs-sources` tests `filter_values_lenient`; `rbs-api` tests the 1.8 methods, the `filter.set_settings` patch semantics (on the lenient values; a stored out-of-range key does not refuse a patch of another key; the full set is written), `invalid_params` for settings of an unknown type and that a 1.7 client sees `method_not_found` for them; `rbs-app` tests that a cancelled drag restores the model's values.

Per type (golden values read back in tests only): colour correction with defaults is the identity within 4/1000 and brightness +0.1 adds 0.1 to the sRGB-encoded value; an sRGB-encoded input is decoded; chroma key makes a pure key-coloured input transparent and keeps a far colour opaque; blur keeps a uniform colour and spreads a single bright pixel; sharpen with amount 0 is the identity.

## Open questions

- Fusing adjacent per-pixel filters into one pass (ADR-0053 decision 8): decided on numbers from `benches/filters.rs`.
- A before/after toggle in the Filters tab: needs the source's unfiltered picture in the preview, a second layer or a bypass flag; later.
