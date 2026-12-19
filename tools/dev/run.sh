#!/bin/sh
# Runs the RBS app in one of several ways (macOS and Linux; Windows: run.ps1).
#
#   tools/dev/run.sh [mode] [options] [-- app arguments]
#
# Modes (one):
#   (none)          the debug build
#   --release       the release build
#   --fast          the fast device test build (target/devrel; see build.sh --fast)
#   --ui-dev        UI live preview: saving a .slint file reloads the windows, no Rust
#                   build (`cargo xtask ui-dev`; never for measurements)
#
# Options:
#   --build         build first (tools/dev/build.sh with the same profile)
#   --no-browser    with --build: skip the CEF browser runner
#   --test-browser  browser sources use rbs-browser-helper, the synthetic page, instead
#                   of CEF (built with --build; RBS_BROWSER_HELPER)
#   --fresh-config  start from an empty configuration in a new temporary folder (the
#                   first-run page); your own configuration is not touched
#   --config DIR    use DIR as the configuration folder (RBS_CONFIG_DIR)
#   --log LEVELS    diagnostics log levels for this run (RBS_LOG, docs/specs/diagnostics-log.md)
#
# On macOS the app runs from RBS.app/Contents/MacOS/rbs so it keeps the bundle's name,
# icon and privacy grants. It is started with `open` (never by running the executable
# from a shell: macOS would attribute the privacy grants to the terminal); the output
# goes to $TMPDIR/rbs-run.log, which this script follows until RBS quits.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
profile=debug
mode=build
build=0
build_flags=
test_browser=0
fresh=0
config=
log=
while [ $# -gt 0 ]; do
    case $1 in
        --release) profile=release; build_flags="$build_flags --release" ;;
        --fast) profile=devrel; build_flags="$build_flags --fast" ;;
        --ui-dev) mode=ui-dev ;;
        --build) build=1 ;;
        --no-browser) build_flags="$build_flags --no-browser" ;;
        --test-browser) test_browser=1; build_flags="$build_flags --test-browser" ;;
        --fresh-config) fresh=1 ;;
        --config) shift; config=${1:?--config needs a folder} ;;
        --log) shift; log=${1:?--log needs a level} ;;
        --) shift; break ;;
        -h|--help) sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "run.sh: unknown option $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done
out=$target/$profile

if [ "$fresh" = 1 ]; then
    config=$(mktemp -d "${TMPDIR:-/tmp}/rbs-fresh-config.XXXXXX")
    echo "Fresh configuration: $config"
fi
if [ -n "$config" ]; then export RBS_CONFIG_DIR="$config"; fi
if [ -n "$log" ]; then export RBS_LOG="$log"; fi

if [ "$mode" = ui-dev ]; then
    if [ "$test_browser" = 1 ]; then
        echo "run.sh: --test-browser is not used with --ui-dev" >&2
    fi
    cd "$root"
    exec cargo xtask ui-dev "$@"
fi

if [ "$build" = 1 ]; then
    # shellcheck disable=SC2086 # the flags are words
    "$root/tools/dev/build.sh" $build_flags
fi

if [ "$test_browser" = 1 ]; then
    if [ ! -x "$out/rbs-browser-helper" ]; then
        echo "run.sh: $out/rbs-browser-helper is missing; add --build" >&2
        exit 1
    fi
    export RBS_BROWSER_HELPER="$out/rbs-browser-helper"
fi

if [ "$(uname -s)" = Darwin ] && [ -x "$out/RBS.app/Contents/MacOS/rbs" ]; then
    # Start the bundle through LaunchServices (`open`), never by running its executable
    # from this terminal. macOS gives camera, microphone and screen recording grants to
    # the *responsible* app: a bundle executable started from a shell is attributed to
    # the terminal (or Claude, or any parent app), so RBS's own permission prompt never
    # appears ("capture permission not requested yet", Allow does nothing). Started by
    # `open`, RBS is its own responsible app and the prompt works.
    app=$out/RBS.app
    log_file=${TMPDIR:-/tmp}/rbs-run.log
    : > "$log_file"
    env_args=
    for var in RBS_CONFIG_DIR RBS_LOG RBS_LOG_DIR RBS_BROWSER_HELPER RBS_GUESTS RBS_CEF_RUNTIME RBS_MEASURE_UI; do
        eval "val=\${$var:-}"
        if [ -n "$val" ]; then env_args="$env_args --env $var=$val"; fi
    done
    echo "RBS.app started through open; its output is in $log_file (Ctrl-C stops following it, RBS keeps running)"
    # `open -W` returns when this RBS quits, and the script ends with it. Both helpers run
    # in the background so that Ctrl-C or a closed terminal window reaches the trap at once;
    # it stops the helpers, never RBS.
    open_pid=
    tail_pid=
    trap 'kill $open_pid $tail_pid 2>/dev/null || true' EXIT
    trap 'exit 130' INT TERM HUP
    tail -n +1 -f "$log_file" &
    tail_pid=$!
    # shellcheck disable=SC2086 # the env flags are words
    open -n -W $env_args --stdout "$log_file" --stderr "$log_file" "$app" --args "$@" &
    open_pid=$!
    status=0
    wait "$open_pid" || status=$?
    # Let tail print the last lines RBS wrote.
    sleep 1
    if [ "$status" = 0 ]; then echo "RBS has quit."; fi
    exit "$status"
fi
exe=$out/rbs
if [ ! -x "$exe" ]; then
    echo "run.sh: $exe is missing; add --build" >&2
    exit 1
fi
exec "$exe" "$@"
