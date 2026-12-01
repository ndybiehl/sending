# Sending

Private voice calls between friends, played like a tabletop fantasy game.
Peer-to-peer, end-to-end encrypted, no accounts, no servers you have to trust,
no telemetry. Mac and Linux.

*Named for the old spell that carries your words to one friend far away, and
to no one else.*

Before your first call you create a character: a name, an ancestry, a class,
and six ability scores rolled 4d6-drop-the-lowest, **once, for keeps**. Your
friends are your party. You *cast Sending* to call one and *attune* to wait for
a call. Every call opens with a d20 roll, shows both character cards, and earns
XP toward new levels, titles, and name colours.

```
✦ SENDING ✦  linked with alice · direct 192.168.1.20:7600 · 03:12

╔═══════════════ YOU ═══════════════╗ ╔══════════════ alice ══════════════╗
║    /\       Brom Ironvoice        ║ ║   ___      Thalia                 ║
║   /✦ \      Dwarf Wizard 4        ║ ║  (^‿^)     Elf Bard 6             ║
║  (•_•)|     Apprentice            ║ ║  /|♪|\     Troubadour             ║
╚═══════════════════════════════════╝ ╚═══════════════════════════════════╝
Your d20: 20  NATURAL 20! Your Sending arrives with a peal of distant bells.
Runic seal ᚢᛈᛏᛉᛞᛚᛊᛇᚢᛗᚦᛟ
Safety no. 40417 88213 09256 61190 37702 15548 92031 77460 21985 63307 48122 05519
● SPEAKING you ▮▮▮▮▮···  alice ▮▮······  weave loss 0.0%
```

The game never touches the call: dice don't block or change anything, and the
encryption is the same as ever. See the [security precautions](docs/MANUAL.md#security-precautions).

Status: **milestone 1** — working two-person encrypted calls on a LAN (or any
reachable address), in a full-screen terminal app. See [Roadmap](#roadmap).

**Protocol version 2.** This version protects its handshakes in a way older
releases don't understand, so everyone you call needs to update (run the
install line again). A current Sending tells you when the other side is too
old, and sends the older one a message saying so (shown on its call screen
before the call ends by itself).

## User manual

A plain-language [user manual](docs/MANUAL.md) covers install, character
creation, the tavern, calls, levels, the safety number, networking, the
optional relay, troubleshooting, and every security precaution.

A PDF built from that file is published with the repository:

<https://github.com/ndybiehl/sending/releases/latest/download/Sending-User-Manual.pdf>

---

## Why

Mumble sounds good but is a server product with a lot of knobs, and its
voice channel is encrypted to the *server*, not to the person you're talking
to. Sending is the opposite trade-off: two people, one key each, encryption
end to end, almost nothing to configure.

Goals, in order: **privacy**, **clear audio**, **small enough to read**.

## Quick start

```sh
sending        # enter the tavern; the first time, create your character
```

**Inviting a friend takes two lines.** Press `i` in the tavern (or run
`sending invite`) and send your friend what it prints:

```sh
curl -fsSL https://raw.githubusercontent.com/ndybiehl/sending/main/install.sh | sh
sending join 'sending:<your id>@<your addresses>#<one-time code>'
```

Then press `a` to wait. When they run the second line you're connected and in
each other's party. The join line carries every address you have (home
network, Tailscale, and your public address if your router opens the port
automatically); their Sending tries them all. The code works once, within 7
days, so send it privately.

In the tavern: `i` invites a friend, `a` attunes (waits for a call from your
party), Enter casts Sending to the chosen friend, `r` recruits from a plain
sigil.

The same from the command line (old names still work):

```sh
sending invite                                  # aka: sigil (two lines to send)
sending join 'sending:...#...'                  # run the line a friend sent
sending recruit alice 'sending:abcd...@192.168.1.20:7600'   # aka: add
sending attune                                  # aka: listen
sending cast alice                              # aka: call
sending hero                                    # your character sheet
sending doctor                                  # aka: scry (who can reach me, and why)
```

On the call, compare the **safety number** out loud, at least the first six
of its twelve groups (both sides see the same 60 digits; the runic seal is
drawn from them, but is too short to rely on alone). If it matches, you are
talking to the key you saved, and nobody is in the middle.

