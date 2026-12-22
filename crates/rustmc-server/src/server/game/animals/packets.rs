//! Protocol packet codecs for passive animals (cow, pig, sheep, chicken):
//! `Add Entity`, `Set Entity Data`, `Entity Position Sync`, `Rotate Head`,
//! `Remove Entities`, `serverbound::INTERACT`, and `serverbound::ATTACK`.
//!
//! Why: keeping wire codecs separate from animal AI and physics keeps both
//! files focused and easy to test against captured Official 26.3 packets.
//! Done: spawn, adult/baby/dying/sheep-wool metadata, position sync, head
//! rotation, removal, and 26.3 interact/attack decoders with unit tests.
//! TODO: delta-move packet compaction (`move_entity_pos_rot`).
//!
//! Sources: Official Java 26.3 packet captures (`docs/PROVENANCE.md`).

use super::{Animal, AnimalKind};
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
/// Sheep wool flags byte (`(sheared << 4) | (color & 0x0F)`), verified index 18 (`0x12`).
const META_SHEEP_WOOL: u8 = 18;
const META_TYPE_BYTE: u32 = 0;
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

/// Exact Official 26.3 `Set Entity Data` payload for a passive animal:
/// - Dying pose (index 6, serializer 20 = 7) when dead
/// - Health (index 9, serializer 3 = f32)
/// - `is_baby` (index 16, serializer 8 = bool) when baby or changed
/// - Sheep wool byte (index 18, serializer 0 = `(sheared << 4) | color`)
pub(super) fn animal_metadata_packet(animal: &Animal) -> Packet {
    let mut body = Vec::new();
    put_varint(animal.entity_id as u32, &mut body);
    if animal.dying_ticks.is_some() {
        body.push(META_POSE);
        put_varint(META_TYPE_POSE, &mut body);
        put_varint(pose::DYING as u32, &mut body);
    }
    animal.exposure.put_entries(&animal.shown, &mut body);
    body.push(META_HEALTH);
    put_varint(META_TYPE_FLOAT, &mut body);
    body.extend(animal.health.to_be_bytes());
    if animal.is_baby() {
        body.push(META_IS_BABY);
        put_varint(META_TYPE_BOOLEAN, &mut body);
        body.push(1);
    } else if animal.grew_up {
        body.push(META_IS_BABY);
        put_varint(META_TYPE_BOOLEAN, &mut body);
        body.push(0);
    }
    if animal.kind == AnimalKind::Sheep {
        let wool_byte = (u8::from(animal.sheared) << 4) | (animal.wool_color & 0x0F);
        if wool_byte != 0 || animal.meta_dirty {
            body.push(META_SHEEP_WOOL);
            put_varint(META_TYPE_BYTE, &mut body);
            body.push(wool_byte);
        }
    }
    body.push(METADATA_TERMINATOR);
    Packet {
        id: clientbound::SET_ENTITY_DATA,
        body,
    }
}

pub(super) fn animal_spawn_packets(animal: &Animal, entity_type: i32) -> Option<[Packet; 2]> {
    let yaw = angle_to_byte(f64::from(animal.yaw));
    let pitch = angle_to_byte(f64::from(animal.pitch));
    let spawn = SpawnEntityPacket::new(EntitySpawnFields {
        entity_id: animal.entity_id,
        uuid: animal.uuid,
        entity_type,
        position: animal.position,
        pitch,
        yaw,
        head_yaw: yaw,
        data: 0,
    })
    .ok()?
    .with_velocity(animal.velocity);
    let mut spawn_body = Vec::new();
    spawn.encode_payload(&mut spawn_body);
    Some([
        Packet {
            id: clientbound::ADD_ENTITY,
            body: spawn_body,
        },
        animal_metadata_packet(animal),
    ])
}

