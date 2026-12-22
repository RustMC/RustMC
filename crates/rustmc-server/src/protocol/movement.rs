//! The movement packets of a client, checked while they are read.
//!
//! Why: position packets are the ones a server gets most and the ones cheats
//! change, so a bad number must stop here.
//! Done: the four movement packets and the answer to a teleport. Numbers that
//! are not finite and unknown flags are refused; yaw is brought into
//! `[-180, 180)` and pitch into `[-90, 90]` degrees. Whether a move is allowed is
//! decided in `server::game::movement`.
//!
//! Sources: the public protocol reference for 26.3 / protocol 777, minecraft.wiki
//! `Java Edition protocol/Packets`:
//!
//! - Set Player Position (0x1E): x, y, z (doubles), flags.
//! - Set Player Position and Rotation (0x1F): x, y, z, yaw, pitch (floats), flags.
//! - Set Player Rotation (0x20): yaw, pitch, flags.
//! - Set Player Movement Flags (0x21): flags.
//! - Confirm Teleportation (0x00): the teleport's id (VarInt), then the position
//!   and rotation the client confirms.

use std::fmt;

use crate::java_wire;

/// Serverbound packet ID for Java 26.3 AcceptTeleportation (Play state).
pub const PACKET_ID_ACCEPT_TELEPORTATION: u32 = 0x00;

/// Serverbound packet ID for Java 26.3 MovePlayerPos (Play state 30 / 0x1E).
pub const PACKET_ID_MOVE_PLAYER_POS: u32 = 0x1E;

/// Serverbound packet ID for Java 26.3 MovePlayerPosRot (Play state 31 / 0x1F).
pub const PACKET_ID_MOVE_PLAYER_POS_ROT: u32 = 0x1F;

/// Serverbound packet ID for Java 26.3 MovePlayerRot (Play state 32 / 0x20).
pub const PACKET_ID_MOVE_PLAYER_ROT: u32 = 0x20;

/// Serverbound packet ID for Java 26.3 MovePlayerStatus (Play state 33 / 0x21).
pub const PACKET_ID_MOVE_PLAYER_STATUS: u32 = 0x21;

/// Errors occurring during movement packet decoding, framing, or parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovementError {
    UnexpectedEof,
    MalformedVarInt,
    TrailingData,
    InvalidPacketLength { expected: usize, received: usize },
    InvalidFlags(u8),
    NonFiniteCoordinate,
    NonFiniteRotation,
    UnknownPacketId(u32),
}

impl fmt::Display for MovementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "unexpected end of packet buffer"),
            Self::MalformedVarInt => write!(f, "malformed VarInt in packet stream"),
            Self::TrailingData => write!(f, "unparsed trailing data remaining in packet"),
            Self::InvalidPacketLength { expected, received } => {
                write!(
                    f,
                    "invalid packet length: expected {expected} bytes, received {received}"
                )
            }
            Self::InvalidFlags(flags) => {
                write!(
                    f,
                    "invalid movement flags byte with unknown bits: 0x{flags:02X}"
                )
            }
            Self::NonFiniteCoordinate => {
                write!(f, "movement coordinate is non-finite (NaN or Inf)")
            }
            Self::NonFiniteRotation => write!(f, "rotation angle is non-finite (NaN or Inf)"),
            Self::UnknownPacketId(id) => write!(f, "unknown movement packet ID: 0x{id:02X}"),
        }
    }
}

impl std::error::Error for MovementError {}

/// Reads a VarInt from a byte buffer. Returns `(value, bytes_read)` on success.
pub fn read_varint(input: &[u8]) -> Result<(i32, usize), MovementError> {
    match java_wire::read_varint(input) {
        Ok(Some((value, bytes_read))) => Ok((value as i32, bytes_read)),
        Ok(None) => Err(MovementError::UnexpectedEof),
        Err(_) => Err(MovementError::MalformedVarInt),
    }
}

#[inline]
fn read_f64(input: &[u8]) -> Result<(f64, &[u8]), MovementError> {
    java_wire::read_f64_be(input).map_err(|_| MovementError::UnexpectedEof)
}

#[inline]
fn read_f32(input: &[u8]) -> Result<(f32, &[u8]), MovementError> {
    java_wire::read_f32_be(input).map_err(|_| MovementError::UnexpectedEof)
}

/// Validates whether float coordinates (x, y, z) are finite (not NaN or Infinity).
#[inline]
pub fn validate_coords(x: f64, y: f64, z: f64) -> Result<(), MovementError> {
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return Err(MovementError::NonFiniteCoordinate);
    }
    Ok(())
}

/// Validates whether rotation angles (yaw, pitch) are finite.
#[inline]
pub fn validate_rotation(yaw: f32, pitch: f32) -> Result<(), MovementError> {
    if !yaw.is_finite() || !pitch.is_finite() {
        return Err(MovementError::NonFiniteRotation);
    }
    Ok(())
}

/// Normalizes yaw angle to the standard range `[-180.0, 180.0)` degrees.
#[inline]
pub fn normalize_yaw(yaw: f32) -> f32 {
    let mut wrapped = yaw % 360.0;
    if wrapped >= 180.0 {
        wrapped -= 360.0;
    } else if wrapped < -180.0 {
        wrapped += 360.0;
    }
    if wrapped == -0.0 { 0.0 } else { wrapped }
}

/// Clamps pitch angle to `[-90.0, 90.0]` degrees.
#[inline]
pub fn normalize_pitch(pitch: f32) -> f32 {
    pitch.clamp(-90.0, 90.0)
}

/// Parses the movement flags byte (bit 0 = on_ground, bit 1 = horizontal_collision).
///
/// Rejects flags with unknown upper bits set (`byte & !0x03 != 0`).
#[inline]
pub fn parse_flags_byte(byte: u8) -> Result<(bool, bool), MovementError> {
    if (byte & !0x03) != 0 {
        return Err(MovementError::InvalidFlags(byte));
    }
    let on_ground = (byte & 0x01) != 0;
    let horizontal_collision = (byte & 0x02) != 0;
    Ok((on_ground, horizontal_collision))
}

mod packets;
pub use packets::*;

#[cfg(test)]
mod tests;
