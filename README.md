# Sending

Private voice calls between friends, played like a tabletop fantasy game.
Peer-to-peer, end-to-end encrypted, no accounts, no servers you have to trust,
no telemetry. Mac, Linux and Windows.

*Named for the old spell that carries your words to one friend far away, and
to no one else.*

<p align="center">
  <img src="docs/shots6/call-tray.png" alt="A call in the Sending window: portraits of five friends, with the side panel open" width="860">
</p>

* **Start a party, send one line, talk.** No sign-up, no server, no settings
  to fiddle with first.
* **Your friends are a party.** Everyone has a character: an ancestry, a
  class, and a level that grows the more you talk.
* **Play a short D&D quest while you chat.** A built-in Dungeon Master runs
  10 to 20 minute adventures for everyone on the call. It works offline and
  needs no account, no API key, and no AI service.

The game never touches the call itself: dice, files and quests ride on the
same encrypted line, and nothing about them changes the voice path. See the
[security precautions](docs/MANUAL.md#security-precautions).

> **Protocol version 2.** This version protects its handshakes in a way older
> releases don't understand, so everyone you call needs to update. A current
> Sending tells you when the other side is too old.

## Contents

[Install](#install) · [Your first call](#your-first-call) ·
[The window](#the-window) · [Characters and levels](#characters-classes-and-levels) ·
[Quest](#quest-a-short-adventure-run-by-a-computer-dungeon-master) ·
[Terminal and command line](#terminal-app-and-command-line) ·
[Across the internet](#across-the-internet) · [Privacy](#threat-model) ·
[Build](#build) · [User manual](#user-manual)

## Install

### macOS

**The signed app (recommended).** Get `Sending-GUI-latest.zip` from whoever
built it for you, double-click it, and drag **Sending.app** into
Applications. It is signed with its builder's own developer certificate, not
notarized by Apple, so macOS asks once: right-click the app, choose **Open**,
and confirm. Allow microphone access when asked.

Making that zip on your own Mac is one command (it also installs the app into
`/Applications`; add `--zip-only` to just make the zip):

```sh
git clone https://github.com/ndybiehl/sending.git && cd sending
scripts/build-macos-app.sh
```

It signs with a stable local certificate and writes the zip for handing to a
friend; see the comments at the top of the script for the options.

**Or let the installer do it.** This builds from the public source (so you run
exactly what is in the repository) and puts `sending`, `sending-gui` and
`sending-relay` in `~/.local/bin`. Run it again to update.

```sh
curl -fsSL https://raw.githubusercontent.com/ndybiehl/sending/main/install.sh | sh
```

The first build takes a few minutes. On a Mac it asks for Apple's command line
tools if you lack them, and installs CMake.

### Linux

Run the same one-liner above (it asks your package manager for a compiler,
CMake and the audio and window libraries, which may need your password). It
also adds a launcher entry and registers `sending:` links. Tagged releases on
the [Releases page](https://github.com/ndybiehl/sending/releases) carry a
`.tar.gz` with the Linux window.

### Windows

Download `sending-gui-windows-x86_64.zip` from the
[Releases page](https://github.com/ndybiehl/sending/releases) and run
`sending-gui.exe`.

Building by hand is covered under [Build](#build).

## Your first call

Two Macs (or any two computers) connect with one pasted line. Nothing is
installed on a server and neither of you needs an account.

1. **Both of you** open Sending. The first time, you are seated as a bard
   named after your login. **Make it yours** opens one screen for a name,
   ancestry, class and colour. Your six ability scores are rolled once, for
   keeps.
2. **You** click **Start a party**. Sending opens your door and copies an
   invite line to the clipboard. Send it to your friend by any private
   channel (a message, an email). It works once, within 7 days.
3. **Your friend** pastes it anywhere in their window (Cmd+V or Ctrl+V), or
   clicks **Paste an invite**, then **Join party**. Opening a `sending:` link
   does the same.
4. You are connected. The lock at the top right says the call is sealed; click
   it to see the route and the **safety number**. Read the first few groups
   aloud together. If they match, nobody is in the middle.

After that, everyone you have shared a table with is listed under **Your
party**, newest first, each with a **Join** button, so the next call is one
click.

<table>
  <tr>
    <td width="50%"><img src="docs/shots6/home.png" alt="Home: Start a party, Paste an invite, and your recent friends"></td>
    <td width="50%"><img src="docs/shots6/invite.png" alt="Pasting an invite from a friend"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home: <b>Start a party</b>, <b>Paste an invite</b>, recent friends</sub></td>
    <td align="center"><sub>An invite from a friend, one click from joining</sub></td>
  </tr>
</table>

**How two Macs find each other.** The invite carries every address you have:
your home network, Tailscale if you use it, and your public address when your
router agrees to open the port automatically (NAT-PMP or UPnP). Your friend's
Sending tries them all. On the same Wi-Fi it just works. Across the internet
it works through most home routers; if yours won't cooperate, see
[Across the internet](#across-the-internet) for a relay or a forwarded port.
Run `sending doctor` any time to see what can reach you and why.

## The window

On a call, everyone is a big portrait card that glows while they speak. The
dock holds **mute**, **deafen** (M and O work too) and **leave**, plus **Hold
to talk** in push-to-talk mode. Drop a file anywhere on the window to share
it.

The satchel button opens the side panel:

| Tab | What it does |
| --- | --- |
| **Dice** | A d20 and d4 through d100. The roll plays on screen and goes to the table as a text line. |
| **Files** | Drag a file in to offer it. Incoming files ask you to take or decline them. Progress shows here. |
| **Quest** | Start or join a short adventure run by the built-in Dungeon Master. [More below.](#quest-a-short-adventure-run-by-a-computer-dungeon-master) |
| **Journey** | Your level, title and XP bar. |

If you hold the door, the panel also offers **Invite another friend**.

<table>
  <tr>
    <td width="50%"><img src="docs/shots6/dice.png" alt="A d20 roll playing over the call"></td>
    <td width="50%"><img src="docs/shots6/character.png" alt="The character screen: name, ancestry, class and colour"></td>
  </tr>
  <tr>
    <td align="center"><sub>A d20 roll, seen by the whole table</sub></td>
    <td align="center"><sub>Make it yours: name, ancestry, class, colour</sub></td>
  </tr>
</table>

**Settings** holds your microphone and speakers, open mic or push-to-talk,
the theme (obsidian by default, parchment for light), calm motion, sound cues
and the save folder. The relay, echo cancellation, noise suppression,
automatic gain, the global talk key and your ID live in its **Advanced**
drawer. Everything is stored in `gui.txt` next to `identity.key`.

Push to talk is the Space bar inside the window, or the Hold to talk button.
A global key (Right Alt unless you pick another) is off until you turn it on;
it only reads whether that key is down and never asks macOS for Accessibility
or Input Monitoring. The window and the terminal app share the same identity,
party, character and protocol, so one can call the other.

macOS asks once for microphone access.

## Characters, classes and levels

Your character is the same file in the window and the terminal.

* **Ancestry:** Human, Elf, Dwarf, Halfling, Gnome, Half-Elf, Half-Orc.
* **Class:** Barbarian, Bard, Cleric, Druid, Fighter, Monk, Paladin, Ranger,
  Rogue, Sorcerer, Warlock, Wizard. Each has its own portrait sigil and
  colour.
* **Level:** 1 to 20. Every call earns XP (more the longer you stay, with a
  bonus for a natural 20 on the opening roll), and quests earn more. A new
  level brings a new title. Editing your character keeps your rolls and XP.

Without a character you can still call and play: you are a plain adventurer
("Just a voice for now") with a generic kit.

## Quest: a short adventure run by a computer Dungeon Master

Quest is a small game of D&D for everyone on the call, in the **Quest** tab.
There is no AI service: the Dungeon Master is part of the app, works offline,
and tells hand-written stories that change a little every time you play.

### How to play

1. Open the **Quest** tab and pick a quest, or press **Surprise me**.
2. **Pick one piece of gear.** Each class has three, each with a real effect
   (a bonus to some skills, a once-per-quest reroll, fewer hits taken, and so
   on). Your last pick is remembered.
3. **Gather the party.** The person who started is the leader. Friends on the
   call get an invite in their Quest tab and click **Join**. Playing alone is
   fine. Press **Begin the quest** when everyone is in.
4. **Each scene** gives a few choices. Everyone taps to vote, and you can see
   who picked what; the most votes wins, or the leader can **Decide now**.
   Some choices only open up for certain classes (a Druid can ask the bats the
   way, a Rogue can pick the lock).
5. **Skill checks.** A choice may call for a d20 roll plus your modifier
   against a difficulty. The best-suited hero rolls, on screen, for everyone
   to see. A natural 20 always succeeds; a natural 1 always fails. You can
   call on your class talent once per quest to roll with advantage or get a
   boost.
6. **Combat.** Fights are turn-based. The monster is scaled to your party and
   shows what it plans to do next, so you can coordinate. Each round, everyone
   secretly picks: **Attack**, your class **Talent**, **Defend**, **Tend
   wounds**, or a **Potion** for a friend. Then the dice fall together.
7. **The epilogue** tells how it ended (a win, a narrow escape, or a defeat),
   hands out loot flavor, and pays **XP** straight into your Journey: more
   for a success, a bonus for every skill check you passed and every natural
   20. Leaving early still pays a little.

If someone drops off the call, the quest carries on without them; if the
leader drops, the others are told and the quest ends. Everyone can leave at
any time.

<table>
  <tr>
    <td width="50%"><img src="docs/shots6/quest-menu.png" alt="The Quest tab: pick a quest or press Surprise me"></td>
    <td width="50%"><img src="docs/shots6/quest-gear.png" alt="Picking a piece of gear before the quest"></td>
  </tr>
  <tr>
    <td align="center"><sub>Pick a quest, or <b>Surprise me</b></sub></td>
    <td align="center"><sub>Choose your gear; your class and race shape the rest</sub></td>
  </tr>
  <tr>
    <td><img src="docs/shots6/quest-scene.png" alt="A scene with choices and who voted for each"></td>
    <td><img src="docs/shots6/quest-check.png" alt="A skill check: d20 plus a modifier against a difficulty"></td>
  </tr>
  <tr>
    <td align="center"><sub>A scene: vote on what to do (class-gated choices too)</sub></td>
    <td align="center"><sub>A skill check, rolled on screen for everyone</sub></td>
  </tr>
  <tr>
    <td><img src="docs/shots6/quest-fight.png" alt="Combat against a Goblin Boss that shows its next move"></td>
    <td><img src="docs/shots6/quest-epilogue.png" alt="The epilogue with loot and the XP awarded"></td>
  </tr>
  <tr>
    <td align="center"><sub>Combat: the monster shows its next move</sub></td>
    <td align="center"><sub>Epilogue: the story's end, loot, and XP</sub></td>
  </tr>
</table>

### The quests

| Quest | The hook |
| --- | --- |
| **The Goblin Cave Rescue** | An apprentice has been snatched by goblins. Follow the trail to their cave and bring everyone home. |
| **The Haunted Mill** | The mill on Windlass Hill grinds by itself at midnight. Find out why, and whose voice is in the wheel. |
| **The Missing Caravan** | A wagon train never reached Stonebridge. Follow the road, find the wagons, find out why. |
| **The Tavern Brawl Mystery** | Somebody stole the Gilded Goose's prize cask, started a brawl, and fled. Find them before closing time. |
| **The Dragon-Egg Heist** | A terrible idea that pays very well: swipe a dragon's egg from the lair on Cinder Peak. |
| **The Drowned Shrine** | Low tide has uncovered a shrine nobody remembers, and its bell is ringing under the waves. |

Each has 4 to 5 scenes with branching choices, class-only options, skill
checks and at least one fight. Names, monsters, loot and a twist are picked
fresh from the run's seed, so a replay is not the same story.

### What your character changes

* **Class** gives you skills, a combat kit, a once-per-quest talent (a
  Druid's wild shape and healing, a Rogue's sneak attack, a Wizard's spells, a
  Cleric's healing and turn undead, and so on for all twelve), and which
  choices open for you.
* **Race** gives one small passive (for example, sharper senses or a bit more
  toughness).
* **Level** raises your hit points and modifiers and strengthens your talent.
* **Gear** adds one more effect of your choosing.

### Under the hood

Quests are plain JSON files (`crates/sending-gui/quests/`), checked on load
for broken links, unreachable scenes and missing endings, so adding a story
needs no code. Drop your own `.json` files in a `quests` folder inside your
Sending config folder (next to `identity.key`) and they appear in the list;
anyone who joins needs the same file. The rules engine is pure and unit-tested,
and one machine (the leader's) decides every roll, so all windows show the
same story. Quest messages travel as ordinary encrypted text lines on the
call, prefixed `~Q1 ` and hidden from the chat. A friend on an older build
without Quest would see them as odd text lines, so update everyone before
playing. The Dungeon Master sits behind a small `Dm` trait, so a smarter
narrator could be plugged in later without touching the rules.

## Terminal app and command line

The same calls work in a full-screen terminal app (`sending`), with the tavern,
the character card exchange and an opening d20. Run it with no command to
enter the tavern. In the tavern: `i` invites a friend, `a` attunes (waits for
a call from your party), Enter casts Sending to the chosen friend, `r`
recruits from a plain sigil.

```
✦ SENDING ✦  linked with alice · direct 192.168.1.20:7600 · 03:12

╔═══════════════ YOU ═══════════════╗ ╔══════════════ alice ══════════════╗
║    /\       Brom Ironvoice        ║ ║   ___      Thalia                 ║
║   /✦ \      Dwarf Wizard 4        ║ ║  (^‿^)     Elf Bard 6             ║
║  (•_•)|     Apprentice            ║ ║  /|♪|\     Troubadour             ║
╚═══════════════════════════════════╝ ╚═══════════════════════════════════╝
Your d20: 20  NATURAL 20! Your Sending arrives with a peal of distant bells.
```

The same from the command line (the older names still work):

```sh
sending invite                                  # two lines to send a friend (aka: sigil)
sending join 'sending:...#...'                  # run the line a friend sent you
sending recruit alice 'sending:abcd...@192.168.1.20:7600'   # add a friend by hand (aka: add)
sending attune                                  # wait for a call (aka: listen)
sending cast alice                              # call a friend (aka: call)
sending hero                                    # your character sheet
sending devices                                 # list microphones and speakers
sending doctor                                  # who can reach me, and why (aka: scry)
```

On a call, compare the **safety number** out loud, at least the first six of
its twelve groups. Calls start in **push-to-talk** with sound off: hold space
(or `sending ptt-key` to change it). Keys during a call: hold `space` to talk
· `m` mute · `s` sound on/off · `v` push-to-talk / voice activation · `n`
noise ward · `t` write a missive · `f` send a file or photo · `y`/`x`
accept/decline a file · `q` end the spell. Calls reconnect by themselves if the
line drops.

Options: `--vox`, `--input <device>`, `--output <device>`, `--no-denoise`,
`--bitrate`, `--jitter`, `--relay host:port`, `--no-card`, `--save-dir <dir>`,
`--unmuted`, `--sound-on`, `--no-router`, `--home <dir>`. Run two copies on one
machine with `sending --home /tmp/a ...` and `sending --home /tmp/b ...`.

## Across the internet

* **Automatic:** while your door is open, Sending asks your router (NAT-PMP or
  UPnP) to open the port, and invites carry your public address when it can.
  Same Wi-Fi and Tailscale addresses are always included.
* **Your own relay:** run `sending-relay` on a box you control (one install
  line on a Raspberry Pi) and set `sending relay host:7601` on each computer
  (or paste it in Settings, Advanced). Calls that can't connect directly go
  through it and then **punch through to a direct path by themselves** (most
  home routers; not two symmetric or carrier-grade NATs, which simply stay on
  the relay). The relay only forwards ciphertext; once everyone is current,
  run it with `--strict` so nobody can use it to send traffic to a forged
  address. `sending doctor` checks your side (port, router, relay).
* **By hand:** forward a UDP port (default 7600) and put your public address
  in the invite (`--addr`), or swap STUN-discovered addresses
  (`sending invite --stun`, which tells that STUN server your IP) and use
  `sending listen --punch <addr>`.

## User manual

A plain-language [user manual](docs/MANUAL.md) covers install, character
creation, the tavern, calls, levels, the safety number, networking, the
optional relay, troubleshooting, and every security precaution. A PDF built
from that file is published with the repository:

<https://github.com/ndybiehl/sending/releases/latest/download/Sending-User-Manual.pdf>

---

## Why

Mumble sounds good but is a server product with a lot of knobs, and its
voice channel is encrypted to the *server*, not to the person you're talking
to. Sending is the opposite trade-off: two people, one key each, encryption
end to end, almost nothing to configure.

Goals, in order: **privacy**, **clear audio**, **small enough to read**.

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
| `crates/sending-gui` | the desktop window (`sending-gui`): the same calls with portraits, the tray, and the Quest game (rules in `src/quest/`, quests in `quests/*.json`) | yes |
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

```sh
cargo build --release --locked -p sending-gui
./target/release/sending-gui
```

On a Mac, `scripts/build-macos-app.sh` builds it, signs it with that same
local certificate (no hardened runtime, microphone only), installs
`/Applications/Sending.app`, and zips it for handoff. Quit the app first. The
script does not replace a running copy.

Windows and Linux builds are published from GitHub Actions
(`.github/workflows/gui.yml`) on a `v*` tag or a manual run: a zip of
`sending-gui.exe`, and a `.tar.gz` with the Linux binary plus
`sending-gui.desktop`. The macOS artifact from CI is an unsigned bundle; the
signed app is the one `build-macos-app.sh` makes on your Mac.

`sending-gui --shots DIR` draws every major screen (home, an invite, the
character screen, the open party, a call, the tray, a roll, every Quest
screen, Settings and Advanced, plus home and a call at 900x600) from made-up
data and writes one PNG per screen. It opens no microphone and does not touch
your identity. The pictures in this README are in
[`docs/shots6/`](docs/shots6/).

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
      once), the tavern, encrypted character cards, opening d20, XP and levels.
- [x] **Files:** send and receive files and photos during a call, end-to-end
      encrypted, acknowledged and retransmitted, hash-checked before saving.
- [x] **Audio:** echo cancellation (WebRTC AEC3, pure-Rust port), automatic
      gain, band-limited resampling.
- [x] **Passphrase:** `sending passphrase` seals the identity key
      (Argon2id 64 MiB + ChaCha20-Poly1305).
- [x] **Relay rendezvous:** run your own relay; calls fall back to it and then
      punch through to direct by themselves.
- [x] **Push-to-talk by default**, with your choice of key.
- [x] **Group calls:** party members call the host and join the same call
      (up to 13); per-speaker mixing, who's-talking list, group messages.
- [x] **Desktop window:** `sending-gui` on macOS, Windows, and Linux, redesigned
      around **Start a party**, portraits, and the side panel.
- [x] **Quest:** a computer Dungeon Master, six short quests, class and race
      mechanics, skill checks and combat, XP into your Journey.
- [ ] **More quests,** and a way to share them.
- [ ] **M3:** notarized release binaries, Nix build.

Speakers work: echo cancellation is on by default (`e` toggles it during a
call in the terminal app). Headphones still sound best.

## License

[GPL-3.0-or-later](LICENSE). Copyleft is deliberate: anyone who ships a modified
build has to publish its source too, so a privacy tool can't quietly turn into
a closed one. All dependencies are under GPL-compatible licenses (MIT, Apache-2.0,
BSD-3-Clause).
