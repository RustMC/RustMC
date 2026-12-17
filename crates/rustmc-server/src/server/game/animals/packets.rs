//! Protocol packet codecs for passive animals (`minecraft:cow`):
//! `Add Entity`, `Set Entity Data`, `Entity Position Sync`, `Rotate Head`,
//! `Remove Entities`, `serverbound::INTERACT`, and `serverbound::ATTACK`.
//!
//! Why: keeping wire codecs separate from animal AI and physics keeps both
//! files focused and easy to test against captured 26.3 packets.
//! Done: cow spawn, adult/baby/dying metadata, position sync, head rotation,
//! removal, and 26.3 interact/attack decoders with unit tests.
//! Not done: delta-move packet compaction (`move_entity_pos_rot`).
//!
//! Sources: Official Java 26.3 packet captures (`docs/PROVENANCE.md`).

use super::Cow;
use crate::java_packets::play::clientbound;
use crate::java_wire::{put_varint, read_varint};
use crate::net::framing::Packet;
use crate::protocol::entity_spawn::velocity::read_velocity;
use crate::protocol::entity_spawn::{
    EntitySpawnFields, METADATA_TERMINATOR, RemoveEntitiesPacket, SpawnEntityPacket, angle_to_byte,
    pose,
};

/// Entity metadata indices & serializer IDs verified live on Official 26.3.
const META_POSE: u8 = 6;
const META_HEALTH: u8 = 9;
const META_IS_BABY: u8 = 16;
const META_TYPE_FLOAT: u32 = 3;
const META_TYPE_BOOLEAN: u32 = 8;
const META_TYPE_POSE: u32 = 20;

/// Entity Position Sync path type (0 = Linear).
const PATH_LINEAR: u32 = 0;

/// Decoded `serverbound::INTERACT` (Java 26.3 packet 26):
/// `entity_id: VarInt`, `hand: VarInt`, `location: LpVec3`, `secondary: bool`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractPacket {
    pub entity_id: i32,
    pub hand: u32,
    pub location: [f64; 3],
    pub using_secondary: bool,
}

pub fn decode_interact(body: &[u8]) -> Option<InteractPacket> {
    let (entity_id, n1) = read_varint(body).ok()??;
    let rest = &body[n1..];
    let (hand, n2) = read_varint(rest).ok()??;
    let rest = &rest[n2..];
    let (location, n3) = read_velocity(rest).ok()?;
    let rest = &rest[n3..];
    let &[sec] = rest else {
        return None;
    };
    Some(InteractPacket {
        entity_id: entity_id as i32,
        hand,
        location,
        using_secondary: sec != 0,
    })
}

/// Decoded `serverbound::ATTACK` (Java 26.3 packet 1): `entity_id: VarInt`.
pub fn decode_attack(body: &[u8]) -> Option<i32> {
    let (entity_id, n) = read_varint(body).ok()??;
    (n == body.len()).then_some(entity_id as i32)
}

/// Exact Official 26.3 `Set Entity Data` payload for a cow:
/// - Dying pose (index 6, serializer 20 = 7) when dead
/// - Health (index 9, serializer 3 = f32)
/// - `is_baby` (index 16, serializer 8 = bool) when baby or changed
pub(super) fn cow_metadata_packet(cow: &Cow) -> Packet {
    let mut body = Vec::new();
    put_varint(cow.entity_id as u32, &mut body);
    if cow.dying_ticks.is_some() {
        body.push(META_POSE);
        put_varint(META_TYPE_POSE, &mut body);
        put_varint(pose::DYING as u32, &mut body);
    }
    body.push(META_HEALTH);
    put_varint(META_TYPE_FLOAT, &mut body);
    body.extend(cow.health.to_be_bytes());
    if cow.is_baby() {
        body.push(META_IS_BABY);
        put_varint(META_TYPE_BOOLEAN, &mut body);
        body.push(1);
    } else if cow.meta_dirty && cow.age == 0 {
        body.push(META_IS_BABY);
        put_varint(META_TYPE_BOOLEAN, &mut body);
        body.push(0);
    }
    body.push(METADATA_TERMINATOR);
    Packet {
        id: clientbound::SET_ENTITY_DATA,
        body,
    }
}

pub(super) fn cow_spawn_packets(cow: &Cow, entity_type: i32) -> Option<[Packet; 2]> {
    let yaw = angle_to_byte(f64::from(cow.yaw));
    let pitch = angle_to_byte(f64::from(cow.pitch));
    let spawn = SpawnEntityPacket::new(EntitySpawnFields {
        entity_id: cow.entity_id,
        uuid: cow.uuid,
        entity_type,
        position: cow.position,
        pitch,
        yaw,
        head_yaw: yaw,
        data: 0,
    })
    .ok()?
    .with_velocity(cow.velocity);
    let mut spawn_body = Vec::new();
    spawn.encode_payload(&mut spawn_body);
    Some([
        Packet {
            id: clientbound::ADD_ENTITY,
            body: spawn_body,
        },
        cow_metadata_packet(cow),
    ])
}

