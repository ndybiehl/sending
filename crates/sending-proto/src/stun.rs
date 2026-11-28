//! Minimal STUN Binding client (RFC 8489) to learn our public address for
//! NAT hole punching. Opt-in only: contacting a STUN server tells that server
//! your IP address.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const MAGIC: u32 = 0x2112_A442;

pub fn binding_request(txid: &[u8; 12]) -> [u8; 20] {
    let mut p = [0u8; 20];
    p[0..2].copy_from_slice(&0x0001u16.to_be_bytes());
    // length 0
    p[4..8].copy_from_slice(&MAGIC.to_be_bytes());
    p[8..20].copy_from_slice(txid);
    p
}

/// Parse a Binding Success Response; returns the (XOR-)MAPPED-ADDRESS.
pub fn parse_response(buf: &[u8], txid: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 20 || u16::from_be_bytes([buf[0], buf[1]]) != 0x0101 {
        return None;
    }
    if buf[4..8] != MAGIC.to_be_bytes() || &buf[8..20] != txid {
        return None;
    }
    let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let body = buf.get(20..20 + len)?;
    let mut i = 0;
    let mut mapped = None;
    while i + 4 <= body.len() {
        let t = u16::from_be_bytes([body[i], body[i + 1]]);
        let l = u16::from_be_bytes([body[i + 2], body[i + 3]]) as usize;
        let v = body.get(i + 4..i + 4 + l)?;
        match t {
            0x0020 => return parse_addr(v, true, txid),
            0x0001 => mapped = parse_addr(v, false, txid),
            _ => {}
        }
        i += 4 + ((l + 3) & !3);
    }
    mapped
}

fn parse_addr(v: &[u8], xor: bool, txid: &[u8; 12]) -> Option<SocketAddr> {
    if v.len() < 8 {
        return None;
    }
    let mut port = u16::from_be_bytes([v[2], v[3]]);
    if xor {
        port ^= (MAGIC >> 16) as u16;
    }
    let ip = match v[1] {
        0x01 => {
            let mut o = [v[4], v[5], v[6], v[7]];
            if xor {
                for (k, b) in o.iter_mut().zip(MAGIC.to_be_bytes()) {
                    *k ^= b;
                }
            }
            IpAddr::V4(Ipv4Addr::from(o))
        }
        0x02 if v.len() >= 20 => {
            let mut o = [0u8; 16];
            o.copy_from_slice(&v[4..20]);
            if xor {
                let mut key = [0u8; 16];
                key[..4].copy_from_slice(&MAGIC.to_be_bytes());
                key[4..].copy_from_slice(txid);
                for (k, b) in o.iter_mut().zip(key) {
                    *k ^= b;
                }
            }
            IpAddr::V6(Ipv6Addr::from(o))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

/// Ask `server` what our public address is, using `socket` (the same socket
/// the call will use, so the NAT mapping is the one the peer must hit).
pub fn discover(
    socket: &UdpSocket,
    server: SocketAddr,
    timeout: Duration,
) -> std::io::Result<SocketAddr> {
    let mut txid = [0u8; 12];
    getrandom(&mut txid);
    let req = binding_request(&txid);
    let deadline = Instant::now() + timeout;
    let old = socket.read_timeout()?;
    socket.set_read_timeout(Some(Duration::from_millis(300)))?;
    let mut buf = [0u8; 1500];
    let result = loop {
        if Instant::now() >= deadline {
            break Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "no STUN response",
            ));
        }
        socket.send_to(&req, server)?;
        match socket.recv_from(&mut buf) {
            Ok((n, from)) if from == server => {
                if let Some(a) = parse_response(&buf[..n], &txid) {
                    break Ok(a);
                }
            }
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => break Err(e),
        }
    };
    socket.set_read_timeout(old)?;
    result
}

/// Fill with OS randomness (snow's default RNG, backed by getrandom).
pub(crate) fn getrandom(buf: &mut [u8]) {
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    let mut rng = DefaultResolver.resolve_rng().expect("rng");
    rng.try_fill_bytes(buf).expect("rng");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xor_mapped_v4() {
        let txid = [7u8; 12];
        let addr: SocketAddr = "203.0.113.9:54321".parse().unwrap();
        let mut resp = vec![0x01, 0x01, 0, 12];
        resp.extend_from_slice(&MAGIC.to_be_bytes());
        resp.extend_from_slice(&txid);
        resp.extend_from_slice(&0x0020u16.to_be_bytes());
        resp.extend_from_slice(&8u16.to_be_bytes());
        resp.push(0);
        resp.push(1);
        resp.extend_from_slice(&(54321u16 ^ 0x2112).to_be_bytes());
        let ip = [203u8, 0, 113, 9];
        for (b, m) in ip.iter().zip(MAGIC.to_be_bytes()) {
            resp.push(b ^ m);
        }
        assert_eq!(parse_response(&resp, &txid), Some(addr));
        assert_eq!(parse_response(&resp, &[0u8; 12]), None);
    }
}
