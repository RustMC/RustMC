//! Spawn Entity and Remove Entities packet codecs.
//!
//! Why: a client shows an entity only between these two packets.

use super::velocity::put_velocity;
use super::*;

/// Core placement and identity fields of a [`SpawnEntityPacket`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntitySpawnFields {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub entity_type: i32,
    pub position: [f64; 3],
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
    pub data: i32,
}

/// Entity spawn fields taking angles in degrees for [`SpawnEntityPacket::with_angles`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntitySpawnAngles {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub entity_type: i32,
    pub position: [f64; 3],
    pub pitch_deg: f64,
    pub yaw_deg: f64,
    pub head_yaw_deg: f64,
    pub data: i32,
}

/// Clientbound packet for spawning entities in Java Edition 26.3 (protocol 777).
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnEntityPacket {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub entity_type: i32,
    pub position: [f64; 3],
    /// Blocks per tick.
    pub velocity: [f64; 3],
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
    pub data: i32,
}

impl SpawnEntityPacket {
    /// Creates a new `SpawnEntityPacket` at rest, with raw angle bytes.
    pub fn new(fields: EntitySpawnFields) -> Result<Self, EntityProtocolError> {
        validate_coordinates(fields.position)?;
        Ok(Self {
            entity_id: fields.entity_id,
            uuid: fields.uuid,
            entity_type: fields.entity_type,
            position: fields.position,
            velocity: [0.0; 3],
            pitch: fields.pitch,
            yaw: fields.yaw,
            head_yaw: fields.head_yaw,
            data: fields.data,
        })
    }

    /// Creates a new `SpawnEntityPacket` at rest, converting angles in degrees.
    pub fn with_angles(fields: EntitySpawnAngles) -> Result<Self, EntityProtocolError> {
        Self::new(EntitySpawnFields {
            entity_id: fields.entity_id,
            uuid: fields.uuid,
            entity_type: fields.entity_type,
            position: fields.position,
            pitch: angle_to_byte(fields.pitch_deg),
            yaw: angle_to_byte(fields.yaw_deg),
            head_yaw: angle_to_byte(fields.head_yaw_deg),
            data: fields.data,
        })
    }

    /// The same entity, moving.
    #[must_use]
    pub fn with_velocity(mut self, velocity: [f64; 3]) -> Self {
        self.velocity = velocity;
        self
    }

    /// Encodes the packet payload (without outer packet length or packet ID frame).
    pub fn encode_payload(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        out.extend_from_slice(&self.uuid);
        write_varint(self.entity_type, out);
        out.extend_from_slice(&self.position[0].to_be_bytes());
        out.extend_from_slice(&self.position[1].to_be_bytes());
        out.extend_from_slice(&self.position[2].to_be_bytes());
        put_velocity(self.velocity, out);
        out.push(self.pitch);
        out.push(self.yaw);
        out.push(self.head_yaw);
        write_varint(self.data, out);
    }
}

// ---------------------------------------------------------------------------
// RemoveEntitiesPacket (0x4E)
// ---------------------------------------------------------------------------

/// Clientbound packet for despawning entities in Java Edition 26.3 (protocol 777).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveEntitiesPacket {
    pub entity_ids: Vec<i32>,
}

impl RemoveEntitiesPacket {
    /// Creates a packet removing a single entity by ID.
    pub fn single(entity_id: i32) -> Self {
        Self {
            entity_ids: vec![entity_id],
        }
    }

    /// Encodes the packet payload (VarInt count followed by each VarInt entity ID).
    pub fn encode_payload(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_ids.len() as i32, out);
        for &id in &self.entity_ids {
            write_varint(id, out);
        }
    }
}
