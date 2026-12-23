//! Unit tests for `net::framing`.
//!
//! Why: broken and oversized packets are what an attacker sends first.

use super::*;

fn round_trip(encoder: &mut FrameEncoder, decoder: &mut FrameDecoder, id: u32, body: &[u8]) {
    let mut wire = Vec::new();
    encoder.encode(id, body, &mut wire).expect("encode");
    // Feed one byte at a time to exercise partial reads.
    let mut decoded = None;
    for byte in &wire {
        decoder.push(&[*byte]).expect("push");
        if let Some(packet) = decoder.next_packet().expect("decode") {
            decoded = Some(packet);
        }
    }
    assert_eq!(
        decoded,
        Some(Packet {
            id,
            body: body.to_vec()
        })
    );
}

#[test]
fn plain_compressed_and_encrypted_frames_round_trip() {
    let secret = crate::net::crypto::test_secret();
    let mut encoder = FrameEncoder::new();
    let mut decoder = FrameDecoder::new(1 << 20);
    round_trip(&mut encoder, &mut decoder, 7, b"plain");
    encoder.enable_compression(64);
    decoder.enable_compression(64);
    round_trip(&mut encoder, &mut decoder, 8, b"short");
    round_trip(&mut encoder, &mut decoder, 9, &[42; 4096]);
    encoder.enable_encryption(&secret);
    decoder.enable_encryption(&secret);
    round_trip(&mut encoder, &mut decoder, 10, &[1; 300]);
    round_trip(&mut encoder, &mut decoder, 11, b"again");
}

#[test]
fn plain_frame_bytes_are_length_id_body() {
    let mut wire = Vec::new();
    FrameEncoder::new()
        .encode(2, &[0xaa, 0xbb], &mut wire)
        .expect("encode");
    assert_eq!(wire, [3, 2, 0xaa, 0xbb]);
}

#[test]
fn bytes_received_with_the_enabling_frame_are_decrypted_retroactively() {
    let secret = crate::net::crypto::test_secret();
    let mut first = Vec::new();
    FrameEncoder::new()
        .encode(1, b"key", &mut first)
        .expect("encode");
    let mut client = FrameEncoder::new();
    client.enable_encryption(&secret);
    let mut second = Vec::new();
    client.encode(3, b"after", &mut second).expect("encode");
    let mut decoder = FrameDecoder::new(1024);
    let mut both = first.clone();
    both.extend_from_slice(&second);
    decoder.push(&both).expect("push");
    assert_eq!(decoder.next_packet().expect("first").map(|p| p.id), Some(1));
    decoder.enable_encryption(&secret);
    assert_eq!(
        decoder.next_packet().expect("second"),
        Some(Packet {
            id: 3,
            body: b"after".to_vec()
        })
    );
}

#[test]
fn oversized_and_malformed_frames_are_rejected() {
    let mut decoder = FrameDecoder::new(16);
    decoder.push(&[100, 0]).expect("push");
    assert!(matches!(
        decoder.next_packet(),
        Err(FrameError::TooLarge { .. })
    ));
    let mut decoder = FrameDecoder::new(16);
    decoder.push(&[0xff, 0xff, 0xff, 0xff, 0x0f]).expect("push");
    assert!(decoder.next_packet().is_err());
    let mut decoder = FrameDecoder::new(16);
    assert!(decoder.push(&[0; 100]).is_err(), "buffer is bounded");
}

#[test]
fn compressed_frames_below_the_threshold_with_data_are_rejected() {
    // Data Length 3 (below threshold 64) claims compression: invalid.
    let mut decoder = FrameDecoder::new(1024);
    decoder.enable_compression(64);
    decoder.push(&[3, 3, 0x78, 0x9c]).expect("push");
    assert!(decoder.next_packet().is_err());
}

#[test]
fn a_reused_packet_reaches_every_connection_like_any_other() {
    let packet = |length: usize| Packet {
        id: 0x2d,
        body: (0..length).map(|n| (n / 7) as u8).collect(),
    };
    for (length, threshold) in [(5_000, Some(256)), (100, Some(256)), (5_000, None)] {
        for reused in [
            Reused::plain(packet(length)),
            Reused::compressed(packet(length), threshold),
        ] {
            // Two connections, the second one encrypted, and each sends it twice.
            for encrypted in [false, true] {
                let mut encoder = FrameEncoder::new();
                let mut usual = FrameEncoder::new();
                if let Some(threshold) = threshold {
                    encoder.enable_compression(threshold);
                    usual.enable_compression(threshold);
                }
                if encrypted {
                    let secret = crate::net::crypto::test_secret();
                    encoder.enable_encryption(&secret);
                    usual.enable_encryption(&secret);
                }
                let (mut sent, mut expected) = (vec![1], vec![1]);
                let same = packet(length);
                for _ in 0..2 {
                    encoder.encode_reused(&reused, &mut sent).expect("fits");
                    usual
                        .encode(same.id, &same.body, &mut expected)
                        .expect("fits");
                }
                assert_eq!(
                    sent, expected,
                    "{length} {threshold:?} encrypted: {encrypted}"
                );
            }
        }
    }
}

#[test]
fn only_the_frame_of_a_compressed_packet_is_kept() {
    let packet = || Packet {
        id: 1,
        body: vec![0; 10_000],
    };
    let Reused::Framed(frame) = Reused::compressed(packet(), Some(256)) else {
        panic!("compressed");
    };
    assert!(frame.capacity() < 200, "{}", frame.capacity());
    assert!(matches!(
        Reused::compressed(packet(), None),
        Reused::Plain { .. }
    ));
}