Calls start in **push-to-talk** with sound off: your mic is live only while
you hold the key (space by default; `sending ptt-key` to change it). Two big
bars show MIC READY/LIVE/OFF and SOUND ON/OFF, and calls reconnect by
themselves if the line drops. Keys during a call: hold `space` to talk · `m`
mute · `s` sound on/off · `v` push-to-talk / voice activation
· `n` noise ward · `t` write a missive · `f` send a file or photo (or drag one
onto the window) · `y`/`x` accept/decline a file · `q` end the spell.

Options: `--vox`, `--input <device>`, `--output <device>` (see `sending devices`),
`--no-denoise`, `--bitrate`, `--jitter`, `--relay host:port`, `--no-card`,
`--save-dir <dir>`, `--unmuted`, `--sound-on`, `--no-router`, `--home <dir>`.

macOS will ask once for microphone access for your terminal app.

### Across the internet

* **Automatic:** while attuned, Sending asks your router (NAT-PMP or UPnP)
  to open the port, and invites carry your public address when it can. Same
  Wi-Fi and Tailscale addresses are always included.
* **Your own relay:** run `sending-relay` on a box you control (one install
  line on a Raspberry Pi) and `sending relay host:7601` on each computer.
  Calls that can't connect directly go through it and then **punch through
  to a direct path by themselves** (most home routers; not two symmetric or
  carrier-grade NATs, which simply stay on the relay). The relay only forwards
  ciphertext; keep it updated along with Sending, and once everyone is, run it
  with `--strict` so nobody can use it to send traffic to a forged address.
  `sending doctor` checks your side (port, router, relay).
* **By hand:** forward a UDP port (default 7600) and put your public address in
  the invite (`--addr`), or swap STUN-discovered addresses (`sending invite --stun`,
  which tells that STUN server your IP) and use `sending listen --punch <addr>`.

## Threat model

**Protected**

