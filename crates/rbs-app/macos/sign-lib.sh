# Sourced (after setting SIGN_LIB_DIR to this folder) by bundle.sh and tools/dev/macos-bundle.sh. One signing rule for every
# Mac dev build: sign with the local identity "RBS Development", never ad hoc.
# macOS keys privacy grants (camera, microphone, screen recording) on the bundle id
# plus the designated requirement. Ad hoc signing makes the requirement a cdhash that
# changes on every build, so each build looks like a new app and the old grant no
# longer applies. A certificate based requirement stays the same across builds.

ensure_identity() {
    SIGN_IDENTITY=${RBS_SIGN_IDENTITY:-RBS Development}
    if [ "$SIGN_IDENTITY" = - ]; then
        echo "sign-lib: ad hoc signing is not allowed for RBS dev builds (privacy grants would not survive)." >&2
        exit 1
    fi
    if ! security find-certificate -c "$SIGN_IDENTITY" >/dev/null 2>&1; then
        echo "sign-lib: identity \"$SIGN_IDENTITY\" is missing; creating it once." >&2
        "$SIGN_LIB_DIR/dev-identity.sh" >&2
    fi
    export SIGN_IDENTITY
}

# Fails unless the requirement names the certificate, not a cdhash.
check_requirement() { # <bundle>
    req=$(codesign -d -r- "$1" 2>&1 | sed -n 's/^designated => //p')
    case $req in
        *cdhash*|"") echo "sign-lib: $1 has an ad hoc style requirement ($req); refusing." >&2; exit 1 ;;
    esac
    echo "Designated requirement: $req" >&2
}

sign_bundle() { # <bundle>
    ensure_identity
    codesign --force --sign "$SIGN_IDENTITY" "$1"
    check_requirement "$1"
}
