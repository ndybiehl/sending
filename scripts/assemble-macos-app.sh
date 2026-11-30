#!/bin/bash
# Wrap the sending-gui binary in a macOS app bundle. Does not sign it and
# does not copy it to /Applications. scripts/build-macos-app.sh does both.
#
#   scripts/assemble-macos-app.sh [binary] [Sending.app]
#
# Defaults: target/release/sending-gui and target/Sending.app

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${1:-$ROOT/target/release/sending-gui}"
DEST="${2:-$ROOT/target/Sending.app}"

die() {
    printf '\033[1;31mError:\033[0m %s\n' "$*" >&2
    exit 1
}

[ "$(uname -s)" = Darwin ] || die "this script is for macOS"
[ -f "$BIN" ] || die "no binary at $BIN (build sending-gui first)"

ver="$(awk -F'"' '/^version = /{print $2; exit}' "$ROOT/Cargo.toml")"
[ -n "$ver" ] || ver="0.2.0"

rm -rf "$DEST"
mkdir -p "$DEST/Contents/MacOS" "$DEST/Contents/Resources"
cp "$BIN" "$DEST/Contents/MacOS/sending-gui"
chmod 755 "$DEST/Contents/MacOS/sending-gui"

cat >"$DEST/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Sending</string>
  <key>CFBundleDisplayName</key>
  <string>Sending</string>
  <key>CFBundleIdentifier</key>
  <string>com.ndybiehl.sending</string>
  <key>CFBundleVersion</key>
  <string>${ver}</string>
  <key>CFBundleShortVersionString</key>
  <string>${ver}</string>
  <key>CFBundleExecutable</key>
  <string>sending-gui</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.social-networking</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>Sending uses the microphone for voice calls.</string>
</dict>
</plist>
EOF

echo "$DEST"
