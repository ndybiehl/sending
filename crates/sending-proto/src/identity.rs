//! Long-term identity = an X25519 keypair. The public half, encoded with a
//! small checksum, is the "ID" people share. There are no accounts.

use blake2::{Blake2b512, Blake2s256, Digest};
use data_encoding::BASE32_NOPAD;
use std::fmt;
use std::net::SocketAddr;

pub const KEY_LEN: usize = 32;
/// One-time join secret carried in a join code (`...#<token>`).
pub type JoinToken = [u8; JOIN_TOKEN_LEN];
pub const JOIN_TOKEN_LEN: usize = 16;

/// What a listener keeps of a join code it issued: a one-way digest, enough
/// to recognise the code when someone presents it but useless to anyone who
/// copies the listener's files.
pub type JoinDigest = [u8; 32];

pub fn join_digest(token: &JoinToken) -> JoinDigest {
    let mut h = Blake2s256::new();
    h.update(crate::APP_NAME.as_bytes());
    h.update(b"/join-code/v1");
    h.update(token);
    h.finalize().into()
}
const CHECKSUM_LEN: usize = 2;

/// Longest address list an invite may carry (several addresses plus a relay).
pub const MAX_ADDR_LEN: usize = 512;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IdError {
    #[error("not a valid ID (bad characters or length)")]
    Encoding,
    #[error("ID checksum does not match (typo?)")]
    Checksum,
    #[error("invite is malformed")]
    Invite,
    #[error("that ID is not a usable key")]
    WeakKey,
}

/// True for X25519 public keys whose Diffie-Hellman result does not depend
/// on the other side's secret: the points of small order on the curve or its
/// twist (including 0, 1 and their non-canonical encodings). Handshakes with
/// such a key would derive keys anyone can compute, so they are refused
/// everywhere a key comes from outside.
pub fn is_weak_key(key: &[u8; KEY_LEN]) -> bool {
    // A clamped scalar is a multiple of 8, which sends every point of order
    // 1, 2, 4 or 8 to the identity, encoded as u = 0. Every other point has a
    // large prime factor in its order and stays away from it.
    curve25519_dalek::MontgomeryPoint(*key)
        .mul_clamped([0x5a; KEY_LEN])
        .to_bytes()
        == [0u8; KEY_LEN]
}

/// Can `s` be an invite's address list? Host names, IPv4 and IPv6 literals
/// (with ports, brackets and zone ids), commas between entries and
/// `relay=host:port`. Everything else (spaces, newlines, quotes, `#`, escape
/// codes) is refused, so a crafted invite can't add lines to the contacts
/// file or put control sequences on the screen.
pub fn valid_addr_list(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ADDR_LEN
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:-[]%,=_".contains(&b))
}

/// A peer's public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicId(pub [u8; KEY_LEN]);

impl PublicId {
    fn checksum(key: &[u8; KEY_LEN]) -> [u8; CHECKSUM_LEN] {
        let mut h = Blake2s256::new();
        h.update(b"id-checksum");
        h.update(key);
        let out = h.finalize();
        [out[0], out[1]]
    }

    /// Lowercase base32 of key || checksum (55 chars).
    pub fn encode(&self) -> String {
        let mut buf = Vec::with_capacity(KEY_LEN + CHECKSUM_LEN);
        buf.extend_from_slice(&self.0);
        buf.extend_from_slice(&Self::checksum(&self.0));
        BASE32_NOPAD.encode(&buf).to_ascii_lowercase()
    }

    pub fn parse(s: &str) -> Result<Self, IdError> {
        let cleaned: String = s
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect::<String>()
            .to_ascii_uppercase();
        let raw = BASE32_NOPAD
            .decode(cleaned.as_bytes())
            .map_err(|_| IdError::Encoding)?;
        if raw.len() != KEY_LEN + CHECKSUM_LEN {
            return Err(IdError::Encoding);
        }
        let mut key = [0u8; KEY_LEN];
        key.copy_from_slice(&raw[..KEY_LEN]);
        if raw[KEY_LEN..] != Self::checksum(&key) {
            return Err(IdError::Checksum);
        }
        if is_weak_key(&key) {
            return Err(IdError::WeakKey);
        }
        Ok(PublicId(key))
    }

    /// Short human fingerprint for display (first 8 chars of the ID).
    pub fn short(&self) -> String {
        self.encode()[..8].to_string()
    }
}

