#!/bin/sh
# Builds the RBS app and the programs it starts from its own folder, and puts them
# together so the app finds them (macOS and Linux; Windows: build.ps1).
#
#   tools/dev/build.sh [--release | --fast] [--no-browser] [--browser-only] [--test-browser] [--no-guests]
#
#   --release       optimised build (target/release); default is debug (target/debug)
#   --fast          device test build (target/devrel, profile devrel): optimised, but
#                   incremental, no cross-crate LTO, 16 codegen units; a small change
#                   rebuilds in minutes. Not for hot-path measurements or shipping.
#   --no-browser    skip the CEF browser runner (browser sources stay Unavailable)
#   --browser-only  build only the CEF browser runner
#   --test-browser  also build rbs-browser-helper, the synthetic page used without CEF
#   --no-guests     build rbs without the guest feature, as download builds are (ADR-0245);
#                   writes build-features.txt beside the binaries either way
#
# What it puts next to `rbs` (rbs-app `browser_tree::resolve_runner`, `ai_tools`):
#   rbs-mcp             AI tools server
#   rbs-browser-cef     CEF browser runner; on macOS the bundle rbs-browser-cef.app
#                       with its helper apps, inside RBS.app/Contents/MacOS
# The browser engine (CEF runtime) is not built here: the app downloads it in
# Settings > Add-ons (ADR-0145). The runner build needs cmake, ninja and a C++
# compiler; the first one downloads CEF once for its headers and import library.
# Honours CARGO_TARGET_DIR and CARGO_BUILD_JOBS.
#
# Cargo never prunes old incremental data, so each `incremental` folder under the
# target directory grows with every branch and build (241 GB on the owner's Mac,
# 2026-12-04). Before building, any `target/<profile>/incremental` over
# RBS_INCREMENTAL_CAP_GB (default 20) is removed; the next build is a few minutes
# longer. A target directory over RBS_TARGET_WARN_GB (default 120) gets a warning.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
profile=debug
release_flag=
app=1
browser=1
test_browser=0
guests=on
for arg in "$@"; do
    case $arg in
        --release) profile=release; release_flag=--release ;;
        --fast) profile=devrel; release_flag="--profile devrel" ;;
        --no-browser) browser=0 ;;
        --browser-only) app=0 ;;
        --test-browser) test_browser=1 ;;
        --no-guests) guests=off ;;
        -h|--help) sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "build.sh: unknown option $arg (see --help)" >&2; exit 2 ;;
    esac
done
out=$target/$profile
os=$(uname -s)

step() { printf '\n== %s\n' "$*"; }

# Removes incremental folders over the cap and warns when the target directory is big.
prune_target() {
    cap_kb=$(( ${RBS_INCREMENTAL_CAP_GB:-20} * 1024 * 1024 ))
    for inc in "$target"/*/incremental; do
        [ -d "$inc" ] || continue
        kb=$(du -sk "$inc" | cut -f1)
        if [ "$kb" -gt "$cap_kb" ]; then
            step "Removing $inc ($(( kb / 1024 / 1024 )) GB, over the ${RBS_INCREMENTAL_CAP_GB:-20} GB cap)"
            rm -rf "$inc"
        fi
    done
    if [ -d "$target" ]; then
        kb=$(du -sk "$target" | cut -f1)
        if [ "$kb" -gt $(( ${RBS_TARGET_WARN_GB:-120} * 1024 * 1024 )) ]; then
            printf '\nNote: %s is %s GB. A profile you do not use can go, for example\n' "$target" "$(( kb / 1024 / 1024 ))"
            printf '      cargo clean --profile dev   (target/debug, tests and debug builds)\n'
        fi
    fi
}
prune_target

# The oldest macOS the app runs on (Info.plist LSMinimumSystemVersion), for every build
# this script makes, the browser runner's included. Without it rustc targets 10.12 on an
# Intel Mac and the app fails at start (no LC_RPATH, see tools/package/package.sh).
if [ "$(uname -s)" = Darwin ]; then
    export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-12.3}
fi

if [ "$app" = 1 ]; then
    step "Building rbs, rbs-mcp and rbs-ndi-runner ($profile, guests $guests)"
    set -- -p rbs-app -p rbs-mcp -p rbs-ndi-runner
    if [ "$test_browser" = 1 ]; then set -- "$@" -p rbs-browser-runner; fi
    # Only rbs-app has default features (`guests`); the others in this command have none.
    if [ "$guests" = off ]; then set -- "$@" --no-default-features; fi
    rm -f "$out/build-features.txt"
    (cd "$root" && cargo build $release_flag "$@")
    # The package scripts read this stamp to refuse a tree built with guests (ADR-0245).
    mkdir -p "$out"
    printf 'guests = %s\n' "$guests" > "$out/build-features.txt"
fi

if [ "$browser" = 1 ]; then
    step "Building the CEF browser runner ($profile)"
    # Its own workspace and lock file (ADR-0132 decision 1); the shared target
    # directory puts the executables beside `rbs`.
    cargo build $release_flag --manifest-path "$root/crates/rbs-browser-cef/Cargo.toml" \
        --target-dir "$target"
fi

if [ "$os" = Darwin ]; then
    # shellcheck source=tools/dev/macos-bundle.sh
    . "$root/tools/dev/macos-bundle.sh"
    if [ "$app" = 1 ]; then
        step "Making RBS.app"
        "$root/crates/rbs-app/macos/bundle.sh" "$profile" "$out" >/dev/null
        cp "$out/rbs-mcp" "$out/RBS.app/Contents/MacOS/rbs-mcp"
        cp "$out/rbs-ndi-runner" "$out/RBS.app/Contents/MacOS/rbs-ndi-runner"
    fi
    if [ "$browser" = 1 ] && [ -d "$out/RBS.app" ]; then
        step "Putting rbs-browser-cef.app into RBS.app"
        runner_bundle "$out" "$out/RBS.app/Contents/MacOS"
    fi
    if [ -d "$out/RBS.app" ]; then
        sign_app "$out/RBS.app"
        printf '\nReady: %s\n' "$out/RBS.app"
    fi
else
    # Sample scene collections and output profiles next to the program (ADR-0227).
    rm -rf "$out/samples"
    cp -R "$root/samples" "$out/samples"
    # Shipped UI languages next to the program (ADR-0273 decision 5).
    out_abs=$(cd "$out" && pwd)
    (cd "$root" && cargo xtask pack-translations "$out_abs/translations")
    printf '\nReady: %s\n' "$out/rbs"
fi
if [ "$browser" = 0 ] && [ "$app" = 1 ]; then
    echo "No browser runner built: browser sources show helper_missing."
fi
