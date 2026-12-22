//! Unit tests for `protocol::movement`.
//!
//! Why: "not a number" and huge positions must never reach the world.

use super::*;
use crate::java_wire::put_varint;

/// The body of a movement packet: coordinates, angles, flags.
fn body(coordinates: &[f64], angles: &[f32], flags: u8) -> Vec<u8> {
    let mut out: Vec<u8> = coordinates.iter().flat_map(|c| c.to_be_bytes()).collect();
    out.extend(angles.iter().flat_map(|a| a.to_be_bytes()));
    out.push(flags);
    out
}

/// The body of a teleport confirmation without the position.
fn teleport(id: u32) -> Vec<u8> {
    let mut out = Vec::new();
    put_varint(id, &mut out);
    out
}

#[test]
fn test_varint_roundtrip() {
    for val in [
        0,
        1,
        127,
        128,
        255,
        256,
        16383,
        16384,
        2097151,
        -1,
        -2147483648,
        2147483647,
    ] {
        let mut buf = Vec::new();
        put_varint(val as u32, &mut buf);
        let (decoded, bytes) = read_varint(&buf).unwrap();
        assert_eq!(decoded, val);
        assert_eq!(bytes, buf.len());
    }

    // Non-canonical VarInt rejection (e.g. 0 encoded with continuation bit: [0x80, 0x00])
    assert_eq!(
        read_varint(&[0x80, 0x00]),
        Err(MovementError::MalformedVarInt)
    );

    // VarInt overflow (> 5 bytes)
    assert_eq!(
        read_varint(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]),
        Err(MovementError::MalformedVarInt)
    );
}

#[test]
fn test_varint_rejects_non_canonical_nonzero() {
    assert_eq!(
        read_varint(&[0x81, 0x00]),
        Err(MovementError::MalformedVarInt)
    );
}

#[test]
fn test_decode_move_player_pos_valid_and_malformed() {
    // Valid packet
    let encoded = body(&[12.5, 64.0, -100.25], &[], 1);
    assert_eq!(encoded.len(), 25);
    let decoded = MovePlayerPos::decode(&encoded).unwrap();
    assert_eq!((decoded.x, decoded.y, decoded.z), (12.5, 64.0, -100.25));
    assert!(decoded.on_ground);
    assert!(!decoded.horizontal_collision);

    // Valid with horizontal collision flag = 3
    let mut data = encoded.clone();
    data[24] = 3;
    let decoded = MovePlayerPos::decode(&data).unwrap();
    assert!(decoded.on_ground);
    assert!(decoded.horizontal_collision);

    // Reject NaN coordinates
    let mut nan_x = encoded.clone();
    nan_x[0..8].copy_from_slice(&f64::NAN.to_be_bytes());
    assert_eq!(
        MovePlayerPos::decode(&nan_x),
        Err(MovementError::NonFiniteCoordinate)
    );

    let mut nan_y = encoded.clone();
    nan_y[8..16].copy_from_slice(&f64::NAN.to_be_bytes());
    assert_eq!(
        MovePlayerPos::decode(&nan_y),
        Err(MovementError::NonFiniteCoordinate)
    );

    let mut nan_z = encoded.clone();
    nan_z[16..24].copy_from_slice(&f64::NAN.to_be_bytes());
    assert_eq!(
        MovePlayerPos::decode(&nan_z),
        Err(MovementError::NonFiniteCoordinate)
    );

    // Reject Infinity coordinates
    let mut inf_x = encoded.clone();
    inf_x[0..8].copy_from_slice(&f64::INFINITY.to_be_bytes());
    assert_eq!(
        MovePlayerPos::decode(&inf_x),
        Err(MovementError::NonFiniteCoordinate)
    );

    let mut neg_inf_y = encoded.clone();
    neg_inf_y[8..16].copy_from_slice(&f64::NEG_INFINITY.to_be_bytes());
    assert_eq!(
        MovePlayerPos::decode(&neg_inf_y),
        Err(MovementError::NonFiniteCoordinate)
    );

    // Reject invalid length
    assert!(matches!(
        MovePlayerPos::decode(&encoded[0..24]),
        Err(MovementError::InvalidPacketLength {
            expected: 25,
            received: 24
        })
    ));

    // Reject invalid flag bits (> 3)
    let mut invalid_flag = encoded.clone();
    invalid_flag[24] = 4;
    assert_eq!(
        MovePlayerPos::decode(&invalid_flag),
        Err(MovementError::InvalidFlags(4))
    );
    invalid_flag[24] = 255;
    assert_eq!(
        MovePlayerPos::decode(&invalid_flag),
        Err(MovementError::InvalidFlags(255))
    );
}

