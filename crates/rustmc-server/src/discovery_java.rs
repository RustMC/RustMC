//! Java Edition 26.3 protocol constants, keep-alive tracking and the block
//! action packets (Player Action, Use Item On) the server decodes.
//!
//! Why: digging and placing arrive in these packets, and a client that stopped
//! answering has to be noticed.

pub mod keepalive;

#[cfg(test)]
mod tests_keepalive;

use crate::java_wire::{WireError, read_f32_be, read_i64_be, read_varint, unpack_block_position};
#[cfg(test)]
use crate::java_wire::{pack_block_position, put_varint};

/// The protocol number of Minecraft Java 26.3.
pub const PROTOCOL: i32 = 777;
/// The Minecraft version this server speaks.
pub const VERSION: &str = "26.3";

/// Why a serverbound packet could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Malformed,
}

/// Maps wire-level decoding failures into [`Error::Malformed`].
impl From<WireError> for Error {
    fn from(_: WireError) -> Self {
        Self::Malformed
    }
}

pub(crate) mod actions;

#[cfg(test)]
mod tests;
