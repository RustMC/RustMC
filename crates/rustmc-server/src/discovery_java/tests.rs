//! Unit tests for the block action packets in `discovery_java::actions`.
//!
//! Why: a wrong bit in a position would change another block than the player
//! meant.

use super::actions::*;
use super::*;

#[test]
fn test_unpack_and_pack_block_pos() {
    let test_coords = [
        (0, 0, 0),
        (1, 2, 3),
        (-1, -2, -3),
        (10, 20, 30),
        (-10, -20, -30),
        (12345, -64, -98765),
        (-30_000_000, -64, -30_000_000),
        (30_000_000, 319, 30_000_000),
        (33_554_431, 2047, 33_554_431),
        (-33_554_432, -2048, -33_554_432),
        (1, -1, 1),
        (-1, 1, -1),
    ];
    for (x, y, z) in test_coords {
        let packed = pack_block_pos(x, y, z);
        let unpacked = unpack_block_pos(packed);
        assert_eq!((x, y, z), unpacked, "round trip failed for ({x}, {y}, {z})");
    }
}

#[test]
fn test_player_action_decoding_positive_and_negative_coords() {
    // Positive coordinates
    let action_pos = PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos: (1234, 100, 5678),
        face: 1, // Up
        sequence: 42,
    };
    let encoded = encode_player_action(&action_pos);
    let decoded = decode_player_action(&encoded).expect("valid positive coords player action");
    assert_eq!(decoded, action_pos);

    // Negative coordinates
    let action_neg = PlayerAction {
        status: PlayerActionStatus::FinishedDigging,
        pos: (-500, -64, -1200),
        face: 2, // North
        sequence: 99,
    };
    let encoded_neg = encode_player_action(&action_neg);
    let decoded_neg =
        decode_player_action(&encoded_neg).expect("valid negative coords player action");
    assert_eq!(decoded_neg, action_neg);

    // Test all status variants (0..=6)
    let statuses = [
        PlayerActionStatus::StartedDigging,
        PlayerActionStatus::CancelledDigging,
        PlayerActionStatus::FinishedDigging,
        PlayerActionStatus::DropItemStack,
        PlayerActionStatus::DropItem,
        PlayerActionStatus::ShootArrowOrFinishEating,
        PlayerActionStatus::SwapItemInHand,
    ];
    for (i, status) in statuses.into_iter().enumerate() {
        let action = PlayerAction {
            status,
            pos: (i as i32 * 10, (i as i32 * 10) - 20, -(i as i32 * 10)),
            face: (i % 6) as u8,
            sequence: i as u32 + 1,
        };
        let enc = encode_player_action(&action);
        let dec = decode_player_action(&enc).expect("status variant decode");
        assert_eq!(dec, action);
    }

    // Test all faces 0..=5
    for face in 0..=5 {
        let action = PlayerAction {
            status: PlayerActionStatus::StartedDigging,
            pos: (0, 0, 0),
            face,
            sequence: 1,
        };
        let enc = encode_player_action(&action);
        let dec = decode_player_action(&enc).expect("face variant decode");
        assert_eq!(dec.face, face);
    }
}

