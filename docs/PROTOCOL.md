# Wire protocol (v1)

All traffic is UDP. The first byte of every datagram is a type; all our types
have the top bit set so they never collide with STUN (top two bits zero).

| Type | Name | Body |
| --- | --- | --- |
| `0x81` | HS1 | Noise IK message 1 (caller → callee). Encrypted payload: 8-byte big-endian Unix time. |
| `0x82` | HS2 | Noise IK message 2 (callee → caller). Empty payload. |
| `0x90` | DATA | `nonce: u64 BE` then ChaCha20-Poly1305 ciphertext of an inner message. |
| `0xA0` | JOIN | `room: [u8; 32]` — relay registration, never forwarded. |
| `0xB0` | PUNCH | 16 random bytes — NAT hole-punch filler, ignored. |

## Handshake

`Noise_IK_25519_ChaChaPoly_BLAKE2s`, prologue `"<app>/voice/v1"`.

1. The caller knows the callee's static key from the invite and sends HS1,
   retransmitting every 400 ms until HS2 arrives.
2. The callee decrypts HS1, learns the caller's static key, and **drops it
   silently** unless that key is on its allow-list and the timestamp is within
   15 minutes of its clock. Otherwise it replies with HS2 (and re-sends the same
   HS2 if the same HS1 arrives again).
3. The caller immediately sends an authenticated DATA keepalive. The callee only
   considers the call connected once a DATA packet authenticates, so a replayed
   HS1 never results in a connected call.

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

Audio flows continuously for the whole call (silence frames when muted or not
talking), so packet timing and size don't reveal speech.

## Roaming

On a direct route, the peer address follows the source of the latest
authenticated packet, so a call survives a NAT rebinding or network change.

## Relay

`room = BLAKE2s("<app>" || "/relay-room/v1" || min(pkA, pkB) || max(pkA, pkB))`.
Peers send JOIN every few seconds; the relay pairs the (at most) two addresses in a room and
forwards only HS1/HS2/DATA between them. Members expire after 30 s of silence.
