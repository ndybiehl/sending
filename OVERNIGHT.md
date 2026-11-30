# Overnight log — 2026-11-28/29

Branch `claude/overnight-2026-11-29` (from `origin/main` 4b6d855). All times America/Denver.
Brief: `~/.claude-overnight/sending-brief.md`; rules: `~/.claude-overnight/RULES.md`.

Nothing here touched `~/.local/bin/sending`, the running `sending` tmux session, the
microphone, or the Keychain. Builds and tests ran only in this worktree.

## Morning summary (kept up to date)

49 commits on `claude/overnight-2026-11-29`, tests 70 → 121, clippy clean (current
toolchain), `cargo fmt` clean. Not merged anywhere; nothing installed.

**Security fixes (pass 1)**
- Crafted invites could add a line (another key) to `contacts.txt`, i.e. to your allow-list:
  invite addresses are now strictly validated.
- A replayed handshake could knock out the real caller's pending handshake; replays of an
  answered handshake are now ignored outright (cache of answered ephemerals), and several
  pending handshakes are kept apart.
- Forged relay answers (SEEN) could reveal your friend's IP to whoever forged them: SEEN
  is now tagged/proven. Plus an **opt-in `sending-relay --strict`** mode with
  return-routability cookies so the relay can't be used as a reflector.
- Join codes are spent by whoever presents them; small-order keys refused; private files
  written atomically at mode 600; received files quarantined on macOS and never
  clobbered; a hidden-file bypass in received names (`". .bashrc"`); bidi characters
  stripped; group-roster impersonation blocked; per-guest safety numbers for hosts;
  the "read the first digits" guidance raised to six groups (shorter prefixes can be
  ground offline).

**Bugs that affected real use (passes 2–3)**
- **Hole punching never worked in the real app on macOS** (IPv4 probes on a dual-stack
  socket → `EINVAL`). Fixed and verified in the real binary.
- **Dropped hosted calls often failed to reconnect** ("Address already in use"): fixed.
- Joiners and group guests couldn't always get back in after a drop: fixed (including a
  regression of my own from earlier in the night, caught by the end-to-end runs).
- A lock-order inversion could deadlock a relayed call silently: fixed.
- Transient network errors ended calls instead of reconnecting: fixed.
- Jitter buffer kept extra delay forever after each network stall (e.g. 60 → 180 ms):
  now trimmed in speech pauses, and the buffer adapts to measured jitter.
- Push-to-talk cut the last syllable, and stayed live if you switched windows while
  holding the key: fixed.
- Large received files no longer stall that person's audio or freeze the screen while
  their hash is checked.
- Plus: friend's wrong clock is now explained on the attune screen, long non-ASCII
  messages no longer fail, idle calls no longer wake the CPU 500×/s, CJK names render,
  UI glitches fixed.

**New**
- `sending doctor` (aka `scry`): who can reach you, and why.
- `sending-relay --strict` (opt-in) and `scripts/build-macos-local.sh` (stable signing).
- `SENDING_FAKE_AUDIO=1`: run real calls without audio devices (testing).

**Protocol v2 (this morning, approved)**: WireGuard-style MAC1 on HS1/HS2 (strangers who
don't know your key can't make Sending do any DH work) and cookies when flooded (forged
sources cost nothing). Incompatible with v1: a current caller says "their Sending is an
older version... ask them to update"; a current listener names the friend who tried with an
old version; and the old build itself gets a message on its call screen saying it is out of
date, then the call ends (no silent hang on either side). Verified end to end against the
previous release built from source (except the old side's call screen, which would open the
microphone), and through the previous release's relay.

**For you to do**
1. **Everyone must update** (protocol v2), including you on every machine. Update the relay
   on the Pi too (`SENDING_RELAY=1 ... install.sh` once this is merged); v2 calls do work
   through an old relay, but cookies and authenticated punching need the new one. `--strict`
   stays opt-in as you decided.
2. Signing: `scripts/build-macos-local.sh --dry-run`, then without `--dry-run` (may ask
   once for Keychain access to the GrokBar Local Dev key), `--install` to replace
   `~/.local/bin` safely. I did not run it.