#[test]
fn test_use_item_on_decoding_cursor_and_faces() {
    // Positive & negative coords with main hand
    let use_item = UseItemOn {
        hand: 0,
        pos: (42, 64, -84),
        face: 1, // Up
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.25,
        inside_block: false,
        world_border_hit: false,
        sequence: 10,
    };
    let encoded = encode_use_item_on(&use_item);
    let decoded = decode_use_item_on(&encoded).expect("valid use_item_on");
    assert_eq!(decoded, use_item);
    assert_eq!(
        (decoded.cursor_x, decoded.cursor_y, decoded.cursor_z),
        (0.5, 1.0, 0.25)
    );

    // Off-hand with negative coords and inside_block = true
    let use_item_off = UseItemOn {
        hand: 1,
        pos: (-100, -50, 200),
        face: 4, // West
        cursor_x: 0.0,
        cursor_y: 0.0,
        cursor_z: 0.0,
        inside_block: true,
        world_border_hit: false,
        sequence: 100,
    };
    let encoded_off = encode_use_item_on(&use_item_off);
    let decoded_off = decode_use_item_on(&encoded_off).expect("valid off-hand use_item_on");
    assert_eq!(decoded_off, use_item_off);

    // Edge cursor coordinates (1.0, 1.0, 1.0)
    let use_edge = UseItemOn {
        hand: 0,
        pos: (0, 0, 0),
        face: 5,
        cursor_x: 1.0,
        cursor_y: 1.0,
        cursor_z: 1.0,
        inside_block: false,
        world_border_hit: false,
        sequence: 55,
    };
    let enc_edge = encode_use_item_on(&use_edge);
    let dec_edge = decode_use_item_on(&enc_edge).expect("edge cursor use_item_on");
    assert_eq!(dec_edge, use_edge);

    // All faces 0..=5
    for face in 0..=5 {
        let action = UseItemOn {
            hand: 0,
            pos: (0, 0, 0),
            face,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 1,
        };
        let enc = encode_use_item_on(&action);
        let dec = decode_use_item_on(&enc).expect("face decode");
        assert_eq!(dec.face, face);
    }

    // Test with world_border_hit: u8 representation
    let mut with_border = Vec::new();
    put_varint(0, &mut with_border); // hand
    let packed = pack_block_pos(10, 20, 30);
    with_border.extend_from_slice(&packed.to_be_bytes());
    put_varint(3, &mut with_border); // face: South
    with_border.extend_from_slice(&0.25f32.to_be_bytes());
    with_border.extend_from_slice(&0.5f32.to_be_bytes());
    with_border.extend_from_slice(&0.75f32.to_be_bytes());
    with_border.push(0); // inside_block
    with_border.push(1); // world_border_hit
    put_varint(77, &mut with_border); // sequence
    let dec_border = decode_use_item_on(&with_border).expect("use_item_on with world_border_hit");
    assert_eq!(dec_border.hand, 0);
    assert_eq!(dec_border.pos, (10, 20, 30));
    assert_eq!(dec_border.face, 3);
    assert_eq!(dec_border.cursor_x, 0.25);
    assert_eq!(dec_border.cursor_y, 0.5);
    assert_eq!(dec_border.cursor_z, 0.75);
    assert!(!dec_border.inside_block);
    assert!(dec_border.world_border_hit);
    assert_eq!(dec_border.sequence, 77);
}

