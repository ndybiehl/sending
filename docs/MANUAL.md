# Sending User Manual

For Sending 0.1.0 (milestone 1). This manual describes the current
command-line app for macOS and Linux. If a flag or command here disagrees
with the binary on your machine, trust `sending --help` and
`sending <command> --help`.

A PDF of this manual is published from the public GitHub repository:

<https://github.com/ndybiehl/sending/releases/download/manual-v1/Sending-User-Manual.pdf>

The Markdown source lives at [docs/MANUAL.md](MANUAL.md) in the same repo.

## What Sending is

Sending is a small, open-source app for private voice calls between two
people. Calls go peer-to-peer when they can, and are end-to-end encrypted
with the Noise protocol. There are no accounts, no phone-home servers, and
no telemetry.

It is meant as a simple alternative to Mumble for two friends who want to
talk without trusting a voice server. The first milestone runs in a
terminal. A small app window, echo cancellation, and other features are
planned; they are not in this version.

Sending is licensed under GPL-3.0-or-later. The source is at
<https://github.com/ndybiehl/sending>.

## Install

This version does not yet publish prebuilt binaries as GitHub Releases.
Build from source. You need Rust 1.85 or newer (the repo pins **1.85.1** in
`rust-toolchain.toml`) and CMake, because Opus is compiled from vendored
source.

