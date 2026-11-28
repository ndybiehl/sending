//! Optional relay for when NAT blocks a direct path. The relay pairs two
//! sockets that present the same 32-byte room tag and blindly forwards
//! datagrams between them. It never sees keys or plaintext; the Noise
//! session is end-to-end between the two peers.
//!
//! The room tag is a hash of both public keys, so the relay cannot learn who
//! you are, but it can tell that the same pair talks again later.

use crate::identity::PublicId;
use crate::packet;
use blake2::{Blake2s256, Digest};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub const ROOM_TTL: Duration = Duration::from_secs(30);
pub const MAX_ROOMS: usize = 4096;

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

pub fn join_packet(room: &[u8; 32]) -> Vec<u8> {
    let mut p = Vec::with_capacity(33);
    p.push(packet::JOIN);
    p.extend_from_slice(room);
    p
}

struct Member {
    addr: SocketAddr,
    seen: Instant,
}

/// Pure relay state machine (the binary wraps this in a socket loop).
#[derive(Default)]
pub struct RelayState {
    rooms: HashMap<[u8; 32], Vec<Member>>,
    by_addr: HashMap<SocketAddr, [u8; 32]>,
}

impl RelayState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn room_count(&self) -> usize {
        self.rooms.len()
    }

    /// Handle one datagram; returns where (if anywhere) to forward it.
    pub fn handle(&mut self, from: SocketAddr, pkt: &[u8], now: Instant) -> Option<SocketAddr> {
        match pkt.first() {
            Some(&packet::JOIN) if pkt.len() == 33 => {
                let room: [u8; 32] = pkt[1..].try_into().ok()?;
                self.join(from, room, now);
                None
            }
            // Only forward our own packet types; never act as a generic reflector.
            Some(&packet::HS1) | Some(&packet::HS2) | Some(&packet::DATA) => {
                let room = *self.by_addr.get(&from)?;
                let members = self.rooms.get_mut(&room)?;
                let mut to = None;
                for m in members.iter_mut() {
                    if m.addr == from {
                        m.seen = now;
                    } else {
                        to = Some(m.addr);
                    }
                }
                to
            }
            _ => None,
        }
    }

    fn join(&mut self, from: SocketAddr, room: [u8; 32], now: Instant) {
        if let Some(old) = self.by_addr.get(&from).copied() {
            if old != room {
                self.remove(from, old);
            }
        }
        if !self.rooms.contains_key(&room) && self.rooms.len() >= MAX_ROOMS {
            return;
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
            self.by_addr.remove(&gone);
        }
        members.push(Member {
            addr: from,
            seen: now,
        });
        self.by_addr.insert(from, room);
    }

    fn remove(&mut self, addr: SocketAddr, room: [u8; 32]) {
        if let Some(ms) = self.rooms.get_mut(&room) {
            ms.retain(|m| m.addr != addr);
            if ms.is_empty() {
                self.rooms.remove(&room);
            }
        }
        self.by_addr.remove(&addr);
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
        assert_eq!(r.handle(pa, &join_packet(&room), t), None);
        assert_eq!(r.handle(pa, &[packet::DATA, 1, 2], t), None); // alone
        r.handle(pb, &join_packet(&room), t);
        assert_eq!(r.handle(pa, &[packet::DATA, 1, 2], t), Some(pb));
        assert_eq!(r.handle(pb, &[packet::HS2, 9], t), Some(pa));
        assert_eq!(r.handle(pa, &[0x00, 1, 2], t), None); // not ours
        let stranger: SocketAddr = "10.0.0.3:3000".parse().unwrap();
        assert_eq!(r.handle(stranger, &[packet::DATA, 1], t), None);
        r.expire(t + ROOM_TTL + Duration::from_secs(1));
        assert_eq!(r.room_count(), 0);
    }
}