pub(super) fn animal_movement_packets(animal: &Animal) -> [Packet; 2] {
    let mut pos_body = Vec::with_capacity(40);
    put_varint(animal.entity_id as u32, &mut pos_body);
    put_varint(PATH_LINEAR, &mut pos_body);
    for coord in animal.position {
        pos_body.extend(coord.to_be_bytes());
    }
    pos_body.extend(animal.yaw.to_be_bytes());
    pos_body.extend(animal.pitch.to_be_bytes());
    pos_body.push(u8::from(animal.on_ground));

    let mut head_body = Vec::new();
    put_varint(animal.entity_id as u32, &mut head_body);
    head_body.push(angle_to_byte(f64::from(animal.yaw)));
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
    use crate::server::game::animals::BABY_AGE_TICKS;

    #[test]
    fn animal_metadata_bytes_match_official_26_3_captures() {
        // Adult cow & pig (10.0 HP): 09 03 41 20 00 00 ff
        let mut cow = Animal::new_for_test(AnimalKind::Cow, 1, [0.0; 3], 0, 0, false);
        assert_eq!(
            &animal_metadata_packet(&cow).body[1..],
            &[0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0xff]
        );
        // Baby cow (10.0 HP, is_baby=true): 09 03 41 20 00 00 10 08 01 ff
        cow.age = BABY_AGE_TICKS;
        assert_eq!(
            &animal_metadata_packet(&cow).body[1..],
            &[0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0x10, 0x08, 0x01, 0xff]
        );
        // Dying cow: 06 14 07 09 03 00 00 00 00 ff
        cow.age = 0;
        cow.health = 0.0;
        cow.dying_ticks = Some(20);
        assert_eq!(
            &animal_metadata_packet(&cow).body[1..],
            &[0x06, 0x14, 0x07, 0x09, 0x03, 0x00, 0x00, 0x00, 0x00, 0xff]
        );

        // Sheep white (8.0 HP): 09 03 41 00 00 00 ff
        let sheep_white = Animal::new_for_test(AnimalKind::Sheep, 2, [0.0; 3], 0, 0, false);
        assert_eq!(
            &animal_metadata_packet(&sheep_white).body[1..],
            &[0x09, 0x03, 0x41, 0x00, 0x00, 0x00, 0xff]
        );
        // Sheep red unsheared (Color 14 = 0x0e): 09 03 41 00 00 00 12 00 0e ff
        let sheep_red = Animal::new_for_test(AnimalKind::Sheep, 3, [0.0; 3], 0, 14, false);
        assert_eq!(
            &animal_metadata_packet(&sheep_red).body[1..],
            &[0x09, 0x03, 0x41, 0x00, 0x00, 0x00, 0x12, 0x00, 0x0e, 0xff]
        );
        // Sheep red sheared (0x10 | 0x0e = 0x1e): 09 03 41 00 00 00 12 00 1e ff
        let sheep_sheared = Animal::new_for_test(AnimalKind::Sheep, 4, [0.0; 3], 0, 14, true);
        assert_eq!(
            &animal_metadata_packet(&sheep_sheared).body[1..],
            &[0x09, 0x03, 0x41, 0x00, 0x00, 0x00, 0x12, 0x00, 0x1e, 0xff]
        );
        // Chicken adult (4.0 HP): 09 03 40 80 00 00 ff
        let chicken = Animal::new_for_test(AnimalKind::Chicken, 5, [0.0; 3], 0, 0, false);
        assert_eq!(
            &animal_metadata_packet(&chicken).body[1..],
            &[0x09, 0x03, 0x40, 0x80, 0x00, 0x00, 0xff]
        );
    }

    #[test]
    fn decode_interact_and_attack_and_position_sync_match_26_3() {
        let mut buf = Vec::new();
        put_varint(42, &mut buf);
        put_varint(1, &mut buf);
        buf.push(0x00);
        buf.push(0x00);
        let parsed = decode_interact(&buf).expect("interact");
        assert_eq!(parsed.entity_id, 42);
        assert_eq!(parsed.hand, 1);

        let mut atk = Vec::new();
        put_varint(99, &mut atk);
        assert_eq!(decode_attack(&atk), Some(99));

        let pig = Animal::new_for_test(AnimalKind::Pig, 7, [1.5, 64.0, -2.5], 0, 0, false);
        let [pos_pkt, head_pkt] = animal_movement_packets(&pig);
        assert_eq!(pos_pkt.body.len(), 35);
        assert_eq!(pos_pkt.body[0], 7);
        assert_eq!(pos_pkt.body[1], 0);
        assert_eq!(head_pkt.body.len(), 2);
    }
}
