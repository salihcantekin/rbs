# ADR-0224: Three filter passes and a half-size blur

- Status: Accepted
- Date: 2026-12-04
- Deciders: Salih (owner)
- Supersedes: [ADR-0062](0062-built-in-video-filters-and-properties-tabs.md) in part: decision 4's "for a two-pass type, one intermediate at the first pass's scale"; decision 6's blur parenthetical "a separable Gaussian whose first pass downsamples to half size and whose second pass upsamples, so a radius up to 64 pixels costs two passes"; and decision 6's "one or two full-frame passes". Decisions 5 and 7 are unchanged and apply to each intermediate

## Context

ADR-0062 fixed a filter type at one or two passes (`MAX_PASSES = 2`) and the blur at two: horizontal at half size, then vertical while upsampling to full size. The [2026-11 performance audit](../perf/audit-2026-11/render-gpu.md) (R-14, code-health package K9-b) found the second pass the expensive one: it runs every tap (up to 63) at full size, about 163 million texture fetches per 1080p frame at radius 64, while it only needs full size to upsample. Running it at half size needs a third pass for the upsample. On its own texel grid the vertical pass can also merge taps in pairs into one bilinear fetch (the standard linear-sampling trick), which is exact there and halves its fetches.

Cloud bench (llvmpipe, 1080p, `rbs-filters` `blur/frame`, radius 8 and 32 alternating): 144.5 ms before, 50.7 ms after. At radius 64: about 163 million fetches before, about 52 million after.

## Decision

1. **`MAX_PASSES` is 3.** A filter type has 1 to 3 passes; the first samples `Input`, the last targets `Full` (unchanged rules). A type with N passes holds N - 1 intermediates, each at its pass's scale, acquired and given back as ADR-0062 decision 5 says for one. Widening the limit keeps every existing type valid; a plugin type may use the third pass. The limit only ever grows. A host refuses a type with more passes than it allows when the type is registered (`RegisterError::Invalid`; `prepare` refuses it too). A future plugin SDK must give a plugin the host's limit (as data or by SDK version), not a constant compiled into the plugin, so a plugin with more passes than an older host allows is refused with that reason.
2. **Blur has three passes.** Pass 1: horizontal at half size, every tap (as before). Pass 2: vertical at half size on pass 1's texels, taps `2j-1` and `2j` merged into one bilinear fetch at the offset that splits the pair in its weights' ratio (at most 16 fetches on each side). Pass 3: bilinear upsample to full size (the normalise shader). The settings, the Gaussian (sigma = radius / 2 source pixels), the 31-tap cut and the look are unchanged; the result differs from before only by where the upsample happens and by bilinear filter precision.
3. **Memory.** A blur node holds one more half-size `Rgba16Float` intermediate while it runs: about 4.1 MB at 1080p, 16.6 MB at 4K; a blur node at 1080p holds about 41.5 MB instead of 37.3 MB (two outputs plus the intermediates, +11 %). It is given back like the others (ADR-0062 decisions 5 and 7, ADR-0217 low-water trim). Every other filter node pays only the larger fixed per-pass arrays (about 256 bytes of node state).
4. **Hot path (P15).** The code merges only after the owner's sign-off, with a row in `docs/architecture/hot-paths.md`; Mac release numbers follow at the next device build.

## Consequences

- Blur costs about a third of its time on llvmpipe, where fetch count dominates; device numbers are pending. The audit's estimate of about 35 million fetches assumed pass 1 paired too; 52 million is the figure without that.
- The filter spec (`docs/specs/video-filters.md`) states the new limit and blur passes (done in the same change). The conformance and registry checks use the constant and need no other change.
- Tests: registry refuses `MAX_PASSES + 1` passes; the built-in blur runs the conformance and allocation suites as a three-pass type; golden `blur_spreads_the_same_along_x_and_y` checks the paired taps against the unpaired ones.

## Alternatives considered

- **Keep two passes, pair the taps of the full-size pass.** Not exact there (the taps do not land on texel centres) and saves only about 40 %.
- **Let the compositor upsample a half-size filter output.** Saves the third pass but changes the filter output contract (outputs are input-sized) and every reader of a filter output; a bigger change for one more full-size pass of one fetch.
- **A downsample pyramid (quarter or eighth size for large radii, a dual-filter blur, as `rbs-filters-segment` does for its background blur at 1/8 size).** Cuts fetches further at large radii and would lift the 31-tap cut, but needs more than three passes or a pass count that depends on the radius, and changes the look at small radii. Not taken now; it would raise the limit again under this ADR's "only grows" rule, after numbers on a device show blur still matters.
- **A compute-shader blur.** Filter passes are fragment passes by contract (ADR-0062 decision 1); a compute path is a separate decision.
- **Pair the taps of pass 1 too.** Pass 1 samples the full-size input at half-size spacing, so a merged fetch is not exact; left as it is.

## Review

- Independent AI session, 2026-12-04, on the code (commit 88f9680): approve with changes. Non-finite transforms in the compositor's cover test, the missing ADR for ADR-0062's pass count (this ADR), memory not stated, missing tests (4:2:0 cover, group-span intermediate, a stronger no-blend test), spec wording. All fixed in 536b586.
- Independent AI session, 2026-12-04, on this ADR: approve with changes. Supersession scope widened to the whole blur clause; plugin limit and "only grows" rule stated; pyramid and compute alternatives listed; numbers marked as llvmpipe; memory totals; P15 sign-off stated; registry test for `MAX_PASSES + 1`. All applied.
- Owner approval: Salih, 2026-12-04, on the decision card in the K9-b thread ("Kabul, main'e al").
