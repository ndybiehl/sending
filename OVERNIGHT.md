# Overnight log — 2026-11-28/29

Branch `claude/overnight-2026-11-29` (from `origin/main` 4b6d855). All times America/Denver.
Brief: `~/.claude-overnight/sending-brief.md`; rules: `~/.claude-overnight/RULES.md`.

Nothing here touched `~/.local/bin/sending`, the running `sending` tmux session, the
microphone, or the Keychain. Builds and tests ran only in this worktree.

## Morning summary (kept up to date)

_Filled in as passes complete; see the log below for details._

## Open questions for Randy

1. **Relay as a source-hiding reflector.** Anyone can spoof JOINs for a victim's address
   into a made-up room, join it themselves (also spoofed), and have your relay forward up to
   1.5 MB/s per spoofed sender to the victim. Not an amplifier (1:1), but it hides the
   attacker and could get your home IP flagged. The real fix is a return-routability cookie
   in SEEN that clients echo in JOIN (a protocol change, old clients would need a
   compatibility mode). Want it? I left it out tonight because it changes the relay contract.
2. **DoS hardening of HS1 (WireGuard-style MAC1).** A stranger's garbage HS1 still costs one
   X25519 operation. A MAC keyed by your public key would let the listener drop packets from
   anyone who doesn't know your key without DH, but it's an incompatible handshake change.
   The README already lists DoS as out of scope; I only removed the replay cost.
3. **Join codes are stored raw** in `join-codes.txt` (mode 600). With a passphrase-sealed
   identity, that file is the softest thing in the folder: a stolen copy lets someone use an
   unspent code within 7 days. Storing only a hash would need the relay join room derived
   from the hash too (incompatible with current clients for relayed joins).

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
