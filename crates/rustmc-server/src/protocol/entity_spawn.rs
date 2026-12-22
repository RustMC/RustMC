//! Spawn Entity and Remove Entities, and the parts other entity packets share.
//!
//! Why: everything that moves (players, animals, items, arrows) is shown to a
//! client with these packets.
//! Done: spawning, moving and at rest; removing. What an entity looks like
//! (Set Entity Data) is written by the kinds themselves in `server::game`,
//! which also knows who sees what.
//!
//! Sources: packet ids from the 26.3 server's generated packet report; layouts
//! from the public protocol reference for 26.3 / protocol 777:
//! <https://minecraft.wiki/w/Java_Edition_protocol/Packets> (revision 3868170),
//! <https://minecraft.wiki/w/Java_Edition_protocol/Data_types> (revision 3855787) and
//! <https://minecraft.wiki/w/Java_Edition_protocol/Entity_metadata> (revision 3869248).
//!
//! - Spawn Entity (0x01): entity id (VarInt), UUID (16 bytes), type (VarInt),
//!   position (three doubles), velocity (LpVec3, see `velocity`), pitch, yaw and
//!   head yaw (bytes, 1/256 of a turn), data (VarInt, its meaning depends on the
//!   type).
//! - Remove Entities (0x4E): how many (VarInt), then their ids (VarInt).

use std::fmt;

use crate::java_wire::{self, put_varint};

/// Sentinel byte terminating entity metadata collections in Java Edition protocol.
pub const METADATA_TERMINATOR: u8 = 0xFF;

/// Protocol pose constants.
pub mod pose {
    pub const DYING: i32 = 7;
}

/// Quantizes an angle in degrees into Minecraft's protocol angle byte (0..=255).
///
/// Quantizes with `(angle * 256.0 / 360.0).floor() as u8`, a RustMC rounding choice;
/// the protocol defines only the 1/256-turn step.
#[inline]
pub fn angle_to_byte(angle: f64) -> u8 {
    let steps = (angle * 256.0 / 360.0).floor() as i64;
    steps.rem_euclid(256) as u8
}

/// Why an entity packet could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityProtocolError {
    UnexpectedEof,
    MalformedVarInt,
    NonFiniteCoordinate,
}

impl fmt::Display for EntityProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "unexpected end of packet buffer"),
            Self::MalformedVarInt => write!(f, "malformed VarInt in packet stream"),
            Self::NonFiniteCoordinate => write!(f, "coordinates contain non-finite float"),
        }
    }
}

impl std::error::Error for EntityProtocolError {}

/// Reads a VarInt from a byte slice.
pub fn read_varint(input: &[u8]) -> Result<(i32, usize), EntityProtocolError> {
    match java_wire::read_varint(input) {
        Ok(Some((value, bytes_read))) => Ok((value as i32, bytes_read)),
        Ok(None) => Err(EntityProtocolError::UnexpectedEof),
        Err(_) => Err(EntityProtocolError::MalformedVarInt),
    }
}

/// Writes a VarInt into a byte vector.
pub fn write_varint(value: i32, out: &mut Vec<u8>) {
    put_varint(value as u32, out);
}

/// Validates that 3D coordinates are finite (neither NaN nor Infinity).
#[inline]
pub fn validate_coordinates(pos: [f64; 3]) -> Result<(), EntityProtocolError> {
    if pos[0].is_finite() && pos[1].is_finite() && pos[2].is_finite() {
        Ok(())
    } else {
        Err(EntityProtocolError::NonFiniteCoordinate)
    }
}

// ---------------------------------------------------------------------------
// SpawnEntityPacket (0x01)
// ---------------------------------------------------------------------------

mod spawn;
pub use spawn::*;
pub mod velocity;

#[cfg(test)]
mod tests;
