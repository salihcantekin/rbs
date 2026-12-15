# ADR-0257: Area mean for a non-integer output downscale

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Supersedes: [ADR-0102](0102-output-size-distinct-from-canvas.md) in part: decision 5's table row "Any other downscale | Existing bilinear in linear light, unchanged | `fs_luma_scaled`, `fs_chroma_scaled`", and the alternative "Non-integer downscale keeps bilinear". The rest of ADR-0102 (when a converter scales, the box and Catmull-Rom rows, the fit, chroma siting, one kernel per converter, no Lanczos entry point) is unchanged

## Context

A recording, stream or virtual camera whose output size differs from the canvas scales once from the linear `Rgba16Float` canvas inside the luma and chroma passes of `YuvConverter` (`crates/rbs-gpu/src/yuv.rs`, `shaders/yuv.wgsl`; [conversion spec](../specs/gpu-compositor/conversion-and-transfer.md)). ADR-0102 gave integer downscales a box and upscales Catmull-Rom, and left every other downscale on one bilinear sample per output pixel. The commonest stream setup is that case: a 1080p canvas streamed at 720p (ratio 3/2), and 1440p to 1080p (4/3).

One bilinear tap per output pixel at a ratio above 1 reads only the two nearest texels on each axis and skips the rest. At 3/2 a one-texel line keeps 3/4 of its light in some positions and 1/2 in others (at 4.5 some lines vanish), so thin text strokes come out uneven and fine detail shimmers as the scene moves. The 12-15 filter review ([report](https://claude.ai/artifact/DngGN66n417Ym46Vj7ShJ7)) flagged it. There is no user scale-filter setting today and none is needed: the kernel is chosen from the sizes (ADR-0102 decision 5).

A first version used the Keys cubic widened by the ratio (36 loads per luma pixel at 3/2). Measured on the Mac (M4 Pro, criterion, one conversion plus submit and wait per sample): 1080p to 720p went from 0.21 ms to 1.00 ms, 1440p to 1080p 1.85 ms, 4K to 1440p 3.49 ms per frame. That is too much of a 16.7 ms frame. The same reference math shows the exact-area mean gives the same even line light and almost the same edge contrast (mean edge step 0.778 against the cubic's 0.781 at 3/2) at a sixth of the loads.

Forces: ADR-0102 decision 3 (one pass, no intermediate scaled canvas), the colour-mode rule (no per-frame branch on an unused kernel), P13 (an equal size still does not sample), and the hot-path rule (P15: numbers and the owner's sign-off).

## Decision

1. **Kernel.** The "any other scale" row of ADR-0102 decision 5 must use the area mean in linear light: canvas texel `k` spans `[k, k + 1)` on each axis, the output pixel's footprint is `[a, b)` in canvas texels (`b - a` is the ratio), and each texel's weight is its overlap with the footprint divided by the footprint, with taps clamped to the canvas edge. Black outside the fitted picture, then the colour mode's curve and matrix, as on the other scaled rows. At an integer ratio this equals the box row. `ScaleKernel::Bilinear` is renamed `ScaleKernel::Area`.
2. **Entry points.** `fs_luma_area` / `fs_chroma_area`, with `_open_area` and `_srgb_area` for the other colour modes. The bilinear scaled entry points (`fs_luma_scaled` and the `_open`, `_srgb` pairs) are removed. One pair per converter, as before. Exact `textureLoad`, not hardware bilinear fetches, so the result matches the reference to the code.
3. **One pass, no stored middle.** The kernel runs inside the existing luma and chroma passes. The chroma pass must keep ADR-0102's siting (the mean, in the coded domain, of the four luma-pixel values of its 2×2 block) and must load each canvas texel under the block once (the four footprints tile the block).
4. **Cost.** At most `(ceil(r) + 1)^2` loads per luma pixel. Per frame about `W·H·(1 + 1/r)²` loads for luma and `W·H·(1 + 1/(2r))²` for chroma (`W·H` the canvas): at 3/2 about 2.8 + 1.8 per canvas texel, never more than about 4 + 2.25, so no cap is needed. Time still grows with the ratio, because each output pixel runs a longer serial loop on fewer threads: the worst measured case, 4K to 480p, takes 1.05 ms on the M4 Pro against 0.76 ms for 4K to 1440p with fewer loads.
5. **No new setting.** The kernel is chosen from the sizes as before. No user-visible change other than the picture.
6. **Hot path.** Before merge: `nv12_planes_scaled_to_720p` (`crates/rbs-gpu/benches/compositor.rs`) before and after, plus `nv12_planes_scaled_1440p_to_1080p`, `_2160p_to_1440p` and `_2160p_to_480p`, on the Mac (M4 Pro) and SC-PC (RTX 4090, and its AMD iGPU when it can be selected), the 1:1 and box benches unchanged, the `hot-path-review` checklist, and the owner's approval.

## Consequences

- Every canvas texel under an output pixel counts by its covered share, so a thin line keeps `1 / r` of its light wherever it falls, and strokes stay even. A letterbox whose picture is not scaled (`r = 1`) returns each texel unchanged, as bilinear did. Edges are about as crisp as a widened cubic and without its ringing.
- Cost: at 3/2 about 6 loads per luma pixel (was one bilinear tap) and 16 per chroma pixel (was four bilinear taps). 1080p to 720p is about 9 M loads per frame against 46 M for the measured cubic. M4 Pro, per conversion including about 0.17 ms of submit and wait: 1080p to 720p 0.21 ms (bilinear) to 0.27 ms; 1440p to 1080p 0.61 ms; 4K to 1440p 0.76 ms; 4K to 480p 1.05 ms (decision 4). SC-PC numbers are recorded in the PR before merge (decision 6). The 1:1, box and Catmull-Rom paths do not change.
- Tests (ADR-0032): the GPU output matches a CPU reference of the area mean on a 3/2 stripe pattern (luma and chroma); a thin line keeps `1 / r` of its light at every position at 3/2 and 4.5 while bilinear varies; a flat field stays flat at several ratios; `r = 1` returns texels unchanged; kernel choice and entry-point isolation tests use the new names.
- Spec updates in this change: the conversion spec, `gpu-compositor.md` tests list, `hot-paths.md`, `io-nodes.md`.

## Alternatives considered

- **Keys cubic (Catmull-Rom) widened by the ratio.** Built and measured first: 1.00 ms for 1080p to 720p and 3.5 ms for 4K to 1440p on the M4 Pro, for edges only marginally crisper than the area mean (see Context). Its negative lobes also ring at hard edges. Rejected on cost.
- **Mitchell-Netravali (B = C = 1/3) widened by the ratio.** Less ringing than Catmull-Rom, same footprint and cost. Rejected with it.
- **Lanczos-2 or -3 widened by the ratio.** Similar footprint plus a `sin` per tap, more ringing. ADR-0102 already refused Lanczos.
- **Area through paired hardware bilinear fetches.** About half the fetches, but the GPU's 8-bit sub-texel weights make it inexact near black, and the exact version is already cheap.
- **Two separable passes with a stored middle picture.** Fewer loads, but ADR-0102 decision 3 forbids an intermediate scaled canvas and it adds a texture per output.
- **Mipmaps plus trilinear.** Needs a mip chain of the canvas every frame and blurs more.
- **A user scale-filter setting (as OBS has).** One good default chosen from the sizes is enough; a setting adds UI and test burden for no case that needs bilinear.

## Review

Independent AI session, 2026-12-15, on the widened-cubic version: accepted with changes. (1) Unbounded cost with the ratio: the area mean's loads per frame are bounded by the canvas size (decision 4). (2) Bench only the cheapest case: 1440p to 1080p, 4K to 1440p and 4K to 480p added (decision 6). (3) Loop-bounds wording: the footprint's texel range moves by one texel between pixels; the ratio is per frame. (4) Mitchell considered: listed under Alternatives. The kernel then changed to the area mean on the Mac measurements. Second look (same reviewer, 2026-12-15): accepted with two text fixes: the cost formula in decision 4 and the shader comment (loads per canvas texel depend on the ratio; time grows with it), now corrected; SC-PC numbers still owed before merge. Optional: `keys` back inside the Catmull-Rom part, done.
