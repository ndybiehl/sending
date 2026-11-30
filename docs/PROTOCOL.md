# Wire protocol (v2)

Version 2 (this document) can't complete a handshake with version 1, the
protocol of releases before handshake MACs. Both sides must run a current
build; see [Versions](#versions) for what each side is told when they don't.

All traffic is UDP. The first byte of every datagram is a type; all our types
have the top bit set so they never collide with STUN (top two bits zero).

| Type | Name | Body |
| --- | --- | --- |
| `0x81` | HS1 | Noise IK message 1 (caller → callee; 104 bytes, or 120 with a join code), then `mac1: [u8; 16]` and `mac2: [u8; 16]`. Encrypted payload: 8-byte big-endian Unix time, optionally followed by a 16-byte join code. |
| `0x82` | HS2 | Noise IK message 2 (callee → caller; 48 bytes), then `mac1: [u8; 16]`. Empty payload. |
| `0x83` | COOKIE | Busy callee → caller: `nonce: [u8; 24]`, then the 16-byte cookie sealed with ChaCha20-Poly1305 (32 bytes). |
| `0x90` | DATA | `nonce: u64 BE` then ChaCha20-Poly1305 ciphertext of an inner message. |
| `0xA0` | JOIN | `room: [u8; 32]`, optionally followed by an 8-byte random `tag`, optionally followed by a 16-byte `cookie` (zeros until the relay has given one) — relay registration, never forwarded. |
| `0xA1` | SEEN | Relay → client reply to JOIN: the client's own public address (`4|6`, IP, port BE), followed by the JOIN's `tag` if it had one, followed by a fresh `cookie` if the JOIN had a cookie field. |
| `0xA2` | FWD | `room: [u8; 32]` then an HS1, HS2, COOKIE or DATA packet, for the other member of that room. |
| `0xB0` | PUNCH | 16 random bytes — NAT hole-punch filler, ignored. |

## Handshake

`Noise_IK_25519_ChaChaPoly_BLAKE2s`, prologue `"<app>/voice/v2"`.

1. The caller knows the callee's static key from the invite and sends HS1,
   retransmitting every 400 ms until HS2 arrives.
2. The callee first checks `mac1` (below), which costs one keyed hash; an HS1
   without a valid one is dropped before any Diffie-Hellman work. It then
   decrypts HS1, learns the caller's static key, and **drops it
   silently** unless that key is on its allow-list (or the payload carries one
   of the callee's unused join codes, compared in constant time) and the
   timestamp is within 15 minutes of its clock. Payloads of any length other
   than 8 or 24 bytes are dropped, as are small-order (degenerate) ephemeral or
   static keys. Otherwise it replies with HS2 (and re-sends the same
   HS2 if the same HS1 arrives again).
   * The callee remembers the ephemeral key of every HS1 it answered for 31
     minutes (the whole window in which its timestamp is acceptable) and
     ignores a *different* arrival of the same HS1 before doing any
     Diffie-Hellman work: a replayed handshake gets no reply at all.
   * Up to 8 answered handshakes wait for confirmation at once (20 s each,
     oldest dropped first), so a stray HS1 can't displace the caller who is
     really there.
3. The caller checks HS2's `mac1` before any Diffie-Hellman work, reads it,
   and immediately sends an authenticated DATA keepalive. The callee only
   considers the call connected once a DATA packet authenticates, so a replayed
   HS1 never results in a connected call (and a join code is only spent then).

### MACs and cookies

As in WireGuard. With `HASH` = BLAKE2s-256 and `MAC(key, m)` = keyed
BLAKE2s-128:

* `mac1 = MAC(HASH("<app>" || "/mac1/v2" || receiver_static_public), packet up to mac1)`.
  Only someone who knows the receiver's public key can make it, so scanners and
  strangers can't make a listener do any expensive work. On HS2 the receiver is
  the caller.
* `mac2 = MAC(cookie, packet up to mac2)`, or 16 zero bytes without a cookie.
* A callee that does Diffie-Hellman work for more than 20 HS1s in a second is
  *busy* for the next 5 s. While busy, an HS1 with a valid `mac1` but no valid
  `mac2` gets a COOKIE reply and nothing else, and each source that does present
  one may start at most 2 handshakes a second (burst 4).
* `cookie = MAC(secret, sender address || relay room, if relayed)`, where
  `secret` is random and replaced every 2 minutes (a cookie made with the
  previous secret still counts). Only someone who receives packets at the
  sender address can echo it, so forged source addresses cost nothing.
* The COOKIE reply seals the cookie with ChaCha20-Poly1305 under
  `HASH(HASH("<app>" || "/cookie/v2" || callee_static_public) || nonce)` (a
  fresh random 24-byte nonce per reply, so no key encrypts twice), with the
  triggering HS1's `mac1` as associated data: only the caller who sent that HS1,
  and knows the callee's key, can open it. 57 bytes, smaller than any HS1.
* A caller that opens a COOKIE re-sends its HS1 at once with `mac2` set. The
  callee recognises a retransmission by the HS1 without its MACs.

### Versions

HS1 and HS2 keep their type bytes, so relays that predate version 2 still
forward its handshakes (only COOKIE replies need a current relay).

* A current **caller** also sends, once a second, a version-1 HS1 (the
  `v1` prologue, no MACs, 105 or 121 bytes) whose timestamp's lowest byte is
  `0xA5`. Only an older callee answers it; a 49-byte version-1 HS2 that
  decrypts tells the caller the friend must update.
* A current **callee** reads a version-1 HS1 at most once a second (two
  Diffie-Hellman operations). If it comes from someone allowed to call (or
  with a valid join code, which is not spent), has a timestamp within 15
  minutes and isn't marked `0xA5`, it tells its user which friend tried with an
  older version.
* So that the **older** side's user is told too, using only what older builds
  already do: the current side completes the version-1 handshake (the callee
  answers such an HS1, at most once per person every 30 s, re-sending the same
  answer if the HS1 is retransmitted; the caller confirms
  the probe's answer, except when it carried a join code, which confirming
  would spend), sends one TEXT, *"Your Sending is out of date: the person on the
  other end runs a newer version, which can't talk to this one. Update it…"*,
  and a BYE 8 seconds later. The older build shows the message on its call
  screen, then "… ended the spell", and doesn't reconnect. Nothing it sends
  over that session is used; it is never a real call.

An invite may list several addresses separated by commas
(`<app>:<id>@a,b,c[#code]`). The caller sends HS1 to all of them each retry
and takes the first HS2; on a direct route the callee accepts the confirming
DATA from whichever source address it arrives (it is authenticated) and
follows it.

### Join codes

`#<code>` on an invite is 16 random bytes in lowercase base32. The issuer
stores unused codes for 7 days, but only as `BLAKE2s("<app>" || "/join-code/v1"
|| code)` plus the code's relay room (both one-way), so its files can't be used
to join; a caller presenting one in HS1 is admitted
once even if not on the allow-list, after which the app adds them as a contact
and deletes the code. Contacts are always saved without the code.

Both sides then use Noise's stateless transport mode: each DATA packet carries
its own nonce (a per-direction counter starting at 0), which the AEAD
authenticates. The receiver keeps a 1024-packet sliding replay window.

## Inner messages

| Kind | Body |
| --- | --- |
| `1` AUDIO | `seq: u32 BE`, one Opus frame (20 ms, 48 kHz mono, CBR) |
| `2` KEEPALIVE | — |
| `3` TEXT | `len: u16 BE`, UTF-8, zero padding to a multiple of 128 bytes |
| `4` BYE | — (sent 3× on hang-up) |
| `5` CARD | `len: u16 BE`, UTF-8 character card, zero padding to exactly 256 bytes |
| `6` FILE_OFFER | `id: u32`, `size: u64`, `blake2s: [u8; 32]`, `name_len: u16`, UTF-8 name (≤ 255 bytes), zero padding to a multiple of 128 bytes |
| `7` FILE_ACCEPT | `id: u32` |
| `8` FILE_CANCEL | `id: u32`, `reason: u8` (0 declined, 1 cancelled, 2 failed); sent 3× |
| `9` FILE_CHUNK | `id: u32`, `index: u32`, exactly 1024 bytes (last chunk zero-padded) |
| `10` FILE_ACK | `id: u32`, `base: u32`, `bitmap: [u8; 32]` |
| `13` GROUP_AUDIO | host → guest: `speaker: u8`, `seq: u32 BE`, one Opus frame (another participant's, forwarded unchanged) |
| `14` ROSTER | host → guest: `count: u8`, then `[id: u8][len: u8][name]` per participant (host is id 0), then `[0xFF][id]` naming the recipient's own entry (older hosts omit it), zero-padded to 512 bytes |
| `15` GROUP_TEXT | host → guest: `speaker: u8`, `len: u16 BE`, UTF-8, zero-padded to a multiple of 128 bytes |
| `11` FILE_DONE | `id: u32`, `ok: u8` (1 if the whole-file hash matched) |

All integers are big-endian.

Audio flows continuously for the whole call (silence frames when muted or not
talking), so packet timing and size don't reveal speech.

Receivers ignore inner kinds they don't know, so new kinds (like CARD) don't
need a protocol version bump: older builds drop them silently.

### File transfer

Files ride the call's existing Noise transport, so they get the same
end-to-end encryption, authentication and replay protection as audio. `id`
is chosen by the sender and is unique per direction for the call.

1. The sender hashes the file (BLAKE2s-256) and sends FILE_OFFER, repeating it
   every second until it hears back (up to 2 minutes).
2. The receiver shows the offer to the user. Nothing else happens until they
   accept (FILE_ACCEPT) or decline (FILE_CANCEL). A repeated offer is answered
   with the earlier decision.
3. The sender sends chunks inside a congestion window (starts at 16 chunks,
   slow start then additive increase, halved on a retransmit timeout, capped at
   256 chunks, and never past `base + 256` so every in-flight chunk fits the
   ack bitmap). The retransmit
   timeout is 3× the smoothed round-trip time, between 150 ms and 3 s.
4. The receiver writes chunks at their offsets in a hidden mode-600 part file
   and sends FILE_ACK after every 8 chunks or 20 ms: `base` = every chunk below
   it has arrived; bit `i` of `bitmap` (LSB first within each byte) = chunk
   `base + 1 + i` has arrived.
5. When every chunk is in, the receiver checks the hash, renames the part file
   to a sanitised, non-clobbering name, and sends FILE_DONE. While waiting for
   DONE the sender re-sends the last chunk once a second; a chunk or offer for
   a finished id is answered with the same DONE.
6. Either side may send FILE_CANCEL at any time. A transfer that hears nothing
   for 20 s is cancelled. Part files are deleted on cancel, failure, or hang-up.

Files are limited to 16 GiB; larger offers are declined before anything is
allocated. The receiver treats the name as untrusted: only the last path component is
kept, control characters and leading dots are stripped, and `:` becomes `_`.

### Character card

Each side sends a CARD 4 times (about 0 s, 0.5 s, 2 s and 5 s into the call;
repeats only because UDP is lossy). It is always padded to 256 bytes and always
sent, with an empty body when the user passes `--no-card`, so traffic does not
reveal whether a card is shared. The body (max 253 bytes) is:

```
card-v1|<name>|<ancestry>|<class>|<level>|<STR>,<DEX>,<CON>,<INT>,<WIS>,<CHA>|<hp>|<d20>
```

The receiver treats it as untrusted: the format must match exactly, ancestry
and class must be known keys, numbers must be in range (level 1-20, scores
1-30, hp ≤ 999, d20 1-20), and the name is reduced to letters, digits, space
and `' - .`. Anything else is ignored. The card is cosmetic and never affects
the call.

## Group calls

A group call is a star of ordinary two-party sessions. The host keeps its
listening socket open for more callers; a dispatcher hands each datagram to the
session whose path it came on (peer address, relay room, or punched address),
tries authenticating unclaimed DATA against each session (a peer that roamed),
and passes anything left (new handshakes) to the acceptor, which applies the
usual allow-list and join-code rules. Each guest is numbered 1, 2, ...

The host sends its own voice as AUDIO on every session and, for every AUDIO it
receives from guest *n*, sends GROUP_AUDIO with `speaker = n` to every other
guest (same Opus bytes, re-encrypted per session). Guests keep one jitter
buffer and decoder per speaker (the host's own voice is speaker 0) and mix them.
The host sends ROSTER on every change and every 5 s, and turns each guest's TEXT
into GROUP_TEXT for the others. Each guest sends its CARD to the host as in a
1:1 call; the host uses the name in the roster. Guests cannot authenticate
which participant produced a forwarded frame; they trust the host for that.

## Roaming

On a direct route, the peer address follows the source of the latest
authenticated packet, so a call survives a NAT rebinding or network change.

## Relay

`room = BLAKE2s("<app>" || "/relay-room/v1" || min(pkA, pkB) || max(pkA, pkB))`
for two friends, and `BLAKE2s("<app>" || "/relay-join/v1" || pk_host || join_code)`
for someone joining with a one-time code (only the host and the code holder can
compute it).

Peers send JOIN every few seconds; the relay answers with SEEN (the sender's
own address, never anyone else's) and pairs the (at most) two addresses in each
room. A JOIN may end with an 8-byte random tag, which the relay copies to the
end of its SEEN, so the client can tell the relay's real answer from a forged
one (anyone able to spoof the relay's address could otherwise make a client
announce *their* address to its friend, who would then reveal its own IP to them
by probing it). Relays from before the tag ignore a tagged JOIN, so clients send
each JOIN both plain and tagged; old clients never tag and get plain SEENs.

**Cookies (return routability).** A JOIN with the cookie field (57 bytes) gets a
SEEN that also carries `cookie = BLAKE2s("relay-cookie/v1" || secret ||
address || epoch)[..16]`, where `secret` is random per relay run and an epoch
is 2 minutes; a cookie is valid in its epoch and the next. Clients echo the
latest cookie in every JOIN (and send the plain JOIN only until a relay has
answered with a cookie). A relay started with `--strict` only makes an address
a member of a room when its JOIN echoes a valid cookie for that address, so a
forged JOIN can't enrol someone else's address, and the relay can't be used to
send traffic to it. Without `--strict` every kind of JOIN enrols, as before.
The answer is always smaller than the JOIN it answers. One address may be in up to 64 rooms (a listener waits in one per friend
and per unused join code, on one socket), so packets are tagged: clients send
`FWD room packet`, and the relay forwards the whole FWD datagram to the other
member of that room, only for HS1/HS2/COOKIE/DATA inside, only from a member, within a
per-sender budget (1.5 MB/s, 3 MB burst). Untagged HS1/HS2/DATA from a member of
exactly one room are still forwarded for older clients. Members expire after
30 s of silence.

### Hole punching through the relay

On a relayed call each side sends inner message `12` ADDR (`count`, then up to
three addresses, zero-padded to 64 bytes) carrying the public address the relay
reported in a SEEN that echoed the client's tag (or, if no tagged SEEN arrives
within 3 s, i.e. the relay predates tags, the untagged one), inside the
encrypted session, a few times, and again whenever that address changes. On receiving ADDR a
peer probes those addresses with PUNCH filler plus an authenticated DATA
keepalive, every 500 ms for 20 s and then every 5 s. The first authenticated
DATA that arrives directly (not via the relay) switches sending to that address;
if nothing authenticated arrives on it for 4 s, sending falls back to the relay
and fast probing restarts. A caller may send HS1 over direct addresses and the
relay at once; the callee answers on whichever path each copy came in on, and
the path of the confirming DATA becomes the route.
