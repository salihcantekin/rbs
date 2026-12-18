#!/bin/sh
# Makes the download zip of RBS for this computer (macOS and Linux; Windows:
# package.ps1). The same script runs on a developer machine and in CI.
#
#   tools/package/package.sh [--no-build] [--version TEXT] [--label TEXT] [--out DIR]
#
#   --no-build   package what is already built in target/release; it must come from
#                tools/dev/build.sh --release --no-guests (checked, ADR-0245)
#   --version TEXT  version in the name and VERSION.txt (default: Cargo.toml)
#   --label TEXT name part after the version (default: the platform, such as macos-arm64)
#   --out DIR    where the zip goes (default: dist/ in the repository)
#
# Builds the release app with tools/dev/build.sh --release --no-guests (rbs without the
# guest feature, ADR-0245; rbs-mcp and the CEF
# browser runner), collects exactly the files a user needs, plus the notes in tools/package/<platform>/, into
# <out>/RBS-<version>-<label>/ and zips it to <out>/RBS-<version>-<label>.zip, with a
# .sha256 file beside it. The browser engine (CEF runtime) is not included: the app
# downloads it in Settings > Add-ons (ADR-0145). Prints the zip path on its last line.
# Honours CARGO_TARGET_DIR and CARGO_BUILD_JOBS.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
out=$root/dist
build=1
label=
version_override=
while [ $# -gt 0 ]; do
    case $1 in
        --no-build) build=0 ;;
        --version) shift; version_override=${1:?--version needs a value} ;;
        --label) shift; label=${1:?--label needs a value} ;;
        --out) shift; out=${1:?--out needs a value} ;;
        -h|--help) sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "package.sh: unknown option $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done
os=$(uname -s)
arch=$(uname -m)
case $os in
    Darwin) platform=macos ;;
    Linux) platform=linux ;;
    *) echo "package.sh: unsupported system $os (Windows: package.ps1)" >&2; exit 2 ;;
esac
case $arch in arm64|aarch64) arch=arm64 ;; x86_64|amd64) arch=x64 ;; esac
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
version=${version_override:-$version}
[ -n "$version" ] || { echo "package.sh: no version in Cargo.toml" >&2; exit 1; }
label=${label:-$platform-$arch}
name=RBS-$version-$label
bin=$target/release

# The oldest macOS the app runs on (Info.plist LSMinimumSystemVersion, macos-bundle.sh).
# Without it an Intel build made on Apple silicon targeted 10.12 and crashed at start
# (no LC_RPATH, missing @rpath/libswiftCoreMedia.dylib; beta.2, 2026-12-13).
if [ "$platform" = macos ]; then
    export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-12.3}
fi
if [ "$build" = 1 ]; then
    "$root/tools/dev/build.sh" --release --no-guests
fi
# A download never carries the guest feature (ADR-0245).
if ! grep -qx 'guests = off' "$bin/build-features.txt" 2>/dev/null; then
    echo "package.sh: $bin was not built with --no-guests (see build-features.txt); run tools/dev/build.sh --release --no-guests or drop --no-build" >&2
    exit 1
fi

stage=$out/$name
rm -rf "$stage" "$out/$name.zip" "$out/$name.zip.sha256"
mkdir -p "$stage"

need() { [ -e "$1" ] || { echo "package.sh: missing $1 (build first, or drop --no-build)" >&2; exit 1; }; }

if [ "$platform" = macos ]; then
    need "$bin/RBS.app"
    # ditto keeps the signature, symbolic links and extended attributes.
    ditto "$bin/RBS.app" "$stage/RBS.app"
else
    need "$bin/rbs"
    need "$bin/rbs-mcp"
    cp "$bin/rbs" "$bin/rbs-mcp" "$stage/"
    # The browser runner is optional: without it browser sources are unavailable.
    if [ -e "$bin/rbs-browser-cef" ]; then cp "$bin/rbs-browser-cef" "$stage/"; fi
    # Sample scene collections and output profiles, next to the program (ADR-0227).
    cp -R "$root/samples" "$stage/samples"
    # Shipped UI languages next to the program (ADR-0273 decision 5); the macOS
    # bundle already has them in Contents/Resources/translations (bundle.sh).
    stage_abs=$(cd "$stage" && pwd)
    (cd "$root" && cargo xtask pack-translations "$stage_abs/translations")
fi

cp "$root/LICENSE" "$root/NOTICE" "$stage/"
# Made by the release workflow (cargo about, tools/release/about.toml); optional locally.
if [ -e "$root/THIRD_PARTY_LICENSES.txt" ]; then cp "$root/THIRD_PARTY_LICENSES.txt" "$stage/"; fi
# Everything in tools/package/<platform>/ (README.txt and any other notes) goes in as is.
cp -R "$root/tools/package/$platform/." "$stage/"
printf '%s\n' "$version" > "$stage/VERSION.txt"

(
    cd "$out"
    if [ "$platform" = macos ]; then
        # No AppleDouble `._*` entries (--norsrc, COPYFILE_DISABLE): plain `unzip` turns
        # them into files inside RBS.app, which breaks its signature (beta.2, 2026-12-13).
        COPYFILE_DISABLE=1 ditto -c -k --norsrc --keepParent "$name" "$name.zip"
    else
        zip -qr -X "$name.zip" "$name"
    fi
    if command -v shasum >/dev/null 2>&1; then shasum -a 256 "$name.zip" > "$name.zip.sha256"
    else sha256sum "$name.zip" > "$name.zip.sha256"; fi
)
rm -rf "$stage"
printf '%s\n' "$out/$name.zip"
