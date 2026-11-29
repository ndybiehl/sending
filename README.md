# Sending

Private voice calls between friends. Peer-to-peer, end-to-end encrypted, no
accounts, no servers you have to trust, no telemetry. Mac and Linux.

*Named for the old spell that carries your words to one friend far away, and
to no one else.*

```
$ sending call alice
Calling alice...
Connected to alice (192.168.1.20:7600, direct).
Safety number: 40417 88213 09256 61190 37702 15548 92031 77460 21985 63307 48122 05519
Read the first few digits to each other. If they differ, hang up.

● TALKING VOX you ▮▮▮▮▮    alice ▮▮       loss 0.0%  ns on
```

Status: **milestone 1** — working two-person encrypted calls on a LAN (or any
reachable address), from the terminal. See [Roadmap](#roadmap).

## User manual

A plain-language [user manual](docs/MANUAL.md) covers install, first-time
setup, calls, the safety number, networking, the optional relay,
troubleshooting, and the privacy model.

A PDF built from that file is published with the repository:

<https://github.com/ndybiehl/sending/releases/download/manual-v1/Sending-User-Manual.pdf>

---

## Why

Mumble sounds good but is a server product with a lot of knobs, and its
voice channel is encrypted to the *server*, not to the person you're talking
to. Sending is the opposite trade-off: two people, one key each, encryption
end to end, almost nothing to configure.

Goals, in order: **privacy**, **clear audio**, **small enough to read**.

## Quick start

```sh
# both of you, once
sending id                      # creates your identity, shows your ID
sending invite --addr 192.168.1.20:7600   # an invite with where to reach you

# swap invites out of band (in person, Signal, ...) and save each other
sending add alice 'sending:abcd...@192.168.1.20:7600'

# one of you listens, the other calls
sending listen                  # accepts calls from saved contacts only
sending call alice
```

On the call, compare the **safety number** out loud (both sides see the same
60 digits). If it matches, you are talking to the key you saved, and nobody is
in the middle.

Keys during a call: `m` mute · `v` switch voice activation / push-to-talk ·
`space` talk (held where the terminal reports key releases, otherwise tap on/off)
· `n` noise suppression · `t` send a text line · `q` hang up.

Options: `--ptt`, `--input <device>`, `--output <device>` (see `sending devices`),
`--no-denoise`, `--bitrate`, `--jitter`, `--relay host:port`, `--home <dir>`.

macOS will ask once for microphone access for your terminal app.

### Across the internet

* **Simplest:** one side forwards a UDP port (default 7600) on their router
  and puts their public address in the invite.
* **Hole punching (experimental):** each side learns its public address with
  `sending invite --stun` (this contacts a STUN server, which therefore sees your
  IP; it is opt-in). Swap those, then run `sending listen --punch <their addr>` and
  `sending call <invite with your friend's public addr>` at about the same time.
  Works through most home NATs, not through symmetric/carrier-grade NAT.
* **Relay (fallback):** run `sending-relay` on any box you control and use
  `--relay host:7601` on both sides. The relay only forwards ciphertext.

## Threat model

**Protected**

| Threat | How |
| --- | --- |
| Someone on the network (Wi-Fi, ISP, relay operator) listening in | Every packet is ChaCha20-Poly1305 encrypted with keys from a Noise handshake only the two of you can complete. |
| Recording now, breaking keys later | Fresh ephemeral X25519 keys per call (forward secrecy). Stealing your identity key later does not decrypt past calls. |
| Impersonation / man in the middle | The caller must already know the callee's public key (from the invite); the handshake fails for anyone else. The safety number lets you check the invite wasn't swapped. |
| Strangers calling you, port scanners | The listener answers only allow-listed keys. To anyone else (including someone who doesn't know your key) the port is silent. |
| Tampering, replay, injection | Authenticated encryption per packet, a 64-bit explicit nonce, and a sliding replay window. Replayed handshakes are never confirmed (a timestamp plus a required authenticated packet). |
| Inferring *what* you say from packet sizes | Opus runs at **constant bitrate**, so all voice packets are the same size. (Variable-bitrate encrypted VoIP has been shown to leak phrases.) |
| Inferring *when* you talk | Silent frames keep flowing while you're muted or not talking, so traffic looks the same either way. |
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
  as you in future calls. It is not passphrase-protected yet.
* **Denial of service.** Anyone can flood your UDP port.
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
| `crates/sending` | the app: audio devices, Opus, RNNoise, jitter buffer, call engine, CLI | yes |
| `crates/sending-relay` | optional blind relay (≈60 lines around `sending-proto::relay`) | no |

## How to verify

* **Read it.** The security-relevant code is `crates/sending-proto/src/session.rs`
  (handshake + transport, ~400 lines) and `replay.rs`. Everything else is audio.
* **Run the tests:** `cargo test --all`. They make real UDP calls on
  localhost: a tone must cross the call; strangers, wrong keys, replayed
  handshakes, replayed or tampered packets must all fail; calls through the
  relay must work.
* **Watch the wire:** `sudo tcpdump -n -X udp port 7600` during a call. You
  will see the one-byte packet type, the counter, and uniform-size ciphertext.
* **Check what it talks to:** with no `--stun`/`--relay`, the only peer address
  in any packet is the one you called (or that called you).
* **Dependencies:** `cargo tree`, and CI runs `cargo audit` on every push.
  `Cargo.lock` pins every dependency version and hash.

## Build

Rust 1.85+ (pinned in `rust-toolchain.toml`) and CMake (Opus is compiled from
vendored source).

```sh
# macOS
brew install cmake            # plus Rust from rustup.rs or `brew install rust`
# Debian/Ubuntu
sudo apt install build-essential cmake pkg-config libasound2-dev
# Fedora
sudo dnf install gcc cmake pkgconf alsa-lib-devel

cargo build --release --locked
./target/release/sending --help
```

Run two copies on one machine with separate identities:
`sending --home /tmp/a ...` and `sending --home /tmp/b ...`.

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
- [ ] **M2:** a small native window (one screen: contact, call, mute, PTT key),
      global push-to-talk hotkey, echo cancellation (WebRTC AEC3) so speakers
      work without headphones, better resampling.
- [ ] **M3:** passphrase-encrypted identity file, automatic hole punching via
      the relay as a rendezvous, signed release binaries, Nix build.

Use headphones for now: there is no echo cancellation yet.

## License

[GPL-3.0-or-later](LICENSE). Copyleft is deliberate: anyone who ships a modified
build has to publish its source too, so a privacy tool can't quietly turn into
a closed one. All dependencies are under GPL-compatible licenses (MIT, Apache-2.0,
BSD-3-Clause).
