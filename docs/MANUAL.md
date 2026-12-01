# Sending User Manual

For Sending 0.1.0. This manual describes the terminal app for macOS and
Linux. If a flag or command here disagrees with the binary on your machine,
trust `sending --help` and `sending <command> --help`.

A PDF of this manual is published from the public GitHub repository:

<https://github.com/ndybiehl/sending/releases/latest/download/Sending-User-Manual.pdf>

The Markdown source lives at [docs/MANUAL.md](MANUAL.md) in the same repo.

## What Sending is

Sending is a small, open-source app for private voice calls between two
people, dressed up as a tabletop fantasy game. Calls go peer-to-peer when
they can, and are end-to-end encrypted with the Noise protocol. There are no
accounts, no phone-home servers, and no telemetry.

It is named for the old spell that carries your words to one friend far
away, and to no one else. So the app plays the part:

- Before your first call you **create a character**: a name, an ancestry,
  a class, and six ability scores rolled with real dice rules (4d6, drop
  the lowest, rolled once).
- Your friends are your **party**. You **cast Sending** to call one, or
  **attune** to wait for a call.
- Each call opens with a **d20 roll**, shows both characters' cards, and
  earns **XP**. Levels unlock new titles and name colours.

The game is decoration on top of a serious privacy tool. Dice and levels
never block, delay, or change a call, and nothing in the game weakens the
encryption. See [Security precautions](#security-precautions).

Sending is licensed under GPL-3.0-or-later. The source is at
<https://github.com/ndybiehl/sending>.

## Words used in this manual

| In the game | What it is |
| --- | --- |
| Tavern | The home screen (run `sending` with no command) |
| Party | Your saved contacts |
| Sigil | Your invite: your public ID, plus where to reach you |
| Recruit | Save a friend's sigil as a contact |
| Cast Sending | Call someone |
| Attune | Wait for a call (listen) |
| Runic seal / safety number | The 60-digit check you read aloud; the runes are decoration made from the same digits |
| Silence | Mute |
| Concentration | Push-to-talk |
| Noise ward | Noise suppression |
| Missive | A text message during a call |
| Courier | The optional blind relay |
| The Weave falters | Packet loss |

The old command names still work (`call`, `listen`, `invite`, `add`,
`contacts`), and so do the game names (`cast`, `attune`, `sigil`,
`recruit`, `party`).

## Install

The easy way, on a Mac or Linux computer: paste this into a terminal.

```sh
curl -fsSL https://raw.githubusercontent.com/ndybiehl/sending/main/install.sh | sh
```

It installs the build tools it needs (on a Mac: Apple's command line tools
and CMake; on Linux: your package manager's compiler, CMake and ALSA
headers, which may ask for your password), installs Rust if you don't have
it, downloads the source from the public repository, builds it, and puts
`sending` in `~/.local/bin`. Run it again any time to update. The first
build takes a few minutes. Read the script first if you like: it is
`install.sh` in the repository.

### Building by hand

This version does not yet publish prebuilt binaries. Build from source. You
need Rust 1.88 or newer (the repo pins **1.88.0** in `rust-toolchain.toml`)
and CMake, because Opus is compiled from vendored source.

If you use [rustup](https://rustup.rs), checking out the repo will select
the pinned toolchain automatically.

### macOS

```sh
brew install cmake
# plus Rust from rustup.rs, or: brew install rust
git clone https://github.com/ndybiehl/sending.git
cd sending
cargo install --locked --path crates/sending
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
cargo install --locked --path crates/sending
```

### After the build

The install line puts `sending` in `~/.local/bin` (and adds it to your
`PATH` in your shell's startup file; open a new terminal window). `cargo
install` instead puts it in `~/.cargo/bin`. If typing `sending` says
"command not found", add the right folder to your `PATH`, for example
`export PATH="$HOME/.local/bin:$PATH"` in `~/.zprofile`.

The optional relay is built separately:

```sh
cargo install --locked --path crates/sending-relay
```

Check that it runs:

```sh
sending --version
```

To try two characters on one machine without mixing their keys, give each
its own config folder: `sending --home /tmp/a` and `sending --home /tmp/b`.

### Updating

```sh
cd sending
git pull
cargo install --locked --path crates/sending
```

Your identity, party, and character live in your config folder, not in the
program, so updating never touches them. (If you installed with the one-line
install command, just run it again.)

**Everyone needs the same protocol version.** The current version (2) protects
its handshakes in a way older releases don't understand: a current Sending and
an older one can't call each other. When that happens, the current one says so
("their Sending is an older version... ask them to update"), and the older one
briefly opens its call screen with a message from the other side saying it is
out of date, then ends the call by itself. Update your relay too (see below).

## Your first session

Open a terminal and run:

```sh
sending
```

Use a window at least 100 columns wide and 30 rows tall for the best view.

**You can use the mouse.** Every key shown on screen is also a button you
can click, the big MIC and SOUND bars on the call screen toggle when
clicked, and in the tavern you click a friend to choose them (click again
to call). Because Sending takes the mouse, selecting text works a little
differently: hold Option (Mac) or Shift (most Linux terminals) while you
drag.

### 1. Create your character

The first time you run Sending, it forges a new identity (your private key)
and then walks you through character creation. You cannot cast or attune
until you have a character.

1. **Name.** Letters, digits, spaces, and `' - .` only, up to 24
   characters. Your friends see it when you call them.
2. **Ancestry.** Human (+1 to every ability), Elf (+2 DEX), Dwarf (+2 CON),
   Halfling (+2 DEX), Gnome (+2 INT), Half-Elf (+2 CHA), or Half-Orc (+2 STR,
   +1 CON). Use the Up/Down arrow keys and Enter.
3. **Class.** Barbarian, Bard, Cleric, Druid, Fighter, Monk, Paladin,
   Ranger, Rogue, Sorcerer, Warlock, or Wizard. Each has a hit die, a key
   ability, a portrait, and its own titles as you level up.
4. **Roll for stats.** Press `R`. Sending rolls four six-sided dice six
   times and drops the lowest die each time. You see each roll tumble and
   settle, with the dropped die greyed out.
5. **Assign your scores.** Put each of the six totals on one ability. Use
   the Up/Down arrows to pick an ability and Left/Right to swap a different
   roll onto it. Press
   `s` to arrange them the way your class would, and Enter to accept. Your
   ancestry bonus and the modifier for each score are shown as you go.
6. **Your character sheet** appears: scores, modifiers, hit points, armour
   class, and an XP bar.

**You roll once.** As in the old games, there are no rerolls. The roll is
saved to disk *before* the dice animation plays, so quitting halfway and
starting over brings you back to the same dice. Your name, ancestry, and
class are sealed along with the roll.

### 2. The tavern

After creation (and every time you run `sending` afterwards) you arrive at
the tavern. Your character is on the left and your party on the right.

| Key | Action |
| --- | --- |
| Up/Down arrows | Choose a party member |
| Enter | Cast Sending (call the chosen party member) |
| `a` | Attune (wait for a call from anyone in your party) |
| `i` | Invite a friend (one-time join code) |
| `r` | Recruit a friend from their sigil |
| `c` | Character sheet |
| `q` or Esc | Leave the tavern |

### 3. Invite a friend (the easy way)

Press `i` in the tavern (or run `sending invite`). You get two lines to send
your friend, by Signal, text, or email:

```
1) Install Sending (Mac or Linux):
   curl -fsSL https://raw.githubusercontent.com/ndybiehl/sending/main/install.sh | sh
2) Join me:
   sending join 'sending:<your id>@<your addresses>#<one-time code>'
```

Press `y` to copy both lines, then `a` to wait for them. Your friend pastes
line 1 into a terminal, then line 2. Sending asks them to create a character,
then calls you. You're connected, and each of you is added to the other's
party automatically, named after the other's character. From then on, just
pick them in the tavern.

**How they reach you.** The join line lists every address this computer
has: your home network, your Tailscale address if you use
[Tailscale](https://tailscale.com), and your public internet address if
your router agreed to open the port. Your friend's Sending tries them all
at once and keeps whichever answers. So it works on the same Wi-Fi, over
Tailscale from anywhere, or over the internet if one of you has a router
that opens ports automatically (UPnP or NAT-PMP; most home routers do).
If none of those apply, see [Connecting over the
internet](#connecting-over-the-internet).

**The join code works once, within 7 days.** Treat it like a password until
it's used: whoever has it can call you that one time. Once someone joins
with it, it stops working. To invite someone else, press `i` again for a
fresh code.

### 3b. Trade sigils by hand

Press `r` to recruit someone from their **sigil**: a reusable invite without
a join code (`sending sigil --plain` prints yours). It looks like
`sending:<your id>@192.168.1.20:7600`. The tavern fills in this
computer's address on your local network automatically, without sending
anything over the network to find it. Press `y` to copy it.

Give your sigil to your friend **out of band**: in person, or over a
messenger you already trust. Never trust a sigil that just appeared from a
stranger.

For calls across the internet, make a sigil with a public address from the
command line instead (see [Connecting over the
internet](#connecting-over-the-internet)):

```sh
sending sigil --addr your.public.host:7600
```

### 4. Recruit them

When your friend sends you their sigil, press `r` in the tavern, paste it,
press Enter, and give them a one-word name (letters, digits, `-` or `_`).
Sending shows the **runic seal and safety number** for the two of you.
Compare it with them on your first call.

From the command line:

```sh
sending recruit alice 'sending:abcd...@192.168.1.20:7600'
```

### 5. Cast Sending

One of you **attunes** (press `a` in the tavern); the other **casts** (pick
them in the party list and press Enter). The person attuning must already
have the caster in their party, or the caster must hold one of their unused
join codes: Sending answers no one else. To anyone else, including a
scanner, the port stays silent.

While you attune, Sending asks your router to open the port (UPnP or
NAT-PMP) and closes it again when you stop. The waiting screen says whether
it worked. Pass `--no-router` to skip this.

From the command line:

```sh
sending attune               # wait for anyone in your party
sending attune --from alice  # only alice
sending cast alice           # call alice
```

Casting gives up after 20 seconds if no one answers. Press Esc to stop
casting or attuning early.

## During a call

**Every call starts in push-to-talk with sound OFF.** You're connected,
but nobody hears anything until they choose to: your mic is live only while
you hold the push-to-talk key (space unless you change it), and you hear
your friend once you turn sound on. Two big bars at the top of the screen
always show where you stand:

- **MIC READY** (amber: hold your key to talk) / **MIC LIVE** (red, pulsing)
  / **MIC OFF** (grey: muted even when you hold the key). Press `m` to mute
  or unmute.
- **SOUND OFF** (grey) / **SOUND ON** (green). Press `s` to turn sound on
  or off. With sound off you still see when your friend is talking.

The terminal window's title says the same thing (`● MIC LIVE · SOUND ON`),
so you can tell even when the window is behind others.

**If the connection drops**, Sending reconnects by itself: the caller keeps
calling back and the other side keeps waiting, and your mic and sound come
back exactly as you left them. Press Esc on the "reconnecting" screen to
give up. Hanging up with `q` ends the call for good.

The call screen also shows:

- **Both character cards**: yours, and your friend's once it arrives. A
  friend on an older version of Sending shows up as a hooded figure.
- **The opening roll.** Each side rolls a d20 as the call connects. A
  natural 20 is worth bonus XP; a natural 1 earns a joke. The call is
  already up by then, so the roll changes nothing but the text.
- **The runic seal and the safety number.** Read at least the first six
  digit groups aloud to each other. If any differ, hang up: an impostor may
  be in the middle.
- **Levels**: your voice level, theirs, and the "weave loss" (packet loss)
  percentage.
- **Missives**: text messages for this call only.
- **Files in flight**: a progress bar for each file being sent or received.

Keys:

| Key | Action |
| --- | --- |
| `m` | Mic on or off. Every call starts with the mic off |
| `s` | Sound on or off. Every call starts with sound off |
| `e` | Echo cancellation on or off (on by default, so speakers work) |
| `g` | Automatic gain on or off (on by default: a quiet mic comes up, a loud one does not clip) |
| `v` | Switch between push-to-talk (the default) and voice activation |
| `space` (or your key) | Push-to-talk: hold to talk if your terminal reports key releases (Ghostty, kitty, WezTerm); otherwise tap to turn talking on and off |
| `n` | Raise or lower the noise ward (noise suppression) |
| `t` | Write a missive (Enter sends, Esc cancels) |
| `f` | Send a file or photo (type its path, or drag the file onto the window; Enter sends, Esc cancels) |
| `y` | Accept the file your friend is offering |
| `x` | Decline the file your friend is offering |
| `w` | Group call (host): show the next person's safety number |
| `q` or Esc | End the spell (hang up) |
| Ctrl-C | End the spell |

Missives are only for the current call. Sending does not store chat
history.

### Group calls

More than two people can be on one call. Whoever is **attuned** (waiting,
`a` in the tavern) is the **host**. Once their call starts, anyone else in
their party (or anyone holding one of their unused join codes) can cast
Sending to them and join the same call, up to 13 people in all. There's
nothing extra to set up: everyone just calls the host.

- The right-hand card turns into **ON THE LINE**, a list of everyone on the
  call with a live meter and a ● next to whoever is talking.
- Messages (`t`) go to everyone, with the writer's name on them.
- Files (`f`) go to everyone you're connected to: a host's file goes to all
  guests, a guest's file goes to the host.
- When a guest leaves, the call goes on for everyone else. When the host
  leaves, the call ends (guests reconnect if the host's connection only
  dropped).
- **Safety numbers are per person.** Each guest checks theirs with the host.
  The host has a different number with every guest: it appears in a note
  when they join, and `w` (or clicking the number) steps through everyone's.
  Read at least six groups with each of them.

**How it works, and what it means for privacy.** Each guest has its own
end-to-end encrypted link to the host, exactly like a two-person call. The
host passes each person's voice on to the others, re-encrypted for each
link (the voice itself isn't decoded or re-encoded), and every computer
mixes the voices it receives. Guests only need to reach the host, not each
other, so a group call works anywhere a two-person call to the host does.
The trade-off: the host hears everyone, as anyone on the call does, and in
principle a modified host could relabel who said what. Host group calls
with people you trust.

### Sending files and photos

During a call, press `f` and type the path of a file, or drag the file from
Finder (or your file manager) onto the terminal window. You can also drop a
file onto the window at any time without pressing `f` first. Your friend
sees the file's name and size and presses `y` to accept or `x` to decline.
Nothing is sent until they accept.

Files travel inside the same encrypted connection as your voice, peer to
peer (or through your courier, which sees only ciphertext). Every piece is
authenticated, and the whole file is checked against a BLAKE2s hash before
it is saved. Lost packets are re-sent, and the sending speed backs off when
the network is busy so your voice keeps flowing.

Files can be up to 16 GiB. Accepted files go to your Downloads folder, or the folder you pass with
`--save-dir`. While a file is arriving it is a hidden `.part` file readable
only by you; it gets its real name only after the hash check passes, and it
never overwrites an existing file (you get `photo (1).jpg` instead). If the
call ends or the transfer fails, the partial file is deleted. Sending keeps
no record of what was sent. On macOS a received file is marked as
downloaded from the internet, like a browser download, so macOS checks an
app or script before it first opens.

Speakers are fine: echo cancellation is on (press `e` to toggle it). On macOS, the terminal app
you run Sending from will ask once for microphone access.

### Call options

These work on both `cast` and `attune` from the command line:

| Option | Meaning |
| --- | --- |
| `--vox` | Start in voice activation instead of push-to-talk |
| `--input <name>` | Input device, substring match (see `sending devices`) |
| `--output <name>` | Output device, substring match |
| `--no-denoise` | Start with the noise ward down |
| `--bitrate <bits/s>` | Opus constant bitrate, 8000 to 128000 (default 32000) |
| `--jitter <n>` | Smallest jitter buffer, in 20 ms frames (1 to 12, default 3). It grows by itself when packets arrive unevenly and shrinks back when they don't; extra delay left by a network hiccup is trimmed away in the pauses |
| `--relay host:port` | Use a courier (blind relay) when a direct connection is impossible. It sees ciphertext only |
| `--no-card` | Don't show your character card to the other person |
| `--unmuted` | Start the call with your microphone live instead of off |
| `--sound-on` | Start the call with sound on instead of off |
| `--no-echo-cancel` | Turn off echo cancellation (only if you always use headphones) |
| `--no-agc` | Turn off automatic gain (a quiet microphone stays quiet) |
| `--no-router` | Don't ask your router to open the port while attuning |
| `--save-dir <dir>` | Folder for files you accept (default: your Downloads folder) |

## Experience and levels

When a call ends you see how long you spent "in the Weave" and the XP you
earned:

- 10 XP per minute on a call (1 XP every 6 seconds)
- 5 XP for every connected call, whoever called
- 25 XP for a natural 20 on the opening roll

| Level | Total XP |
| --- | --- |
| 2 | 100 |
| 3 | 300 |
| 4 | 600 |
| 5 | 1,000 |
| 10 | 4,500 |
| 20 (max) | 19,000 |

Each level needs 50 × level × (level − 1) XP in total. Hit points grow
with each level. At levels 5, 11, and 17 you unlock a new title for your
class and your name takes on a new colour (green, then blue, purple, and
gold).

`sending hero` prints your character sheet in the terminal.

## The safety number and runic seal

The safety number is 60 digits in 12 groups of 5. Both sides always see the
same digits for the same pair of identities. You see it when you recruit
someone, on every call, and its first six groups in `sending party`.

The **runic seal** is 12 runes, one for each group of digits. It is there
to look good and to make a mismatch jump out at a glance. **Always compare
the digits**, not just the runes: the runes are a short summary, and only
the digits are the full check.

Read at least the first **six** groups out loud at the start of a call (all
twelve is best). If they match, you are talking to the key you recruited,
and nobody is sitting in the middle. If they do not match, hang up and trade
sigils again over a channel you trust.

Why six: someone who swaps the sigils you exchange can try billions of keys
in advance until one gives the same *first few* digits as the real pair.
One or two groups (or the runes alone) can be matched that way in minutes
with a graphics card; six groups (30 digits) cannot be matched by anyone.

## Connecting over the internet

On a local network, the sigil from the tavern is usually enough. For a call
between cities, at least one path has to reach across both home routers.

### Forward a UDP port

This is the simplest reliable setup. On one side (the one who attunes):

1. Forward **UDP** port 7600 (or whatever you pass as `--port`) from the
   router to that computer. TCP will not help; Sending uses UDP.
2. Allow that UDP port through the computer's firewall if one is on.
3. Put the public IP or hostname in the sigil:
   `sending sigil --addr your.public.ip:7600`.
4. Attune (in the tavern, or `sending attune`).
5. The other person recruits that sigil and casts.

A stable hostname (dynamic DNS) is easier than a home IP that changes.

### Hole punching (experimental)

Each side learns a public address with `sending sigil --stun`, then you
swap those sigils. At about the same time, the one attuning runs:

```sh
sending attune --punch <caller's public host:port>
```

and the caller casts using the sigil that holds the listener's public
address. You can repeat `--punch`.

This often works through typical home routers. It does not work through
symmetric or carrier-grade NAT. `--stun` contacts a STUN server, which
therefore sees your IP; it is opt-in. With no value it uses
`stun.l.google.com:19302`; pass `--stun host:port` for another server.

### Your own relay (for example on a Raspberry Pi)

A relay is a small program on a machine both of you can reach from the
internet. Calls that can't connect directly go through it, and then
Sending tries to **punch through to a direct connection** on its own,
switching over when that works (the call screen says "direct (punched
through the relay)") and falling back to the relay if the direct path dies.

What the relay can and can't see: it forwards only end-to-end encrypted
packets. It cannot decrypt anything, keeps no traffic logs, stores nothing
on disk, and limits how much each sender can push through it (about 1.5
MB/s), so nobody can use it as a free bulk pipe. It sees both people's IP
addresses and when the same pair talks. It tells each person only their
*own* public address; the two of you then trade addresses inside the
encrypted call, so the relay never hands anyone else's IP to a stranger.

**Keep the relay up to date** along with Sending. Newer relays prove their
answers (they echo a random tag from each request), so someone who forges
packets from the relay's address can't trick you into telling your friend
*their* address, which would reveal your friend's IP to them. An older relay
still works; punching through then trusts its answers as before.

**Set it up on the Pi** (Raspberry Pi OS or any Linux; this builds only the
relay, without audio libraries, and installs a locked-down systemd service
that runs as a throwaway unprivileged user):

```sh
curl -fsSL https://raw.githubusercontent.com/ndybiehl/sending/main/install.sh | SENDING_RELAY=1 SENDING_RELAY_SERVICE=1 sh
```

Then forward **UDP port 7601** on your router to the Pi (only that port).
A stable hostname (dynamic DNS) is easier than a home IP that changes.

**Tell Sending about it**, on each of your computers:

```sh
sending relay your.hostname.example:7601
```

From then on your invites include the relay, so friends you invite reach
you through it automatically, and your calls use it whenever a direct path
doesn't answer. `sending relay` shows the current one; `sending relay off`
removes it. For a single call you can also pass `--relay host:port`. If you
omit the port, Sending assumes **7601**.

Run it by hand instead with `sending-relay` (listens on `0.0.0.0:7601`;
`--listen host:port` to change; `--stats` prints room counts every minute,
never addresses or contents).

**Strict mode.** Once everyone who uses your relay runs a current Sending,
start it with `--strict`: re-run the install line with `SENDING_RELAY_STRICT=1`
added, or add `--strict` to the `ExecStart` line in
`/etc/systemd/system/sending-relay.service`, then `sudo systemctl
daemon-reload && sudo systemctl restart sending-relay`. A strict relay only
accepts computers that prove they can receive its packets, so nobody can
forge someone else's address and use your relay to send them traffic.
Older versions of Sending can't use a strict relay.

## Speakers or headphones

Either works. Sending cancels echo (WebRTC's AEC3 echo canceller): it knows
what your speakers are playing and removes it from your microphone before
anything is sent, so your friend doesn't hear themselves. It takes a second
or two to adapt at the start of a call. Headphones still give the cleanest
sound, and if you always use them you can pass `--no-echo-cancel`. During a
call, `e` turns it on or off.

## Microphone permission on macOS

The first time Sending captures audio, macOS asks for microphone access for
the app that launched it, usually Terminal or iTerm. Allow it. If you
clicked Don't Allow, open System Settings > Privacy & Security >
Microphone, enable it for that terminal app, and try again.

## Config files and `--home`

By default, Sending keeps its files in your OS config folder, under a
folder named `sending`:

- macOS: `~/Library/Application Support/sending`
- Linux: `~/.config/sending` (or `$XDG_CONFIG_HOME/sending`)

That folder holds three files:

- `identity.key`: your private identity. Anyone who copies this file can
  pose as you in future calls, unless you protect it with a passphrase (see
  below). Back it up carefully and never share it.
- `join-codes.txt`: one-time join codes you've handed out and not yet used.
- `contacts.txt`: your party (names and sigils).
- `character.txt`: your character sheet (name, ancestry, class, the six
  dice rolls, assigned scores, XP, a few counters, and the sigil and ink
  the window draws). The sigil and ink are not sent to the other person.
  It holds no secrets.

On macOS and Linux all three are created readable only by you (`0600`), and
the folder is set to `0700`. Nothing else is stored: no call history, no
chat logs, no other logs.

`--home <dir>` (available on every command) uses a different folder. That
is how you run two separate identities and characters on one machine.

### Push-to-talk and choosing its key

Calls start in **push-to-talk**: your mic is live only while you hold the
key (space, unless you change it). The MIC bar shows **MIC READY** (amber)
while you're not holding it and **MIC LIVE** (red) while you are. To use a
different key:

```sh
sending ptt-key          # then press the key you want
sending ptt-key f13      # or name it: space, tab, f1-f24, or a symbol like `
```

Keys the call screen already uses (m s v e n t f q y x w g) can't be chosen.
Press `v` during a call for voice activation instead, or start that way
with `--vox`.

When you let go, the mic stays open for about a tenth of a second, so the
end of your last word isn't cut off (mute, `m`, still cuts at once). If you
switch to another window while holding the key, Sending lets go for you
(in terminals that report focus changes), instead of leaving your mic live.

### Protecting your key with a passphrase

```sh
sending passphrase
```

Type a passphrase (a few words is best; at least 8 characters) twice.
From then on Sending asks for it each time it starts. Run the same command
again to change it, or enter nothing to remove it. If you forget it, there
is no way to recover the key.

A passphrase protects the key from now on. Copies made before you set it
(a Time Machine or other backup, a synced folder) still hold the
unprotected key; if that worries you, start over with a new identity
instead (`sending --home <new folder>`) and invite your friends again.

## Command reference

Global options (all commands):

- `--home <HOME>`: config folder (identity, party, character)
- `-h`, `--help`: help
- `-V`, `--version`: version

| Command | Also called | What it does | Options |
| --- | --- | --- | --- |
| `sending` | | Enter the tavern (creates your character on first run) | |
| `sending hero` | | Print your character sheet | |
| `sending doctor` | `scry` | Check what decides who can reach you: port, home network and Tailscale addresses, router (asks it for its public address), and your relay (asks it who you are and whether it's up to date) | `--port`, `--relay <HOST:PORT>`, `--no-router` |
| `sending id` | | Show your public ID | |
| `sending invite` | `sigil` | Print your sigil | `--addr <ADDR>`, `--stun [<HOST:PORT>]`, `--port <PORT>` (default 7600) |
| `sending add <NAME> <SIGIL>` | `recruit` | Add a friend to your party | |
| `sending contacts` | `party` | List your party | |
| `sending devices` | | List audio devices | |
| `sending listen` | `attune` | Wait for a call from your party | `--from <NAME>` (repeatable; default: whole party), `--port` (default 7600), `--punch <HOST:PORT>` (repeatable), plus the call options |
| `sending call <WHO>` | `cast` | Call a party member by name, or a sigil | `--port` (default 0, any local port), plus the call options |
| `sending-relay` | | Blind UDP relay (courier) | `--listen` (default `0.0.0.0:7601`), `--stats` |

`cast` and `attune` start character creation first if you don't have a
character yet. They need an interactive terminal.

## Troubleshooting

**"command not found" after installing.**
Open a new terminal window, or add `~/.local/bin` (or `~/.cargo/bin` if you
used `cargo install`) to your `PATH` (see [After the build](#after-the-build)).

**The screen looks cramped or cut off.**
Make the terminal window bigger (100 × 30 or more), or use a smaller font.

**Some symbols look misaligned or show as boxes.**
Your terminal font lacks a few fantasy glyphs. The app still works; a font
such as SF Mono, Menlo, JetBrains Mono, or DejaVu Sans Mono looks best.

**I want to reroll my stats.**
You can't. That's the game. If you truly want a new character, move
`character.txt` out of your config folder and run `sending` again. You
start over at level 1 with a fresh roll.

**"character.txt is damaged".**
Sending checks that your scores match the dice you rolled and refuses a
sheet that has been edited by hand. Restore your backup, or move the file
away to create a new character.

**Casting never connects.**
Run `sending doctor` on both computers: it says who can reach you and why
(port, home network, Tailscale, router, relay). Is the other person attuned? Does the sigil have an address they can
actually reach (a public IP or hostname for an internet call, not a
`192.168` address from another city)? Is **UDP** port 7600 forwarded and
allowed through the firewall? Behind a hard NAT, use
[your own relay](#your-own-relay-for-example-on-a-raspberry-pi).

**The attune screen says a friend's clock is off.**
They tried to cast, but their computer's clock is more than 15 minutes
from yours, so Sending can't tell their call from a recording of an old
one and stays silent to them. Fix the clock that's wrong (turn on automatic
time; a Raspberry Pi without internet time is a common culprit) and cast
again.

**"Their Sending is an older version that can't talk to yours"** (when
casting), or **"... tried to cast with an older version of Sending"** (while
attuned).
Your friend needs to update: they run the install line again. Your identity
and party are unaffected; nothing needs to be redone after updating.

**"UDP port 7600 is already in use".**
Another Sending is attuned (in another window or tab). Use that one, close
it, or attune on another port with `--port` (your friend's invite must name
that port).

**"your party is empty".**
Recruit your friend first: press `r` in the tavern, or
`sending recruit <name> <sigil>`.

**"sigil has no address".**
Ask your friend for a sigil made with `--addr` (or `--stun`), or both use
`--relay`.

**Their card shows a hooded figure.**
They are on an older version of Sending, they used `--no-card`, or their
card was lost on a bad network. The call itself is unaffected.

**macOS never asks for the mic, or the mic is silent.**
Grant microphone access to the terminal app, then retry. Check
`sending devices` and pass `--input` if the wrong device was chosen.

**Your friend hears themselves, or the call howls.**
Check that echo cancellation is on (the call screen shows "echo ward up";
press `e`). Turn your speakers down a little, or use headphones.

**Safety numbers do not match.**
Hang up. The sigil may have been swapped. Trade new sigils over a channel
you trust, recruit again, and compare the new number.

**Strangers get no reply.**
That is intentional. Sending does not answer anyone who is not in your
party.

## Security precautions

This section lists everything Sending does to keep your calls private, so
you can check it against the code. Nothing here is homemade cryptography:
Sending uses the well-studied Noise protocol and only frames its messages
into UDP packets.

### Encryption and identity

1. **End-to-end encryption.** Every packet after the handshake is encrypted
   and authenticated with ChaCha20-Poly1305. The keys come from a Noise IK
   handshake (`Noise_IK_25519_ChaChaPoly_BLAKE2s`) that only the two of you
   can complete. The crypto library is [`snow`](https://github.com/mcginty/snow)
   using only the RustCrypto and dalek backends (no OpenSSL).
2. **Forward secrecy.** Each call uses fresh, throwaway X25519 keys. Someone
   who steals your identity key later still cannot decrypt calls they
   recorded earlier.
3. **Mutual authentication.** The caller must already know the other
   person's public key (from their sigil or join code), and the person
   attuning checks the caller's key against their party. Nobody else can
   finish the handshake.
3b. **One-time join codes.** A join code adds a random 128-bit secret to
   your invite. A caller who presents it (inside the encrypted first
   handshake message, readable only by you) is let in once even though they
   aren't in your party yet, and is then added to it. Codes expire after 7
   days, are deleted the moment they're used, and are compared in constant
   time. A code is used up by whoever presents it, even someone already in
   your party. Callers with a wrong or missing code get the same silence as
   any stranger. Only a one-way digest of each unused code is kept (in
   `join-codes.txt`, readable only by you), so a copy of your config folder
   can't be used to join you.
4. **Bound to this app and version.** Every handshake mixes in the app name
   and protocol version, so messages from another program (or another
   version of this one) can never be confused with a Sending call.
5. **Safety numbers.** A 60-digit number derived from both keys (iterated
   BLAKE2b) lets you confirm out loud that nobody swapped a sigil. The
   runic seal is drawn from the same digits; the digits are always shown.

### Who can reach you

6. **Silence for strangers.** While attuned, Sending ignores anyone whose
   key isn't in your party. Strangers and port scanners get no reply at
   all, not even an error.
7. **Replay protection.** A recorded handshake can't be replayed: it carries
   a timestamp that must be within 15 minutes, a handshake Sending already
   answered is ignored outright (no reply, no work), and the call only
   counts as connected after an encrypted packet proves the caller holds
   the keys. Several half-finished handshakes are kept apart, so a stray one
   can't push out the friend who is really calling. Every packet carries a
   64-bit counter, and a 1,024-packet sliding window drops repeats.
8. **Tamper protection.** A packet that fails authentication is dropped
   silently. Sending only follows a change of the other person's network
   address (for example, Wi-Fi to Ethernet) after an authenticated packet
   arrives from the new address. In relay mode it only accepts packets from
   the relay.
9. **Size limits.** Packets are capped at 1,400 bytes, text messages at
   1,000 bytes, and character cards at 253 bytes; anything larger is
   refused.
9a. **No work for strangers.** Every handshake message carries a MAC keyed by
   the receiver's public key (as in WireGuard), so someone who doesn't know
   your key can't make Sending do any cryptographic work at all, and a
   listener flooded with handshakes first hands out a cookie bound to the
   sender's address and only works for handshakes that echo it, so a flood
   from forged addresses costs it nothing.
9b. **The relay can't be tricked or borrowed.** Its answers carry a random
   tag from your request, and your friend is only told an address the relay
   itself confirmed, so someone forging packets from the relay can't learn
   your friend's IP. A relay run with `--strict` only accepts computers that
   echo a cookie it sent them, so nobody can forge someone else's address
   and use your relay to send them traffic.

### What the traffic gives away

10. **Constant-bitrate audio.** Opus runs at a fixed bitrate, so every voice
    packet is the same size. (Variable-bitrate encrypted calls have been
    shown to leak words.)
11. **Silence looks like speech.** Sending keeps sending silent frames
    while you are muted or not talking, so an observer can't tell when you
    speak.
12. **Padded messages.** Text messages are padded to 128-byte steps.
    Character cards are always padded to exactly 256 bytes, and a card
    packet is sent at the same moments in every call, even with
    `--no-card` (an empty card), so the traffic doesn't reveal whether you
    share your character.
13. **Files are padded too.** Every file chunk is the same size on the
    wire (the last one is padded), and file names are padded to 128-byte
    steps. An observer can still see that a transfer happened and roughly
    how big it was; see "What Sending does not hide".

### The game layer

13. **Cards travel only inside the encrypted call.** Your character card is
    sent only after the handshake is confirmed, only to the person you are
    talking to, encrypted like your voice. It is never sent to a relay,
    STUN server, or anyone else in readable form.
14. **Everything from the other side is checked before it's shown.** A
    friend's card must match the expected format exactly, with known
    ancestries and classes and every number in range; anything else is
    ignored. Names are reduced to letters, digits, spaces, and `' - .`.
    Chat messages, file names and audio device names are stripped of control
    characters (including escape codes, zero-width and text-direction
    characters) before they are drawn, so nobody can send text that moves
    your cursor, retitles your window, forges part of your screen, or makes
    `photo<RLO>gpj.app` look like `photoppa.jpg`. In a group call nobody can
    pass as someone else: a name the host gave from its own party list
    can't be changed by a card, and repeated names get a number, like
    "Alice (3)". (The older plain-text call screen printed received messages
    as-is; this closes that hole.)
15. **The dice are fair and can't affect the call.** Rolls use your
    operating system's secure random number generator with rejection
    sampling, so every face is equally likely. The d20 is rolled after the
    call is already connected and only changes the text on screen.
16. **Roll once, checked on load.** Your rolls are written to disk before
    you see them. When the sheet is loaded, Sending checks that your
    assigned scores are exactly the dice you rolled and that every value is
    in range, and refuses a damaged or edited sheet instead of guessing.
    (This keeps the game honest. It is not a security boundary: you can
    always delete the sheet and start a new character.)
17. **No new compatibility risk.** Older versions of Sending simply ignore
    the card message, so calls between old and new versions still work and
    the protocol version didn't need to change.
18. **Clean cancel.** Pressing Esc while attuned stops listening within a
    fraction of a second and frees the port. No background listener is
    left running.
19. **No network lookups for convenience.** The tavern finds your local
    network address by asking your operating system which interface it
    would use; no packet is sent. Copying your sigil (`y`) uses your
    system's own clipboard tool, only when you press the key.

### On your computer

20. **Private files.** Your identity key, party list, and character sheet
    are created readable only by you, in a folder only you can open.
20b. **Optional passphrase.** `sending passphrase` seals your identity key:
    the passphrase is stretched with Argon2id (64 MiB of memory, 3 passes,
    so each guess is slow and expensive) into a key that encrypts the file
    with ChaCha20-Poly1305. The cost settings are authenticated too, so a
    tampered file can't quietly weaken them. The key file is replaced
    atomically, so a crash can't leave you without one. Sending asks for
    the passphrase once each time it starts. Forget it and there is no
    recovery: make a new identity and have your friends invite you again.
21. **Your private key stays put.** It never leaves your config folder.
    When background tasks need it to set up a call, they share the one
    copy in memory rather than duplicating it.
22. **Your terminal is put back.** Sending restores your terminal (normal
    screen, cursor, line mode) when it exits, even after an error.

### No phoning home

23. **No accounts, no telemetry, no analytics, no automatic updates.** With
    no `--stun` and no `--relay`, the only computer Sending talks to is the
    person you called or who called you. STUN and relays are opt-in.
24. **Blind relay.** The optional relay forwards only handshake and
    encrypted packets between the two members of a room. It cannot decrypt
    anything, keeps no traffic logs, stores nothing on disk, and forgets
    members after 30 seconds of silence. It sees a room tag derived from
    both keys, not the keys themselves.

### How it's built and checked

25. **Memory-safe code.** Sending is written in Rust, which rules out the
    memory bugs common in code that parses packets from the internet.
26. **Pinned and audited dependencies.** `Cargo.lock` pins every dependency
    version and checksum, builds use `--locked`, and CI runs `cargo audit`
    for known vulnerabilities on every push.
27. **Tests that try to break in.** The automated tests make real encrypted
    calls on your own machine and check that a tone crosses and character
    cards cross, and that strangers, wrong keys, replayed handshakes, and
    replayed or tampered packets all fail. Hostile character cards and
    escape-code names are tested too.
28. **Reproducible builds.** CI builds macOS and Linux binaries with path
    remapping and publishes checksums, so anyone can rebuild and compare.
29. **Open source under GPL-3.0-or-later**, so a modified build has to
    publish its source too.

### What Sending does not hide

- That a call happened, between which IP addresses, and for how long.
- Your IP address in a direct call (your friend sees it). A relay sees both
  IPs and can tell when the same pair talks again.
- In a group call, everything said, to the host (who relays the voices),
  and the host could in principle change who appears to have said what.
- That you sent a file, and roughly how large it was (to the nearest
  kilobyte), because a transfer adds packets to the call. The name and
  contents stay encrypted.
- Your character card, to the person you call. Your level roughly reflects
  how much time you have spent on calls; use `--no-card` if that bothers
  you.
- Anything on a compromised computer. Malware can still hear the
  microphone.
- A swapped sigil, if you never compare safety numbers.
- Your `identity.key` if someone copies it and you haven't set a
  passphrase (`sending passphrase`), or if they also learn your passphrase.
- Floods of traffic to your UDP port.
- A future quantum attacker; X25519 is not quantum-resistant.

Report vulnerabilities privately through GitHub's Security tab on the
repository, not in a public issue. See [SECURITY.md](../SECURITY.md) and
the threat model in the [README](../README.md).

## Desktop window

`sending-gui` is the same call in a window. It shares the identity, the
party, the relay, and `character.txt` with the terminal app, and it speaks
protocol 2, so either side can call the other.

### Starting and joining

**Start a party** on the home page opens your door and copies an invite
line, such as `Thalia invites you to a Sending party: sending:…`, to the
clipboard. Send it to a friend however you like. Each invite works once,
for seven days. While the party is open, **Copy** copies it again and
**New** makes another for a second friend. **Close the party** shuts the
door.

To join, copy the invite line and press Ctrl+V (Cmd+V on a Mac) anywhere in
the window, or click **Paste an invite**. A card shows who invited you;
**Join party** (or Enter) calls them. Pasting your own invite, or half of
one, says so instead. On Linux, `sending-gui.desktop` registers the
`sending:` scheme, so clicking an invite link opens the window with that
card up. Windows does the same when the link is passed to `sending-gui`.
On macOS, paste the invite.

Everyone you have shared a table with appears under **Your party**, most
recent first, with when you last played. Join calls them directly.

### Your character

You don't need one to talk. Until you make one, you sit in as a bard named
after your login. **Make it yours** on the home page (later **Edit**) opens
one screen with name, ancestry, class, and colour, each with a default.
**Not now** leaves without saving. Rolls and XP stay when you edit.

### On a call

Each person is a portrait card that glows while they speak. The dock at the
bottom has mute (M), deafen (O), and leave; in push-to-talk mode it also has
Hold to talk. The satchel button opens a small tray:

- **Dice**: a d20 and d4 through d100. A roll plays on screen and goes out
  as one text line on the call's chat. Everyone on a current Sending sees
  it. If the line cannot be sent, it stays on your screen and says so.
- **Files**: drop a file anywhere on the window to offer it to the table.
  Progress shows here. An incoming file shows its name and size with Take
  and No thanks. It is saved to the folder from Settings, which must
  already exist. Blank uses Downloads.
- **Quest**: a short adventure run by a computer Dungeon Master, for
  everyone on the call. See [Quest](#quest) below.
- **Journey**: your level and XP. Every call earns XP, more the longer you
  stay, and quests earn more.

If you hold the door, the tray also has **Invite another friend**.

The lock at the top right means the call is sealed end to end. Click it for
the route (direct or through your relay), the safety number to read aloud
together, and your ID.

### Quest

The Quest tab runs a 10 to 20 minute game of D&D for the people on the call.
The Dungeon Master is part of the app: it works offline and uses no AI
service or account.

1. Pick one of the six quests (or **Surprise me**), then pick one piece of
   gear for your class. Your last pick is remembered.
2. Whoever started is the leader and presses **Begin the quest**. Friends on
   the call see an invite in their Quest tab and click **Join**. Playing alone
   works too.
3. Each scene offers a few choices. Everyone taps to vote and sees who picked
   what; the most votes wins, or the leader can **Decide now**. Some choices
   open only for certain classes.
4. A **skill check** is a d20 plus your modifier against a difficulty. The
   best-suited hero rolls, on screen for everyone. A natural 20 always passes
   and a natural 1 always fails. Once per quest you can call on your class
   talent.
5. In a **fight**, the monster shows its next move. Each round every hero
   picks Attack, Talent, Defend, Tend wounds, or Potion (for a friend); then
   the dice fall together.
6. The epilogue tells how it ended and pays XP into your Journey: more for a
   success, plus extra for each skill check passed and each natural 20.
   Leaving early pays a little.

Your class gives skills, a combat kit, a talent and gated choices; your
race gives one small passive; your level raises hit points and modifiers; your
gear adds one more effect. Without a character you play a plain adventurer.

The leader's computer decides every roll and sends the result to everyone, so
all windows show the same story. If a friend drops off, the quest goes on; if
the leader drops, the quest ends for the rest. Quest messages ride the call's
encrypted text line (starting with `~Q1 `) and are hidden from the chat; update
everyone before playing, because older builds would show them as odd text.

**Your own quests.** A quest is a JSON file; see the six in
`crates/sending-gui/quests/`. Put new `.json` files in a `quests` folder next
to your `identity.key`. Files that fail the checks (broken links, unreachable
scenes, missing endings) are skipped. Everyone at the table needs the same
file at the same revision to play it.

### Settings

Settings (the gear on the home page) holds the microphone, the speakers,
open mic or push to talk, the theme, Calm the window (less motion; the
system's reduce-motion setting does the same), Sound cues, and the save
folder. Sound cues for a roll, a level-up, and an incoming file are off
until you turn them on.

The **Advanced** drawer holds the relay, Echo cancel, Noise suppression,
Auto gain, the global talk key, and the fine print (your ID, the version,
and the config folder). Echo cancel, Noise suppression, and Auto gain are on
by default and apply from the next call. The terminal uses the same three
(keys `e`, `n`, and `g`).

Global push-to-talk is off by default. Turn on Talk from any app in
Advanced and pick Right Alt, Right Ctrl, Space, or F13. The window then notices that key
while another app is in front. It does not steal the key. On macOS this is
a read of the key state, not an event tap, and the app does not ask for
Accessibility or Input Monitoring. If a future macOS hides that read until
you grant Input Monitoring, Sending will not request it: leave the option
off and hold Space in the window. On Linux the read uses X11
(`XQueryKeymap` via XWayland counts). A pure Wayland session with no X11
display cannot see the key, and Space inside the window is the fallback.
Windows uses `GetAsyncKeyState`, which does not install a keyboard hook.

## Known limits

- There is no iPhone or iOS app. The terminal app runs on macOS and Linux. The desktop window also runs on Windows.
- The terminal app runs full-screen in a terminal. `sending-gui` is a separate window on macOS, Windows, and Linux.
- Prebuilt, signed release binaries are not published yet.
- Hole punching through your relay works through most home routers, but not
  when both sides are behind "symmetric" NATs (many mobile and carrier
  networks); the call then simply stays on the relay.
- The terminal build is macOS and Linux. On Windows, use the desktop app.

Planned next: richer graphics in the terminal, and signed release binaries.
The window already has an opt-in global push-to-talk key (off by default).

## License

Sending is [GPL-3.0-or-later](https://github.com/ndybiehl/sending/blob/main/LICENSE).