| Threat | How |
| --- | --- |
| Someone on the network (Wi-Fi, ISP, relay operator) listening in | Every packet is ChaCha20-Poly1305 encrypted with keys from a Noise handshake only the two of you can complete. |
| Recording now, breaking keys later | Fresh ephemeral X25519 keys per call (forward secrecy). Stealing your identity key later does not decrypt past calls. |
| Impersonation / man in the middle | The caller must already know the callee's public key (from the invite); the handshake fails for anyone else. The safety number lets you check the invite wasn't swapped. |
| Strangers calling you, port scanners | The listener answers only allow-listed keys. To anyone else (including someone who doesn't know your key) the port is silent. Every handshake carries a MAC keyed by your public key, so someone who doesn't know it can't even make Sending do any cryptographic work. |
| Handshake floods | Past 20 handshakes a second, the listener first hands out a cookie bound to the sender's address (as WireGuard does) and only works for handshakes that echo it, so floods from forged addresses cost nothing. |
| Tampering, replay, injection | Authenticated encryption per packet, a 64-bit explicit nonce, and a sliding replay window. Replayed handshakes are never confirmed (a timestamp plus a required authenticated packet), one the listener already answered gets no reply at all, and a stray one can't push out the real caller. |
| Inferring *what* you say from packet sizes | Opus runs at **constant bitrate**, so all voice packets are the same size. (Variable-bitrate encrypted VoIP has been shown to leak phrases.) |
| Inferring *when* you talk | Silent frames keep flowing while you're muted or not talking, so traffic looks the same either way. |
| A friend's screen text attacking your terminal | Character cards are strictly validated and every received string is stripped of control and escape characters before it is drawn. |
| Learning whether you share your character card | A fixed-size (256-byte) card packet is sent at the same moments in every call, empty with `--no-card`. |
| Someone forging your relay's answers | The relay echoes a random tag from each request; your friend is only ever told an address the relay itself confirmed, so a forger can't learn your friend's IP by having them probe it. |
| Your relay used to send traffic at someone else | With `--strict`, the relay only enrols addresses that echo a cookie it sent there, so a forged source address never becomes a forwarding target. |
| Hidden code, telemetry, accounts | None. No accounts, no phone-home, no analytics, no auto-update. The only network traffic is to your peer (and to a STUN server or relay only if you ask). The source is all here. |

**Not protected**

* **That a call happened.** Anyone watching the network sees two IP addresses
  exchanging ~40 kbit/s of UDP, and for how long. Use a VPN/Tor-capable
  transport if that matters to you (not built in).
* **IP addresses.** In a direct call your friend learns your IP. A relay
  learns both IPs and can tell when the same pair talks again (it sees a room
  tag derived from both keys, not the keys themselves).
* **A compromised computer.** Malware on either end can hear the microphone
  regardless of any encryption.
* **The invite channel.** If someone swaps the invite you're sent and you
  never compare safety numbers, you could be talking to them.
* **Your identity file.** `identity.key` in your config folder is your
  identity (stored with owner-only permissions). Anyone who copies it can pose
  as you in future calls, unless you protect it with `sending passphrase`
  (Argon2id + ChaCha20-Poly1305; asked once each time Sending starts).
* **Denial of service.** Anyone can still fill up your connection with traffic;
  Sending only makes sure that doing so costs your computer next to nothing.
* **Post-quantum attackers.** X25519 is not quantum-resistant.

## Design and why this stack

* **Language: Rust**, a native binary of a few MB. No Electron, no browser
  engine, no runtime. Memory safety matters for code that parses packets
  from the internet.
* **Crypto: the [Noise Protocol Framework](https://noiseprotocol.org/)**,
  `Noise_IK_25519_ChaChaPoly_BLAKE2s`, via [`snow`](https://github.com/mcginty/snow)
  using only the RustCrypto/dalek backends (no OpenSSL). Noise is the
  framework behind WireGuard, WhatsApp's transport and Lightning; it is
  small, formally analysed, and has no cipher negotiation to downgrade. IK fits
  a contact-list app exactly: the caller already knows who they're calling,
  so the callee never reveals anything to strangers. Nothing here is
  homemade crypto: we only frame Noise messages into UDP packets.
  * Why not WebRTC (DTLS-SRTP)? It's proven too, but it pulls in a huge stack
    (ICE, DTLS, SRTP, SDP) that is hard for one person to audit, and its
    identity model is certificate fingerprints in SDP. Noise gives the same
    guarantees in a few hundred lines we can read.
* **Transport: plain UDP**, one socket. Noise's stateless transport mode with
  an explicit nonce per packet, so loss and reordering are fine.
* **Audio: Opus** (the codec Mumble, Discord and WebRTC use), 48 kHz mono, 20 ms
  frames, 32 kbit/s CBR with in-band FEC, built from the vendored libopus
  source. A jitter buffer reorders packets and hides loss with FEC and
  packet-loss concealment.
* **Noise suppression + voice detection: RNNoise** via the pure-Rust port
  [`nnnoiseless`](https://github.com/jneem/nnnoiseless). No models downloaded
  at runtime.
* **Audio I/O: [`cpal`](https://github.com/RustAudio/cpal)** (CoreAudio on macOS,
  ALSA/PipeWire on Linux).
* **Identity:** an X25519 keypair; your ID is its public key in base32 with a
  2-byte checksum. Safety number: iterated BLAKE2b of both keys, 12 groups of 5 digits.

Wire format: [docs/PROTOCOL.md](docs/PROTOCOL.md).

Code layout:

| Crate | What | Depends on audio? |
| --- | --- | --- |
| `crates/sending-proto` | identities, invites, Noise handshake, encrypted transport, replay window, STUN, relay logic | no |
| `crates/sending` | the app: audio devices, Opus, RNNoise, jitter buffer, call engine, the character/dice rules (`hero.rs`), the full-screen terminal UI (`tui.rs`, `creation.rs`, `table.rs`), CLI | yes |
| `crates/sending-relay` | optional blind relay (≈60 lines around `sending-proto::relay`) | no |

## How to verify

* **Read it.** The security-relevant code is in `crates/sending-proto`:
  `session.rs` (handshake, listener, encrypted transport), `handshake.rs` (the
  handshake MACs and cookies), `replay.rs`, `identity.rs` (keys, invites) and
  `relay.rs`. The app crate is mostly audio and the game.
* **Run the tests:** `cargo test --all`. They make real UDP calls on
  localhost: a tone must cross the call; strangers, wrong keys, replayed
  handshakes, replayed or tampered packets must all fail; calls through the
  relay must work and punch through to direct (also on dual-stack sockets);
  forged relay answers must not be passed on; every parser is fed random and
  mutated bytes and must not panic.
* **Watch the wire:** `sudo tcpdump -n -X udp port 7600` during a call. You
  will see the one-byte packet type, the counter, and uniform-size ciphertext.
* **Check what it talks to:** with no `--stun`/`--relay`, the only peer address
  in any packet is the one you called (or that called you).
* **Dependencies:** `cargo tree`, and CI runs `cargo audit` on every push.
  `Cargo.lock` pins every dependency version and hash.

## Build

Rust 1.88+ (pinned in `rust-toolchain.toml`) and CMake (Opus is compiled from
vendored source).

```sh
# macOS
brew install cmake            # plus Rust from rustup.rs or `brew install rust`
# Debian/Ubuntu (ALSA for the terminal app; X11/GL for the desktop window)
sudo apt install build-essential cmake pkg-config libasound2-dev libssl-dev \
  libxcb1-dev libxkbcommon-dev libx11-dev libxcursor-dev libxrandr-dev \
  libxi-dev libgl1-mesa-dev libxinerama-dev libxfixes-dev
# Fedora
sudo dnf install gcc cmake pkgconf alsa-lib-devel openssl-devel libxcb-devel \
  libxkbcommon-devel libX11-devel mesa-libGL-devel

cargo build --release --locked
./target/release/sending --help
```

Run two copies on one machine with separate identities:
`sending --home /tmp/a ...` and `sending --home /tmp/b ...`.

On your own Mac, `scripts/build-macos-local.sh [--install]` builds and signs
the terminal programs with one stable local code-signing certificate (never
ad hoc), so the signature is the same on every rebuild; `--install` replaces
the files in `~/.local/bin` without disturbing a copy that is running.
`--dry-run` shows what it would do.

### Desktop window

`sending-gui` is the same calls in a window (macOS, Windows, and Linux). It
uses the same identity, party, character sheet, and relay as the terminal
app, and the same protocol, so a window can call a terminal and the other
way around.

The home page has one big button, **Start a party**. It opens your door and
copies an invite line to the clipboard for you to send to a friend. Your
friend pastes it into their window (Ctrl+V or Cmd+V anywhere, or **Paste an
invite**) and clicks **Join party**. Opening a `sending:` link does the same
on Linux (the `.desktop` file registers the scheme) and on Windows when the
link is passed to `sending-gui`. Everyone you have shared a table with is
listed under **Your party**, newest first, each with a Join button.

There is nothing to set up first. Without a character you sit in as a bard
named after your login, and **Make it yours** (or Edit) opens one screen
with name, ancestry, class, and colour. That sheet is the same file the
terminal uses, and editing it keeps your rolls and XP.

On a call, each person is a portrait card that glows while they speak. The
dock holds mute, deafen, and leave (M and O work too). The satchel next to
them opens a small tray with dice, files, and your level. Drop a file
anywhere on the window to share it. A roll plays on screen, then goes out
as an ordinary text line. The lock at the top right says the call is sealed
end to end; click it for the route and the safety number.

Settings has your microphone and speakers, open mic or push to talk, the
theme (obsidian by default, parchment for light), calm motion, sound cues,
and the save folder. The relay, echo cancel, noise suppression, automatic
gain (all three on by default), the global talk key, and your ID live in
its **Advanced** drawer.

`sending-gui --shots DIR` draws every major screen (home, an invite, the
character screen, the open party, a call, the tray, a roll, Settings and
Advanced, plus home and a call at 900x600) and writes one PNG per screen.
It does not open a microphone and it does not read or write your identity.
The current set is in [`docs/shots5/`](docs/shots5/).

Push to talk is the Space bar inside the window, or the Hold to talk button.
A global key (Right Alt unless you pick another) is off until you turn it
on. It only reads whether that key is down. It does not take the key away
from other apps, and it does not ask macOS for Accessibility or Input
Monitoring. If the system hides that read, Space inside the window still
works. On Linux the global key needs an X11 display (including XWayland).
A pure Wayland session keeps using Space in the window.

An incoming file asks you to take it or decline it. It is saved into the
folder from Settings, which has to exist already. Leave it blank to use
Downloads.

Sound cues (a roll, a level-up, an incoming file) are off until you turn
them on.

```sh
cargo build --release --locked -p sending-gui
./target/release/sending-gui
```

On a Mac, `scripts/build-macos-app.sh` builds it, signs it with that same
local certificate (no hardened runtime, microphone only), and installs
`/Applications/Sending.app`. Quit the app first. The script does not replace
a running copy.

Windows and Linux builds are published from GitHub Actions (`.github/workflows/gui.yml`)
on a `v*` tag or a manual run: a zip of `sending-gui.exe`, and a `.tar.gz`
with the Linux binary plus `sending-gui.desktop`. The macOS artifact from CI
is an unsigned bundle. The signed app is the one `build-macos-app.sh` makes
on your Mac.

Settings for the window (theme, devices, echo cancel, noise suppression,
automatic gain, push to talk, calm motion, sound cues, the global key, the
save folder, and the list of recent friends) are stored in `gui.txt` next
to `identity.key`. The relay stays in
`relay.txt`, shared with the terminal.

To try the app without any audio device (no microphone permission, nothing
played), set `SENDING_FAKE_AUDIO=1`: the "microphone" sends a quiet tone and
the "speaker" discards what arrives. Handy for two or three copies on one
machine (`--home`, `listen --port`, `--no-router`) to test calls, group calls
and reconnects.

### Reproducible builds

CI builds Linux x86_64 and macOS (Apple Silicon and Intel) on every push and
publishes SHA-256 checksums. To reproduce a binary:

1. Check out the same commit; use the pinned toolchain (`rust-toolchain.toml`)
   and `--locked` so `Cargo.lock` is honored exactly.
2. Build with path remapping so your home directory doesn't end up in the binary:
   ```sh
   SOURCE_DATE_EPOCH=1700000000 CARGO_INCREMENTAL=0 \
   RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=." \
     cargo build --release --locked --target <target>
   ```
3. Compare `shasum -a 256` with the CI artifact.

Bit-for-bit matches are expected on the same OS image and target; differences
across distros or Xcode versions come from the system C toolchain that builds
libopus. Fully hermetic builds (e.g. Nix) are on the roadmap.

## Roadmap

- [x] **M1:** identities, invites, safety numbers, Noise IK over UDP, Opus CBR +
      FEC, jitter buffer, RNNoise, voice activation / push-to-talk, mute, device
      choice, text lines, STUN discovery, hole punching, blind relay, tests, CI.
- [x] **The game:** character creation (ancestry, class, 4d6-drop-lowest rolled
      once), the tavern, encrypted character cards, opening d20, XP and levels,
      full-screen terminal UI.
- [x] **Files:** send and receive files and photos during a call, end-to-end
      encrypted, acknowledged and retransmitted, hash-checked before saving.
- [x] **Audio:** echo cancellation (WebRTC AEC3, pure-Rust port) so speakers
      work without headphones; band-limited (windowed-sinc) resampling.
- [x] **Mouse:** every on-screen key is a clickable button; click the MIC/SOUND
      bars; click a friend to choose and call.
- [x] **Global push-to-talk in the window** (opt-in, off by default; see Desktop window).
- [ ] **M2:** richer graphics in the terminal.
- [x] **Passphrase:** `sending passphrase` seals the identity key
      (Argon2id 64 MiB + ChaCha20-Poly1305).
- [x] **Relay rendezvous:** run your own relay (one install line on a
      Raspberry Pi, hardened systemd service); `sending relay host:port`.
      Calls fall back to it and then punch through to direct by themselves.
- [x] **Push-to-talk by default**, with your choice of key (`sending ptt-key`).
- [x] **Group calls:** party members call the host and join the same call
      (up to 13); per-speaker mixing, who's-talking list, group messages.
- [x] **Desktop window:** `sending-gui` on macOS, Windows, and Linux (same protocol as the terminal).
- [ ] **M3:** signed release binaries, Nix build.

Speakers work: echo cancellation is on by default (`e` toggles it during a
call). Headphones still sound best.

## License

[GPL-3.0-or-later](LICENSE). Copyleft is deliberate: anyone who ships a modified
build has to publish its source too, so a privacy tool can't quietly turn into
a closed one. All dependencies are under GPL-compatible licenses (MIT, Apache-2.0,
BSD-3-Clause).
