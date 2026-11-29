//! `identity.key` on disk: either plain (hex, as before) or sealed with a
//! passphrase.
//!
//! Sealed format, one line:
//!
//! ```text
//! sending-identity-v2 argon2id m=65536 t=3 p=1 <salt hex> <nonce hex> <ciphertext hex>
//! ```
//!
//! The passphrase goes through Argon2id (64 MiB, 3 passes: slow and
//! memory-hard, so guessing is expensive) to make a 256-bit key, which seals
//! the 32-byte private key with ChaCha20-Poly1305. Everything before the
//! nonce is authenticated too, so the parameters can't be quietly weakened.

use anyhow::{anyhow, bail, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use sending_proto::identity::{Identity, KEY_LEN};
use zeroize::Zeroizing;

pub const TAG: &str = "sending-identity-v2";
/// Argon2id cost: memory in KiB, passes, lanes.
pub const DEFAULT_COST: (u32, u32, u32) = (64 * 1024, 3, 1);

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("wrong passphrase")]
    WrongPassphrase,
    #[error("identity.key is damaged ({0})")]
    Corrupt(&'static str),
}

pub fn is_sealed(file: &str) -> bool {
    file.trim_start().starts_with(TAG)
}

fn derive(pass: &str, salt: &[u8], (m, t, p): (u32, u32, u32)) -> Result<Zeroizing<[u8; 32]>> {
    let params = Params::new(m, t, p, Some(32)).map_err(|e| anyhow!("argon2: {e}"))?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, &mut *key)
        .map_err(|e| anyhow!("argon2: {e}"))?;
    Ok(key)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Seal `id` with `pass`, returning the file contents.
pub fn seal(id: &Identity, pass: &str) -> Result<String> {
    seal_with_cost(id, pass, DEFAULT_COST)
}

pub fn seal_with_cost(id: &Identity, pass: &str, cost: (u32, u32, u32)) -> Result<String> {
    if pass.is_empty() {
        bail!("empty passphrase");
    }
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut salt).map_err(|e| anyhow!("random: {e}"))?;
    getrandom::fill(&mut nonce).map_err(|e| anyhow!("random: {e}"))?;
    let header = format!(
        "{TAG} argon2id m={} t={} p={} {}",
        cost.0,
        cost.1,
        cost.2,
        hex(&salt)
    );
    let key = derive(pass, &salt, cost)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&*key));
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: id.private_bytes(),
                aad: header.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("encryption failed"))?;
    Ok(format!("{header} {} {}\n", hex(&nonce), hex(&ct)))
}

/// Open a sealed identity file with `pass`.
pub fn open(file: &str, pass: &str) -> Result<Identity, OpenError> {
    let f: Vec<&str> = file.split_whitespace().collect();
    if f.len() != 8 || f[0] != TAG || f[1] != "argon2id" {
        return Err(OpenError::Corrupt("unknown format"));
    }
    let num = |s: &str, k: &str| -> Option<u32> { s.strip_prefix(k)?.parse().ok() };
    let (Some(m), Some(t), Some(p)) = (num(f[2], "m="), num(f[3], "t="), num(f[4], "p=")) else {
        return Err(OpenError::Corrupt("bad parameters"));
    };
    // Refuse absurd costs (a damaged file must not hang or exhaust memory).
    if !(8..=4 * 1024 * 1024).contains(&m) || !(1..=16).contains(&t) || !(1..=8).contains(&p) {
        return Err(OpenError::Corrupt("bad parameters"));
    }
    let (Some(salt), Some(nonce), Some(ct)) = (unhex(f[5]), unhex(f[6]), unhex(f[7])) else {
        return Err(OpenError::Corrupt("bad encoding"));
    };
    if salt.len() < 16 || nonce.len() != 12 || ct.len() != KEY_LEN + 16 {
        return Err(OpenError::Corrupt("bad lengths"));
    }
    let header = f[..6].join(" ");
    let key = derive(pass, &salt, (m, t, p)).map_err(|_| OpenError::Corrupt("bad parameters"))?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&*key));
    let pt = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &ct,
                    aad: header.as_bytes(),
                },
            )
            .map_err(|_| OpenError::WrongPassphrase)?,
    );
    let mut private = [0u8; KEY_LEN];
    private.copy_from_slice(&pt);
    let id = Identity::from_private(private);
    zeroize::Zeroize::zeroize(&mut private);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Cheap cost so tests are fast; the format and checks are the same.
    const FAST: (u32, u32, u32) = (8, 1, 1);

    #[test]
    fn seal_and_open_roundtrip() {
        let id = Identity::generate();
        let file = seal_with_cost(&id, "correct horse battery", FAST).unwrap();
        assert!(is_sealed(&file));
        assert!(!file.contains(&id.to_file_string()), "private key leaked");
        let back = open(&file, "correct horse battery").unwrap();
        assert_eq!(back.public, id.public);
    }

    #[test]
    fn wrong_passphrase_and_tampering_are_rejected() {
        let id = Identity::generate();
        let file = seal_with_cost(&id, "right", FAST).unwrap();
        assert!(matches!(
            open(&file, "wrong"),
            Err(OpenError::WrongPassphrase)
        ));
        // Weakening the stored cost breaks the authentication tag.
        let weaker = file.replacen("t=1", "t=2", 1);
        assert!(open(&weaker, "right").is_err());
        // Flipping a ciphertext digit too.
        let mut chars: Vec<char> = file.trim_end().chars().collect();
        let last = chars.len() - 1;
        chars[last] = if chars[last] == '0' { '1' } else { '0' };
        let flipped: String = chars.into_iter().collect();
        assert!(open(&flipped, "right").is_err());
        assert!(matches!(
            open("sending-identity-v2 nonsense", "right"),
            Err(OpenError::Corrupt(_))
        ));
        // Absurd cost in a damaged file is refused before any work is done.
        let huge = file.replacen("m=8", "m=999999999", 1);
        assert!(matches!(open(&huge, "right"), Err(OpenError::Corrupt(_))));
    }

    #[test]
    fn same_passphrase_gives_different_files() {
        let id = Identity::generate();
        let a = seal_with_cost(&id, "pw", FAST).unwrap();
        let b = seal_with_cost(&id, "pw", FAST).unwrap();
        assert_ne!(a, b, "salt and nonce must be fresh each time");
    }
}