If you use [rustup](https://rustup.rs), checking out the repo will select
the pinned toolchain automatically.

### macOS

```sh
brew install cmake
# plus Rust from rustup.rs, or: brew install rust
git clone https://github.com/ndybiehl/sending.git
cd sending
cargo build --release --locked
```

### Linux

Debian or Ubuntu:

```sh
sudo apt install build-essential cmake pkg-config libasound2-dev
```

Fedora:

```sh
sudo dnf install gcc cmake pkgconf alsa-lib-devel
```

Then, as on macOS:

```sh
git clone https://github.com/ndybiehl/sending.git
cd sending
cargo build --release --locked
```

### After the build

The binaries are:

- `./target/release/sending` — the voice app
- `./target/release/sending-relay` — an optional blind relay (only needed
  if a direct call cannot get through)

Copy them to a directory on your `PATH` if you like, then check that they
run:

```sh
sending --help
sending --version
```

To try two identities on one machine without mixing their keys, give each
copy its own config directory, for example
`sending --home /tmp/a ...` and `sending --home /tmp/b ...`.

## First-time setup

Do this once on each computer. You and your friend each need an identity
and a way to reach each other.

### 1. Create your identity

```sh
sending id
```

The first time any Sending command runs, it creates an identity and tells
you where the private key was written. `sending id` prints your public ID.
That ID is safe to share. The private key never leaves your config
directory (see [Config files](#config-files-and---home)).

### 2. Make an invite

An invite is a short string that holds your ID and, usually, the address
your friend should call. Give it a reachable address with `--addr`, using
the UDP port you will listen on (default **7600**):

```sh
sending invite --addr 192.168.1.20:7600
```

The printed line looks like `sending:<id>@192.168.1.20:7600`. For a call
across the internet, put a public hostname or public IP here, not a LAN
address, and see [Connecting over the internet](#connecting-over-the-internet).

`--addr` is optional. Without it, the invite is just `sending:<id>` and
has no address. A friend can still save that invite, but they cannot
`sending call` you directly until you give them an address or you both
use a [relay](#blind-relay).

You can also ask a STUN server for your public address (this is opt-in,
and that server will see your IP):

```sh
sending invite --stun
```

With no value, `--stun` uses `stun.l.google.com:19302`. You may pass a
different server as `--stun host:port`. Sending will also print a note
that the discovered port is only valid while your NAT keeps that mapping.
Use `--port` if you will listen on something other than 7600 (the STUN
query is sent from that local UDP port).

Hand the invite over out of band: in person, or over some other channel
you already trust, such as Signal. Do not trust an invite that just
appeared from a stranger.

### 3. Save each other's invites

```sh
sending add scott 'sending:abcd...@192.168.1.20:7600'
```

The name (`scott` in the example) cannot contain spaces. Sending will
print a **safety number** for the two of you. Compare it with your friend
in person or by voice so you know the invite was not swapped. You can
list saved contacts later with:

```sh
sending contacts
```

## Making a call

One of you listens; the other calls. The listener must already have the
caller saved as a contact. Sending answers only allow-listed keys. To
anyone else, including a scanner that does not know your key, the port is
silent.

On the listener's machine:

```sh
sending listen
```

By default this waits on UDP port 7600 and accepts a call from any saved
contact. To accept only certain people, repeat `--from`:

```sh
sending listen --from scott
```

On the caller's machine:

```sh
sending call scott
```

You can also call an invite string directly instead of a saved name.
The caller binds any local UDP port by default (`--port 0`). The call
gives up after 20 seconds if it cannot connect.

When the call comes up, both sides print the same 60-digit safety number
and a reminder to read the first few digits to each other. If they
differ, hang up.

Use headphones until echo cancellation ships (it is not in this version).
On macOS, the Terminal (or other terminal app you launch Sending from)
will ask once for microphone access.

## The safety number

The safety number is 60 digits in 12 groups of 5. Both sides always see
the same digits for the same pair of identities. You also see it when you
`sending add` a contact, and a short prefix of it in `sending contacts`.

Read at least the first few groups out loud at the start of a call. If
they match, you are talking to the key you saved, and nobody is sitting
in the middle. If they do not match, hang up and exchange invites again
over a channel you trust.

## During a call

Keys (type them in the terminal that is running the call):

| Key | Action |
| --- | --- |
| `m` | Mute or unmute |
| `v` | Switch between voice activation and push-to-talk |
| `space` | Talk. Held while space is down if your terminal reports key releases; otherwise tap to toggle talk on or off |
| `n` | Toggle noise suppression |
| `t` | Type a text line (Enter sends, Esc cancels) |
| `q` or Esc | Hang up |
| Ctrl-C | Hang up |

Text sent with `t` is only for the current call. Sending does not store
chat history.

Shared options on both `listen` and `call`:

| Option | Meaning |
| --- | --- |
| `--ptt` | Start in push-to-talk instead of voice activation |
| `--input <name>` | Input device, substring match (see `sending devices`) |
| `--output <name>` | Output device, substring match |
| `--no-denoise` | Disable noise suppression |
| `--bitrate <bits/s>` | Opus constant bitrate (default 32000) |
| `--jitter <n>` | Jitter buffer in 20 ms frames (default 3). Higher is smoother on a bad network, with more delay |
| `--relay host:port` | Use a blind relay when a direct connection is impossible. The relay sees ciphertext only |

`sending devices` lists the audio input and output devices Sending can
see.

## Connecting over the internet

On a LAN, a local `--addr` is usually enough. For a call between cities
(for example about a thousand miles apart), at least one path has to
reach across both NATs.

### Forward a UDP port

This is the simplest reliable setup. On one side (the listener):

1. Forward **UDP** port 7600 (or whatever you pass as `--port`) from the
   router to that computer. TCP will not help; Sending uses UDP.
2. Allow that UDP port through the computer's firewall if one is on.
3. Put the public IP or hostname in the invite:
   `sending invite --addr your.public.ip:7600`.
4. Run `sending listen` (with `--port` if you chose a different port).
5. The other person saves that invite and runs `sending call <name>`.

A stable hostname (dynamic DNS or a machine you already host) is easier
than a home IP that changes.

### Hole punching (experimental)

Each side learns a public address with `sending invite --stun`, then you
swap those invites. At about the same time, the listener runs:

```sh
sending listen --punch <caller's public host:port>
```

and the caller runs `sending call` with the invite that contains the
listener's public address. You can repeat `--punch` if you need more than
one address.

This often works through typical home NATs. It does not work through
symmetric or carrier-grade NAT. `--stun` contacts a STUN server, which
therefore sees your IP; it is opt-in.

### Blind relay

If neither port forwarding nor hole punching works, run the optional
relay on any machine you both can reach (a VPS you control, for example).
The relay only forwards ciphertext. It cannot decrypt the call. It keeps
no traffic logs and stores nothing on disk.

On the relay host, after building the project:

```sh
sending-relay
```

By default it listens on `0.0.0.0:7601`. Use `--listen host:port` to
change that. `--stats` prints room and member counts every minute, never
addresses or contents.

Both sides of the call then pass the relay, and the listener must accept
exactly one contact:

```sh
sending listen --from scott --relay relay.example.com:7601
sending call scott --relay relay.example.com:7601
```

If you omit the port, Sending assumes **7601** for a relay. On `listen`,
`--relay` requires exactly one `--from` contact.

## Headphones

There is no echo cancellation in this version (it is planned). Use
headphones so your microphone does not pick up the speakers. Otherwise
your friend will hear an echo, or the call may howl.

## Microphone permission on macOS

The first time Sending captures audio, macOS asks for microphone access
for the app that launched it — usually Terminal, iTerm, or the app that
runs your shell. Allow it. If you clicked Don't Allow, open
System Settings → Privacy & Security → Microphone, enable it for that
terminal app, and try again.

## Config files and `--home`

By default, Sending keeps its files in your OS config directory, under a
folder named `sending`:

- macOS: `~/Library/Application Support/sending`
- Linux: `~/.config/sending` (or `$XDG_CONFIG_HOME/sending`)

That folder holds:

- `identity.key` — your private identity. On Unix it is created with
  owner-only permissions (`0600`), and the folder is set to `0700`.
  Anyone who copies this file can pose as you in future calls. It is not
  passphrase-protected yet. Back it up carefully, and do not share it.
- `contacts.txt` — saved names and invites. Nothing else is stored: no
  call history and no logs.

`--home <dir>` (available on every command) uses a different folder
instead. That is how you run two separate identities on one machine.

## Command reference

Global options (all commands):

- `--home <HOME>` — config directory (identity and contacts)
- `-h`, `--help` — help
- `-V`, `--version` — version (`sending --version` prints `sending 0.1.0`)

| Command | What it does | Extra options and arguments |
| --- | --- | --- |
| `sending id` | Show your ID (creates one on first run) | |
| `sending invite` | Print an invite to give a friend | `--addr <ADDR>`, `--stun [<HOST:PORT>]`, `--port <PORT>` (default 7600) |
| `sending add <NAME> <INVITE>` | Save a friend's invite under a short name | |
| `sending contacts` | List saved contacts | |
| `sending devices` | List audio devices | |
| `sending listen` | Wait for a call from a contact | `--from <FROM>` (repeatable; default: all saved contacts), `--port` (default 7600), `--punch <HOST:PORT>` (repeatable), plus the call options in the table above |
| `sending call <WHO>` | Call a saved contact name, or an invite string | `--port` (default 0, meaning any local port), plus the call options in the table above |
| `sending-relay` | Blind UDP relay | `--listen` (default `0.0.0.0:7601`), `--stats` |

## Troubleshooting

**The call never connects, or it says the port may not be reachable.**
Is the other person already running `sending listen`? Does the invite
have an address they can actually route to (public IP or hostname for an
internet call, not a `192.168` address from another city)? Is **UDP**
port 7600 forwarded and allowed through the firewall? If you are behind
a hard NAT, try the [relay](#blind-relay).

**`listen` says there are no contacts to accept calls from.**
Save your friend's invite with `sending add <name> <invite>` first.

**`call` says the invite has no address.**
Ask your friend for an invite made with `--addr` (or `--stun`), or both
use `--relay`.

**`add` refuses an invite as your own.**
That string is your identity, not your friend's.

**macOS never asks for the mic, or the mic is silent.**
Grant microphone access to the terminal app, then retry. Check
`sending devices` and pass `--input` if the wrong device was chosen.

**You hear yourself, or the call howls.**
Use headphones. There is no echo cancellation yet.

**Safety numbers do not match.**
Hang up. The invite may have been swapped. Exchange a new invite on a
channel you trust, `sending add` it again, and compare the new number.

**`--relay` on `listen` is rejected.**
Pass exactly one `--from` contact, and use the same `--relay host:port`
on both sides.

**Hole punching does not connect.**
You probably have a symmetric or carrier-grade NAT. Forward a UDP port
or use the relay.

**Strangers, or you before you are saved as a contact, get no reply.**
That is intentional. The listener does not answer anyone who is not
allow-listed.

## Privacy and security

Sending encrypts every packet with ChaCha20-Poly1305. The keys come from
a Noise IK handshake (`Noise_IK_25519_ChaChaPoly_BLAKE2s`) that only the
two of you can complete. Each call also uses fresh ephemeral X25519 keys,
so stealing your identity key later does not decrypt past calls.

The listener answers only saved (or `--from`) keys. Voice is Opus at a
constant bitrate, and silent frames keep going while you are muted or
not talking, so packet sizes and talk spurts do not leak the words or
the rhythm of the conversation as easily as variable-bitrate VoIP would.

With no `--stun` and no `--relay`, the only network peer is the person
you called or who called you.

**What this does not hide:**

- That a call happened, between which IP addresses, and for how long.
- Your IP address, in a direct call (your friend sees it). A relay sees
  both IPs and can tell when the same pair talks again (it sees a room
  tag derived from both keys, not the keys themselves).
- Anything on a compromised computer; malware can still hear the
  microphone.
- A swapped invite, if you never compare safety numbers.
- Your `identity.key` if someone copies it. It is not
  passphrase-protected yet.
- Floods of traffic to your UDP port.
- A future quantum attacker; X25519 is not quantum-resistant.

Report vulnerabilities privately through GitHub's Security tab on the
repository, not in a public issue. See [SECURITY.md](../SECURITY.md) and
the threat model in the [README](../README.md).

## Known limits (milestone 1)

- There is no iPhone or iOS app. Sending runs on macOS and Linux only.
- There is no graphical window. The app is a terminal program.
- There is no echo cancellation. Use headphones.
- Chat text is not saved after the call.
- The identity file is not passphrase-protected.
- Prebuilt, signed release binaries are not published yet.
- Automatic hole punching via the relay as a rendezvous is not built
  yet; you set `--punch` or `--relay` yourself.
- Windows is not supported.

Milestone 2 is planned to add a small native window and echo
cancellation. Milestone 3 is planned to add a passphrase on the identity
file, automatic hole punching with the relay as rendezvous, and signed
release binaries.

## License

Sending is [GPL-3.0-or-later](https://github.com/ndybiehl/sending/blob/main/LICENSE).