#[test]
fn test_malformed_packet_rejection() {
    // --- PlayerAction malformed tests ---
    // 1. Truncated bytes
    assert_eq!(decode_player_action(&[]), Err(Error::Malformed));
    assert_eq!(decode_player_action(&[0]), Err(Error::Malformed)); // Status only, missing pos
    let mut partial = vec![0];
    partial.extend_from_slice(&[0; 4]); // Only 4 bytes of pos
    assert_eq!(decode_player_action(&partial), Err(Error::Malformed));
    let mut missing_face = vec![0];
    missing_face.extend_from_slice(&0i64.to_be_bytes());
    assert_eq!(decode_player_action(&missing_face), Err(Error::Malformed));
    let mut missing_seq = missing_face.clone();
    missing_seq.push(1); // Face present, missing sequence
    assert_eq!(decode_player_action(&missing_seq), Err(Error::Malformed));
    let mut truncated_varint = missing_seq.clone();
    truncated_varint.push(0x80); // Incomplete varint
    assert_eq!(
        decode_player_action(&truncated_varint),
        Err(Error::Malformed)
    );

    // 2. Invalid face > 5
    let mut bad_face = missing_face.clone();
    bad_face.push(6); // Invalid face
    put_varint(1, &mut bad_face);
    assert_eq!(decode_player_action(&bad_face), Err(Error::Malformed));
    bad_face[9] = 255;
    assert_eq!(decode_player_action(&bad_face), Err(Error::Malformed));

    // 3. Invalid status
    let mut bad_status = Vec::new();
    put_varint(9, &mut bad_status); // only 0..=8 exist
    bad_status.extend_from_slice(&0i64.to_be_bytes());
    bad_status.push(0);
    put_varint(1, &mut bad_status);
    assert_eq!(decode_player_action(&bad_status), Err(Error::Malformed));
    let mut bad_status2 = Vec::new();
    put_varint(100, &mut bad_status2);
    bad_status2.extend_from_slice(&0i64.to_be_bytes());
    bad_status2.push(0);
    put_varint(1, &mut bad_status2);
    assert_eq!(decode_player_action(&bad_status2), Err(Error::Malformed));

    // 4. Invalid coordinate range
    for (bx, by, bz) in [
        (0, -65, 0),
        (0, 320, 0),
        (30_000_001, 0, 0),
        (-30_000_001, 0, 0),
        (0, 0, 30_000_001),
        (0, 0, -30_000_001),
    ] {
        let mut bad_coord = vec![0];
        let packed = pack_block_pos(bx, by, bz);
        bad_coord.extend_from_slice(&packed.to_be_bytes());
        bad_coord.push(0);
        put_varint(1, &mut bad_coord);
        assert_eq!(
            decode_player_action(&bad_coord),
            Err(Error::Malformed),
            "coord ({bx}, {by}, {bz}) should be rejected"
        );
    }

    // 5. Surplus / trailing bytes
    let mut surplus = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos: (0, 0, 0),
        face: 0,
        sequence: 1,
    });
    surplus.push(0xff);
    assert_eq!(decode_player_action(&surplus), Err(Error::Malformed));

    // --- UseItemOn malformed tests ---
    // 1. Truncated bytes
    assert_eq!(decode_use_item_on(&[]), Err(Error::Malformed));
    assert_eq!(decode_use_item_on(&[0]), Err(Error::Malformed)); // Hand only
    let mut u_partial = vec![0];
    u_partial.extend_from_slice(&[0; 4]); // Partial pos
    assert_eq!(decode_use_item_on(&u_partial), Err(Error::Malformed));
    let mut u_missing_face = vec![0];
    u_missing_face.extend_from_slice(&0i64.to_be_bytes());
    assert_eq!(decode_use_item_on(&u_missing_face), Err(Error::Malformed));
    let mut u_missing_cursor = u_missing_face.clone();
    put_varint(1, &mut u_missing_cursor); // Face present
    assert_eq!(decode_use_item_on(&u_missing_cursor), Err(Error::Malformed));
    u_missing_cursor.extend_from_slice(&0.5f32.to_be_bytes()); // Only 4 bytes cursor
    assert_eq!(decode_use_item_on(&u_missing_cursor), Err(Error::Malformed));
    let mut u_missing_inside = u_missing_face.clone();
    put_varint(1, &mut u_missing_inside);
    u_missing_inside.extend_from_slice(&0.5f32.to_be_bytes());
    u_missing_inside.extend_from_slice(&0.5f32.to_be_bytes());
    u_missing_inside.extend_from_slice(&0.5f32.to_be_bytes());
    assert_eq!(decode_use_item_on(&u_missing_inside), Err(Error::Malformed));
    let mut u_missing_seq = u_missing_inside.clone();
    u_missing_seq.push(0); // inside_block present, missing sequence
    assert_eq!(decode_use_item_on(&u_missing_seq), Err(Error::Malformed));

    // 2. Invalid hand > 1
    let mut bad_hand = Vec::new();
    put_varint(2, &mut bad_hand);
    bad_hand.extend_from_slice(&0i64.to_be_bytes());
    put_varint(1, &mut bad_hand);
    bad_hand.extend_from_slice(&0.5f32.to_be_bytes());
    bad_hand.extend_from_slice(&0.5f32.to_be_bytes());
    bad_hand.extend_from_slice(&0.5f32.to_be_bytes());
    bad_hand.push(0);
    put_varint(1, &mut bad_hand);
    assert_eq!(decode_use_item_on(&bad_hand), Err(Error::Malformed));

    // 3. Invalid face > 5
    let mut u_bad_face = Vec::new();
    put_varint(0, &mut u_bad_face);
    u_bad_face.extend_from_slice(&0i64.to_be_bytes());
    put_varint(6, &mut u_bad_face); // Face 6 is invalid
    u_bad_face.extend_from_slice(&0.5f32.to_be_bytes());
    u_bad_face.extend_from_slice(&0.5f32.to_be_bytes());
    u_bad_face.extend_from_slice(&0.5f32.to_be_bytes());
    u_bad_face.push(0);
    put_varint(1, &mut u_bad_face);
    assert_eq!(decode_use_item_on(&u_bad_face), Err(Error::Malformed));

    // 4. NaN, infinity, and out-of-range cursor floats
    // A click far from the block, or at no place at all, is ignored later and
    // is no reason to disconnect.
    let click = |x: f32, y: f32, z: f32| {
        let mut body = vec![0];
        body.extend_from_slice(&0i64.to_be_bytes());
        body.push(0);
        for at in [x, y, z] {
            body.extend_from_slice(&at.to_be_bytes());
        }
        body.extend_from_slice(&[0, 0, 1]);
        decode_use_item_on(&body)
            .expect("any place decodes")
            .is_near_block()
    };
    for near in [0.0, -2.2e-16, -0.25, -0.5, 1.0, 1.000_000_1, 1.5] {
        assert!(click(near, 0.5, 0.5), "x {near}");
        assert!(click(0.5, near, 0.5), "y {near}");
        assert!(click(0.5, 0.5, near), "z {near}");
    }
    for far in [
        -0.500_000_1,
        -2.0,
        1.500_000_1,
        1e30,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        assert!(!click(far, 0.5, 0.5), "x {far}");
        assert!(!click(0.5, far, 0.5), "y {far}");
        assert!(!click(0.5, 0.5, far), "z {far}");
    }

    // 5. Invalid inside_block > 1
    let mut bad_inside = Vec::new();
    put_varint(0, &mut bad_inside);
    bad_inside.extend_from_slice(&0i64.to_be_bytes());
    put_varint(0, &mut bad_inside);
    bad_inside.extend_from_slice(&0.5f32.to_be_bytes());
    bad_inside.extend_from_slice(&0.5f32.to_be_bytes());
    bad_inside.extend_from_slice(&0.5f32.to_be_bytes());
    bad_inside.push(2); // Invalid inside_block
    put_varint(1, &mut bad_inside);
    assert_eq!(decode_use_item_on(&bad_inside), Err(Error::Malformed));

    // 6. Invalid coordinate range for UseItemOn
    for (bx, by, bz) in [(0, -65, 0), (0, 320, 0), (30_000_001, 0, 0)] {
        let mut bad_coord = Vec::new();
        put_varint(0, &mut bad_coord);
        let packed = pack_block_pos(bx, by, bz);
        bad_coord.extend_from_slice(&packed.to_be_bytes());
        put_varint(0, &mut bad_coord);
        bad_coord.extend_from_slice(&0.5f32.to_be_bytes());
        bad_coord.extend_from_slice(&0.5f32.to_be_bytes());
        bad_coord.extend_from_slice(&0.5f32.to_be_bytes());
        bad_coord.push(0);
        put_varint(1, &mut bad_coord);
        assert_eq!(decode_use_item_on(&bad_coord), Err(Error::Malformed));
    }

    // 7. Surplus bytes
    let mut u_surplus = encode_use_item_on(&UseItemOn {
        hand: 0,
        pos: (0, 0, 0),
        face: 0,
        cursor_x: 0.5,
        cursor_y: 0.5,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 1,
    });
    u_surplus.push(0xaa);
    assert_eq!(decode_use_item_on(&u_surplus), Err(Error::Malformed));
}

/// Sent by the real 26.3 client when its player opened a door by hand.
#[test]
fn a_click_that_the_client_rounded_to_just_outside_the_block_is_accepted() {
    let body = [
        0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x04, 0xef, 0xc5, 0x04, 0xa5, 0x80, 0x00, 0x00, 0x3e,
        0xd3, 0x62, 0xd1, 0x3e, 0xfb, 0x5c, 0x7a, 0x00, 0x00, 0x01,
    ];
    let click = decode_use_item_on(&body).expect("an honest click");
    assert!(click.cursor_x < 0.0);
    assert!(click.is_near_block());
}
