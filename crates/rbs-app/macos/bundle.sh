#!/bin/sh
# Builds RBS.app from an rbs-app executable, so macOS shows the name "RBS" and the
# RBS icon in the Dock, Cmd+Tab and the menu bar.
#   crates/rbs-app/macos/bundle.sh [profile] [output-dir]
# profile: debug (default) or release; the executable must already be built (in
# $CARGO_TARGET_DIR when it is set, else target/).
# Always signs the bundle with the identity "RBS Development" (or $RBS_SIGN_IDENTITY),
# so privacy grants survive rebuilds. If the keychain lacks it, dev-identity.sh makes
# it. There is NO ad hoc fallback: an ad hoc build gets a new designated requirement
# (a cdhash) every time and macOS treats it as a new app. The script fails instead.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
profile=${1:-debug}
target=${CARGO_TARGET_DIR:-$root/target}
out=${2:-$target/$profile}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
app="$out/RBS.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/$profile/rbs" "$app/Contents/MacOS/rbs"
cp "$here/../assets/brand/rbs.icns" "$app/Contents/Resources/rbs.icns"
# Sample scene collections and output profiles (ADR-0227); inside the bundle so the
# signature covers them. The app finds them at ../Resources/samples.
cp -R "$here/../../../samples" "$app/Contents/Resources/samples"
# Shipped UI languages (ADR-0273 decision 5): the newest version of each shipped
# language as <tag>.po, stamped with its version. Inside the bundle for the signature.
app_abs=$(cd "$app" && pwd)
(cd "$root" && cargo xtask pack-translations "$app_abs/Contents/Resources/translations" >/dev/null)
sed "s/@VERSION@/${version:-0.0.0}/g" "$here/Info.plist" > "$app/Contents/Info.plist"
SIGN_LIB_DIR=$here
. "$here/sign-lib.sh"
sign_bundle "$app"
echo "$app"
