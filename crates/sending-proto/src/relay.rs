//! Optional relay for when NAT blocks a direct path. The relay pairs two
//! sockets that present the same 32-byte room tag and blindly forwards
//! datagrams between them. It never sees keys or plaintext; the Noise
//! session is end-to-end between the two peers.
//!
//! The room tag is a hash of both public keys, so the relay cannot learn who
//! you are, but it can tell that the same pair talks again later.

use crate::identity::{JoinToken, PublicId};
use crate::packet;
use blake2::{Blake2s256, Digest};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub const ROOM_TTL: Duration = Duration::from_secs(30);
pub const MAX_ROOMS: usize = 4096;
/// One listener may wait in several rooms (one per friend and join code).
pub const MAX_ROOMS_PER_ADDR: usize = 64;
/// Per-sender forwarding budget: plenty for voice plus a file transfer, but
/// stops anyone using the relay as a free bulk pipe.
pub const RATE_BYTES_PER_SEC: f64 = 1_500_000.0;
pub const RATE_BURST_BYTES: f64 = 3_000_000.0;

/// Room tag for a pair of identities (order-independent).
pub fn room_id(a: &PublicId, b: &PublicId) -> [u8; 32] {
    let (lo, hi) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let mut h = Blake2s256::new();
    h.update(crate::APP_NAME.as_bytes());
    h.update(b"/relay-room/v1");
    h.update(lo.0);
    h.update(hi.0);
    h.finalize().into()
}

/// Room tag for someone joining `host` with one-time join code `token`. Only
/// the host and whoever holds the code can compute it.
pub fn join_room(host: &PublicId, token: &JoinToken) -> [u8; 32] {
    let mut h = Blake2s256::new();
    h.update(crate::APP_NAME.as_bytes());
    h.update(b"/relay-join/v1");
    h.update(host.0);
    h.update(token);
    h.finalize().into()
}

/// Length of the random tag a client may append to JOIN. The relay echoes it
/// in its SEEN answer, which shows the answer really came from the relay: an
/// off-path forger can't know the tag, so it can't make you announce its
/// address to your friend as yours. Relays that predate the tag ignore a
/// tagged JOIN, so clients send the plain one too.
pub const SEEN_TAG_LEN: usize = 8;

pub fn join_packet(room: &[u8; 32]) -> Vec<u8> {
    let mut p = Vec::with_capacity(33);
    p.push(packet::JOIN);
    p.extend_from_slice(room);
    p
}

/// `[JOIN][room][tag]`: a JOIN whose SEEN answer will carry `tag`.
pub fn join_packet_tagged(room: &[u8; 32], tag: &[u8; SEEN_TAG_LEN]) -> Vec<u8> {
    let mut p = join_packet(room);
    p.extend_from_slice(tag);
    p
}

/// `[FWD][room][packet]`: a packet for the other member of `room`.
pub fn wrap(room: &[u8; 32], pkt: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(33 + pkt.len());
    p.push(packet::FWD);
    p.extend_from_slice(room);
    p.extend_from_slice(pkt);
    p
}

/// Split a `FWD` packet into its room and the packet inside.
pub fn unwrap(pkt: &[u8]) -> Option<([u8; 32], &[u8])> {
    if pkt.len() < 34 || pkt[0] != packet::FWD {
        return None;
    }
    let room: [u8; 32] = pkt[1..33].try_into().ok()?;
    Some((room, &pkt[33..]))
}

/// `[SEEN][4|6][ip][port]`: the relay telling you your own public address.
pub fn seen_packet(addr: SocketAddr) -> Vec<u8> {
    let mut p = vec![packet::SEEN];
    p.extend_from_slice(&encode_addr(addr));
    p
}

/// `[SEEN][addr][tag]`: the answer to a tagged JOIN.
pub fn seen_packet_tagged(addr: SocketAddr, tag: &[u8; SEEN_TAG_LEN]) -> Vec<u8> {
    let mut p = seen_packet(addr);
    p.extend_from_slice(tag);
    p
}

pub fn parse_seen(pkt: &[u8]) -> Option<SocketAddr> {
    parse_seen_tagged(pkt).map(|(a, _)| a)
}

/// SEEN's address and, if the JOIN it answers was tagged, the tag.
pub fn parse_seen_tagged(pkt: &[u8]) -> Option<(SocketAddr, Option<[u8; SEEN_TAG_LEN]>)> {
    if pkt.first() != Some(&packet::SEEN) {
        return None;
    }
    let (addr, used) = decode_addr(&pkt[1..])?;
    let tag = pkt.get(1 + used..).and_then(|t| t.try_into().ok());
    Some((addr, tag))
}

