//! `/speed` over a real connection: the packets it sends and the longer
//! moves it allows.

use super::*;
use crate::server::join::ability;

fn move_by(client: &mut Client, from: [f64; 3], dx: f64) {
    let mut body = Vec::new();
    for value in [from[0] + dx, from[1], from[2]] {
        body.extend(value.to_be_bytes());
    }
    body.push(0);
    client.send(play::serverbound::MOVE_PLAYER_POS, &body);
}

fn float(body: &[u8], at: usize) -> f32 {
    f32::from_be_bytes(body[at..at + 4].try_into().expect("float"))
}

#[test]
fn speed_keeps_the_player_flying_and_allows_longer_moves() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Runner"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Runner","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Runner");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);

    client.send(play::serverbound::PLAYER_ABILITIES, &[ability::FLYING]);
    run_command(&mut client, "speed 20");
    let walking = receive_until(&mut client, play::clientbound::UPDATE_ATTRIBUTES);
    assert!(walking.body.windows(8).any(|w| w == 2.0f64.to_be_bytes()));
    let flying = receive_until(&mut client, play::clientbound::PLAYER_ABILITIES).body;
    assert_ne!(flying[0] & ability::FLYING, 0, "still in the air");
    assert_eq!((float(&flying, 1), float(&flying, 5)), (1.0, 2.0));
    expect_message(&mut client, "Set speed to 20x for Runner");

    // 150 blocks pass at 20x; the same step is undone at normal speed.
    let start: [f64; 3] = [0.5, 100.0, 0.5];
    run_command(&mut client, "tp 0.5 100 0.5");
    let teleport = receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let (id, _) = read_varint(&teleport.body).unwrap().unwrap();
    let mut confirmation = Vec::new();
    put_varint(id, &mut confirmation);
    for value in start {
        confirmation.extend(value.to_be_bytes());
    }
    confirmation.extend([0u8; 8]);
    client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirmation);
    move_by(&mut client, start, 150.0);
    run_command(&mut client, "speed 1");
    expect_message(&mut client, "Set speed to 1x for Runner");
    move_by(&mut client, start, 300.0);
    let back = receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let (_, n) = read_varint(&back.body).unwrap().unwrap();
    let x = f64::from_be_bytes(back.body[n..n + 8].try_into().expect("x"));
    assert_eq!(x, start[0] + 150.0, "the fast move was accepted");
}
