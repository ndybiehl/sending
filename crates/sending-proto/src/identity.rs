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
const CHECKSUM_LEN: usize = 2;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IdError {
    #[error("not a valid ID (bad characters or length)")]
    Encoding,
    #[error("ID checksum does not match (typo?)")]
    Checksum,
    #[error("invite is malformed")]
    Invite,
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
            Some((id, addr)) if !addr.is_empty() => (id, Some(addr.to_string())),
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