3. Read "Open questions" below.
4. Try `SENDING_FAKE_AUDIO=1` with two `--home` folders to see calls without audio devices.

**Compatibility**: new clients ↔ old relay, old clients ↔ new (non-strict) relay, and
old ↔ new clients all keep working (old guests ignore the new roster trailer; old relays
ignore tagged/cookie JOINs). Only a `--strict` relay requires new clients.

## Open questions for Randy

1. **Strict relay by default?** `--strict` is opt-in tonight so nobody gets locked out.
   Once everyone is updated it could become the default (and the service file's).
2. ~~DoS hardening of HS1~~: **done this morning on your go-ahead** (protocol v2, see the
   09:45 entry). Everyone, including the relay, needs to update; current builds explain
   version mismatches.
3. ~~Join codes stored raw~~: done after all (05:30). The host now keeps only a digest of
   each code plus its relay room (both one-way), which needed no protocol change; old files
   are upgraded on first read.
4. **Safety numbers depend only on the static keys**, so they can be ground offline; the fix
   tonight is guidance (six groups). A stronger design would make the comparison string
   depend on each call's handshake (ZRTP-style short authentication string) or use a
   memory-hard derivation; both change what users see. Worth discussing.
5. `SENDING_FAKE_AUDIO=1` is a developer switch I added for testing; keep it, or hide it
   behind a build feature?

## Log

### 23:50 — Start, read-through

- No earlier overnight work existed on this branch (no OVERNIGHT.md, no remote branch),
  so this run starts from scratch.
- Toolchain: Homebrew cargo/rustc 1.100 (no rustup here, so `rust-toolchain.toml`'s 1.88
  pin isn't honoured locally). Baseline: `cargo build --workspace --all-targets` OK,
  `cargo test --workspace` **70/70 pass**, `cargo fmt --check` clean, `cargo clippy -D warnings`
  fails on 5 lints that only exist in newer clippy (`manual_is_multiple_of`,
  `chunks_exact` with a constant size); fixable with APIs that exist in 1.88.
- Read all of `sending-proto` (session, identity, relay, replay, stun, file, packet), the relay
  binary, and the app's security-relevant code (config, keyfile, main, table, call, transfer,
  tui, portmap, hero card parser), plus PROTOCOL.md, README threat model and install.sh.

Findings queued for pass 1 (security), most important first:

1. **Contacts-file injection through a crafted invite.** `Invite::parse` accepts any bytes in
   the address part, including newlines. `sending join '<id>@1.2.3.4\nalice sending:<other
   key>@...#code'` saves an extra `alice` line with someone else's key into `contacts.txt`,
   i.e. onto your allow-list, and escape sequences in an address reach the terminal via
   `sending contacts`.
2. **A replayed HS1 can knock out a legitimate pending handshake.** The listener keeps only one
   unconfirmed handshake; a captured HS1 replayed within the 15-minute clock window replaces
   it, so the real caller's confirming DATA no longer authenticates and the call never comes
   up. A replay also costs the listener 5 X25519 operations.
3. **Join codes are not always spent.** If the person presenting a code is already in your
   party, the code stays valid (both in `attune` and when joining a running group call), so a
   "works once" code can be used again by someone else.
4. **Hub handshake queue is unbounded** and receives every unclaimed datagram (garbage
   included); a flood grows memory without limit while hosting.
5. **Relay `SEEN` is unauthenticated.** Anyone who can spoof a datagram from the relay's
   address to your socket can make you announce *their* address as yours inside the call; your
   friend then probes it, revealing your friend's IP to them, and they can sit in the direct
   path. Needs a relay change (nonce echo) that stays compatible with old relays/clients.
6. Low-order X25519 public keys are accepted (in invites and handshakes). With such a key the
   DH results are predictable; anyone could impersonate a contact saved with one (e.g. a
   joiner who deliberately uses one). Defence in depth.
7. Smaller items: bidi/format characters (U+202E etc.) not stripped from peer text and file
   names; `write_private` keeps old permissions on an existing file; identity file not fsynced
   before rename; unbounded pending file offers; relay exits on unexpected socket errors.

Robustness bugs noticed while reading (pass 2):

- **Hole punching cannot work in the real app on macOS**: the app binds a dual-stack `[::]`
  socket, but punch probes go to plain IPv4 candidate addresses, which macOS rejects with
  `EINVAL` (verified with a scratch program); the tests use IPv4-only sockets so they pass.
- Group host's door thread restarts `accept_queued` every second, dropping any handshake that
  is mid-confirmation at that moment; the joiner then sits silent for 15 s.
- A guest reconnecting from the same address can't get back in until their old leg times out.
- Transient send errors (no route, network down after Wi-Fi change or sleep) end a call with
  "The spell broke" instead of the automatic reconnect.
- Host speaker ids wrap after 255 joins (`AtomicU8`), colliding with the host's id 0.

### 00:05 — Pass 1 (security): first two batches committed (58ffbe8, 8532f69)

Fixed, each with a test that fails on the old code (checked by temporarily reverting the
fix where practical):

| Issue | Fix | Test |
| --- | --- | --- |
| Contacts injection via invite address | `Invite::parse` only accepts `[A-Za-z0-9.:-[]%,=_]` (≤ 512 bytes) after `@`; `sending invite --addr` checked too | `invites_with_smuggled_text_are_refused` |
| Weak (small-order) X25519 keys | refused in `PublicId::parse`, in HS1 (ephemeral + static) and HS2 (ephemeral) | `weak_keys_are_refused` |
| Replayed HS1 displaces the real caller | up to 8 pending handshakes (20 s each) instead of 1 | `replayed_handshake_cannot_push_out_the_real_caller` (fails with 1 slot) |
| Replayed HS1 answered / costs 5 DH ops | process-wide cache of answered HS1 ephemerals (31 min, ≤ 4096), checked before any DH | `handshake_replayed_after_the_call_gets_no_answer`; retransmissions still work: `lost_answers_are_recovered_by_retransmission` |
| Join code not spent by a known contact | spent whenever presented (attune + joining a running call) | (UI path; logic is two lines) |
| Unbounded hub queue, garbage queued | `sync_channel(256)` + `try_send`; only HS1/DATA queued | covered by group tests |
| Forged relay SEEN leaks friend's IP | JOIN carries an 8-byte random tag, SEEN echoes it; only proven addresses are announced; untagged fallback after 3 s for old relays | `forged_relay_answer_is_not_announced` (fails if forged answer preferred), `punching_still_works_with_an_old_relay`, relay unit test |
| Peer text / file names with bidi overrides | `tui::clean` and `safe_name` drop zero-width and bidi characters | unit tests |
| Private files | atomic temp+fsync+rename, always chmod 600, key text zeroized, contact names one safe word | `private_files_are_tightened_and_written_whole` |
| Offer flood | ≤ 32 unanswered offers, bounded refused/finished id sets | `a_flood_of_offers_is_capped` |
| Debug-build panics on crafted numbers | jitter seq math and file-ack base use wrapping/checked arithmetic | `hostile_sequence_numbers_do_not_panic` |
| Short Opus frames left stale samples | decode must return exactly 960 samples | `only_whole_20ms_frames_decode` |
| Relay exits on unexpected socket error | logs once a minute and continues | — |
| Passphrase buffer reallocations | prompt buffer pre-sized (no stray copies), pasted text zeroized | — |

Robustness fixes that fell out of the same code (pass 2 items, done early):

- **Hole punching works on the app's dual-stack socket** (v4-mapped probe addresses):
  `punching_works_on_dual_stack_sockets` fails without the fix. This was broken for every
  real relayed call on macOS.
- Group calls: the door no longer restarts its listener every second; a guest calling back
  from the same address is admitted at once and replaces their dead leg
  (`guest_calling_back_from_the_same_address_gets_straight_back_in`, fails on old hub);
  speaker ids never wrap onto the host's 0.
- Transient network errors (no route / network down / ENOBUFS / ICMP) no longer end calls or
  waits; the 15 s idle timer leads to the normal reconnect instead of "The spell broke".

Protocol doc updated (tagged JOIN/SEEN, replay cache, pending handshakes). Compatibility:
old clients ↔ new relay and new clients ↔ old relay both keep working (tested with an
emulated old relay). **Randy: update the relay on the Pi** to get authenticated SEEN.

Considered and deliberately not changed (see open questions): relay JOIN source validation
(cookie), WireGuard-style MAC1 for HS1, hashing stored join codes.

### 00:10 — Pass 1 finished (75e167b, 58afb1e)

- **Safety-number guidance was too weak.** The number depends only on the two static keys,
  so whoever swaps sigils can grind keys offline to match a prefix: 1–2 groups (~33 bits)
  fall to a birthday search in seconds, the 12 runes (~55 bits) in minutes on a GPU, six
  groups (~100 bits) are out of reach. The call screen said "Read the first digits aloud";
  now call screen, CLI, README and manual say *at least the first six groups*, and
  `sending party` shows six groups.
- Group roster: a guest's character card can no longer rename a guest the host named from
  its own party, and duplicate names get the speaker number ("Alice (3)").
- Received files: hard-linked into place (never replace a file that appeared meanwhile;
  dangling symlinks count as taken), and quarantined on macOS (`com.apple.quarantine`), so
  Gatekeeper checks a received app or script before it runs.
- `--home` only chmods a folder Sending created (`--home ~` used to chmod your home to 700).
- UPnP follows a description URL only on the device that answered, at a private address.
- `identity.key` with loose permissions is made 600 on load; `sending passphrase` notes that
  older backups still hold the unsealed key.

### 00:15 — Pass 2 (robustness), pass 3 (call quality), pass 4 (UX)

Pass 2:
- **Dropped hosted calls often couldn't reconnect**: `attune` re-bound port 7600 right away
  while the hub and door threads still held the socket → "Address already in use". The hub
  now joins its thread on stop and the app joins the door thread (test
  `hosting_frees_the_port_as_soon_as_the_call_ends` reproduced the bug).
- After a hosted call drops, the reconnect wait admits the whole party (not just whoever
  called first), so everyone in a group call can come back.
- Relay rooms re-joined every 1 s for 5 s, then every 5 s (was 500 ms per room).
- Idle calls no longer wake the file thread 500×/s.

Pass 3:
- Echo: the brief says "no AEC today", but WebRTC AEC3 (pure-Rust `aec3` crate) is already in
  and on by default (`e` toggles); its tests show >15 dB echo reduction. No change needed.
- **Jitter buffer latency**: every network stall and any fast sender clock added delay that
  stayed until 8 extra frames piled up (one 150 ms stall left a 60 ms buffer at 180 ms for
  the rest of the call). Now surplus held over a whole 2 s window is trimmed, in speech
  pauses when possible, and the target adapts to measured jitter (95th percentile of
  lateness over 5 s, drift fitted out), between `--jitter` and 12 frames. Simulation tests
  for drift, stalls, bursts and non-stop talking (drift/stall tests fail without trimming).
- **Push-to-talk tail**: 120 ms after letting go (the last syllable was still in the
  pipeline and got zeroed). Mute still cuts at once.
- **Push-to-talk focus loss**: switching windows while holding the key left the mic live
  (the release went to the other window). Focus reporting is now on; losing focus lets go.

Pass 4:
- Help text for all positional args; `--bitrate`/`--jitter` range-checked; clearer
  `sending add` errors.
- TUI walk-through in a detached tmux session (scratch `--home`, no calls, no invite screen
  since it talks to the router): fixed backdrop stars showing inside the tavern boxes and
  between buttons, and text running over the dice panel's border.

### 00:20–00:30 — Pass 5 (tests, docs) and loose ends

- **Fuzz-style tests** for every parser that sees network input (inner messages, ADDR,
  relay/STUN packets, file messages, invites, character cards, file names), run under debug
  overflow checks. None panic. They found one real bug: `safe_name` turned `". .bashrc"`
  into the hidden `.bashrc` (fixed: any leading run of dots and spaces is stripped).
- Hub flood test (≤ 256 queued, filler never queued).
- **Clock-skew diagnosis**: a friend whose clock is > 15 min off got silence forever with no
  explanation. The listener (after authenticating them) now shows "Alice tried to cast, but
  their clock is N minutes ahead/behind yours" on the attune screen. Test included.
- Busy port error says "is Sending already attuned in another window?".
- `scripts/build-macos-local.sh`: build + sign with the stable "GrokBar Local Dev" identity
  (CLAUDE.md rule), no ad-hoc fallback, installs by replacing files (no exit 137). **Only run
  with `--dry-run`** tonight; the real run may need a one-time Keychain approval from you.
- Manual and README brought up to date (several sections were wrong: "automatic hole
  punching is not built yet", `~/.cargo/bin` PATH advice, a dead `#courier-blind-relay`
  link).

Note: the session paused for a usage-limit reset around 00:35 and resumed at 04:41.

### 04:41 — Round two

- **Group calls: the host can now check every guest's safety number** (it only ever saw the
  first guest's). Shown in a note when someone joins; `w` (or clicking the number) steps
  through everyone. `w` is now reserved from push-to-talk keys.
- **Deadlock fixed**: `tick()` took `punch` then `candidates`; `process()` took them in the
  opposite order on an ADDR message. If they met, the send and receive threads hung and the
  call went silent without ever timing out. Audited all other lock nestings: no others.
- **Regression of mine, fixed**: after my earlier "let the whole party back in" change, the
  reconnect wait used the allow-list and relay rooms from when attuning began, so someone who
  had just joined with a join code (code spent, not yet on that list, host not in their relay
  pair room) couldn't get back in after a drop. The host now keeps a shared list that grows
  with everyone let in during the session, and derives relay rooms from it on every restart
  (also for the group door). Unit test for `HostSetup`.
- Jitter estimator resets after a ≥ 5 s gap; guests drop buffers of speakers who left.

### 04:50 — End-to-end runs of the real app (no audio devices)

Added `SENDING_FAKE_AUDIO=1` (no audio device is opened at all: the "mic" sends a quiet tone,
the "speaker" drains and discards). With it I drove real calls between scratch `--home`
copies in detached tmux sessions on localhost ports 7711–7713 and 7791 (never 7600, never
the router: `--no-router`, `--addr`, local relay):

| Flow | Result |
| --- | --- |
| 1:1 call (attune/cast), talk toggle, sound on, message both ways | works; escape text arrives as literal text |
| Drop (caller frozen 19 s) → host RECONNECTING → caller back | works (port re-bind fix confirmed in the app) |
| Three-way group call | works; found and fixed: first guest shown by card name, guests' "(you)" missing, guest's safety number not labelled as "with the host", "others" meter label, `::ffff:` in addresses |
| Mid-session recruit joining the group | fixed: the door now also checks the current party list |
| Join code onboarding (`invite --addr` → `join`) | works; both sides save each other; code consumed |
| Joiner drops and reconnects | works; placeholder names ("your friend") now replaced by the saved names |
| 300 kB file via the UI | byte-identical, mode 600, quarantine flag set |
| Relayed call (dead direct address) via local `sending-relay` | **punched through to direct within ~1 s on dual-stack sockets** (the real-app case that used to fail) |

The ROSTER message now carries the recipient's own number after the entries (`[0xFF][id]`),
which older guests ignore.

### 05:00 — Round two, continued

- **Relay cookies + `sending-relay --strict`** (was open question 1): SEEN answers to
  cookie JOINs carry a 16-byte address-bound cookie (keyed BLAKE2s, random per run, valid
  2–4 min); clients echo it everywhere they JOIN and re-join at once when it changes; a
  strict relay only enrols addresses that echo a valid cookie, so forged sources can never
  become forwarding targets. Opt-in: without `--strict` nothing changes, and old clients
  can't use a strict relay. Unit test (forged address can't enrol, cookies expire) and
  integration tests (relayed join-code call and punch-through via a strict relay; both fail
  if clients don't echo). Also verified in the real app: group call with both guests via a
  strict local relay, all legs punched through, forwarded voice heard.
- **`sending doctor`** (alias `scry`): identity, party, port, home/Tailscale addresses,
  router (public IP / CGNAT, skippable with `--no-router`), relay (answers? latency, address
  it sees, up to date?), then plain advice. `relay::probe` is tested against current, strict,
  old and missing relays. Run tonight only with `--no-router` against local relays.
- **Hashing moved off the audio and screen threads**: a received file's final hash check
  ran on the leg's receive thread with the transfer lock held (audio stalled, screen froze
  for seconds on big files), and offering a file hashed it on the screen thread. Both now
  run on their own short-lived threads ("sealing it..." / "checking seal..."). Test: offering
  a large file returns at once.
