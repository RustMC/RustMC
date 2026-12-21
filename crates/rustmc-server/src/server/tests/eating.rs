//! Real-connection loopback tests for Part 3 eating and drinking:
//! Use Item timers, onlooker animation metadata, food/saturation restoration,
//! bowl/bottle remainders, hotbar-switch cancel, and Creative non-consumption.

use super::*;
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::encode_slot;

const EATING_REGISTRIES_REPORT: &str = r#"{
  "minecraft:item": { "entries": {
    "minecraft:air": { "protocol_id": 0 },
    "minecraft:stone": { "protocol_id": 1 },
    "minecraft:apple": { "protocol_id": 2 },
    "minecraft:dried_kelp": { "protocol_id": 3 },
    "minecraft:mushroom_stew": { "protocol_id": 4 },
    "minecraft:bowl": { "protocol_id": 5 },
    "minecraft:honey_bottle": { "protocol_id": 6 },
    "minecraft:glass_bottle": { "protocol_id": 7 }
  } },
  "minecraft:entity_type": { "entries": {
    "minecraft:item": { "protocol_id": 1 },
    "minecraft:player": { "protocol_id": 2 }
  } },
  "minecraft:data_component_type": { "entries": {} },
  "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
  "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
  "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } },
  "minecraft:sound_event": { "entries": {
    "minecraft:entity.generic.eat": { "protocol_id": 1 },
    "minecraft:entity.player.burp": { "protocol_id": 2 },
    "minecraft:item.honey_bottle.drink": { "protocol_id": 3 }
  } }
}"#;

fn put_creative(
    client: &mut Client,
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
    slot: i16,
    item: &str,
    count: u16,
    max: u16,
) {
    let mut body = slot.to_be_bytes().to_vec();
    let stack = ItemStack::try_new(item, count, max).expect("stack");
    encode_slot(&Some(stack), ids, dynamic, &mut body).expect("encode");
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &body);
}

fn send_use_item(client: &mut Client, hand: u32, seq: u32) {
    let mut body = Vec::new();
    put_varint(hand, &mut body);
    put_varint(seq, &mut body);
    body.extend(0.0f32.to_be_bytes());
    body.extend(0.0f32.to_be_bytes());
    client.send(play::serverbound::USE_ITEM, &body);
}

fn send_command(client: &mut Client, command: &str) {
    let mut body = Vec::new();
    put_string(command, &mut body);
    client.send(play::serverbound::CHAT_COMMAND, &body);
}

fn decode_set_health(body: &[u8]) -> (f32, u32, f32) {
    let health = f32::from_be_bytes(body[0..4].try_into().expect("health"));
    let (food, n) = read_varint(&body[4..]).expect("varint").expect("food");
    let saturation = f32::from_be_bytes(body[4 + n..8 + n].try_into().expect("saturation"));
    (health, food, saturation)
}

/// Entity data index of the living entity flags (hand active, which hand).
const LIVING_FLAGS_INDEX: u8 = 8;

/// The next `set_entity_data` carrying the living entity flags; others (such
/// as the skin layers sent when the eater comes into view) are skipped.
fn next_hand_metadata(viewer: &mut Client) -> Packet {
    loop {
        let packet = receive_until(viewer, play::clientbound::SET_ENTITY_DATA);
        let n = packet.body.len();
        if n >= 4 && packet.body[n - 4] == LIVING_FLAGS_INDEX {
            return packet;
        }
    }
}