/// Compact address encoding: family byte (4 or 6), IP, port (big-endian).
pub fn encode_addr(addr: SocketAddr) -> Vec<u8> {
    let mut p = Vec::with_capacity(19);
    match addr.ip() {
        std::net::IpAddr::V4(ip) => {
            p.push(4);
            p.extend_from_slice(&ip.octets());
        }
        std::net::IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => {
                p.push(4);
                p.extend_from_slice(&v4.octets());
            }
            None => {
                p.push(6);
                p.extend_from_slice(&ip.octets());
            }
        },
    }
    p.extend_from_slice(&addr.port().to_be_bytes());
    p
}

/// Returns the address and how many bytes it used.
pub fn decode_addr(b: &[u8]) -> Option<(SocketAddr, usize)> {
    match b.first()? {
        4 => {
            let ip: [u8; 4] = b.get(1..5)?.try_into().ok()?;
            let port = u16::from_be_bytes(b.get(5..7)?.try_into().ok()?);
            Some((SocketAddr::from((ip, port)), 7))
        }
        6 => {
            let ip: [u8; 16] = b.get(1..17)?.try_into().ok()?;
            let port = u16::from_be_bytes(b.get(17..19)?.try_into().ok()?);
            Some((SocketAddr::from((ip, port)), 19))
        }
        _ => None,
    }
}

struct Member {
    addr: SocketAddr,
    seen: Instant,
}

struct Budget {
    tokens: f64,
    last: Instant,
}

/// What the relay should do with one datagram.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// Send the same bytes on to this address.
    Forward(SocketAddr),
    /// Send these bytes back to the sender.
    Reply(Vec<u8>),
}

/// Pure relay state machine (the binary wraps this in a socket loop).
#[derive(Default)]
pub struct RelayState {
    rooms: HashMap<[u8; 32], Vec<Member>>,
    by_addr: HashMap<SocketAddr, Vec<[u8; 32]>>,
    budgets: HashMap<SocketAddr, Budget>,
}

