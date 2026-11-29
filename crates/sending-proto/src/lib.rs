//! Network + crypto core: identities, invites, safety numbers, the Noise
//! handshake, the encrypted UDP transport, STUN discovery and relay framing.
//!
//! This crate has no audio code and no dependencies on audio libraries, so it
//! can be audited (and fuzzed) on its own. The relay binary only depends on it.

pub mod file;
pub mod identity;
pub mod packet;
pub mod relay;
pub mod replay;
pub mod session;
pub mod stun;

/// Product name. Change it here (and run `scripts/rename.sh`) to rename the app.
pub const APP_NAME: &str = "sending";

/// Wire protocol version. Bumped on any incompatible change.
pub const PROTOCOL_VERSION: u8 = 1;

/// Noise protocol pattern. IK: the caller already knows the callee's static
/// key (from the invite), so the callee never reveals anything to strangers.
pub const NOISE_PARAMS: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";

/// Bound into every handshake so transcripts from other protocols (or other
/// versions of this one) can never be confused with ours.
pub fn prologue() -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(APP_NAME.as_bytes());
    p.extend_from_slice(b"/voice/v");
    p.push(b'0' + PROTOCOL_VERSION);
    p
}

/// Default UDP port.
pub const DEFAULT_PORT: u16 = 7600;
