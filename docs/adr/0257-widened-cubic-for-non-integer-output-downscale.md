# ADR-0257: Widened cubic for a non-integer output downscale

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Supersedes: [ADR-0102](0102-output-size-distinct-from-canvas.md) in part: decision 5's table row "Any other downscale | Existing bilinear in linear light, unchanged | `fs_luma_scaled`, `fs_chroma_scaled`", and the alternative "Non-integer downscale keeps bilinear". The rest of ADR-0102 (when a converter scales, the box and Catmull-Rom rows, the fit, chroma siting, one kernel per converter, no Lanczos entry point) is unchanged

## Context

A recording, stream or virtual camera whose output size differs from the canvas scales once from the linear `Rgba16Float` canvas inside the luma and chroma passes of `YuvConverter` (`crates/rbs-gpu/src/yuv.rs`, `shaders/yuv.wgsl`; [conversion spec](../specs/gpu-compositor/conversion-and-transfer.md)). ADR-0102 gave integer downscales a box and upscales Catmull-Rom, and left every other downscale on one bilinear sample per output pixel. The commonest stream setup is exactly that case: a 1080p canvas streamed at 720p (ratio 3/2), and 1440p to 1080p (4/3).

One bilinear tap per output pixel at a ratio above 1 reads only the two nearest texels on each axis and skips the rest. At 3/2 a one-texel line keeps 3/4 of its light in some positions and 1/2 in others (reference math in `non_integer_downscale_keeps_every_thin_line`), so thin text strokes come out uneven and fine detail shimmers as the scene moves. The 12-15 filter review ([report](https://claude.ai/artifact/DngGN66n417Ym46Vj7ShJ7)) flagged it. There is no user scale-filter setting today and none is needed: the kernel is chosen from the sizes (ADR-0102 decision 5).

Forces: ADR-0102 decision 3 (one pass, no intermediate scaled canvas, so a two-pass separable filter with a stored middle picture is out), the colour-mode rule (no per-frame branch on an unused kernel), P13 (an equal size still does not sample), and the hot-path rule (P15: numbers and the owner's sign-off).

## Decision

1. **Kernel.** The "any other scale" row of ADR-0102 decision 5 must use the Keys cubic (`a = -0.5`, the upscale kernel) with its footprint widened by the downscale ratio: per axis `r = clamp(canvas / fitted, 1, 3)`, taps at every canvas texel with `|d| < 2r` from the output pixel's centre, weight `keys(d / r)`, in linear light, taps clamped to the canvas edge, each axis's weights divided by their sum. `ScaleKernel::Bilinear` is renamed `ScaleKernel::Cubic`. Black outside the fitted picture, then the colour mode's curve and matrix, as on the other scaled rows.
2. **Entry points.** `fs_luma_cubic` / `fs_chroma_cubic`, with `_open_cubic` and `_srgb_cubic` for the other colour modes. The bilinear scaled entry points (`fs_luma_scaled` and the `_open`, `_srgb` pairs) are removed. One pair per converter, as before.
3. **One pass, no stored middle.** The kernel runs inside the existing luma and chroma passes. The chroma pass must keep ADR-0102's siting (the mean, in the coded domain, of the four luma-centre values of its 2×2 block) and must load each canvas texel of the union of those four windows once (the four centres form a separable 2×2 grid).
4. **Bounded cost.** The footprint must stop growing at `r = 3` (`CUBIC_MAX_R`): at most 12 taps per axis for a luma pixel (144 loads) and 15 for a chroma pixel (225 loads). The kernel's positive lobe is then 6 canvas texels wide, so up to a ratio of 6 every texel still reaches the output; above it a non-integer downscale filters less (thin lines fade but are not lost at 4.5).
5. **No new setting.** The kernel is chosen from the sizes as before. No user-visible change other than the picture.
6. **Hot path.** Before merge: `nv12_planes_scaled_to_720p` (`crates/rbs-gpu/benches/compositor.rs`) before and after, plus the new `nv12_planes_scaled_1440p_to_1080p`, `_2160p_to_1440p` (the most loads per frame) and `_2160p_to_480p` (above the cap), on the Mac (M4 Pro) and SC-PC (RTX 4090, and its AMD iGPU when it can be selected), the 1:1 bench unchanged, the `hot-path-review` checklist, and the owner's approval.

## Consequences

- Every canvas texel under an output pixel counts, so a thin line keeps the same light wherever it falls, and edges keep the cubic's contrast. A letterbox whose picture is not scaled (`r = 1`) returns each texel unchanged, as bilinear did.
- Cost rises on that one path only. Below the cap, loads per frame are about 16 per canvas texel for luma plus about 6 for chroma, whatever the ratio: 1080p to 720p about 46 M, 1440p to 1080p about 80 M, 4K to 1440p about 190 M (instead of one bilinear tap per luma pixel and four per chroma pixel). The tap range's ends move by one tap between neighbouring pixels; `r` itself is the same for every pixel of a frame. Measured before merge (decision 6); a result near a millisecond per frame at 60 fps sends the kernel back for a cheaper variant (an exact-overlap area kernel, 9 loads per luma pixel at 3/2) before merge. The 1:1, box and Catmull-Rom paths do not change; the common large ratios (2, 3) are integer and stay on the box.
- Tests (ADR-0032): the GPU output matches a CPU reference of the widened cubic on a 3/2 stripe pattern (luma and chroma); a thin line keeps 1/r of its light at every position while bilinear varies; a flat field stays flat at several ratios; `r = 1` returns texels unchanged; kernel choice and entry-point isolation tests use the new names.
- Spec updates in this change: the conversion spec, `gpu-compositor.md` tests list, `hot-paths.md`.

## Alternatives considered

- **Lanczos-2 or -3 widened by the ratio.** Similar footprint, a `sin` per tap, more ringing at hard edges (ADR-0102 already refused Lanczos for upscale). The Keys cubic is already in the module.
- **Area (exact-overlap box) for non-integer ratios.** Fewer taps (3×3 at 3/2) and alias-free, but softer text than the cubic; the point of the change is sharpness.
- **Two separable passes with a stored middle picture.** Fewer loads, but ADR-0102 decision 3 forbids an intermediate scaled canvas and it adds a texture per output.
- **Mipmaps plus trilinear.** Needs a mip chain of the canvas every frame and blurs more than the cubic.
- **Mitchell-Netravali (B = C = 1/3) instead of Catmull-Rom.** Smaller negative lobes, so less halo on light text over mid-grey in linear light, at the cost of a softer edge. Kept as the first alternative if the owner sees halos on device; it is a change of the `keys` weights only, same footprint and cost.
- **A user scale-filter setting (as OBS has).** One good default chosen from the sizes is enough; a setting adds UI and test burden for no case that needs bilinear.

## Review

Independent review per ADR-0014: pending.