impl RelayState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn room_count(&self) -> usize {
        self.rooms.len()
    }

    /// Handle one datagram.
    pub fn handle(&mut self, from: SocketAddr, pkt: &[u8], now: Instant) -> Action {
        match pkt.first() {
            Some(&packet::JOIN) if pkt.len() == 33 || pkt.len() == 33 + SEEN_TAG_LEN => {
                let Ok(room) = pkt[1..33].try_into() else {
                    return Action::Nothing;
                };
                self.join(from, room, now);
                // Tell them their public address, so they can offer it to their
                // friend inside the encrypted call. (No one else's address is
                // ever revealed, and the reply is smaller than the request.)
                Action::Reply(match pkt[33..].try_into() {
                    Ok(tag) => seen_packet_tagged(from, tag),
                    Err(_) => seen_packet(from),
                })
            }
            Some(&packet::FWD) => {
                let Some((room, inner)) = unwrap(pkt) else {
                    return Action::Nothing;
                };
                if !matches!(
                    inner.first(),
                    Some(&packet::HS1) | Some(&packet::HS2) | Some(&packet::DATA)
                ) {
                    return Action::Nothing;
                }
                self.forward(from, room, pkt.len(), now)
            }
            // Older clients: untagged, only when the sender is in exactly one room.
            Some(&packet::HS1) | Some(&packet::HS2) | Some(&packet::DATA) => {
                let room = match self.by_addr.get(&from).map(Vec::as_slice) {
                    Some([only]) => *only,
                    _ => return Action::Nothing,
                };
                self.forward(from, room, pkt.len(), now)
            }
            // Never act as a generic reflector.
            _ => Action::Nothing,
        }
    }

    fn forward(&mut self, from: SocketAddr, room: [u8; 32], len: usize, now: Instant) -> Action {
        if !self.by_addr.get(&from).is_some_and(|r| r.contains(&room)) {
            return Action::Nothing;
        }
        if !self.spend(from, len, now) {
            return Action::Nothing;
        }
        let Some(members) = self.rooms.get_mut(&room) else {
            return Action::Nothing;
        };
        let mut to = None;
        for m in members.iter_mut() {
            if m.addr == from {
                m.seen = now;
            } else {
                to = Some(m.addr);
            }
        }
        to.map_or(Action::Nothing, Action::Forward)
    }

    fn spend(&mut self, from: SocketAddr, len: usize, now: Instant) -> bool {
        let b = self.budgets.entry(from).or_insert(Budget {
            tokens: RATE_BURST_BYTES,
            last: now,
        });
        let dt = now.saturating_duration_since(b.last).as_secs_f64();
        b.tokens = (b.tokens + dt * RATE_BYTES_PER_SEC).min(RATE_BURST_BYTES);
        b.last = now;
        if b.tokens < len as f64 {
            return false;
        }
        b.tokens -= len as f64;
        true
    }

    fn join(&mut self, from: SocketAddr, room: [u8; 32], now: Instant) {
        let mine = self
            .by_addr
            .get(&from)
            .map(|r| r.contains(&room))
            .unwrap_or(false);
        if !mine {
            if self
                .by_addr
                .get(&from)
                .is_some_and(|r| r.len() >= MAX_ROOMS_PER_ADDR)
            {
                return;
            }
            if !self.rooms.contains_key(&room) && self.rooms.len() >= MAX_ROOMS {
                return;
            }
        }
        let members = self.rooms.entry(room).or_default();
        if let Some(m) = members.iter_mut().find(|m| m.addr == from) {
            m.seen = now;
            return;
        }
        if members.len() >= 2 {
            // Replace the stalest member (handles a peer whose NAT port changed).
            members.sort_by_key(|m| m.seen);
            let gone = members.remove(0).addr;
            if let Some(rs) = self.by_addr.get_mut(&gone) {
                rs.retain(|r| *r != room);
                if rs.is_empty() {
                    self.by_addr.remove(&gone);
                }
            }
        }
        members.push(Member {
            addr: from,
            seen: now,
        });
        self.by_addr.entry(from).or_default().push(room);
    }

    fn remove(&mut self, addr: SocketAddr, room: [u8; 32]) {
        if let Some(ms) = self.rooms.get_mut(&room) {
            ms.retain(|m| m.addr != addr);
            if ms.is_empty() {
                self.rooms.remove(&room);
            }
        }
        if let Some(rs) = self.by_addr.get_mut(&addr) {
            rs.retain(|r| *r != room);
            if rs.is_empty() {
                self.by_addr.remove(&addr);
            }
        }
    }

    /// Drop members not heard from within the TTL.
    pub fn expire(&mut self, now: Instant) {
        let stale: Vec<(SocketAddr, [u8; 32])> = self
            .rooms
            .iter()
            .flat_map(|(r, ms)| {
                ms.iter()
                    .filter(|m| now.duration_since(m.seen) > ROOM_TTL)
                    .map(move |m| (m.addr, *r))
            })
            .collect();
        for (a, r) in stale {
            self.remove(a, r);
        }
        let by_addr = &self.by_addr;
        self.budgets.retain(|a, _| by_addr.contains_key(a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    #[test]
    fn pairs_and_forwards_only_our_packets() {
        let a = Identity::generate().public;
        let b = Identity::generate().public;
        let room = room_id(&a, &b);
        assert_eq!(room, room_id(&b, &a));
        let pa: SocketAddr = "10.0.0.1:1000".parse().unwrap();
        let pb: SocketAddr = "10.0.0.2:2000".parse().unwrap();
        let mut r = RelayState::new();
        let t = Instant::now();
        // Joining tells you your own public address, nobody else's.
        assert_eq!(
            r.handle(pa, &join_packet(&room), t),
            Action::Reply(seen_packet(pa))
        );
        assert_eq!(parse_seen(&seen_packet(pa)), Some(pa));
        assert_eq!(r.handle(pa, &[packet::DATA, 1, 2], t), Action::Nothing); // alone
        r.handle(pb, &join_packet(&room), t);
        assert_eq!(r.handle(pa, &[packet::DATA, 1, 2], t), Action::Forward(pb));
        assert_eq!(r.handle(pb, &[packet::HS2, 9], t), Action::Forward(pa));
        assert_eq!(
            r.handle(pa, &wrap(&room, &[packet::DATA, 3]), t),
            Action::Forward(pb)
        );
        assert_eq!(r.handle(pa, &[0x00, 1, 2], t), Action::Nothing); // not ours
        assert_eq!(r.handle(pa, &wrap(&room, &[0x00, 1]), t), Action::Nothing);
        let stranger: SocketAddr = "10.0.0.3:3000".parse().unwrap();
        assert_eq!(r.handle(stranger, &[packet::DATA, 1], t), Action::Nothing);
        // A stranger can't push packets into a room it hasn't joined.
        assert_eq!(
            r.handle(stranger, &wrap(&room, &[packet::DATA, 1]), t),
            Action::Nothing
        );
        r.expire(t + ROOM_TTL + Duration::from_secs(1));
        assert_eq!(r.room_count(), 0);
    }

    #[test]
    fn one_listener_waits_in_many_rooms() {
        let host = Identity::generate().public;
        let f1 = Identity::generate().public;
        let room1 = room_id(&host, &f1);
        let room2 = join_room(&host, &[9u8; 16]);
        let h: SocketAddr = "10.0.0.1:1000".parse().unwrap();
        let a: SocketAddr = "10.0.0.2:2000".parse().unwrap();
        let b: SocketAddr = "10.0.0.3:3000".parse().unwrap();
        let mut r = RelayState::new();
        let t = Instant::now();
        r.handle(h, &join_packet(&room1), t);
        r.handle(h, &join_packet(&room2), t);
        r.handle(a, &join_packet(&room1), t);
        r.handle(b, &join_packet(&room2), t);
        // Tagged packets go to the right friend.
        assert_eq!(
            r.handle(h, &wrap(&room1, &[packet::HS2]), t),
            Action::Forward(a)
        );
        assert_eq!(
            r.handle(h, &wrap(&room2, &[packet::HS2]), t),
            Action::Forward(b)
        );
        assert_eq!(
            r.handle(b, &wrap(&room2, &[packet::HS1]), t),
            Action::Forward(h)
        );
        // Untagged is ambiguous for a multi-room member, so it is dropped.
        assert_eq!(r.handle(h, &[packet::DATA], t), Action::Nothing);
    }

    #[test]
    fn rate_limit_stops_bulk_abuse() {
        let a = Identity::generate().public;
        let b = Identity::generate().public;
        let room = room_id(&a, &b);
        let pa: SocketAddr = "10.0.0.1:1000".parse().unwrap();
        let pb: SocketAddr = "10.0.0.2:2000".parse().unwrap();
        let mut r = RelayState::new();
        let t = Instant::now();
        r.handle(pa, &join_packet(&room), t);
        r.handle(pb, &join_packet(&room), t);
        let big = wrap(&room, &[packet::DATA; 1300]);
        let sent = (0..5000)
            .filter(|_| r.handle(pa, &big, t) == Action::Forward(pb))
            .count();
        // Burst allowance only (no time passed): about 3 MB, not 6.5 MB.
        assert!(sent < 2500 && sent > 1500, "{sent}");
        // Budget refills with time.
        assert_eq!(
            r.handle(pa, &big, t + Duration::from_secs(1)),
            Action::Forward(pb)
        );
    }

    #[test]
    fn tagged_joins_get_tagged_answers_and_old_ones_still_work() {
        let a = Identity::generate().public;
        let b = Identity::generate().public;
        let room = room_id(&a, &b);
        let pa: SocketAddr = "198.51.100.7:4000".parse().unwrap();
        let mut r = RelayState::new();
        let t = Instant::now();
        let tag = [7u8; SEEN_TAG_LEN];
        let Action::Reply(seen) = r.handle(pa, &join_packet_tagged(&room, &tag), t) else {
            panic!("a tagged JOIN must be answered");
        };
        assert_eq!(parse_seen_tagged(&seen), Some((pa, Some(tag))));
        assert_eq!(parse_seen(&seen), Some(pa), "older clients still read it");
        // The answer is still smaller than the request (no amplification).
        assert!(seen.len() < join_packet_tagged(&room, &tag).len());
        let Action::Reply(plain) = r.handle(pa, &join_packet(&room), t) else {
            panic!("a plain JOIN must be answered");
        };
        assert_eq!(parse_seen_tagged(&plain), Some((pa, None)));
        // Both forms register the same membership.
        assert_eq!(r.room_count(), 1);
        // Any other JOIN length is ignored.
        let mut odd = join_packet(&room);
        odd.push(1);
        assert_eq!(r.handle(pa, &odd, t), Action::Nothing);
    }

    #[test]
    fn addresses_roundtrip() {
        for a in [
            "203.0.113.5:7600",
            "[2001:db8::1]:9",
            "[::ffff:192.0.2.1]:80",
        ] {
            let addr: SocketAddr = a.parse().unwrap();
            let (back, _) = decode_addr(&encode_addr(addr)).unwrap();
            assert_eq!(back.port(), addr.port());
        }
    }
}