- Long messages with non-ASCII text are split into packet-sized pieces instead of failing.
- A join attempt that finds no one mentions a used/expired code and `sending doctor`.
- **Wide characters** (CJK, emoji) in names are drawn in two cells instead of being
  garbled by the next character; centring/truncation by display width.

### 05:15 — More round-two fixes

- `SENDING_RELAY_STRICT=1` for the Pi installer (adds `--strict` to the service).
- Character-sheet parser fuzzed (damaged sheets refused, no panics).
- **Esc while casting** used to leave the handshake running for up to 20 s; if the friend
  answered meanwhile, they got a call with nobody on it (connected, then silent, then a
  reconnect loop). The caller's handshake is now cancellable and stops within a poll
  interval; RECONNECTING no longer freezes for 3 s on Esc. Test included.

### 05:25 — Reconnect XP, join codes at rest

- A reconnect now continues the same casting: same opening d20 (no second tumble), and later
  segments earn time XP only. Before, every reconnect counted as a new cast with a fresh
  natural-20 chance, so a flaky line farmed XP.
- **Join codes are no longer stored in the clear**: `join-codes.txt` keeps
  `BLAKE2s(app || "/join-code/v1" || code)` and the code's relay room; the listener compares
  digests in constant time. Old files are upgraded on first read (test), and an end-to-end
  join with a code works and spends it. No protocol change.
