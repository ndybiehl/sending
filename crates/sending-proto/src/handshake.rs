//! Handshake framing for protocol v2: WireGuard-style MACs around the Noise
//! IK messages, and the cookie a flooded listener hands out.
//!
//! * `mac1` (on HS1 and HS2) is a keyed BLAKE2s of the message, keyed by a
//!   hash of the *receiver's* static public key. Anyone who doesn't know
//!   that key (a port scanner, a stranger) can't produce it, so the
//!   receiver drops their packets before any Diffie-Hellman work.
//! * `mac2` (on HS1) is keyed by a cookie: 16 bytes the listener derives
//!   from the sender's address and a secret it replaces every two minutes.
//!   A listener only insists on it while it is flooded with handshakes: it
//!   then answers an HS1 without a valid `mac2` with a COOKIE reply (the
//!   cookie, encrypted to holders of the listener's public key and bound to
//!   that HS1's `mac1`) instead of doing any work, so handshakes from forged
//!   source addresses cost it nothing.
//!
//! Layouts (all lengths in bytes):
//!
//! ```text
//! HS1     [0x81][Noise message 1: 104, or 120 with a join code][mac1 16][mac2 16]
//! HS2     [0x82][Noise message 2: 48][mac1 16]
//! COOKIE  [0x83][nonce 24][encrypted cookie 16][tag 16]
//! ```

use crate::identity::PublicId;
use crate::packet;
use blake2::digest::{consts::U16, KeyInit, Mac};
use blake2::{Blake2s256, Blake2sMac, Digest};

pub const MAC_LEN: usize = 16;
/// A listener's cookie for one sender address.
pub const HS_COOKIE_LEN: usize = 16;
/// Noise IK message 1 without and with a join code: e 32, s 32+16, payload
/// 8 or 24 plus its 16-byte tag.
const HS1_NOISE: [usize; 2] = [104, 120];
const HS2_NOISE: usize = 48;
/// A v2 HS2.
pub const HS2_LEN: usize = 1 + HS2_NOISE + MAC_LEN;
/// A v1 HS2: an older listener answering a version probe.
pub const HS2_V1_LEN: usize = 1 + HS2_NOISE;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
pub const COOKIE_REPLY_LEN: usize = 1 + NONCE_LEN + HS_COOKIE_LEN + TAG_LEN;

/// Is `n` the length of a v2 HS1?
pub fn is_hs1_len(n: usize) -> bool {
    HS1_NOISE.iter().any(|m| n == 1 + m + 2 * MAC_LEN)
}

/// Is `n` the length of a v1 HS1 (an older client, or a version probe)?
pub fn is_hs1_v1_len(n: usize) -> bool {
    HS1_NOISE.iter().any(|m| n == 1 + m)
}

fn labelled(label: &[u8], key: &PublicId) -> [u8; 32] {
    let mut h = Blake2s256::new();
    h.update(crate::APP_NAME.as_bytes());
    h.update(label);
    h.update(key.0);
    h.finalize().into()
}

fn mac1_key(receiver: &PublicId) -> [u8; 32] {
    labelled(b"/mac1/v2", receiver)
}

/// Keyed BLAKE2s-128 over `parts`.
pub(crate) fn mac(key: &[u8], parts: &[&[u8]]) -> [u8; MAC_LEN] {
    let mut m = <Blake2sMac<U16> as KeyInit>::new_from_slice(key).expect("key of at most 32 bytes");
    for p in parts {
        Mac::update(&mut m, p);
    }
    m.finalize().into_bytes().into()
}

/// Constant-time comparison.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Append mac1 (for `receiver`) and mac2 (keyed by `cookie`, or zeros
/// without one) to `[HS1][Noise message 1]`.
pub fn seal_hs1(msg: &mut Vec<u8>, receiver: &PublicId, cookie: Option<&[u8; HS_COOKIE_LEN]>) {
    let mac1 = mac(&mac1_key(receiver), &[msg]);
    msg.extend_from_slice(&mac1);
    let mac2 = match cookie {
        Some(c) => mac(c, &[msg]),
        None => [0; MAC_LEN],
    };
    msg.extend_from_slice(&mac2);
}