#[test]
fn test_decode_move_player_pos_rot_valid_normalization_and_malformed() {
    // Valid packet with yaw=450.0 (normalizes to 90.0) and pitch=120.0 (clamps to 90.0)
    let encoded = body(&[0.0, 64.0, 0.0], &[450.0, 120.0], 0);
    assert_eq!(encoded.len(), 33);
    let decoded = MovePlayerPosRot::decode(&encoded).unwrap();
    assert_eq!(decoded.x, 0.0);
    assert_eq!(decoded.y, 64.0);
    assert_eq!(decoded.z, 0.0);
    assert!((decoded.yaw - 90.0).abs() < 1e-4);
    assert_eq!(decoded.pitch, 90.0);
    assert!(!decoded.on_ground);

    // Negative pitch clamped to -90.0
    let negative = body(&[0.0, 64.0, 0.0], &[-190.0, -120.0], 1);
    let decoded_neg = MovePlayerPosRot::decode(&negative).unwrap();
    assert!((decoded_neg.yaw - 170.0).abs() < 1e-4);
    assert_eq!(decoded_neg.pitch, -90.0);
    assert!(decoded_neg.on_ground);

    // Reject NaN coordinates and rotation
    let mut nan_buf = encoded.clone();
    nan_buf[0..8].copy_from_slice(&f64::NAN.to_be_bytes());
    assert_eq!(
        MovePlayerPosRot::decode(&nan_buf),
        Err(MovementError::NonFiniteCoordinate)
    );

    let mut nan_rot = encoded.clone();
    nan_rot[24..28].copy_from_slice(&f32::NAN.to_be_bytes());
    assert_eq!(
        MovePlayerPosRot::decode(&nan_rot),
        Err(MovementError::NonFiniteRotation)
    );

    let mut inf_rot = encoded.clone();
    inf_rot[28..32].copy_from_slice(&f32::INFINITY.to_be_bytes());
    assert_eq!(
        MovePlayerPosRot::decode(&inf_rot),
        Err(MovementError::NonFiniteRotation)
    );

    // Reject invalid packet length
    assert!(matches!(
        MovePlayerPosRot::decode(&encoded[0..32]),
        Err(MovementError::InvalidPacketLength {
            expected: 33,
            received: 32
        })
    ));

    // Reject invalid flag byte
    let mut invalid_flag = encoded.clone();
    invalid_flag[32] = 5;
    assert_eq!(
        MovePlayerPosRot::decode(&invalid_flag),
        Err(MovementError::InvalidFlags(5))
    );
}

#[test]
fn test_decode_move_player_rot_valid_and_malformed() {
    let encoded = body(&[], &[180.0, -45.0], 1);
    assert_eq!(encoded.len(), 9);
    let decoded = MovePlayerRot::decode(&encoded).unwrap();
    assert_eq!(decoded.yaw, -180.0);
    assert_eq!(decoded.pitch, -45.0);
    assert!(decoded.on_ground);

    // Reject NaN / Inf
    let mut nan_yaw = encoded.clone();
    nan_yaw[0..4].copy_from_slice(&f32::NAN.to_be_bytes());
    assert_eq!(
        MovePlayerRot::decode(&nan_yaw),
        Err(MovementError::NonFiniteRotation)
    );

    let mut inf_pitch = encoded.clone();
    inf_pitch[4..8].copy_from_slice(&f32::NEG_INFINITY.to_be_bytes());
    assert_eq!(
        MovePlayerRot::decode(&inf_pitch),
        Err(MovementError::NonFiniteRotation)
    );

    // Reject invalid length
    assert!(matches!(
        MovePlayerRot::decode(&encoded[0..8]),
        Err(MovementError::InvalidPacketLength {
            expected: 9,
            received: 8
        })
    ));

    // Reject invalid flags
    let mut inv_flag = encoded.clone();
    inv_flag[8] = 8;
    assert_eq!(
        MovePlayerRot::decode(&inv_flag),
        Err(MovementError::InvalidFlags(8))
    );
}

