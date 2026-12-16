//! What a player owns and how they are, across a restart of the server.

use super::*;
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::{decode_slot, encode_slot};

fn ids() -> (ProtocolIds, DynamicRegistryIds) {
    let path = std::path::Path::new("r.json");
    (
        ProtocolIds::from_json_str(path, REGISTRIES_REPORT).expect("ids"),
        DynamicRegistryIds::default(),
    )
}

/// The slots of a Set Container Content packet, the cursor last.
fn slots(packet: &Packet) -> Vec<Option<ItemStack>> {
    let (ids, dynamic) = ids();
    let mut rest = packet.body.as_slice();
    let mut number = || {
        let (value, n) = read_varint(rest).unwrap().unwrap();
        rest = &rest[n..];
        value
    };
    assert_eq!(number(), 0, "player window");
    number(); // state id
    assert_eq!(number(), 46);
    let slots: Vec<_> = (0..=46)
        .map(|_| {
            let (stack, n) = decode_slot(rest, &ids, &dynamic).expect("slot");
            rest = &rest[n..];
            stack
        })
        .collect();
    assert!(rest.is_empty());
    slots
}

#[test]
fn items_the_selected_slot_and_health_survive_a_restart() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Keeper"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Keeper","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");
    {
        let server = start_in(&dir, false, None);
        let mut client = join_playing(server.address, "Keeper");
        let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
        assert!(slots(&content).iter().all(Option::is_none), "starts empty");
        run_command(&mut client, "give @s stone 70");
        receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
        let mut off_hand = 45i16.to_be_bytes().to_vec();
        let (ids, dynamic) = ids();
        let dirt = ItemStack::try_new("minecraft:dirt", 9, 64).expect("dirt");
        encode_slot(&Some(dirt), &ids, &dynamic, &mut off_hand).expect("slot");
        client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &off_hand);
        client.send(play::serverbound::SET_CARRIED_ITEM, &3i16.to_be_bytes());
        run_command(&mut client, "gamemode survival");
        // A fall of eight blocks costs five points.
        run_command(&mut client, "tp @s 0.5 100 0.5");
        receive_until(&mut client, play::clientbound::PLAYER_POSITION);
        let mut confirmation = vec![2];
        for value in [0.5f64, 100.0, 0.5] {
            confirmation.extend(value.to_be_bytes());
        }
        confirmation.extend([0u8; 8]);
        client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirmation);
        move_to(&mut client, [0.5, 100.0, 0.5], false);
        move_to(&mut client, [0.5, 92.0, 0.5], true);
        let hurt = receive_until(&mut client, play::clientbound::SET_HEALTH);
        assert_eq!(hurt.body[..4], 15f32.to_be_bytes());
        drop(client);
        wait_for_online(server.address, 0);
    }
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Keeper");
    let held = receive_until(&mut client, play::clientbound::SET_HELD_SLOT);
    assert_eq!(held.body, [3]);
    let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    let found: Vec<(usize, String, u16)> = slots(&content)
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let stack = stack.as_ref()?;
            Some((slot, stack.item().to_owned(), stack.count()))
        })
        .collect();
    assert_eq!(
        found,
        [
            (36, "minecraft:stone".to_owned(), 64),
            (37, "minecraft:stone".to_owned(), 6),
            (45, "minecraft:dirt".to_owned(), 9),
        ]
    );
    let health = receive_until(&mut client, play::clientbound::SET_HEALTH);
    let left = f32::from_be_bytes(health.body[..4].try_into().expect("health"));
    assert!((15.0..20.0).contains(&left), "still hurt: {left}");
}

#[test]
fn what_the_cursor_holds_drops_at_death() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Holder"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Holder","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Holder");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    run_command(&mut client, "give @s stone 5");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
    run_command(&mut client, "gamemode survival");
    // A left click on the first hotbar slot, with no claims about the result.
    let mut click = vec![0, 0];
    click.extend(36i16.to_be_bytes());
    click.extend([0, 0, 0, 0]);
    client.send(play::serverbound::CONTAINER_CLICK, &click);
    let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    let cursor = slots(&content)[46].clone().expect("on the cursor");
    assert_eq!((cursor.item(), cursor.count()), ("minecraft:stone", 5));

    run_command(&mut client, "tp @s 0.5 130 0.5");
    receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let mut confirmation = vec![2];
    for value in [0.5f64, 130.0, 0.5] {
        confirmation.extend(value.to_be_bytes());
    }
    confirmation.extend([0u8; 8]);
    client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirmation);
    for step in 0..4 {
        let y = 130.0 - 9.0 * f64::from(step);
        move_to(&mut client, [0.5, y, 0.5], step == 3);
    }
    receive_until(&mut client, play::clientbound::PLAYER_COMBAT_KILL);
    receive_until(&mut client, play::clientbound::ADD_ENTITY);
    client.send(play::serverbound::CLIENT_COMMAND, &[0]);
    let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    assert!(slots(&content).iter().all(Option::is_none));
}
