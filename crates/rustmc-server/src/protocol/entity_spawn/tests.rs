//! Unit tests for `protocol::entity_spawn`.
//!
//! Why: a wrong value makes entities invisible or disconnects the client.

use super::*;

#[test]
fn test_angle_quantization_and_wrapping() {
    assert_eq!(angle_to_byte(0.0), 0);
    assert_eq!(angle_to_byte(90.0), 64);
    assert_eq!(angle_to_byte(180.0), 128);
    assert_eq!(angle_to_byte(270.0), 192);
    assert_eq!(angle_to_byte(360.0), 0);

    // Negative angles
    assert_eq!(angle_to_byte(-90.0), 192);
    assert_eq!(angle_to_byte(-180.0), 128);
    assert_eq!(angle_to_byte(-270.0), 64);
    assert_eq!(angle_to_byte(-360.0), 0);

    // Small negative fraction
    assert_eq!(angle_to_byte(-0.5), 255);

    // Round-trip test within 1 byte precision (360.0 / 256.0 = 1.40625 deg)
    for byte in 0..=255u8 {
        assert_eq!(angle_to_byte(f64::from(byte) * 360.0 / 256.0), byte);
    }
}

// Wire fixtures below are written by hand from the protocol tables, not
// produced by this module's encoders.

fn spawn_fixture() -> Vec<u8> {
    let mut bytes = vec![0x2A]; // Entity ID 42.
    bytes.extend([0x12; 16]); // UUID.
    bytes.push(0x64); // Type 100.
    bytes.extend([0x40, 0x24, 0, 0, 0, 0, 0, 0]); // X 10.0.
    bytes.extend([0x40, 0x50, 0, 0, 0, 0, 0, 0]); // Y 64.0.
    bytes.extend([0xC0, 0x24, 0, 0, 0, 0, 0, 0]); // Z -10.0.
    bytes.push(0x00); // Zero LpVec3 velocity comes before the angles.
    bytes.extend([0x40, 0x80, 0xC0]); // Pitch, yaw, head yaw.
    bytes.push(0x07); // Data comes last.
    bytes
}

#[test]
fn spawn_entity_has_the_documented_layout() {
    let packet = SpawnEntityPacket::new(EntitySpawnFields {
        entity_id: 42,
        uuid: [0x12; 16],
        entity_type: 100,
        position: [10.0, 64.0, -10.0],
        pitch: 0x40,
        yaw: 0x80,
        head_yaw: 0xC0,
        data: 7,
    })
    .expect("valid coords");

    let fixture = spawn_fixture();
    let mut payload = Vec::new();
    packet.encode_payload(&mut payload);
    assert_eq!(payload, fixture);

    assert!(
        SpawnEntityPacket::new(EntitySpawnFields {
            entity_id: 1,
            uuid: [0; 16],
            entity_type: 1,
            position: [f64::NAN, 0.0, 0.0],
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        })
        .is_err()
    );

    // The velocity stands between the position and the angles.
    let velocity = [0.0, 1.0, 0.0];
    let mut moving = Vec::new();
    packet.with_velocity(velocity).encode_payload(&mut moving);
    let mut packed = Vec::new();
    velocity::put_velocity(velocity, &mut packed);
    let before = fixture.len() - 5; // One byte at rest, three angles, data.
    assert_eq!(moving[..before], fixture[..before]);
    assert_eq!(moving[before..before + packed.len()], packed);
    assert_eq!(moving[before + packed.len()..], fixture[before + 1..]);
}

#[test]
fn remove_entities_lists_how_many_and_which() {
    // Three IDs: 1, 300 and -1.
    let payload = [0x03, 0x01, 0xAC, 0x02, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F];
    let packet = RemoveEntitiesPacket {
        entity_ids: vec![1, 300, -1],
    };
    let mut encoded = Vec::new();
    packet.encode_payload(&mut encoded);
    assert_eq!(encoded, payload);
}

#[test]
fn test_varint_rejects_non_canonical_nonzero() {
    assert_eq!(
        read_varint(&[0x81, 0x00]),
        Err(EntityProtocolError::MalformedVarInt)
    );
}
