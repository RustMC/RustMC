//! What a player's signature covers, and how signatures are named briefly.
//!
//! Why: a signature is worth something only if it covers who wrote what, when,
//! after which messages; and a message that repeats twenty signatures of 256
//! bytes would be large, so those the receiver has are sent as a number.
//! Done: the bytes that are signed, the packet with a player's key, the
//! signatures each receiver remembers.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Chat` (revision 3624820) and
//! `Java Edition protocol/Packets` (revision 3944637, Player Session, Player
//! Chat Message); the order of remembered signatures was worked out from 1,100
//! messages of the official 26.3 server (docs/provenance/chat.md).

use std::sync::Arc;

use super::{ProtocolError, SIGNATURE_LENGTH, read_i64, read_varint};

/// A chat signature. Shared, since every receiver keeps those they got.
pub type Signature = Arc<[u8; SIGNATURE_LENGTH]>;

/// Longest key and longest signature of a key a client may send.
const MAX_KEY_BYTES: usize = 512;
const MAX_KEY_SIGNATURE_BYTES: usize = 4096;
/// Signatures both sides remember.
const REMEMBERED: usize = 128;
/// The version of the signed layout, which comes first in it.
const LAYOUT_VERSION: i32 = 1;
const MILLIS_PER_SECOND: i64 = 1000;

/// Serverbound Player Session: the key a client signs with from now on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUpdate {
    pub session_id: [u8; 16],
    /// When the key ends, in milliseconds since 1970.
    pub expires_at: i64,
    pub public_key: Vec<u8>,
    /// What the account service signed the key with.
    pub key_signature: Vec<u8>,
}

impl SessionUpdate {
    pub fn decode_payload(body: &[u8]) -> Result<Self, ProtocolError> {
        let (session_id, rest) = body
            .split_first_chunk::<16>()
            .ok_or(ProtocolError::UnexpectedEof)?;
        let (expires_at, rest) = read_i64(rest)?;
        let (public_key, rest) = read_bytes(rest, MAX_KEY_BYTES)?;
        let (key_signature, rest) = read_bytes(rest, MAX_KEY_SIGNATURE_BYTES)?;
        if !rest.is_empty() {
            return Err(ProtocolError::Malformed(
                "Trailing bytes in player session packet".into(),
            ));
        }
        Ok(Self {
            session_id: *session_id,
            expires_at,
            public_key: public_key.to_vec(),
            key_signature: key_signature.to_vec(),
        })
    }
}

fn read_bytes(input: &[u8], max: usize) -> Result<(&[u8], &[u8]), ProtocolError> {
    let (length, prefix) = read_varint(input)?;
    let length = length as usize;
    if length > max {
        return Err(ProtocolError::Oversized(format!(
            "{length} bytes exceed the limit of {max}"
        )));
    }
    input[prefix..]
        .split_at_checked(length)
        .ok_or(ProtocolError::UnexpectedEof)
}

/// A message as its sender signed it.
#[derive(Debug, Clone, Copy)]
pub struct SignedBody<'a> {
    pub sender: &'a [u8; 16],
    pub session_id: &'a [u8; 16],
    /// Its place among the messages of this session.
    pub index: i32,
    pub salt: i64,
    pub timestamp: i64,
    pub text: &'a str,
    /// The messages the sender had seen, oldest first.
    pub seen: &'a [Signature],
}

impl SignedBody<'_> {
    /// The bytes the signature is made over.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = LAYOUT_VERSION.to_be_bytes().to_vec();
        out.extend_from_slice(self.sender);
        out.extend_from_slice(self.session_id);
        out.extend_from_slice(&self.index.to_be_bytes());
        out.extend_from_slice(&self.salt.to_be_bytes());
        out.extend_from_slice(&(self.timestamp.div_euclid(MILLIS_PER_SECOND)).to_be_bytes());
        out.extend_from_slice(&(self.text.len() as i32).to_be_bytes());
        out.extend_from_slice(self.text.as_bytes());
        out.extend_from_slice(&(self.seen.len() as i32).to_be_bytes());
        for signature in self.seen {
            out.extend_from_slice(&signature[..]);
        }
        out
    }
}

/// The signatures one receiver remembers, latest first.
#[derive(Debug, Clone, Default)]
pub struct SignatureMemory(Vec<Signature>);

impl SignatureMemory {
    /// The number the receiver knows `signature` by.
    pub fn number_of(&self, signature: &Signature) -> Option<usize> {
        self.0
            .iter()
            .position(|known| Arc::ptr_eq(known, signature))
    }

    /// Remembers a message that was sent: its own signature first, then the
    /// ones it names from last to first, then what was there before.
    pub fn remember(&mut self, seen: &[Signature], own: &Signature) {
        let mut now = Vec::with_capacity(REMEMBERED);
        now.push(Arc::clone(own));
        now.extend(seen.iter().rev().cloned());
        let named = now.len();
        for old in self.0.drain(..) {
            if now.len() >= REMEMBERED {
                break;
            }
            if !now[..named].iter().any(|new| Arc::ptr_eq(new, &old)) {
                now.push(old);
            }
        }
        self.0 = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signature(byte: u8) -> Signature {
        Arc::new([byte; SIGNATURE_LENGTH])
    }

    #[test]
    fn remembered_signatures_keep_the_official_order() {
        let [a, b, c, d] = [1, 2, 3, 4].map(signature);
        let mut memory = SignatureMemory::default();
        for new in [&a, &b, &c] {
            memory.remember(&[], new);
        }
        let numbers = |memory: &SignatureMemory| [&a, &b, &c, &d].map(|s| memory.number_of(s));
        assert_eq!(numbers(&memory), [Some(2), Some(1), Some(0), None]);
        // A message that names the first two moves them up.
        memory.remember(&[a.clone(), b.clone()], &d);
        assert_eq!(numbers(&memory), [Some(2), Some(1), Some(3), Some(0)]);
    }

    #[test]
    fn no_more_than_128_signatures_are_remembered() {
        let mut memory = SignatureMemory::default();
        let all: Vec<_> = (0..130).map(signature).collect();
        for new in &all {
            memory.remember(&[], new);
        }
        assert_eq!(memory.number_of(&all[2]), Some(127));
        assert_eq!(memory.number_of(&all[1]), None);
    }

    #[test]
    fn a_session_that_is_cut_or_too_large_is_an_error() {
        let mut body = vec![7; 16];
        body.extend(5i64.to_be_bytes());
        body.extend([2, 1, 2, 3, 4, 5, 6]);
        let session = SessionUpdate::decode_payload(&body).expect("session");
        assert_eq!(session.session_id, [7; 16]);
        assert_eq!(session.expires_at, 5);
        assert_eq!(session.public_key, [1, 2]);
        assert_eq!(session.key_signature, [4, 5, 6]);
        for cut in 0..body.len() {
            assert!(
                SessionUpdate::decode_payload(&body[..cut]).is_err(),
                "{cut}"
            );
        }
        body.push(0);
        assert!(SessionUpdate::decode_payload(&body).is_err());
        let mut large = vec![7; 24];
        large.extend([0x81, 0x04]); // 513
        large.resize(24 + 2 + 513 + 1, 0);
        assert!(SessionUpdate::decode_payload(&large).is_err());
    }
}