impl fmt::Display for PublicId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode())
    }
}

impl fmt::Debug for PublicId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicId({})", self.short())
    }
}

/// Our own keypair. The private key never leaves this struct except to the
/// Noise builder and the on-disk identity file.
pub struct Identity {
    private: [u8; KEY_LEN],
    pub public: PublicId,
}

impl Identity {
    pub fn generate() -> Self {
        let params: snow::params::NoiseParams = crate::NOISE_PARAMS.parse().expect("params");
        let kp = snow::Builder::new(params)
            .generate_keypair()
            .expect("system RNG available");
        let mut private = [0u8; KEY_LEN];
        private.copy_from_slice(&kp.private);
        let mut public = [0u8; KEY_LEN];
        public.copy_from_slice(&kp.public);
        Identity {
            private,
            public: PublicId(public),
        }
    }

    /// Rebuild from a stored private key (derives the public key).
    pub fn from_private(private: [u8; KEY_LEN]) -> Self {
        let public = x25519_public(&private);
        Identity {
            private,
            public: PublicId(public),
        }
    }

    pub fn private_bytes(&self) -> &[u8; KEY_LEN] {
        &self.private
    }

    /// Hex-encoded private key, for the identity file only.
    pub fn to_file_string(&self) -> String {
        data_encoding::HEXLOWER.encode(&self.private)
    }

    pub fn from_file_string(s: &str) -> Option<Self> {
        let raw = data_encoding::HEXLOWER_PERMISSIVE
            .decode(s.trim().as_bytes())
            .ok()?;
        let arr: [u8; KEY_LEN] = raw.try_into().ok()?;
        Some(Self::from_private(arr))
    }
}