/// An HS1 without its MACs: what the Noise layer reads, and what tells a
/// retransmission apart from a new handshake (mac2 changes once a cookie
/// arrives).
pub fn hs1_body(pkt: &[u8]) -> &[u8] {
    &pkt[..pkt.len().saturating_sub(2 * MAC_LEN)]
}

pub fn hs1_mac1(pkt: &[u8]) -> Option<[u8; MAC_LEN]> {
    let n = pkt.len().checked_sub(2 * MAC_LEN)?;
    pkt.get(n..n + MAC_LEN)?.try_into().ok()
}

/// Was this HS1 made for `me` (by someone who knows our public key)? One
/// keyed hash; no Diffie-Hellman.
pub fn hs1_mac1_ok(pkt: &[u8], me: &PublicId) -> bool {
    match hs1_mac1(pkt) {
        Some(m) => ct_eq(&mac(&mac1_key(me), &[hs1_body(pkt)]), &m),
        None => false,
    }
}

/// Does this HS1 carry a mac2 made with `cookie`?
pub fn hs1_mac2_ok(pkt: &[u8], cookie: &[u8; HS_COOKIE_LEN]) -> bool {
    match pkt.len().checked_sub(MAC_LEN) {
        Some(n) => ct_eq(&mac(cookie, &[&pkt[..n]]), &pkt[n..]),
        None => false,
    }
}

/// Append mac1 (for `receiver`, the caller) to `[HS2][Noise message 2]`.
pub fn seal_hs2(msg: &mut Vec<u8>, receiver: &PublicId) {
    let mac1 = mac(&mac1_key(receiver), &[msg]);
    msg.extend_from_slice(&mac1);
}

/// Is this a v2 HS2 made for `me`?
pub fn hs2_mac1_ok(pkt: &[u8], me: &PublicId) -> bool {
    pkt.len() == HS2_LEN
        && ct_eq(
            &mac(&mac1_key(me), &[&pkt[..HS2_LEN - MAC_LEN]]),
            &pkt[HS2_LEN - MAC_LEN..],
        )
}

/// An HS2 without its mac1.
pub fn hs2_body(pkt: &[u8]) -> &[u8] {
    &pkt[..pkt.len().saturating_sub(MAC_LEN)]
}

/// The key that seals one cookie reply: derived from the listener's public
/// key (so only someone who knows it can read the cookie) and the reply's
/// random nonce (so no key ever encrypts twice).
fn reply_key(responder: &PublicId, nonce: &[u8]) -> [u8; 32] {
    let mut h = Blake2s256::new();
    h.update(labelled(b"/cookie/v2", responder));
    h.update(nonce);
    h.finalize().into()
}

fn cipher(key: &[u8; 32]) -> Box<dyn snow::types::Cipher> {
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    let mut c = DefaultResolver
        .resolve_cipher(&snow::params::CipherChoice::ChaChaPoly)
        .expect("ChaChaPoly");
    c.set(key);
    c
}

/// `[COOKIE][nonce][cookie, encrypted]`, answering the HS1 whose mac1 was
/// `mac1`. Smaller than that HS1, so it can't be used for amplification.
pub fn cookie_reply(
    responder: &PublicId,
    cookie: &[u8; HS_COOKIE_LEN],
    mac1: &[u8; MAC_LEN],
) -> Vec<u8> {
    let mut p = vec![packet::COOKIE];
    let mut nonce = [0u8; NONCE_LEN];
    crate::stun::getrandom(&mut nonce);
    p.extend_from_slice(&nonce);
    let mut sealed = [0u8; HS_COOKIE_LEN + TAG_LEN];
    let n = cipher(&reply_key(responder, &nonce)).encrypt(0, mac1, cookie, &mut sealed);
    p.extend_from_slice(&sealed[..n]);
    p
}

