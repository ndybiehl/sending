#!/bin/bash
# Build Sending on this Mac and sign it with the one stable local
# code-signing identity (the "GrokBar Local Dev" certificate that GrokBar's
# build already uses), so every build carries the same signature and
# anything macOS remembers about the binary survives rebuilds.
#
#   scripts/build-macos-local.sh             build and sign target/release/{sending,sending-relay}
#   scripts/build-macos-local.sh --install   ...then install them into ~/.local/bin
#   scripts/build-macos-local.sh --dry-run   say what would happen; touch nothing
#
# Never signs ad hoc and never falls back to another identity: if the
# identity can't be used, it stops and says why. Installing replaces the
# files (rm, then copy: a new inode), so a running `sending` keeps running
# its old copy instead of being killed by macOS (exit 137) for a changed
# signature; restart it to use the new one.
#
# Environment (all optional):
#   SENDING_SIGN_IDENTITY       certificate name   (default: GrokBar Local Dev)
#   SENDING_SIGN_KEYCHAIN       keychain file      (default: ~/.grokbar-signing/grokbar-signing.keychain-db)
#   SENDING_SIGN_PASSWORD_FILE  keychain password  (default: ~/.grokbar-signing/.kcpass)
#   SENDING_BIN                 install folder     (default: ~/.local/bin)
#
# The first run may make macOS ask whether codesign may use the key, unless
# the key already allows it (GrokBar's setup does this once). Answer
# "Always Allow" and later builds won't ask.

set -euo pipefail

IDENTITY="${SENDING_SIGN_IDENTITY:-GrokBar Local Dev}"
KEYCHAIN="${SENDING_SIGN_KEYCHAIN:-$HOME/.grokbar-signing/grokbar-signing.keychain-db}"
PASSWORD_FILE="${SENDING_SIGN_PASSWORD_FILE:-$HOME/.grokbar-signing/.kcpass}"
BIN="${SENDING_BIN:-$HOME/.local/bin}"
PROGS=(sending sending-relay)

install=0
dry=0
for a in "$@"; do
    case "$a" in
    --install) install=1 ;;
    --dry-run) dry=1 ;;
    -h | --help)
        sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
    *)
        echo "unknown option: $a (try --help)" >&2
        exit 2
        ;;
    esac
done

say() { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
die() {
    printf '\033[1;31mError:\033[0m %s\n' "$*" >&2
    exit 1
}

[ "$(uname -s)" = Darwin ] || die "this script is for macOS builds"
cd "$(dirname "$0")/.."

[ -f "$KEYCHAIN" ] || die "no signing keychain at $KEYCHAIN (set it up once, as for GrokBar, or set SENDING_SIGN_KEYCHAIN)"
[ -f "$PASSWORD_FILE" ] || die "no keychain password file at $PASSWORD_FILE (or set SENDING_SIGN_PASSWORD_FILE)"

if [ "$dry" = 1 ]; then
    say "Dry run: nothing is built, signed or installed."
    echo "    would build:   cargo build --release --locked"
    echo "    would unlock:  $KEYCHAIN (password from $PASSWORD_FILE)"
    echo "    would require: a code-signing identity named \"$IDENTITY\" in it (no ad-hoc fallback)"
    for p in "${PROGS[@]}"; do
        echo "    would sign:    target/release/$p"
    done
    if [ "$install" = 1 ]; then
        for p in "${PROGS[@]}"; do
            echo "    would install: $BIN/$p (remove, then copy; a running copy keeps running)"
        done
    fi
    exit 0
fi

say "Building (release)..."
cargo build --release --locked

say "Unlocking the signing keychain..."
security unlock-keychain -p "$(cat "$PASSWORD_FILE")" "$KEYCHAIN" >/dev/null 2>&1 ||
    die "could not unlock $KEYCHAIN (check $PASSWORD_FILE)"
security find-identity -p codesigning "$KEYCHAIN" 2>/dev/null | grep -qF "\"$IDENTITY\"" ||
    die "no code-signing identity \"$IDENTITY\" in $KEYCHAIN; not signing ad hoc"

for p in "${PROGS[@]}"; do
    say "Signing $p as \"$IDENTITY\"..."
    # No hardened runtime: a command-line tool with it would need an
    # explicit microphone entitlement, and the terminal already holds the
    # microphone permission for it.
    codesign --force --sign "$IDENTITY" --keychain "$KEYCHAIN" --timestamp=none \
        --identifier "com.ndybiehl.$p" "target/release/$p"
    codesign --verify --strict "target/release/$p"
done
codesign -dv target/release/sending 2>&1 | grep -E '^(Identifier|Authority|Signature)' || true

if [ "$install" = 1 ]; then
    mkdir -p "$BIN"
    for p in "${PROGS[@]}"; do
        if pgrep -x "$p" >/dev/null 2>&1; then
            say "$p is running; it keeps its old copy until you restart it."
        fi
        # Replace, never overwrite in place (see the top of this file).
        rm -f "$BIN/$p"
        cp "target/release/$p" "$BIN/$p"
        codesign --verify --strict "$BIN/$p"
        say "Installed $BIN/$p"
    done
fi
