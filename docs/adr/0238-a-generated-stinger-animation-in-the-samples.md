# ADR-0238: A generated Stinger animation in the samples

- Status: Accepted (owner, 2026-12-11)
- Date: 2026-12-11
- Deciders: Salih (owner)
- Amends: [ADR-0227](0227-sample-scenes-and-profiles-in-the-package.md) decision 3 ("samples need no media file") and its rejected alternative "relative media paths in sample files"
- Builds on: [ADR-0140](0140-stinger-transition.md) (Stinger transition, cut point found from alpha), [ADR-0108](0108-media-file-source.md) (media-file source), [ADR-0218](0218-media-source-probe-decoder-and-kept-animation-frames.md) (animated pictures)

## Context

The owner (2026-12-11) wants a short RBS-branded video in the samples so the Stinger transition can be shown in a demo without hunting for a file, and picked the "aperture" concept: the six blades of the RBS mark close over the program like a camera iris, hold with the mark, and open on the new scene.

Facts this rests on (main e45747d):

- A Stinger needs alpha to hide the change and to have its cut found (ADR-0140 decision 3). AVFoundation keeps alpha for ProRes 4444 and HEVC with alpha; Media Foundation drops it, so no video file gives a transparent stinger on Windows (`media-decode-port.md`, invariant 13).
- The animated-picture adapter `rbs-media-anim` (GIF, APNG, WebP, pure Rust, every platform) already hands out straight-alpha `Rgba8` with the alpha kept, but answered `has_alpha` false, so a transparent APNG played but its cut was never found.
- ADR-0227 decision 3 ships no media file and its alternatives reject relative media paths, because no sample needed one.

## Decision

1. **The file.** `samples/media/rbs-stinger.png`: an APNG with alpha, 1920x1080, 1.1 s on a 30 fps timeline (29 pictures; the closed hold is one picture with a longer delay), plays once, no sound. The iris covers the canvas fully from 0.4 s (frame 12), which is the cut RBS finds. About 1.3 MB.
2. **Made by code, not authored.** `cargo xtask make-stinger` draws every picture from numbers (`xtask/src/make_stinger.rs`): the mark is read from `crates/rbs-app/assets/brand/rbs-mark.svg`, the colours are the brand colours of `generate_icons.py`. Changing the look is a code change, reviewed like one, and the file is written again with the command; `--preview <dir>` writes every picture on black. It is RBS's own work under the repository's licence (GPL-3.0-or-later).
3. **APNG and WebP signal alpha.** `rbs-media-anim` answers `has_alpha` from the file's headers (a PNG colour type with alpha or a `tRNS` chunk, a WebP alpha flag; a GIF names transparency per frame only and answers false) and its `open_for` keeps alpha under `keep_alpha` instead of refusing. So a transparent APNG or WebP stinger has its cut found on every platform, Windows included. Port invariant 13 is unchanged; the adapter's section of the port spec says so.
4. **Relative media paths in samples only.** A sample collection may name a file in the samples folder's `media/` with the relative path `media/<file>` in a source's `path` setting; `<file>` is letters, digits, `.`, `_` and `-` only and does not start with `.` (anything else refuses the sample). When the sample is added (ADR-0227 decisions 4 to 6), the writer thread (`UserSession::add_collection_later`, not the UI thread) reads it, copies each named file into the user data folder's `sample-media/` when nothing of that name is there (a file or link already there is kept, never overwritten; the copy is written as `<file>.part` and renamed, so a cut-short copy never takes the name), and adds the collection with its paths pointing to those copies, under a free name as the library's import does. Library documents themselves keep absolute paths. A user who imports a sample file with the ordinary Import command instead gets the relative path as written, so that stinger shows its file as missing; this is accepted, since "Add sample scenes..." is the way samples are added.
5. **Where it is used.** The sample collection "Starter show" holds a media source "RBS stinger" (placed in no scene, `loop` off) and uses Stinger as its transition in studio mode and outside it. Users who already added the samples get it only by running "Add sample scenes..." after deleting or renaming their "Starter show" (ADR-0227 decision 7).
6. **Cost.** No new thread, watch or per-frame work (rule 10). A playing stinger costs what ADR-0140 decision 11 states: its 29 pictures are over `KEEP_BUDGET`, so each play decodes them on the media worker (measured on the cloud container: 5.6 ms a picture on average, 18 ms the slowest, release build). The package grows by the file's size.

## Consequences

- Demos have a branded stinger on every platform with no setup.
- `rbs-media-anim` changes behaviour for every APNG or WebP chosen as a stinger: its cut is now searched and, for a transparent file, found (before, it was the default half of the duration, ADR-0140 decision 3). An RGBA file whose pixels are all opaque now reads as having alpha; no picture of it covers less than the canvas, so its first picture is the cut, which is what a full-frame stinger means. Only the stinger search reads `has_alpha`; placed sources are unchanged.
- A shipped file that changes in a later version does not replace the copy a user already has (never overwritten); a changed design that must reach existing users ships under a new file name (for example `rbs-stinger-2.png`) and a sample that names it.
- The packages and the macOS bundle copy `samples/` whole already, so `media/` ships with no script change.
- Specs: `user-data.md` (samples), `media-decode-port.md` (animated pictures).

## Alternatives considered

- **ProRes 4444 or HEVC with alpha:** transparent on macOS only; Windows would show the full frame.
- **WebP instead of APNG:** smaller, but the workspace has no pure-Rust animated WebP encoder; the `png` crate writes APNG.
- **A sound in the file:** APNG has none; a separate sound file would need a second source and timing outside ADR-0140.
- **An authored video:** needs an editing tool and a binary nobody can review; the code is the source here.
- **A path variable in the document format (for example `${samples}`):** a format change for one sample; copying at add time keeps documents plain.

## Review

- Round 1, independent AI session, 2026-12-11, approve with changes. Findings and answers:
  1. The copy and rewrite ran on the UI thread: moved to the writer thread (`add_collection_later`, decision 4); no scratch file is written any more.
  2. The file-name check let `C:x` and `a:b` through on Windows: only a plain name is accepted (decision 4), with tests for both.
  3. A cut-short copy or a link at the target: copied as `.part` and renamed; a link is kept as the user's (decision 4).
  4. Shared, predictable scratch folder: gone with answer 1.
  5. An opaque RGBA file now has alpha: stated in Consequences.
  6. A test named for more than it did: renamed; the writer-thread path has its own test in `rbs-studio-host`.
  7. Direct Import of a sample: stated in decision 4 as accepted.
  8. No update path for the file: stated in Consequences.
- Owner approval: Salih accepted the ADR and the merge on 2026-12-11 16:23 UTC.
