#!/bin/sh
# Install Sending: private, peer-to-peer, end-to-end encrypted voice calls.
#
#   curl -fsSL https://raw.githubusercontent.com/ndybiehl/sending/main/install.sh | sh
#
# Builds from source (so you run exactly what is in the public repo) and puts
# `sending`, `sending-gui`, and `sending-relay` in ~/.local/bin. Run it again
# to update. Windows users: download the desktop zip from the GitHub releases
# page instead of this script.
# Nothing is installed system-wide except build tools your package manager
# provides (on Linux it may ask for your password for that step).
#
# Options (environment variables):
#   SENDING_BIN=/some/dir   where to put the programs (default ~/.local/bin)
#   SENDING_SRC=/some/dir   where to keep the source (default ~/.local/share/sending/src)
#   SENDING_REF=main        branch or tag to build
#   SENDING_RELAY=1         build only the relay (for a Raspberry Pi or server;
#                           no audio libraries needed)
#   SENDING_RELAY_SERVICE=1 with SENDING_RELAY=1 on Linux: install it as a
#                           locked-down systemd service on UDP port 7601
#   SENDING_RELAY_STRICT=1  with the service: run it with --strict (only
#                           clients that prove their address; every friend
#                           needs a current Sending)

set -eu

REPO="https://github.com/ndybiehl/sending.git"
REF="${SENDING_REF:-main}"
SRC="${SENDING_SRC:-$HOME/.local/share/sending/src}"
BIN="${SENDING_BIN:-$HOME/.local/bin}"
RELAY_ONLY="${SENDING_RELAY:-0}"
RELAY_SERVICE="${SENDING_RELAY_SERVICE:-0}"
RELAY_STRICT="${SENDING_RELAY_STRICT:-0}"

say() { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m==>\033[0m %s\n' "$*"; }
die() {
    printf '\033[1;31mError:\033[0m %s\n' "$*" >&2
    exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

os=$(uname -s)
case "$os" in
Darwin | Linux) ;;
*) die "This installer builds on macOS and Linux. On Windows, download the desktop zip from https://github.com/ndybiehl/sending/releases" ;;
esac

# ---------------------------------------------------------------- tools ---
if [ "$os" = Darwin ]; then
    if ! xcode-select -p >/dev/null 2>&1; then
        say "Apple's command line tools are needed. A window will open: click Install."
        say "When it finishes, run this same command again."
        xcode-select --install >/dev/null 2>&1 || true
        exit 1
    fi
    if [ "$RELAY_ONLY" != 1 ] && ! have cmake; then
        if have brew; then
            say "Installing CMake with Homebrew..."
            brew install cmake
        else
            say "Installing CMake (Python user package)..."
            python3 -m pip install --user --quiet cmake ||
                die "Couldn't install CMake. Install Homebrew (https://brew.sh) and run this again."
            PATH="$(python3 -m site --user-base)/bin:$PATH"
        fi
    fi
else
    missing=""
    have cc || missing="$missing compiler"
    have git || missing="$missing git"
    if [ "$RELAY_ONLY" != 1 ]; then
        # The relay needs no audio; only the full app needs these.
        have cmake || missing="$missing cmake"
        have pkg-config || missing="$missing pkg-config"
        if have pkg-config && ! pkg-config --exists alsa 2>/dev/null; then
            missing="$missing alsa-headers"
        fi
        # The desktop window (glow) links Wayland or X11, plus OpenGL.
        if have pkg-config && ! pkg-config --exists x11 wayland-client 2>/dev/null; then
            missing="$missing gui"
        fi
    fi
    if [ -n "$missing" ]; then
        say "Installing build tools:$missing"
        SUDO=""
        if [ "$(id -u)" -ne 0 ]; then
            have sudo || die "Need root to install:$missing (install sudo, or run as root)."
            SUDO="sudo"
        fi
        if have apt-get; then
            $SUDO apt-get update -qq
            $SUDO apt-get install -y -qq build-essential cmake pkg-config libasound2-dev libssl-dev \
                libwayland-dev libxcb1-dev libxkbcommon-dev libx11-dev libxcursor-dev \
                libxrandr-dev libxi-dev libgl1-mesa-dev libxinerama-dev libxfixes-dev git curl
        elif have dnf; then
            $SUDO dnf install -y -q gcc gcc-c++ make cmake pkgconf-pkg-config alsa-lib-devel openssl-devel \
                wayland-devel libxcb-devel libxkbcommon-devel libX11-devel libXcursor-devel \
                libXrandr-devel libXi-devel mesa-libGL-devel libXinerama-devel libXfixes-devel git curl
        elif have pacman; then
            $SUDO pacman -S --needed --noconfirm base-devel cmake pkgconf alsa-lib openssl \
                wayland libxcb libxkbcommon libx11 libxcursor libxrandr libxi mesa libxinerama libxfixes git curl
        elif have zypper; then
            $SUDO zypper --non-interactive install gcc gcc-c++ make cmake pkg-config alsa-devel libopenssl-devel \
                wayland-devel libxcb-devel libxkbcommon-devel libX11-devel libXcursor-devel \
                libXrandr-devel libXi-devel Mesa-libGL-devel libXinerama-devel libXfixes-devel git curl
        elif have apk; then
            $SUDO apk add build-base cmake pkgconf alsa-lib-dev openssl-dev \
                wayland-dev libxcb-dev libxkbcommon-dev libx11-dev libxcursor-dev \
                libxrandr-dev libxi-dev mesa-dev libxinerama-dev libxfixes-dev git curl
        else
            die "Please install a C compiler, cmake, pkg-config, git, the ALSA headers, and the X11/OpenGL headers, then run this again."
        fi
    fi
fi

# ----------------------------------------------------------------- Rust ---
if [ -f "$HOME/.cargo/env" ]; then . "$HOME/.cargo/env"; fi
# Homebrew's rustup keeps cargo next to rustup but off PATH.
if ! have cargo && have rustup; then
    PATH="$(dirname "$(command -v rustup)"):$PATH"
fi
for d in /opt/homebrew/opt/rustup/bin /usr/local/opt/rustup/bin; do
    if ! have cargo && [ -x "$d/cargo" ]; then PATH="$d:$PATH"; fi
done
if ! have cargo; then
    say "Installing Rust (rustup, into ~/.cargo)..."
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs |
        sh -s -- -y --profile minimal --default-toolchain none --no-modify-path >/dev/null
    . "$HOME/.cargo/env"
elif ! have rustup; then
    warn "Using your existing Rust ($(cargo --version)); Sending needs 1.88 or newer."
fi

# --------------------------------------------------------------- source ---
if [ -d "$SRC/.git" ]; then
    say "Updating the source in $SRC..."
    git -C "$SRC" fetch -q --depth 1 origin "$REF"
    git -C "$SRC" checkout -q --force FETCH_HEAD
else
    say "Downloading the source to $SRC..."
    mkdir -p "$(dirname "$SRC")"
    git clone -q --depth 1 --branch "$REF" "$REPO" "$SRC"
fi

# ---------------------------------------------------------------- build ---
say "Building (a few minutes the first time; longer on a Raspberry Pi)..."
cd "$SRC"
if [ "$RELAY_ONLY" = 1 ]; then
    cargo build --release --locked --quiet -p sending-relay
    progs="sending-relay"
else
    cargo build --release --locked --quiet
    progs="sending sending-relay sending-gui"
fi
mkdir -p "$BIN"
# Replace (not overwrite) so macOS never runs a binary with a stale signature.
for f in $progs; do
    rm -f "$BIN/$f"
    cp "target/release/$f" "$BIN/$f"
done

# ----------------------------------------------------------------- PATH ---
on_path=yes
case ":$PATH:" in
*":$BIN:"*) ;;
*) on_path=no ;;
esac
if [ "$on_path" = no ]; then
    line="export PATH=\"$BIN:\$PATH\""
    for rc in "$HOME/.zshrc" "$HOME/.bashrc" "$HOME/.profile"; do
        case "$rc" in
        */.zshrc) [ "$os" = Darwin ] || [ -f "$rc" ] || continue ;;
        */.bashrc) [ -f "$rc" ] || continue ;;
        esac
        grep -qsF "$line" "$rc" || printf '\n# Sending\n%s\n' "$line" >>"$rc"
    done