/// The cookie in a reply from `responder` to our HS1 with `mac1`, if it is
/// one (a reply to someone else's HS1, or a forgery, doesn't open).
pub fn open_cookie_reply(
    pkt: &[u8],
    responder: &PublicId,
    mac1: &[u8; MAC_LEN],
) -> Option<[u8; HS_COOKIE_LEN]> {
    if pkt.len() != COOKIE_REPLY_LEN || pkt[0] != packet::COOKIE {
        return None;
    }
    let nonce = &pkt[1..1 + NONCE_LEN];
    let mut out = [0u8; HS_COOKIE_LEN + TAG_LEN];
    let n = cipher(&reply_key(responder, nonce))
        .decrypt(0, mac1, &pkt[1 + NONCE_LEN..], &mut out)
        .ok()?;
    out[..n].try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    #[test]
    fn macs_bind_to_the_receiver_and_the_bytes() {
        let bob = Identity::generate().public;
        let eve = Identity::generate().public;
        let mut hs1 = vec![packet::HS1];
        hs1.extend_from_slice(&[7u8; 104]);
        let mut sealed = hs1.clone();
        seal_hs1(&mut sealed, &bob, None);
        assert!(is_hs1_len(sealed.len()) && !is_hs1_v1_len(sealed.len()));
        assert!(is_hs1_v1_len(hs1.len()));
        assert!(hs1_mac1_ok(&sealed, &bob));
        assert!(!hs1_mac1_ok(&sealed, &eve), "made for Bob only");
        assert_eq!(hs1_body(&sealed), &hs1[..]);
        let mut flipped = sealed.clone();
        flipped[40] ^= 1;
        assert!(!hs1_mac1_ok(&flipped, &bob), "any change breaks it");
        // mac2: zeros without a cookie, keyed by the cookie with one.
        let cookie = [9u8; HS_COOKIE_LEN];
        assert!(!hs1_mac2_ok(&sealed, &cookie));
        let mut with = hs1.clone();
        seal_hs1(&mut with, &bob, Some(&cookie));
        assert!(hs1_mac2_ok(&with, &cookie) && hs1_mac1_ok(&with, &bob));
        assert_eq!(hs1_body(&with), hs1_body(&sealed), "same handshake");
        // HS2
        let mut hs2 = vec![packet::HS2];
        hs2.extend_from_slice(&[3u8; 48]);
        seal_hs2(&mut hs2, &bob);
        assert!(hs2_mac1_ok(&hs2, &bob) && !hs2_mac1_ok(&hs2, &eve));
        assert_eq!(hs2_body(&hs2).len(), HS2_V1_LEN);
    }

    #[test]
    fn cookie_replies_open_only_for_the_right_handshake() {
        let bob = Identity::generate().public;
        let cookie = [5u8; HS_COOKIE_LEN];
        let mac1 = [1u8; MAC_LEN];
        let reply = cookie_reply(&bob, &cookie, &mac1);
        assert_eq!(reply.len(), COOKIE_REPLY_LEN);
        assert!(reply.len() < 1 + 104 + 2 * MAC_LEN, "smaller than an HS1");
        assert_eq!(open_cookie_reply(&reply, &bob, &mac1), Some(cookie));
        assert_eq!(open_cookie_reply(&reply, &bob, &[2u8; MAC_LEN]), None);
        let eve = Identity::generate().public;
        assert_eq!(open_cookie_reply(&reply, &eve, &mac1), None);
        let mut bad = reply.clone();
        bad[30] ^= 1;
        assert_eq!(open_cookie_reply(&bad, &bob, &mac1), None);
        assert_ne!(
            cookie_reply(&bob, &cookie, &mac1),
            reply,
            "fresh nonce each time"
        );
    }
}