pub(super) fn cow_movement_packets(cow: &Cow) -> [Packet; 2] {
    let mut pos_body = Vec::with_capacity(40);
    put_varint(cow.entity_id as u32, &mut pos_body);
    put_varint(PATH_LINEAR, &mut pos_body);
    for coord in cow.position {
        pos_body.extend(coord.to_be_bytes());
    }
    pos_body.extend(cow.yaw.to_be_bytes());
    pos_body.extend(cow.pitch.to_be_bytes());
    pos_body.push(u8::from(cow.on_ground));

    let mut head_body = Vec::new();
    put_varint(cow.entity_id as u32, &mut head_body);
    head_body.push(angle_to_byte(f64::from(cow.yaw)));
    [
        Packet {
            id: clientbound::ENTITY_POSITION_SYNC,
            body: pos_body,
        },
        Packet {
            id: clientbound::ROTATE_HEAD,
            body: head_body,
        },
    ]
}

pub(super) fn remove_entity(entity_id: i32) -> Packet {
    let mut body = Vec::new();
    RemoveEntitiesPacket::single(entity_id).encode_payload(&mut body);
    Packet {
        id: clientbound::REMOVE_ENTITIES,
        body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::game::animals::{BABY_AGE_TICKS, COW_MAX_HEALTH};

    #[test]
    fn cow_metadata_bytes_match_official_26_3_captures() {
        let mut adult = Cow {
            entity_id: 1,
            uuid: [0; 16],
            position: [0.0; 3],
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
            health: COW_MAX_HEALTH,
            age: 0,
            in_love_ticks: 0,
            breed_cooldown: 0,
            mate_ticks: 0,
            hurt_ticks: 0,
            panic_ticks: 0,
            panic_dir: [1.0, 0.0],
            dying_ticks: None,
            wander_target: None,
            idle_ticks: 0,
            ambient_ticks: 100,
            moved: false,
            meta_dirty: false,
        };
        // Official 26.3 capture for adult cow: 09 03 41 20 00 00 ff
        let adult_pkt = cow_metadata_packet(&adult);
        assert_eq!(
            &adult_pkt.body[1..],
            &[0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0xff]
        );

        // Official 26.3 capture for baby cow: 09 03 41 20 00 00 10 08 01 ff
        adult.age = BABY_AGE_TICKS;
        let baby_pkt = cow_metadata_packet(&adult);
        assert_eq!(
            &baby_pkt.body[1..],
            &[0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0x10, 0x08, 0x01, 0xff]
        );

        // Official 26.3 capture on death: 06 14 07 09 03 00 00 00 00 ff
        adult.age = 0;
        adult.health = 0.0;
        adult.dying_ticks = Some(20);
        let dead_pkt = cow_metadata_packet(&adult);
        assert_eq!(
            &dead_pkt.body[1..],
            &[0x06, 0x14, 0x07, 0x09, 0x03, 0x00, 0x00, 0x00, 0x00, 0xff]
        );
    }

    #[test]
    fn decode_interact_and_attack_match_26_3_wire_format() {
        let mut buf = Vec::new();
        put_varint(42, &mut buf);
        put_varint(1, &mut buf); // offhand
        buf.push(0x00); // zero LpVec3
        buf.push(0x00); // secondary = false
        let parsed = decode_interact(&buf).expect("interact");
        assert_eq!(parsed.entity_id, 42);
        assert_eq!(parsed.hand, 1);
        assert_eq!(parsed.location, [0.0, 0.0, 0.0]);
        assert!(!parsed.using_secondary);

        let mut atk = Vec::new();
        put_varint(99, &mut atk);
        assert_eq!(decode_attack(&atk), Some(99));

        // Verify 26.3 Entity Position Sync layout matches real client:
        // eid:VarInt + path:VarInt(0) + xyz(24) + yaw(4) + pitch(4) + on_ground(1) = 35 bytes.
        let cow = Cow {
            entity_id: 7,
            uuid: [0; 16],
            position: [1.5, 64.0, -2.5],
            velocity: [0.1, 0.2, 0.3],
            yaw: 90.0,
            pitch: 0.0,
            on_ground: true,
            health: COW_MAX_HEALTH,
            age: 0,
            in_love_ticks: 0,
            breed_cooldown: 0,
            mate_ticks: 0,
            hurt_ticks: 0,
            panic_ticks: 0,
            panic_dir: [1.0, 0.0],
            dying_ticks: None,
            wander_target: None,
            idle_ticks: 0,
            ambient_ticks: 100,
            moved: true,
            meta_dirty: false,
        };
        let [pos_pkt, head_pkt] = cow_movement_packets(&cow);
        assert_eq!(pos_pkt.body.len(), 1 + 1 + 24 + 4 + 4 + 1);
        assert_eq!(pos_pkt.body[0], 7);
        assert_eq!(pos_pkt.body[1], 0); // PATH_LINEAR
        assert_eq!(head_pkt.body.len(), 2);
    }
}