fi

if [ "$RELAY_ONLY" = 1 ]; then
    echo
    say "sending-relay $("$BIN/sending-relay" --version | awk '{print $2}') is installed in $BIN."
    if [ "$RELAY_SERVICE" = 1 ] && [ "$os" = Linux ] && have systemctl; then
        SUDO=""
        [ "$(id -u)" -ne 0 ] && SUDO="sudo"
        say "Installing the systemd service (sending-relay, UDP port 7601)..."
        $SUDO install -m 0755 "$BIN/sending-relay" /usr/local/bin/sending-relay
        if [ "$RELAY_STRICT" = 1 ]; then
            sed 's|^ExecStart=\(.*sending-relay .*\)$|ExecStart=\1 --strict|' \
                "$SRC/scripts/sending-relay.service" >"$SRC/target/sending-relay.service"
        else
            cp "$SRC/scripts/sending-relay.service" "$SRC/target/sending-relay.service"
        fi
        $SUDO install -m 0644 "$SRC/target/sending-relay.service" /etc/systemd/system/sending-relay.service
        $SUDO systemctl daemon-reload
        $SUDO systemctl enable --now sending-relay
        $SUDO systemctl restart sending-relay
        say "Running. Check it with: systemctl status sending-relay"
    else
        echo "    Run it with: $BIN/sending-relay   (listens on UDP 0.0.0.0:7601)"
        echo "    Or as a service: curl -fsSL .../install.sh | SENDING_RELAY=1 SENDING_RELAY_SERVICE=1 sh"
    fi
    echo "    Forward UDP port 7601 on your router to this machine, then on each computer run:"
    echo "        sending relay <your public hostname or IP>:7601"
    exit 0
fi

if [ "$os" = Linux ]; then
    deskdir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    mkdir -p "$deskdir"
    sed "s|^Exec=.*|Exec=$BIN/sending-gui|" "$SRC/packaging/sending-gui.desktop" \
        >"$deskdir/sending-gui.desktop"
fi

echo
say "Sending $("$BIN/sending" --version | awk '{print $2}') is installed."
echo "    Desktop window: $BIN/sending-gui"
if [ "$on_path" = no ]; then
    echo "    Open a NEW terminal window, then paste the 'sending join ...' line you were sent."
    echo "    (Or right now, in this window: $BIN/sending join '...')"
else
    echo "    Now paste the 'sending join ...' line you were sent."
fi
echo "    The first call asks for microphone access for your terminal app."
echo "    The desktop window asks for the microphone once, for Sending itself."
