//! File-transfer messages. They ride inside the same Noise-encrypted DATA
//! packets as audio and text, so files get the same end-to-end protection:
//! only the two people on the call can read them, and every chunk is
//! authenticated. The relay (if any) only ever sees ciphertext.
//!
//! Reliability (acks, retransmits, pacing) lives in the app crate; this
//! module only defines the wire format.

use crate::packet::inner;

/// Payload bytes per chunk. Every chunk packet is the same size (the last one
/// is zero-padded), so packet sizes do not reveal where a file ends.
pub const CHUNK: usize = 1024;
/// Longest file name we send, in bytes.
pub const MAX_NAME: usize = 255;
/// Chunks covered by the selective-ack bitmap after `base`.
pub const ACK_SPAN: u32 = 256;
/// Largest file we send or accept (16 GiB). Keeps per-transfer bookkeeping
/// small no matter what size a peer claims.
pub const MAX_FILE: u64 = 16 * 1024 * 1024 * 1024;
/// Whole-file hash length (BLAKE2s-256).
pub const HASH_LEN: usize = 32;

/// Why a transfer was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    Declined,
    Cancelled,
    Failed,
}

impl CancelReason {
    fn to_byte(self) -> u8 {
        match self {
            CancelReason::Declined => 0,
            CancelReason::Cancelled => 1,
            CancelReason::Failed => 2,
        }
    }
    fn from_byte(b: u8) -> Self {
        match b {
            0 => CancelReason::Declined,
            1 => CancelReason::Cancelled,
            _ => CancelReason::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileMsg {
    /// Sender proposes a file. Nothing is sent until the receiver accepts.
    Offer {
        id: u32,
        size: u64,
        hash: [u8; HASH_LEN],
        name: String,
    },
    Accept {
        id: u32,
    },
    Cancel {
        id: u32,
        reason: CancelReason,
    },
    /// `data` is always `CHUNK` bytes on the wire; the receiver trims the
    /// last chunk using the size from the offer.
    Chunk {
        id: u32,
        index: u32,
        data: Vec<u8>,
    },
    /// Every chunk below `base` has arrived. Bit `i` of `bitmap` (LSB-first
    /// within each byte) means chunk `base + 1 + i` has arrived too.
    Ack {
        id: u32,
        base: u32,
        bitmap: [u8; (ACK_SPAN / 8) as usize],
    },
    /// Receiver checked the whole-file hash. `ok == false` means it did not match.
    Done {
        id: u32,
        ok: bool,
    },
}

/// Number of chunks for a file of `size` bytes (at least one, so empty files
/// work). Saturates rather than wrapping; callers reject sizes over `MAX_FILE`.
pub fn chunk_count(size: u64) -> u32 {
    u32::try_from(size.div_ceil(CHUNK as u64).max(1)).unwrap_or(u32::MAX)
}

/// Real payload length of chunk `index` in a file of `size` bytes.
pub fn chunk_len(size: u64, index: u32) -> usize {
    let start = index as u64 * CHUNK as u64;
    size.saturating_sub(start).min(CHUNK as u64) as usize
}

impl FileMsg {
    pub fn id(&self) -> u32 {
        match self {
            FileMsg::Offer { id, .. }
            | FileMsg::Accept { id }
            | FileMsg::Cancel { id, .. }
            | FileMsg::Chunk { id, .. }
            | FileMsg::Ack { id, .. }
            | FileMsg::Done { id, .. } => *id,
        }
    }

    /// Plaintext inner message (before encryption).
    pub fn encode(&self) -> Vec<u8> {
        let mut p = Vec::new();
        match self {
            FileMsg::Offer {
                id,
                size,
                hash,
                name,
            } => {
                let name = truncate_utf8(name, MAX_NAME);
                p.push(inner::FILE_OFFER);
                p.extend_from_slice(&id.to_be_bytes());
                p.extend_from_slice(&size.to_be_bytes());
                p.extend_from_slice(hash);
                p.extend_from_slice(&(name.len() as u16).to_be_bytes());
                p.extend_from_slice(name.as_bytes());
                // Pad like TEXT so the name length leaks little.
                p.resize(p.len().div_ceil(128) * 128, 0);
            }
            FileMsg::Accept { id } => {
                p.push(inner::FILE_ACCEPT);
                p.extend_from_slice(&id.to_be_bytes());
            }
            FileMsg::Cancel { id, reason } => {
                p.push(inner::FILE_CANCEL);
                p.extend_from_slice(&id.to_be_bytes());
                p.push(reason.to_byte());
            }
            FileMsg::Chunk { id, index, data } => {
                p.push(inner::FILE_CHUNK);
                p.extend_from_slice(&id.to_be_bytes());
                p.extend_from_slice(&index.to_be_bytes());
                let n = data.len().min(CHUNK);
                p.extend_from_slice(&data[..n]);
                p.resize(9 + CHUNK, 0);
            }
            FileMsg::Ack { id, base, bitmap } => {
                p.push(inner::FILE_ACK);
                p.extend_from_slice(&id.to_be_bytes());
                p.extend_from_slice(&base.to_be_bytes());
                p.extend_from_slice(bitmap);
            }
            FileMsg::Done { id, ok } => {
                p.push(inner::FILE_DONE);
                p.extend_from_slice(&id.to_be_bytes());
                p.push(*ok as u8);
            }
        }
        p
    }

    /// Parse a decrypted inner message. `None` if it is not a well-formed
    /// file message.
    pub fn parse(pt: &[u8]) -> Option<FileMsg> {
        let kind = *pt.first()?;
        let id = u32::from_be_bytes(pt.get(1..5)?.try_into().ok()?);
        match kind {
            inner::FILE_OFFER => {
                let size = u64::from_be_bytes(pt.get(5..13)?.try_into().ok()?);
                let mut hash = [0u8; HASH_LEN];
                hash.copy_from_slice(pt.get(13..13 + HASH_LEN)?);
                let at = 13 + HASH_LEN;
                let n = u16::from_be_bytes(pt.get(at..at + 2)?.try_into().ok()?) as usize;
                if n > MAX_NAME {
                    return None;
                }
                let name = std::str::from_utf8(pt.get(at + 2..at + 2 + n)?)
                    .ok()?
                    .to_string();
                Some(FileMsg::Offer {
                    id,
                    size,
                    hash,
                    name,
                })
            }
            inner::FILE_ACCEPT => Some(FileMsg::Accept { id }),
            inner::FILE_CANCEL => Some(FileMsg::Cancel {
                id,
                reason: CancelReason::from_byte(*pt.get(5)?),
            }),
            inner::FILE_CHUNK => {
                let index = u32::from_be_bytes(pt.get(5..9)?.try_into().ok()?);
                let data = pt.get(9..9 + CHUNK)?.to_vec();
                Some(FileMsg::Chunk { id, index, data })
            }
            inner::FILE_ACK => {
                let base = u32::from_be_bytes(pt.get(5..9)?.try_into().ok()?);
                let mut bitmap = [0u8; (ACK_SPAN / 8) as usize];
                bitmap.copy_from_slice(pt.get(9..9 + (ACK_SPAN / 8) as usize)?);
                Some(FileMsg::Ack { id, base, bitmap })
            }
            inner::FILE_DONE => Some(FileMsg::Done {
                id,
                ok: *pt.get(5)? == 1,
            }),
            _ => None,
        }
    }
}

fn truncate_utf8(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(m: FileMsg) {
        let enc = m.encode();
        assert_eq!(FileMsg::parse(&enc), Some(m));
    }

    #[test]
    fn every_message_roundtrips() {
        roundtrip(FileMsg::Offer {
            id: 7,
            size: 123_456,
            hash: [3; HASH_LEN],
            name: "photo café.jpg".into(),
        });
        roundtrip(FileMsg::Accept { id: 1 });
        for reason in [
            CancelReason::Declined,
            CancelReason::Cancelled,
            CancelReason::Failed,
        ] {
            roundtrip(FileMsg::Cancel { id: 2, reason });
        }
        roundtrip(FileMsg::Chunk {
            id: 3,
            index: 99,
            data: vec![0xAB; CHUNK],
        });
        let mut bitmap = [0u8; 32];
        bitmap[0] = 0b101;
        roundtrip(FileMsg::Ack {
            id: 4,
            base: 10,
            bitmap,
        });
        roundtrip(FileMsg::Done { id: 5, ok: true });
        roundtrip(FileMsg::Done { id: 5, ok: false });
    }

    #[test]
    fn chunks_are_fixed_size_on_the_wire() {
        let short = FileMsg::Chunk {
            id: 1,
            index: 0,
            data: vec![1, 2, 3],
        }
        .encode();
        let full = FileMsg::Chunk {
            id: 1,
            index: 0,
            data: vec![9; CHUNK],
        }
        .encode();
        assert_eq!(short.len(), full.len());
    }

    #[test]
    fn offer_name_length_is_bucketed_and_capped() {
        let a = FileMsg::Offer {
            id: 1,
            size: 1,
            hash: [0; HASH_LEN],
            name: "a".into(),
        }
        .encode();
        let b = FileMsg::Offer {
            id: 1,
            size: 1,
            hash: [0; HASH_LEN],
            name: "abcdefghij".into(),
        }
        .encode();
        assert_eq!(a.len(), b.len());
        let long = FileMsg::Offer {
            id: 1,
            size: 1,
            hash: [0; HASH_LEN],
            name: "é".repeat(300),
        };
        let FileMsg::Offer { name, .. } = FileMsg::parse(&long.encode()).unwrap() else {
            panic!()
        };
        assert!(name.len() <= MAX_NAME);
    }

    #[test]
    fn malformed_messages_are_rejected() {
        assert_eq!(FileMsg::parse(&[]), None);
        assert_eq!(FileMsg::parse(&[inner::FILE_CHUNK, 0, 0, 0, 1, 0]), None);
        assert_eq!(FileMsg::parse(&[inner::FILE_OFFER, 0, 0, 0, 1]), None);
        let mut chunk = FileMsg::Chunk {
            id: 1,
            index: 0,
            data: vec![0; CHUNK],
        }
        .encode();
        chunk.truncate(100);
        assert_eq!(FileMsg::parse(&chunk), None);
    }

    #[test]
    fn chunk_math() {
        assert_eq!(chunk_count(0), 1);
        assert_eq!(chunk_count(1), 1);
        assert_eq!(chunk_count(CHUNK as u64), 1);
        assert_eq!(chunk_count(CHUNK as u64 + 1), 2);
        assert_eq!(chunk_count(u64::MAX), u32::MAX);
        assert_eq!(chunk_count(MAX_FILE), 16 * 1024 * 1024);
        assert_eq!(chunk_len(0, 0), 0);
        assert_eq!(chunk_len(CHUNK as u64 + 5, 0), CHUNK);
        assert_eq!(chunk_len(CHUNK as u64 + 5, 1), 5);
    }
}
