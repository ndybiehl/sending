#!/bin/bash
# Build the Sending desktop app on this Mac, sign it with the same local
# certificate the command-line build uses ("GrokBar Local Dev"), install
# /Applications/Sending.app, and zip that app for handoff.
#
#   scripts/build-macos-app.sh
#   scripts/build-macos-app.sh --dry-run
#   scripts/build-macos-app.sh --zip-only
#
# --zip-only builds, signs, and zips, and does not copy anything into
# /Applications. Use it when Sending.app is already running.
#
# Never signs ad hoc and never falls back to another identity. Installing
# removes the old bundle and copies a new one (a new inode), so a running
# copy is not overwritten. Quit Sending.app before running this.
#
# Environment (all optional, same names as scripts/build-macos-local.sh):
#   SENDING_SIGN_IDENTITY       certificate name   (default: GrokBar Local Dev)
#   SENDING_SIGN_KEYCHAIN       keychain file      (default: ~/.grokbar-signing/grokbar-signing.keychain-db)
#   SENDING_SIGN_PASSWORD_FILE  keychain password  (default: ~/.grokbar-signing/.kcpass)
#   SENDING_APP_ZIP             zip to write       (default: ~/.sending-merge/Sending-GUI-latest.zip)

set -euo pipefail

IDENTITY="${SENDING_SIGN_IDENTITY:-GrokBar Local Dev}"
KEYCHAIN="${SENDING_SIGN_KEYCHAIN:-$HOME/.grokbar-signing/grokbar-signing.keychain-db}"
PASSWORD_FILE="${SENDING_SIGN_PASSWORD_FILE:-$HOME/.grokbar-signing/.kcpass}"
ZIP="${SENDING_APP_ZIP:-$HOME/.sending-merge/Sending-GUI-latest.zip}"

dry=0
zip_only=0
for a in "$@"; do
    case "$a" in
    --dry-run) dry=1 ;;
    --zip-only) zip_only=1 ;;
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
    say "Dry run: nothing is built, signed, installed, or zipped."
    echo "    would build:   cargo build --release --locked -p sending-gui"
    echo "    would unlock:  $KEYCHAIN (password from $PASSWORD_FILE)"
    echo "    would require: a code-signing identity named \"$IDENTITY\" in it (no ad-hoc fallback)"
    echo "    would sign:    target/Sending.app (binary, then the bundle; no hardened runtime)"
    if [ "$zip_only" = 1 ]; then
        echo "    would install: (skipped, --zip-only)"
    else
        echo "    would install: /Applications/Sending.app (remove, then copy)"
    fi
    echo "    would zip:     $ZIP"
    exit 0
fi

say "Building sending-gui (release)..."
# Only this package. A release rebuild of the terminal binary would replace
# a copy that might be in a call.
cargo build --release --locked -p sending-gui

say "Unlocking the signing keychain..."
security unlock-keychain -p "$(cat "$PASSWORD_FILE")" "$KEYCHAIN" >/dev/null 2>&1 ||
    die "could not unlock $KEYCHAIN (check $PASSWORD_FILE)"
security find-identity -p codesigning "$KEYCHAIN" 2>/dev/null | grep -qF "\"$IDENTITY\"" ||
    die "no code-signing identity \"$IDENTITY\" in $KEYCHAIN; not signing ad hoc"

say "Assembling Sending.app..."
APP="$(scripts/assemble-macos-app.sh target/release/sending-gui target/Sending.app)"

sign() {
    # No hardened runtime and no extra entitlements. The only permission
    # the app asks for is the microphone, via Info.plist, when a call opens it.
    codesign --force --sign "$IDENTITY" --keychain "$KEYCHAIN" --timestamp=none \
        --identifier "com.ndybiehl.sending" "$1"
}

say "Signing as \"$IDENTITY\"..."
sign "$APP/Contents/MacOS/sending-gui"
sign "$APP"
codesign --verify --strict --deep "$APP"
codesign -dv "$APP" 2>&1 | grep -E '^(Identifier|Authority|Signature)' || true

if [ "$zip_only" = 1 ]; then
    say "Skipping /Applications (--zip-only)."
elif [ ! -w /Applications ]; then
    die "/Applications is not writable from this account. The signed app is at $APP"
elif pgrep -f "/Applications/Sending.app/Contents/MacOS/sending-gui" >/dev/null 2>&1; then
    die "Sending.app is running. Quit it, then run this again, or pass --zip-only. A running copy is not replaced."
else
    say "Installing /Applications/Sending.app..."
    rm -rf /Applications/Sending.app
    cp -R "$APP" /Applications/Sending.app
    codesign --verify --strict --deep /Applications/Sending.app
fi

say "Zipping $ZIP..."
mkdir -p "$(dirname "$ZIP")"
rm -f "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"
if [ "$zip_only" = 1 ]; then
    say "Left /Applications/Sending.app alone."
else
    say "Installed /Applications/Sending.app"
fi
say "Zip: $ZIP"
