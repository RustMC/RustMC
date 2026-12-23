//! Serverbound chat packets, clientbound player and system chat messages, and
//! JSON/NBT text components for Minecraft Java Edition.
//!
//! Why: chat is typed by players, so its length and characters are checked
//! before anyone else sees it.

use std::{error::Error, fmt};

use crate::java_packets::play::clientbound;
use crate::java_wire::{
    self, MAX_NBT_STRING_BYTES, NBT_TAG_STRING, WireError, encode_modified_utf8, put_varint,
};

// Packet IDs come from `crate::java_packets`. Wire layouts follow the public
// protocol reference for 26.3 / protocol 777:
// https://minecraft.wiki/w/Java_Edition_protocol/Packets (revision 3868170) and
// https://minecraft.wiki/w/Java_Edition_protocol/Data_types (revision 3855787).

/// Clientbound `system_chat` packet ID.
pub const SYSTEM_CHAT_MESSAGE_PACKET_ID: u32 = clientbound::SYSTEM_CHAT;

/// Maximum chat message length in UTF-16 code units.
pub const MAX_CHAT_LENGTH: usize = 256;

/// Maximum command length in UTF-16 code units.
pub const MAX_COMMAND_LENGTH: usize = 32767;

/// Maximum signed arguments in `chat_command_signed`.
pub const MAX_ARGUMENT_SIGNATURES: usize = 8;

/// Maximum signed argument name length in UTF-16 code units.
pub const MAX_ARGUMENT_NAME_LENGTH: usize = 16;

/// Length of a chat or argument signature, which has no length prefix.
pub const SIGNATURE_LENGTH: usize = 256;

/// Bytes in the last-seen Fixed BitSet (20).
pub const LAST_SEEN_BITSET_BYTES: usize = 3;

/// Maximum encoded `system_chat` content in bytes.
pub const MAX_TEXT_COMPONENT_BYTES: usize = 262_144;

/// RustMC policy bound on text component nesting. It limits decoder and encoder
/// recursion; it is not a protocol value.
pub const MAX_TEXT_COMPONENT_DEPTH: usize = 32;

// ============================================================================
// Errors
// ============================================================================

/// Protocol codec and validation errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    Malformed(String),
    Oversized(String),
    StringTooLong { max: usize, actual: usize },
    InvalidUtf8,
    UnexpectedEof,
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(msg) => write!(f, "Malformed packet: {msg}"),
            Self::Oversized(msg) => write!(f, "Oversized packet: {msg}"),
            Self::StringTooLong { max, actual } => {
                write!(
                    f,
                    "String exceeds maximum length of {max} characters (was {actual})"
                )
            }
            Self::InvalidUtf8 => write!(f, "Invalid UTF-8 sequence in packet string"),
            Self::UnexpectedEof => write!(f, "Unexpected end of packet buffer"),
        }
    }
}

impl Error for ProtocolError {}

// ============================================================================
// Wire Codec Adapters over `crate::java_wire`
// ============================================================================

fn map_wire_error(err: WireError) -> ProtocolError {
    match err {
        WireError::Truncated => ProtocolError::UnexpectedEof,
        WireError::VarIntTooLong => ProtocolError::Malformed("VarInt exceeds 5 bytes".into()),
        WireError::NonCanonicalVarInt => {
            ProtocolError::Malformed("Non-canonical VarInt zero".into())
        }
        WireError::TooLong { length, max } => ProtocolError::StringTooLong {
            max,
            actual: length,
        },
        WireError::InvalidText => ProtocolError::InvalidUtf8,
        WireError::BelowCompressionThreshold { length, threshold } => ProtocolError::Malformed(
            format!("Compressed length {length} below threshold {threshold}"),
        ),
        WireError::InvalidCompression | WireError::DecompressedSizeMismatch { .. } => {
            ProtocolError::Malformed("Invalid compressed frame".into())
        }
    }
}

fn read_varint(input: &[u8]) -> Result<(u32, usize), ProtocolError> {
    java_wire::read_varint(input)
        .map_err(map_wire_error)?
        .ok_or(ProtocolError::UnexpectedEof)
}

// ============================================================================
// Packets
// ============================================================================

fn check_utf16_len(value: &str, max: usize) -> Result<(), ProtocolError> {
    let actual = value.encode_utf16().count();
    if actual > max {
        return Err(ProtocolError::StringTooLong { max, actual });
    }
    Ok(())
}

/// Read a protocol string whose limit counts UTF-16 code units, rejecting a
/// hostile byte length prefix before UTF-8 decoding.
fn read_bounded_string(input: &[u8], max: usize) -> Result<(&str, usize), ProtocolError> {
    let byte_limit = max.saturating_mul(3);
    let (value, rest) = java_wire::read_string(input, byte_limit).map_err(|err| match err {
        WireError::TooLong { length, .. } => ProtocolError::StringTooLong {
            max,
            actual: length,
        },
        other => map_wire_error(other),
    })?;
    check_utf16_len(value, max)?;
    Ok((value, input.len() - rest.len()))
}

fn read_i64(input: &[u8]) -> Result<(i64, &[u8]), ProtocolError> {
    let (bytes, rest) = input
        .split_first_chunk::<8>()
        .ok_or(ProtocolError::UnexpectedEof)?;
    Ok((i64::from_be_bytes(*bytes), rest))
}

fn read_signature(input: &[u8]) -> Result<([u8; SIGNATURE_LENGTH], &[u8]), ProtocolError> {
    let (bytes, rest) = input
        .split_first_chunk::<SIGNATURE_LENGTH>()
        .ok_or(ProtocolError::UnexpectedEof)?;
    Ok((*bytes, rest))
}

mod packets;
pub use packets::*;
mod component;
pub use component::*;
mod player;
mod signing;
pub use player::{ChatName, PlayerChat, Signed, chat_refused, disguised_chat, player_notice};
pub use signing::{SessionUpdate, Signature, SignatureMemory, SignedBody};

#[cfg(test)]
mod tests;