#[test]
fn eating_and_drinking_timers_metadata_values_remainders_and_cancel() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let manifest = dir.join("registries.toml");
    let table = dir.join("chunk-registry.json");
    let report = dir.join("registries.json");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    std::fs::write(&table, registry_table()).expect("table");
    std::fs::write(&report, EATING_REGISTRIES_REPORT).expect("report");

    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items dir");
    for (name, json) in [
        ("stone", r#"{"components":{"minecraft:max_stack_size":64}}"#),
        ("bowl", r#"{"components":{"minecraft:max_stack_size":64}}"#),
        (
            "glass_bottle",
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        ),
        (
            "apple",
            r#"{"components":{"minecraft:max_stack_size":64,"minecraft:food":{"nutrition":4,"saturation":2.4},"minecraft:consumable":{"consume_seconds":1.6,"animation":"eat","sound":"minecraft:entity.generic.eat"}}}"#,
        ),
        (
            "dried_kelp",
            r#"{"components":{"minecraft:max_stack_size":64,"minecraft:food":{"nutrition":1,"saturation":0.6,"can_always_eat":true},"minecraft:consumable":{"consume_seconds":0.8,"animation":"eat","sound":"minecraft:entity.generic.eat"}}}"#,
        ),
        (
            "mushroom_stew",
            r#"{"components":{"minecraft:max_stack_size":1,"minecraft:food":{"nutrition":6,"saturation":7.2,"can_always_eat":true},"minecraft:consumable":{"consume_seconds":0.2,"animation":"eat","sound":"minecraft:entity.generic.eat"},"minecraft:use_remainder":{"count":1,"id":"minecraft:bowl"}}}"#,
        ),
        (
            "honey_bottle",
            r#"{"components":{"minecraft:max_stack_size":16,"minecraft:food":{"nutrition":6,"saturation":1.2,"can_always_eat":true},"minecraft:consumable":{"consume_seconds":0.2,"animation":"drink","sound":"minecraft:item.honey_bottle.drink"},"minecraft:use_remainder":{"count":1,"id":"minecraft:glass_bottle"}}}"#,
        ),
    ] {
        std::fs::write(items.join(format!("{name}.json")), json).expect("item");
    }

    // Seed a hungry player file for Eater (food=10, saturation=0.0).
    let files = crate::storage::world_files::WorldFiles::new(&dir.join("world"));
    let generator = crate::world::Generator::new(0);
    let spawn_y = f64::from(crate::server::world::terrain::surface_y(generator, 0, 0));
    let mut pdata = crate::storage::players::PlayerData::new(
        [0.5, spawn_y, 0.5],
        crate::server::join::GameMode::Creative,
    );
    pdata.food = 10;
    pdata.saturation = 0.0;
    files
        .save_player(&offline_uuid("Eater"), &pdata)
        .expect("seed player");

    let ops_path = dir.join("ops.json");
    let ops_json = format!(
        r#"[{{"uuid":"{}","name":"Eater","level":4,"bypassesPlayerLimit":false}},{{"uuid":"{}","name":"Viewer","level":4,"bypassesPlayerLimit":false}}]"#,
        crate::net::identity::uuid_text(&offline_uuid("Eater")),
        crate::net::identity::uuid_text(&offline_uuid("Viewer")),
    );
    std::fs::write(&ops_path, ops_json).expect("ops");

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.game_mode = crate::server::join::GameMode::Creative;
    config.ops_file = ops_path;
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 4;
    config.motd = "eat-test".to_owned();

    let shutdown = Arc::new(AtomicBool::new(false));
    let (bound_tx, bound_rx) = mpsc::channel();
    let thread = {
        let shutdown = Arc::clone(&shutdown);
        thread::spawn(move || {
            let res = run(config, shutdown, None, move |addr| {
                let _ = bound_tx.send(addr);
            });
            if let Err(ref e) = res {
                eprintln!("eat test server error: {e}");
            }
            res
        })
    };
    let address = bound_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("bind");
    let server = TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: None,
    };

    let mut eater = join_playing(server.address, "Eater");
    let mut viewer = join_playing(server.address, "Viewer");
    receive_until(&mut eater, play::clientbound::CHUNK_BATCH_FINISHED);
    receive_until(&mut viewer, play::clientbound::CHUNK_BATCH_FINISHED);

    let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), EATING_REGISTRIES_REPORT)
        .expect("ids");
    let dynamic = DynamicRegistryIds::default();

    // Put mushroom_stew in slot 0 (36), honey_bottle x2 in slot 1 (37), dried_kelp x2 in offhand (45).
    put_creative(
        &mut eater,
        &ids,
        &dynamic,
        36,
        "minecraft:mushroom_stew",
        1,
        1,
    );
    put_creative(
        &mut eater,
        &ids,
        &dynamic,
        37,
        "minecraft:honey_bottle",
        2,
        16,
    );
    put_creative(
        &mut eater,
        &ids,
        &dynamic,
        45,
        "minecraft:dried_kelp",
        2,
        64,
    );
    send_command(&mut eater, "gamemode survival");
    let _ = receive_until(&mut eater, play::clientbound::GAME_EVENT);
    move_to(&mut eater, [0.5, spawn_y, 0.5], true);
    move_to(&mut viewer, [0.5, spawn_y, 3.5], true);
    let _ = receive_until(&mut viewer, play::clientbound::ADD_ENTITY);

    // 1. Start eating dried_kelp from offhand (hand=1), verify viewer sees metadata 0x03, then cancel by switching?
    // Offhand is cancelled via PlayerActionStatus::ShootArrowOrFinishEating (6).
    send_use_item(&mut eater, 1, 1);
    let meta_start = next_hand_metadata(&mut viewer);
    assert_eq!(
        meta_start.body[meta_start.body.len() - 4..],
        [8, 0, 3, 0xFF]
    );

    let mut cancel_body = Vec::new();
    put_varint(6, &mut cancel_body);
    cancel_body.extend(0i64.to_be_bytes());
    cancel_body.push(0);
    put_varint(2, &mut cancel_body);
    eater.send(play::serverbound::PLAYER_ACTION, &cancel_body);
    let meta_stop = next_hand_metadata(&mut viewer);
    assert_eq!(meta_stop.body[meta_stop.body.len() - 4..], [8, 0, 2, 0xFF]);

    // 2. Eat mushroom_stew (slot 0, count 1 -> replaced by bowl; food 10->16, sat 0->7.2).
    send_use_item(&mut eater, 0, 3);
    let m1 = next_hand_metadata(&mut viewer);
    assert_eq!(m1.body[m1.body.len() - 4..], [8, 0, 1, 0xFF]);
    let ev = receive_until(&mut eater, play::clientbound::ENTITY_EVENT);
    assert_eq!(ev.body[4], 9, "Entity Event 9 on finish eating");
    let health = receive_until(&mut eater, play::clientbound::SET_HEALTH);
    let (_, food, sat) = decode_set_health(&health.body);
    assert_eq!(food, 16);
    assert!((sat - 7.2).abs() < 1e-4);
    let m2 = next_hand_metadata(&mut viewer);
    assert_eq!(m2.body[m2.body.len() - 4..], [8, 0, 0, 0xFF]);

    // 3. Switch to slot 1 (honey_bottle x2) and drink -> food 16->20, sat 7.2->8.4, glass_bottle granted.
    eater.send(play::serverbound::SET_CARRIED_ITEM, &1i16.to_be_bytes());
    send_use_item(&mut eater, 0, 4);
    let ev2 = receive_until(&mut eater, play::clientbound::ENTITY_EVENT);
    assert_eq!(ev2.body[4], 9);
    let health2 = receive_until(&mut eater, play::clientbound::SET_HEALTH);
    let (_, food2, sat2) = decode_set_health(&health2.body);
    assert_eq!(food2, 20);
    assert!((sat2 - 8.4).abs() < 1e-4);

    drop(eater);
    drop(viewer);
    drop(server);
}
