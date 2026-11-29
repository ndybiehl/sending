# Overnight log — 2026-11-28/29

Branch `claude/overnight-2026-11-29` (from `origin/main` 4b6d855). All times America/Denver.
Brief: `~/.claude-overnight/sending-brief.md`; rules: `~/.claude-overnight/RULES.md`.

Nothing here touched `~/.local/bin/sending`, the running `sending` tmux session, the
microphone, or the Keychain. Builds and tests ran only in this worktree.

## Morning summary (kept up to date)

_Filled in as passes complete; see the log below for details._

## Open questions for Randy

_(added through the night)_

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