impl Drop for Identity {
    fn drop(&mut self) {
        // Best-effort wipe; volatile write so it is not optimized away.
        for b in self.private.iter_mut() {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

/// X25519 public key = clamped scalar times the base point (RFC 7748),
/// using the same curve25519-dalek crate that `snow` uses internally.
fn x25519_public(private: &[u8; KEY_LEN]) -> [u8; KEY_LEN] {
    curve25519_dalek::MontgomeryPoint::mul_base_clamped(*private).to_bytes()
}

/// Signal-style safety number for a pair of identities: 60 digits in 12
/// groups of 5. Symmetric (both sides see the same digits). Read it aloud at
/// the start of a call; if it matches, nobody is in the middle.
pub fn safety_number(a: &PublicId, b: &PublicId) -> String {
    let (lo, hi) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    // Iterate the hash to make brute-forcing a colliding key more expensive.
    let mut h = Blake2b512::new();
    h.update(b"safety-number-v1");
    h.update(lo.0);
    h.update(hi.0);
    let mut digest = h.finalize();
    for _ in 0..4096 {
        let mut h = Blake2b512::new();
        h.update(digest);
        h.update(lo.0);
        h.update(hi.0);
        digest = h.finalize();
    }
    let groups: Vec<String> = digest[..60]
        .chunks(5)
        .map(|c| {
            let v = c.iter().fold(0u64, |acc, &x| (acc << 8) | x as u64);
            format!("{:05}", v % 100_000)
        })
        .collect();
    groups.join(" ")
}

/// An invite: someone's ID plus (optionally) where to reach them.
/// Text form: `<app>:<id>` or `<app>:<id>@<host:port>`.
///
/// A *join code* adds a one-time secret: `<app>:<id>@<host:port>#<token>`.
/// Whoever holds it may call the issuer once without being on their party
/// list yet; the issuer then adds them. Treat a join code like a password
/// until it has been used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub id: PublicId,
    pub addr: Option<String>,
    pub token: Option<JoinToken>,
}

impl Invite {
    pub fn encode(&self) -> String {
        let mut s = match &self.addr {
            Some(a) => format!("{}:{}@{}", crate::APP_NAME, self.id, a),
            None => format!("{}:{}", crate::APP_NAME, self.id),
        };
        if let Some(t) = &self.token {
            s.push('#');
            s.push_str(&BASE32_NOPAD.encode(t).to_ascii_lowercase());
        }
        s
    }

    /// The same invite without its one-time secret (what gets saved).
    pub fn without_token(&self) -> Invite {
        Invite {
            token: None,
            ..self.clone()
        }
    }

    /// Accepts `<app>:<id>[@addr][#token]`, or the same without the prefix.
    pub fn parse(s: &str) -> Result<Self, IdError> {
        let s = s.trim().trim_matches(|c| c == '\'' || c == '"');
        let prefix = format!("{}:", crate::APP_NAME);
        let body = s.strip_prefix(&prefix).unwrap_or(s);
        let (body, token) = match body.split_once('#') {
            Some((b, t)) => {
                let raw = BASE32_NOPAD
                    .decode(t.trim().to_ascii_uppercase().as_bytes())
                    .map_err(|_| IdError::Invite)?;
                let tok: JoinToken = raw.try_into().map_err(|_| IdError::Invite)?;
                (b, Some(tok))
            }
            None => (body, None),
        };
        let (id, addr) = match body.split_once('@') {
            Some((id, addr)) if valid_addr_list(addr) => (id, Some(addr.to_string())),
            Some(_) => return Err(IdError::Invite),
            None => (body, None),
        };
        Ok(Invite {
            id: PublicId::parse(id)?,
            addr,
            token,
        })
    }

    /// Resolve the first address; a missing port means the default port.
    pub fn socket_addr(&self) -> Option<SocketAddr> {
        self.socket_addrs().into_iter().next()
    }

    /// The relay this person waits on, if their invite names one
    /// (`...,relay=host:port`).
    pub fn relay(&self) -> Option<String> {
        self.addr
            .as_ref()?
            .split(',')
            .find_map(|a| a.trim().strip_prefix("relay="))
            .map(str::to_string)
    }

    /// Every address in the invite. An invite may list several, separated
    /// by commas (home network, Tailscale, public); a caller tries them all
    /// at once and keeps whichever answers.
    pub fn socket_addrs(&self) -> Vec<SocketAddr> {
        use std::net::ToSocketAddrs;
        let Some(list) = self.addr.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for a in list
            .split(',')
            .map(str::trim)
            .filter(|a| !a.is_empty() && !a.starts_with("relay="))
        {
            let found = a
                .to_socket_addrs()
                .ok()
                .and_then(|mut it| it.next())
                .or_else(|| {
                    format!("{}:{}", a, crate::DEFAULT_PORT)
                        .to_socket_addrs()
                        .ok()?
                        .next()
                });
            if let Some(f) = found {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_roundtrip_and_checksum() {
        let me = Identity::generate();
        let s = me.public.encode();
        assert_eq!(s.len(), 55);
        assert_eq!(PublicId::parse(&s).unwrap(), me.public);
        assert_eq!(PublicId::parse(&s.to_uppercase()).unwrap(), me.public);
        // Flip one character -> checksum (or encoding) failure, never a wrong key.
        let mut bad: Vec<char> = s.chars().collect();
        bad[10] = if bad[10] == 'a' { 'b' } else { 'a' };
        let bad: String = bad.into_iter().collect();
        assert!(PublicId::parse(&bad).is_err());
    }

    #[test]
    fn private_key_file_roundtrip_derives_same_public() {
        let me = Identity::generate();
        let again = Identity::from_file_string(&me.to_file_string()).unwrap();
        assert_eq!(again.public, me.public);
    }

    #[test]
    fn safety_number_is_symmetric_and_distinct() {
        let a = Identity::generate().public;
        let b = Identity::generate().public;
        let c = Identity::generate().public;
        let ab = safety_number(&a, &b);
        assert_eq!(ab, safety_number(&b, &a));
        assert_ne!(ab, safety_number(&a, &c));
        assert_eq!(ab.split(' ').count(), 12);
    }

    #[test]
    fn invite_parse() {
        let id = Identity::generate().public;
        let inv = Invite {
            id,
            addr: Some("127.0.0.1:7600".into()),
            token: None,
        };
        let s = inv.encode();
        assert!(s.starts_with(crate::APP_NAME));
        let back = Invite::parse(&s).unwrap();
        assert_eq!(back, inv);
        assert_eq!(back.socket_addr().unwrap().port(), 7600);
        let bare = Invite::parse(&id.encode()).unwrap();
        assert_eq!(bare.addr, None);
        let noport = Invite {
            id,
            addr: Some("127.0.0.1".into()),
            token: None,
        };
        assert_eq!(noport.socket_addr().unwrap().port(), crate::DEFAULT_PORT);
        let many = Invite {
            id,
            addr: Some("127.0.0.1:7600,127.0.0.2,127.0.0.1:7600".into()),
            token: None,
        };
        assert_eq!(many.socket_addrs().len(), 2);
        let with_relay = Invite {
            id,
            addr: Some("127.0.0.1:7600,relay=relay.example:7601".into()),
            token: None,
        };
        assert_eq!(with_relay.socket_addrs().len(), 1);
        assert_eq!(with_relay.relay().as_deref(), Some("relay.example:7601"));
        assert_eq!(Invite::parse(&many.encode()).unwrap(), many);
    }

    #[test]
    fn invites_with_smuggled_text_are_refused() {
        let id = Identity::generate().public;
        let evil = Identity::generate().public;
        // A newline in the address would add a second line (another key!) to
        // contacts.txt when the invite is saved.
        for addr in [
            format!("1.2.3.4\nalice {}:{evil}@5.6.7.8", crate::APP_NAME),
            "1.2.3.4\r:7600".to_string(),
            "1.2.3.4 7600".to_string(),
            "1.2.3.4\u{1b}[2J".to_string(),
            "host'name".to_string(),
            "a".repeat(MAX_ADDR_LEN + 1),
        ] {
            let s = format!("{}:{id}@{addr}", crate::APP_NAME);
            assert_eq!(Invite::parse(&s), Err(IdError::Invite), "{addr:?}");
            assert!(!valid_addr_list(&addr));
        }
        // Everything the app itself writes still parses.
        for addr in [
            "192.168.1.20:7600",
            "[2001:db8::1]:7600",
            "[fe80::1%en0]:7600",
            "my-host.example_net:7600,100.64.1.2:7600,relay=relay.example:7601",
        ] {
            let s = format!("{}:{id}@{addr}", crate::APP_NAME);
            assert_eq!(Invite::parse(&s).unwrap().addr.as_deref(), Some(addr));
        }
    }

    #[test]
    fn weak_keys_are_refused() {
        let mut weak: Vec<[u8; KEY_LEN]> = vec![[0; KEY_LEN], {
            let mut k = [0; KEY_LEN];
            k[0] = 1;
            k
        }];
        // The two points of order 8, and p - 1, p, p + 1 (non-canonical
        // encodings of small-order points), as listed by libsodium.
        weak.push([
            0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae, 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f,
            0xc4, 0x6a, 0xda, 0x09, 0x8d, 0xeb, 0x9c, 0x32, 0xb1, 0xfd, 0x86, 0x62, 0x05, 0x16,
            0x5f, 0x49, 0xb8, 0x00,
        ]);
        weak.push([
            0x5f, 0x9c, 0x95, 0xbc, 0xa3, 0x50, 0x8c, 0x24, 0xb1, 0xd0, 0xb1, 0x55, 0x9c, 0x83,
            0xef, 0x5b, 0x04, 0x44, 0x5c, 0xc4, 0x58, 0x1c, 0x8e, 0x86, 0xd8, 0x22, 0x4e, 0xdd,
            0xd0, 0x9f, 0x11, 0x57,
        ]);
        for low in [0xec, 0xed, 0xee] {
            let mut k = [0xff; KEY_LEN];
            k[0] = low;
            k[31] = 0x7f;
            weak.push(k);
        }
        for k in weak {
            assert!(is_weak_key(&k), "{k:02x?}");
            let text = PublicId(k).encode();
            assert_eq!(PublicId::parse(&text), Err(IdError::WeakKey));
        }
        for _ in 0..200 {
            let id = Identity::generate().public;
            assert!(!is_weak_key(&id.0));
        }
    }

    #[test]
    fn join_code_roundtrip() {
        let id = Identity::generate().public;
        let inv = Invite {
            id,
            addr: Some("203.0.113.9:7600".into()),
            token: Some([7u8; JOIN_TOKEN_LEN]),
        };
        let s = inv.encode();
        assert!(s.contains('#'));
        assert_eq!(Invite::parse(&s).unwrap(), inv);
        // Pasted with shell quotes still parses.
        assert_eq!(Invite::parse(&format!("'{s}'")).unwrap(), inv);
        assert_eq!(inv.without_token().token, None);
        assert!(!inv.without_token().encode().contains('#'));
        assert!(Invite::parse(&format!("{}#abc", inv.without_token().encode())).is_err());
    }
}
