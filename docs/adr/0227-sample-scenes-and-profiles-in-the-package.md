# ADR-0227: Sample scene collections and output profiles in the package

- Status: Accepted (2026-12-16)
- Date: 2026-12-06
- Deciders: Salih (owner)
- Amended by: [ADR-0238](0238-a-generated-stinger-animation-in-the-samples.md) (decision 3 and the rejected alternative "relative media paths": samples may ship media in `samples/media/`)
- Builds on: [ADR-0051](0051-user-data-profiles-and-scene-collections.md) (libraries, import), [ADR-0113](0113-experience-level-and-first-run.md) (first-run page), [ADR-0074](0074-still-image-and-colour-sources.md) (generated sample pictures)

## Context

A new user starts with empty libraries and has nothing to try. The owner wants a few ready profiles and scene collections, and one collection that shows every source type, to arrive with the app, without a fixed place for them inside the app (owner, 2026-12-06). User data lives in the user's config folder, not beside the program, so shipped files cannot simply be "there". The user's own files must never be touched without asking.

## Decision

1. **A read-only `samples` folder ships with the program.** It holds `profiles/*.toml` and `scenes/*.toml`, ordinary library documents (user-data spec), and a README. Where it is, per package: Windows zip and Linux zip (`tools/package/package.ps1`, `package.sh`): `samples` next to the executable (a zip is unpacked by the user; there is no Program Files installer and no AppImage or deb yet, so no other Linux path is defined; a later installer or package states its own path here). macOS: `RBS.app/Contents/Resources/samples`, inside the signed bundle (`crates/rbs-app/macos/bundle.sh`, which `tools/dev/build.sh` and `package.sh` both use; `tools/dev/macos-bundle.sh` only adds the browser runner and needs nothing). Dev builds: `tools/dev/build.sh` (Linux) and `build.ps1` copy it beside the program. `cargo run` from a checkout has no folder.
2. **`RBS_SAMPLES_DIR` overrides the folder**, in every build: it only names a folder whose files are read as library documents after an explicit user action (the switch or the command), so it grants a process that can set the user's environment nothing it does not already have. Documented in `tools/dev/README.md`.
3. **Samples need no media file and open no device.** Pictures are the built-in generated samples, colours and text (ADR-0074). Device sources (display, camera, microphone, desktop sound) name no target, so they read as "the system default", and a web page source uses a plain https URL. Adding samples only writes files into the libraries and changes neither the profile nor the collection in use, so it opens nothing and shows no permission prompt; a source starts only when its scene is shown, under the rules every collection follows (ADR-0152, ADR-0223). A source type with no adapter on the platform, or a plugin type, shows its normal missing or unavailable state in a sample; that is accepted. No sample uses a plugin type, and a sample is trusted no more than a user file: it is read, upgraded and checked by the same code.
4. **Nothing is copied unasked.** The first-run page (ADR-0113 decision 5) gets one switch, "Add sample scenes", on by default, shown only when the folder exists. This amends the page's contract, not ADR-0113's decision: Start adds the samples when the switch is on, Skip for now adds nothing and still means Standard. The command `ui.collection.add_samples` ("Add sample scenes...", File menu, Scene collection context menu and command search) adds them later: after declining, after deleting a sample, or for samples a later version brings.
5. **One command adds both kinds**, profiles and collections; there is no `ui.profile.add_samples`. It is a client-scoped `ui.*` method (scope `control`, in `UI_METHODS`, routed, not in the schema, no protocol bump), the ADR-0163 pattern. It writes the user's libraries, so like the other library-writing `ui.*` methods it needs the window's writer path: `ui.command.run` and the raw method from a remote or control-surface caller answer `not_permitted`, and a global shortcut does nothing. Spec: control-api `clients.md`.
6. **Adding is idempotent and never overwrites.** A sample is added only when no entry of its library has its name (compared ignoring case; entries in `deleted/` do not count, so a deleted sample comes back as a new entry under the same name with a fresh id, ADR-0051). A renamed sample is therefore added again under its own name. The library's import numbers a clashing name only as a guard against a race, so a second run adds nothing. The user sees "Added 3 sample scenes and profiles. 2 were already there." (or "All sample scenes and profiles are already added.").
7. **New samples in a later version appear only through the command.** Nothing is copied at an update or at start.
8. **Version policy.** Sample files are written in the format this build saves. A test re-renders every shipped scene collection and compares it to the file, so a format bump that changes what is saved fails the test until `RBS_REGEN_SAMPLES=1 cargo nextest run --workspace -E 'package(rbs-app) & test(/samples::format_policy/)'` (never `-p rbs-app`, CLAUDE.md gate) rewrites them; the profiles come from `rbs-studio-host`'s `sample_profiles` test the same way. Older files still read through the normal upgrade steps.
9. **Zero cost** (rule 10): the folder is read only when the first-run page is answered or the command runs; no thread, watch or per-frame work exists. A package without the folder hides the switch, and the command says the copy came without samples.

## Consequences

- The sample profiles are generated by a test from the types the app saves (`rbs-studio-host` `sample_profiles`), so they cannot go out of date silently; the collections are hand-written TOML read by a test that imports every shipped file into an empty folder twice and checks the names and numbering.
- A packaged macOS bundle grows by a few KiB; the signature covers it because `bundle.sh` copies before signing.
- A user who renames a sample and runs the command gets the original again under its name (decision 6).
- The first-run page gains one row, a visual change (rules 16 and 18): the owner asked on 2026-12-06 for all visual changes in one build and one approval, so dark screenshots come with that build; the `tr` count of ADR-0215 is unaffected (the text is in `@tr`).

## Alternatives considered

- **Copy at install time.** The installer does not know the user's data folder on every platform, and a portable zip has no installer.
- **Built into the executable.** Samples could not be listed or replaced by a package, and the binary grows for data most users add once.
- **Ask on every start while the folders are empty.** Nags a user who chose none.
- **Relative media paths in sample files.** A new path variable in the document format for no sample that needs it yet.

## Review

Owner approved the plan in the project chat on 2026-12-06. Independent review, 2026-12-06 (independent AI session, `preview-zoom/adr-0228-review.md`): approve with changes. Layering, P13 and rule 10 sound. Changes asked and made above: the API form and error of `ui.collection.add_samples` and the missing spec text (decision 5, clients.md), the contradictory name-clash rule (decision 6), devices, permissions and missing types (decision 3), packaging paths for every build script and Linux (decision 1), `RBS_SAMPLES_DIR` and the format policy (decisions 2 and 8), the first-run Skip contract (decision 4). The ADR stays Proposed until the owner accepts it.

Second independent review 2026-12-16 ([review 2026-12-16](../reviews/2026-12-16-proposed-adrs-on-main.md)): accept with changes. The code matches; changes made in place at acceptance: the ADR-0238 amendment is named in the header, and the regeneration command no longer uses `-p rbs-app`. The first-run row's dark look is checked on the next device build (`docs/ui/owner-checks.md`). The owner accepted on 2026-12-16.