- Threat model / manual: relay answer authentication and strict mode.


## Randy decisions 2026-11-29 morning (added ~8:55 AM MT by Grok Bot, relaying Randy)
- **YES to HS1 DoS hardening (open question 2, WireGuard-style MAC1 / cookie for HS1).** Randy approved the backward-incompatible handshake change. Implement it with tests, update docs/PROTOCOL.md, README/threat model, and note the compatibility break clearly (bump protocol version so old clients fail with a clear message, not a silent hang). Keep it on branch `claude/overnight-2026-11-29` only: no merge to main, no install, do not replace ~/.local/bin/sending, do not touch ~/Projects/sending or the live `sending` tmux session.
- **Strict relay: keep `--strict` opt-in (NOT default).** Randy is undecided; leave the default as is. No further work needed on making it default.
- Everything in RULES.md still applies (never /usage-credits, no spending, push only to the branch).

### 09:45 — Protocol v2: HS1 DoS hardening (Randy approved open question 2)

Randy's decisions arrived via the brief (~08:55): yes to the incompatible MAC1/cookie change
with a version bump and clear messages; keep `--strict` opt-in.

- New module `sending-proto/src/handshake.rs`: `mac1` (keyed BLAKE2s-128, key =
  BLAKE2s(app || "/mac1/v2" || receiver's static public key)) on HS1 and HS2; `mac2` on HS1
  keyed by a cookie; COOKIE reply (0x83, 57 bytes) sealing the cookie with ChaCha20-Poly1305
  under a per-reply key derived from the listener's public key and a random 24-byte nonce,
  bound to the HS1's mac1. No new dependencies (blake2's `Blake2sMac`, snow's cipher).
- Listener: HS1 without a valid mac1 → dropped after one hash (no DH). More than 20 DH-costing
  HS1s/s → busy for 5 s: HS1s without a valid mac2 get a COOKIE and nothing else, proven
  sources are paced (2/s, burst 4). Cookie = MAC(secret rotated every 2 min, address || relay
  room). Retransmissions are matched without their MACs.
- Caller: echoes a cookie at once; checks HS2's mac1 before DH.
- `PROTOCOL_VERSION` 2 (prologue `sending/voice/v2`). HS1/HS2 keep their type bytes so old
  relays still forward them (relays now also forward COOKIE).
- Version messages: a v2 caller also sends a marked v1 HS1 once a second; only an old
  listener answers, and the caller then fails with `PeerTooOld` → "bea answered, but their
  Sending is an older version that can't talk to yours... Ask them to update". A v2 listener
  reads v1 HS1s at most once a second (never answering) and shows "testa tried to cast with
  an older version of Sending..." on the attune screen (or as a note in a hosted call).
  Probes are marked (`0xA5` in the timestamp's low byte) so they aren't mistaken for old
  clients. Old builds themselves can only time out; that can't be fixed from this side.
- Tests (each fails with its mechanism removed): junk and wrong-key HS1s cost no DH
  (per-thread work counter); a flood triggers cookies while a friend still gets in; a v2
  caller is told about an emulated v1 listener; a v2 listener notices a v1 caller and ignores
  a probe. 119 tests total.
- End to end with the previous release built from source in the scratchpad (never Randy's
  installed binary; no call can connect across versions, so no audio device was opened):
  old caller → new listener shows the notice; new caller → old listener gets the message;
  v2 relayed call through the old relay works and punches through.
- Docs: PROTOCOL.md (v2 layouts, MACs/cookies, versions), README (version note, threat
  model), manual (updating, troubleshooting, security precautions).
- Wait screens now size themselves to their text (the notice pushed the rune ring onto the
  button row).

### 10:00 — Wrap-up

- Version 0.2.0; `sending --version` says `sending 0.2.0 (protocol 2)` (a test keeps it in
  step with `PROTOCOL_VERSION`), and `sending doctor` starts with the same line, so friends can
  compare. `Cargo.lock` updated; `--locked` builds, clippy and all 120 tests pass.
- The v2 handshake parsers are in the fuzz tests too.
- Final end-to-end run on this build: join-code onboarding (code spent afterwards), a third
  person joining as a group member, relayed calls through both the old and the new relay.
- Scratch identities and the old-release build lived only in the session scratchpad; nothing
  outside this worktree was changed, installed or signed.

### 10:10 — Randy's decisions re-checked; old clients now get the message too

Re-read the decisions (brief and OVERNIGHT.md, both unchanged since 08:54): HS1 hardening is
done, `--strict` stays opt-in, branch-only. One part of decision 1 was only half met: *old*
clients still timed out silently; only users of the new build got a message. Fixed using only
behaviour old builds already have:

- A current listener answers an old friend's version-1 handshake (at most once per person per
  30 s, only for people allowed to call or holding a valid join code, which is not spent, and
  only with a fresh timestamp), and a current caller confirms an old listener's answer to its
  probe (not when the call used a join code, since confirming would spend it).
- Over that one version-1 session the current side sends a single message, "Your Sending is
  out of date: the person on the other end runs a newer version, which can't talk to this
  one. Update it (run the install line again)…", waits 8 s so it can be read, then hangs up,
  so the old build shows the message on its call screen and then "… ended the spell" (no
  reconnect loop). Nothing received over it is used; it never becomes a real call.
- The new caller's message adds "Their screen shows a note saying so."
- Tests (emulated v1 peers on both sides; both fail if the note isn't sent): the old listener
  receives the note then a BYE; an old caller receives the note then a BYE and the listener
  never reports a call. The earlier "old callers are never answered" assertion was updated to
  the new behaviour (probes are still never answered). 121 tests pass.
- Not run end to end against the real old binary: on the old side this opens a call screen,
  and with it the microphone, which tonight's rules forbid. Worth one manual try with a
  friend who hasn't updated yet.
- Docs: PROTOCOL.md Versions section, README version note, manual's Updating section.

### 14:45 — Afternoon review pass

- No new decisions since 08:54 (brief and OVERNIGHT.md unchanged).
- Fresh-eyes review of the protocol-v2 code. One fix: if the single version-1 answer to an
  old friend was lost, the listener wouldn't answer again for 30 s, so the old client never
  got the update note; the answer is now cached and re-sent for identical retransmissions
  (the old-caller test drops the first answer and fails without the cache).
- README now points at all security-relevant files (it named only `session.rs`, "~400
  lines"); PROTOCOL.md mentions the re-sent answer.
- Release build with LTO compiles (`sending` 3.4 MB), and all 121 tests also pass in release
  mode.