#[test]
fn test_decode_move_player_status_valid_and_malformed() {
    for flag in [0, 1, 2, 3] {
        let decoded = MovePlayerStatus::decode(&[flag]).unwrap();
        assert_eq!(decoded.on_ground, (flag & 0x01) != 0);
        assert_eq!(decoded.horizontal_collision, (flag & 0x02) != 0);
    }

    // Reject length != 1
    assert!(matches!(
        MovePlayerStatus::decode(&[]),
        Err(MovementError::InvalidPacketLength {
            expected: 1,
            received: 0
        })
    ));
    assert!(matches!(
        MovePlayerStatus::decode(&[0, 1]),
        Err(MovementError::InvalidPacketLength {
            expected: 1,
            received: 2
        })
    ));

    // Reject invalid flags
    assert_eq!(
        MovePlayerStatus::decode(&[4]),
        Err(MovementError::InvalidFlags(4))
    );
    assert_eq!(
        MovePlayerStatus::decode(&[255]),
        Err(MovementError::InvalidFlags(255))
    );
}

#[test]
fn test_decode_accept_teleportation_valid_and_malformed() {
    let encoded = teleport(42);
    let decoded = AcceptTeleportation::decode(&encoded).unwrap();
    assert_eq!(decoded.teleport_id, 42);

    // Large VarInt ID
    let decoded_large = AcceptTeleportation::decode(&teleport(1048576)).unwrap();
    assert_eq!(decoded_large.teleport_id, 1048576);

    // Reject trailing unparsed bytes
    let mut trailing = encoded.clone();
    trailing.push(0x00);
    assert_eq!(
        AcceptTeleportation::decode(&trailing),
        Err(MovementError::TrailingData)
    );
}

#[test]
fn each_packet_id_leads_to_its_own_reader() {
    use ServerboundMovementPacket as Packet;
    let decode = |id, body: &[u8]| decode_serverbound_movement_packet(id, body);

    let pos = body(&[10.0, 64.0, 20.0], &[], 1);
    let read = decode(PACKET_ID_MOVE_PLAYER_POS, &pos);
    assert!(matches!(read, Ok(Packet::Pos(moved)) if moved.z == 20.0));

    let pos_rot = body(&[1.0, 2.0, 3.0], &[15.0, 0.0], 0);
    let read = decode(PACKET_ID_MOVE_PLAYER_POS_ROT, &pos_rot);
    assert!(matches!(read, Ok(Packet::PosRot(moved)) if moved.z == 3.0 && moved.yaw == 15.0));

    let rot = body(&[], &[45.0, 30.0], 1);
    let read = decode(PACKET_ID_MOVE_PLAYER_ROT, &rot);
    assert!(matches!(read, Ok(Packet::Rot(moved)) if moved.pitch == 30.0));

    let read = decode(PACKET_ID_MOVE_PLAYER_STATUS, &[1]);
    assert!(matches!(read, Ok(Packet::Status(moved)) if moved.on_ground));

    let read = decode(PACKET_ID_ACCEPT_TELEPORTATION, &teleport(5));
    assert!(matches!(read, Ok(Packet::AcceptTeleport(answer)) if answer.teleport_id == 5));

    assert_eq!(decode(0xFF, &[]), Err(MovementError::UnknownPacketId(0xFF)));
}
