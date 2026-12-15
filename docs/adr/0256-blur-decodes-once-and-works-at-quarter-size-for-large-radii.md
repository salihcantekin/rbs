# ADR-0256: Blur decodes its input once and works at quarter size for a large radius

- Status: Accepted
- Date: 2026-12-15
- Deciders: Salih (owner)
- Supersedes: [ADR-0224](0224-three-filter-passes-and-a-half-size-blur.md) in part: decision 1's "`MAX_PASSES` is 3" (now 4; its other rules stand), decision 2 (the blur's passes) and decision 3's memory figures for the blur. Decision 4 (hot-path sign-off) applies to this change too

## Context

The 2026-12-15 filter algorithm review ([report](https://claude.ai/artifact/DngGN66n417Ym46Vj7ShJ7)) found two costs left in the ADR-0224 blur:

1. **A decode per tap.** Pass 1 fetches the input once per tap, up to 63 taps along x per half-size texel. When the input is sRGB-encoded in a non-sRGB texture (`Transfer::Srgb` or `SrgbStraight`: screen and window captures, stills, text, browser pages, media), each fetch runs the prelude's `srgb_to_linear`, three `pow` calls and a divide. At 1080p and radius 32 that is about 25 million decodes per frame, for about 0.5 million distinct half-size texels.
2. **A cut kernel at a large radius.** The kernel stops at 31 taps on each side of half-size texels, so above a radius of about 41 the Gaussian is cut (about 1.9 sigma at radius 64) and renormalised, and the cost still grows with the radius.

The review suggested sampling through an `Rgba8UnormSrgb` view so the sampler decodes. That needs the texture to be created with that view format: pooled uploads could, but imported capture textures (WGC's typed `B8G8R8A8_UNORM` on Windows, IOSurface on macOS) cannot be reinterpreted without relaxed format casting, and premultiplied sRGB (`Transfer::Srgb`) would decode the premultiplied value, not the colour. Decoding once in a pass of our own works for every input.

## Decision

1. **`MAX_PASSES` is 4.** ADR-0224 decision 1's other rules stand (first pass samples `Input`, last targets `Full`, N - 1 intermediates, the limit only grows, a host refuses more passes than it allows).
2. **Blur has four passes, decoding once.** Pass 1 (`blur_reduce.wgsl`) samples the input at the working size and decodes it: at half size one bilinear fetch per texel (the 2x2 input pixels under it, the same fetch and decode each tap of the old pass 1 made); at quarter size four fetches one input pixel off the texel's centre (the 4x4 input pixels under it). Passes 2 and 3 (`blur_paired.wgsl`) run the Gaussian along x and then y on pass 1's linear texels, taps `2j-1` and `2j` merged into one bilinear fetch (ADR-0224 decision 2's pairing, now on both axes, exact because both run on a texture of the taps' own spacing). Pass 4 is the bilinear upsample (the normalise shader). An sRGB input is decoded once per pass-1 fetch instead of once per tap.
3. **Quarter size from radius 40.** Below 40 the working size is half and the kernel is ADR-0224's (sigma = radius / 4 half-size texels, at most 30 taps on each side, so the 31-tap cut never trims it). From 40 on it is a quarter, with sigma = sqrt((radius / 2)^2 - 3) / 4 quarter-size texels (at most 24 taps on each side): the 4x4 averaging and the coarser upsample spread about 3 square source pixels more than their half-size pair, and the kernel gives that back, so the spread is continuous across the switch. 40 is above the slider's midpoint (32), so a radius moved around the default range keeps one working size. The threshold is `rbs_filters::catalogue::BLUR_QUARTER_FROM`.
4. **A filter type may choose its working size from its values.** `FilterType::target(&self, values, pass) -> Scale` (default: the pass's own `target`) gives each pass's scale for the current values; the node ignores it for the last pass. `Scale` gains `Quarter`. The node works out the targets only when the values or the input size change (no per-frame call), and a changed working size (same input size) gives back at once only the intermediates whose description changed (ADR-0062 decision 5); the outputs stay, so crossing the threshold allocates only the new working size's intermediates on that frame, never the output ring. `FilterStats::resizes` counts only changes of the input size. Adding `Scale::Quarter` breaks a plugin that matches `Scale` exhaustively; no plugin SDK is published yet, and a future SDK marks `Scale` `#[non_exhaustive]`. A plugin type that does not override `target` behaves as before.
5. **Edges.** Taps beyond the picture now repeat the working-size edge texel (the average of the last 2 or 4 input pixels) instead of the last input pixel. Inside the picture the half-size output is the ADR-0224 output up to filter precision.

## Consequences

- Work per 1080p frame, worked out from the passes (fetches, then sRGB decodes; decodes only for an sRGB input):

  | Radius | ADR-0224 | This ADR |
  | --- | --- | --- |
  | 8 (half) | 12.4 M, 6.7 M | 9.8 M, 0.52 M |
  | 32 (half) | 40.4 M, 25.4 M | 28.5 M, 0.52 M |
  | 64 (quarter) | 51.8 M, 32.7 M (cut kernel) | 9.1 M, 0.52 M (full kernel) |

  Device numbers (`cargo bench -p rbs-filters --bench filters -- 'blur/'`, main 1dede006 with the branch's bench file against the branch, 2026-12-15):

  | Bench | Mac M4 Pro | RTX 4090 | AMD iGPU |
  | --- | --- | --- | --- |
  | blur/frame (radius 8 and 32) | 621 to 437 µs, -31 % | 216 to 249 µs, +10 % | 3.49 to 1.78 ms, -49 % |
  | blur/frame_large_srgb (56 and 64, sRGB) | 1.044 ms to 333 µs, -68 % | 272 to 260 µs, -5 % | 8.49 to 1.02 ms, -88 % |
  | blur/record_submit | not significant | not significant | 87 to 114 µs, +30 % |
  | blur/unchanged_input | 119 to 132 ns, +11 % | +2.5 % | +5.4 % |

  On the RTX 4090 the shaders are not the bottleneck at a small radius, so the fourth pass costs about 33 µs a frame; the owner accepted that for the gains on slower GPUs. unchanged_input lost a per-tick plan comparison after the Mac run; one more pool touch for the fourth target stays.
- **Memory.** At half size the node holds three half-size `Rgba16Float` intermediates instead of two: +4.1 MB at 1080p, +16.6 MB at 4K (a 1080p blur node about 45.6 MB instead of 41.5 MB). At quarter size it holds three quarter-size ones (3.1 MB at 1080p) instead of two half-size ones (8.3 MB). Every other filter node pays one more fixed per-pass slot (about 300 bytes).
- **Look.** Half size: the same as ADR-0224 inside the picture, up to filter precision. Quarter size: within 1.5 % of the ADR-0224 blur at radius 40 in the pixel comparison test when the picture is a multiple of 4 on both sides; otherwise within 3 % (mean 0.8 %), because the working texels then sit about 3.9 input pixels apart. A model of both against a true linear-light Gaussian puts the new blur closer to it in that case (mean difference 0.007 against the reference's 0.011). No longer cut above 41.
- **Tests.** Golden `blur_looks_the_same_as_the_reference_blur` keeps the ADR-0224 blur as a test-only filter type (`tests/reference/blur_taps.wgsl`) and compares both on an 8-bit sRGB picture with hard edges, a disc and half-transparent pixels, at radii 0 to 40 and three sizes (96x64, 100x60, and 102x62, which is not a multiple of 4, so the working sizes round up). `blur_switching_working_size_keeps_the_output_and_its_memory` crosses the threshold 20 times. Unit tests: the working size per radius, no cut kernel over the whole range, continuous spread at the switch, steps along x then y. The conformance, allocation and memory suites run blur as a four-pass type.
- The filter spec (`docs/specs/video-filters.md`) states the new limit, `FilterType::target`, `Scale::Quarter` and the blur passes (same change).

## Alternatives considered

- **An `Rgba8UnormSrgb` view so the sampler decodes.** Free decoding, but only for textures RBS creates with that view format; imported capture textures (the most common blurred input) and premultiplied sRGB cannot use it (see Context).
- **A cheaper `pow` (a polynomial fit).** Still once per tap and not exact; decoding once removes the cost instead.
- **Quarter size always.** Half the work again at small radii, but a radius of 2 to 16 visibly loses detail through the 4x4 average and the coarser upsample.
- **A pyramid (eighth size and below) or a dual-filter blur.** More passes or a pass count that depends on the radius; quarter size already keeps the kernel uncut over the slider's range.
- **Keep three passes by fusing the decode into the first blur pass.** That is the ADR-0224 pass 1 and its per-tap decode.

## Review

- Independent AI session, 2026-12-15, on this ADR and the code: accept with changes. (1) A working-size change gave back the full-size output ring too (16.6 MB re-allocated per crossing at 1080p): now only changed intermediates are given back, decision 4 reworded. (2) The test's sizes were all multiples of 4: 102x62 added. (3) The spec shows `FilterType::target` with its default body and notes the exhaustive-match break of `Scale::Quarter`. (4) A misleading `StaleTexture` error for a pass without a target replaced. The maths (sigma compensation, tap counts, premultiplied alpha) checked. All applied.
- Owner, 2026-12-15, on the decision card in the project thread: the RTX 4090 small-radius cost (+10 %, about 33 µs) is accepted ("Kabul, böyle kalsın"). ADR approval: Salih, 2026-12-15, on the decision card in the project thread ("Evet, kabul ve merge").
