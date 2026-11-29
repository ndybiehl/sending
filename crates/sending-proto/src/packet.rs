//! Wire framing. Every UDP datagram starts with one type byte. Our type
//! bytes all have the top bit set, so they can never collide with STUN
//! (whose first two bits are always zero) on a shared socket.

/// Noise IK message 1 (caller -> callee).
pub const HS1: u8 = 0x81;
/// Noise IK message 2 (callee -> caller).
pub const HS2: u8 = 0x82;
/// A flooded listener's answer to an HS1: `[COOKIE][nonce 24][sealed
/// cookie 32]` (see `crate::handshake`).
pub const COOKIE: u8 = 0x83;
/// Encrypted transport packet: `[DATA][nonce: u64 BE][ciphertext+tag]`.
pub const DATA: u8 = 0x90;
/// Relay registration: `[JOIN][room: 32 bytes]`. Never forwarded.
pub const JOIN: u8 = 0xA0;
/// Relay to client: `[SEEN][addr]`, the client's own public address.
pub const SEEN: u8 = 0xA1;
/// Client to relay to client: `[FWD][room: 32][HS1|HS2|DATA packet]`.
pub const FWD: u8 = 0xA2;
/// NAT hole-punch filler: `[PUNCH][16 random bytes]`. Ignored on receipt.
pub const PUNCH: u8 = 0xB0;

/// Largest datagram we send or accept.
pub const MAX_PACKET: usize = 1400;
/// Nonce header length inside a DATA packet.
pub const NONCE_LEN: usize = 8;
/// Poly1305 tag length.
pub const TAG_LEN: usize = 16;

/// Inner (encrypted) message kinds.
pub mod inner {
    /// `[AUDIO][seq: u32 BE][opus frame]`
    pub const AUDIO: u8 = 1;
    /// `[KEEPALIVE]`
    pub const KEEPALIVE: u8 = 2;
    /// `[TEXT][len: u16 BE][utf8][zero padding to a 128-byte bucket]`
    pub const TEXT: u8 = 3;
    /// `[BYE]` — polite hang-up.
    pub const BYE: u8 = 4;
    /// `[CARD][len: u16 BE][utf8][zero padding to a 256-byte bucket]` — the
    /// sender's character card, sent a few times right after connecting.
    /// Older builds ignore unknown kinds, so this needs no version bump.
    pub const CARD: u8 = 5;
    /// File transfer messages; see `crate::file` for their layout.
    pub const FILE_OFFER: u8 = 6;
    pub const FILE_ACCEPT: u8 = 7;
    pub const FILE_CANCEL: u8 = 8;
    pub const FILE_CHUNK: u8 = 9;
    pub const FILE_ACK: u8 = 10;
    pub const FILE_DONE: u8 = 11;
    /// `[ADDR][count][addr...]` zero-padded to 64 bytes: "you can also reach
    /// me directly here" (sent over a relayed call, to try hole punching).
    pub const ADDR: u8 = 12;
    /// Group call, host to guest: `[13][speaker][seq: u32][opus frame]`.
    pub const GROUP_AUDIO: u8 = 13;
    /// Group call, host to guest: `[14][count]{[id][len][name]}`, padded to 512.
    pub const ROSTER: u8 = 14;
    /// Group call, host to guest: `[15][speaker][len: u16][utf8]`, padded to 128s.
    pub const GROUP_TEXT: u8 = 15;
}

/// Max text message length in bytes (keeps one message in one datagram).
pub const MAX_TEXT: usize = 1000;
/// Max character card length in bytes.
pub const MAX_CARD: usize = 253;
