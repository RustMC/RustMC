//! Real-connection loopback tests for visible players: the player's own and
//! its viewers' entity data (sneaking flag, pose, health, main arm, skin
//! layers), arm swings, and live and late-joiner equipment. Expected bytes
//! are the official 26.3 server's (docs/PROVENANCE.md).
//!
//! Why: what onlookers see can be tested only with a second player.

use super::*;
use crate::discovery_java::actions::{UseItemOn, encode_use_item_on};
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::encode_slot;

const APPEARANCE_REGISTRIES_REPORT: &str = r#"{
  "minecraft:item": { "entries": {
    "minecraft:air": { "protocol_id": 0 },
    "minecraft:stone": { "protocol_id": 1 },
    "minecraft:diamond_sword": { "protocol_id": 10 },
    "minecraft:shield": { "protocol_id": 11 },
    "minecraft:iron_boots": { "protocol_id": 12 },
    "minecraft:iron_leggings": { "protocol_id": 13 },
    "minecraft:iron_chestplate": { "protocol_id": 14 },
    "minecraft:iron_helmet": { "protocol_id": 15 }
  } },
  "minecraft:data_component_type": { "entries": {} },
  "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
  "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
  "minecraft:entity_type": { "entries": {
    "minecraft:item": { "protocol_id": 1 },
    "minecraft:player": { "protocol_id": 2 }
  } },
  "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } }
}"#;

fn put_creative(
    client: &mut Client,
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
    slot: i16,
    item: &str,
) {
    let mut body = slot.to_be_bytes().to_vec();
    let stack = ItemStack::try_new(item, 1, 64).expect("stack");
    encode_slot(&Some(stack), ids, dynamic, &mut body).expect("encode");
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &body);
}

#[test]
fn onlookers_see_sneak_swing_held_items_armor_and_skin_layers_live_and_on_join() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let manifest = dir.join("registries.toml");
    let table = dir.join("chunk-registry.json");
    let report = dir.join("registries.json");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    std::fs::write(&table, registry_table()).expect("table");
    std::fs::write(&report, APPEARANCE_REGISTRIES_REPORT).expect("report");

    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items dir");
    for name in [
        "stone",
        "diamond_sword",
        "shield",
        "iron_boots",
        "iron_leggings",
        "iron_chestplate",
        "iron_helmet",
    ] {
        std::fs::write(
            items.join(format!("{name}.json")),
            r#"{"components":{"minecraft:max_stack_size":64,"minecraft:attack_animation":{},"minecraft:interact_animation":{}}}"#,
        )
        .expect("item");
    }

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.game_mode = crate::server::join::GameMode::Creative;
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 4;
    config.motd = "vis-test".to_owned();

    let shutdown = Arc::new(AtomicBool::new(false));
    let (bound_tx, bound_rx) = mpsc::channel();
    let thread = {
        let shutdown = Arc::clone(&shutdown);
        thread::spawn(move || {
            run(config, shutdown, None, move |addr| {
                let _ = bound_tx.send(addr);
            })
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

    let mut actor = join_playing(server.address, "Actor");
    // A client that sent no Client Information has no skin layers and the
    // right arm, so at join only health (index 9, 20.0) differs from the
    // defaults: the player gets that about itself, as officially.
    let own = receive_until(&mut actor, play::clientbound::SET_ENTITY_DATA);
    let eid = entity_id(&own.body);
    assert_eq!(data_of(&own, eid), HEALTH_20);
    let mut watcher = join_playing(server.address, "Watcher");
    receive_until(&mut actor, play::clientbound::CHUNK_BATCH_FINISHED);
    receive_until(&mut watcher, play::clientbound::CHUNK_BATCH_FINISHED);
    let added = receive_until(&mut watcher, play::clientbound::ADD_ENTITY);
    assert_eq!(entity_id(&added.body), eid);
    // The watcher gets the same non-default entries when the actor appears.
    assert_eq!(next_data_about(&mut watcher, eid), HEALTH_20);

    // 1. Skins 0x35 and the left arm: both entries, to both players.
    let mut ci = Vec::new();
    put_string("en_us", &mut ci);
    ci.extend_from_slice(&[8, 0, 1, 0x35, 0, 0, 1, 0]);
    actor.send(play::serverbound::CLIENT_INFORMATION, &ci);
    for client in [&mut actor, &mut watcher] {
        assert_eq!(
            next_data_about(client, eid),
            [0x0f, 0x2a, 0x00, 0x10, 0x00, 0x35, 0xff]
        );
    }

    // 2. Sneaking: the flag, then the pose a tick later; both players.
    actor.send(play::serverbound::PLAYER_INPUT, &[0x20]);
    for client in [&mut actor, &mut watcher] {
        assert_eq!(next_data_about(client, eid), CROUCH_FLAG);
        assert_eq!(next_data_about(client, eid), [0x06, 0x14, 0x05, 0xff]);
    }
    actor.send(play::serverbound::PLAYER_INPUT, &[0x00]);
    for client in [&mut actor, &mut watcher] {
        assert_eq!(next_data_about(client, eid), [0x00, 0x00, 0x00, 0xff]);
        assert_eq!(next_data_about(client, eid), STAND_POSE);
    }

    // 3. Sneaking while flying keeps the standing pose; landing crouches.
    actor.send(play::serverbound::PLAYER_ABILITIES, &[0x02]);
    actor.send(play::serverbound::PLAYER_INPUT, &[0x20]);
    assert_eq!(next_data_about(&mut watcher, eid), CROUCH_FLAG);
    actor.send(play::serverbound::PLAYER_ABILITIES, &[0x00]);
    assert_eq!(
        next_data_about(&mut watcher, eid),
        [0x06, 0x14, 0x05, 0xff],
        "no pose may come before the actor lands"
    );
    actor.send(play::serverbound::PLAYER_INPUT, &[0x00]);
    assert_eq!(next_data_about(&mut watcher, eid), [0x00, 0x00, 0x00, 0xff]);
    assert_eq!(next_data_about(&mut watcher, eid), STAND_POSE);

    // 4. Punch with an empty hand: main hand, type 1, 6 ticks.
    actor.send(play::serverbound::PUNCH, &[]);
    assert_eq!(next_swing_by(&mut watcher, eid), [0x00, 0x01, 0x06]);

    // 5. Equipment: every slot with its item, markers chained correctly.
    let ids =
        ProtocolIds::from_json_str(std::path::Path::new("r.json"), APPEARANCE_REGISTRIES_REPORT)
            .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    put_creative(&mut actor, &ids, &dynamic, 36, "minecraft:diamond_sword");
    put_creative(&mut actor, &ids, &dynamic, 45, "minecraft:shield");
    put_creative(&mut actor, &ids, &dynamic, 8, "minecraft:iron_boots");
    put_creative(&mut actor, &ids, &dynamic, 7, "minecraft:iron_leggings");
    put_creative(&mut actor, &ids, &dynamic, 6, "minecraft:iron_chestplate");
    put_creative(&mut actor, &ids, &dynamic, 5, "minecraft:iron_helmet");
    let mut worn = std::collections::BTreeMap::new();
    while worn.len() < 6 {
        let packet = receive_until(&mut watcher, play::clientbound::SET_EQUIPMENT);
        worn.extend(equipment_of(&packet, eid));
    }
    assert_eq!(worn, ALL_WORN.into_iter().collect());

    // 6. Holding stone, a successful placement swings the used hand twice,
    //    as officially; an empty hotbar slot then clears the main hand.
    put_creative(&mut actor, &ids, &dynamic, 37, "minecraft:stone");
    actor.send(play::serverbound::SET_CARRIED_ITEM, &1i16.to_be_bytes());
    let holding = receive_until(&mut watcher, play::clientbound::SET_EQUIPMENT);
    assert_eq!(equipment_of(&holding, eid), vec![(0, Some(1))]);
    let top = crate::server::world::flat::SURFACE_Y;
    let below = (2, top - 1, 0);
    actor.send(
        play::serverbound::USE_ITEM_ON,
        &encode_use_item_on(&UseItemOn {
            hand: 0,
            pos: below,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 1.0,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 1,
        }),
    );
    assert_eq!(next_swing_by(&mut watcher, eid), [0x00, 0x01, 0x06]);
    assert_eq!(next_swing_by(&mut watcher, eid), [0x00, 0x01, 0x06]);
    actor.send(play::serverbound::SET_CARRIED_ITEM, &2i16.to_be_bytes());
    let cleared = receive_until(&mut watcher, play::clientbound::SET_EQUIPMENT);
    assert_eq!(
        equipment_of(&cleared, eid),
        vec![(0, None)],
        "an empty hotbar slot clears the main hand"
    );

    // Nothing changed for several ticks: the swing that follows is the next
    // thing the watcher hears about the actor.
    std::thread::sleep(Duration::from_millis(300));
    actor.send(play::serverbound::PUNCH, &[]);
    loop {
        let packet = watcher.receive();
        answer_like_a_client(&mut watcher, &packet);
        match packet.id {
            play::clientbound::SWING_ANIMATION => break,
            play::clientbound::SET_EQUIPMENT => panic!("equipment sent again unchanged"),
            play::clientbound::SET_ENTITY_DATA => {
                assert_ne!(
                    entity_id(&packet.body),
                    eid,
                    "entity data sent again unchanged"
                );
            }
            _ => {}
        }
    }

    // 7. A late joiner gets the actor whole: sneaking, health, arm and
    //    skins in index order, and the five worn slots.
    actor.send(play::serverbound::PLAYER_INPUT, &[0x20]);
    assert_eq!(next_data_about(&mut watcher, eid), CROUCH_FLAG);
    assert_eq!(next_data_about(&mut watcher, eid), [0x06, 0x14, 0x05, 0xff]);
    let mut late = join_playing(server.address, "Late");
    // The watcher is in view as well, in either order.
    while entity_id(&receive_until(&mut late, play::clientbound::ADD_ENTITY).body) != eid {}
    assert_eq!(
        next_data_about(&mut late, eid),
        [
            0x00, 0x00, 0x02, 0x06, 0x14, 0x05, 0x09, 0x03, 0x41, 0xa0, 0x00, 0x00, 0x0f, 0x2a,
            0x00, 0x10, 0x00, 0x35, 0xff
        ]
    );
    let equipment = receive_until(&mut late, play::clientbound::SET_EQUIPMENT);
    assert_eq!(equipment_of(&equipment, eid), ALL_WORN[1..].to_vec());

    drop(actor);
    drop(watcher);
    drop(late);
    drop(server);
}

/// Health 20.0 (index 9, Float) and the end marker.
const HEALTH_20: [u8; 7] = [0x09, 0x03, 0x41, 0xa0, 0x00, 0x00, 0xff];
const CROUCH_FLAG: [u8; 4] = [0x00, 0x00, 0x02, 0xff];
const STAND_POSE: [u8; 4] = [0x06, 0x14, 0x00, 0xff];
/// Equipment slot and item protocol id after equipping everything.
const ALL_WORN: [(u8, Option<u32>); 6] = [
    (0, Some(10)),
    (1, Some(11)),
    (2, Some(12)),
    (3, Some(13)),
    (4, Some(14)),
    (5, Some(15)),
];

fn entity_id(body: &[u8]) -> i32 {
    read_varint(body).expect("varint").expect("entity id").0 as i32
}

/// A packet's body after its leading entity id, which must be `eid`.
fn data_of(packet: &Packet, eid: i32) -> Vec<u8> {
    let (id, used) = read_varint(&packet.body).expect("varint").expect("id");
    assert_eq!(id as i32, eid);
    packet.body[used..].to_vec()
}

/// The entries of the next `set_entity_data` about `eid`.
fn next_data_about(client: &mut Client, eid: i32) -> Vec<u8> {
    loop {
        let packet = receive_until(client, play::clientbound::SET_ENTITY_DATA);
        if entity_id(&packet.body) == eid {
            return data_of(&packet, eid);
        }
    }
}

/// Hand, type and duration of the next `swing_animation` by `eid`.
fn next_swing_by(client: &mut Client, eid: i32) -> Vec<u8> {
    loop {
        let packet = receive_until(client, play::clientbound::SWING_ANIMATION);
        if entity_id(&packet.body) == eid {
            return data_of(&packet, eid);
        }
    }
}

/// The `(slot, item id)` entries of a `set_equipment` about `eid`; checks
/// that every entry but the last carries the continue bit.
fn equipment_of(packet: &Packet, eid: i32) -> Vec<(u8, Option<u32>)> {
    let body = data_of(packet, eid);
    let mut rest = body.as_slice();
    let mut entries = Vec::new();
    loop {
        let (&marker, after) = rest.split_first().expect("marker");
        let (count, used) = read_varint(after).expect("count").expect("count");
        let mut after = &after[used..];
        let item = if count == 0 {
            None
        } else {
            let (item, used) = read_varint(after).expect("item").expect("item");
            // No components added or removed.
            assert_eq!(after[used..used + 2], [0, 0]);
            after = &after[used + 2..];
            Some(item)
        };
        entries.push((marker & 0x7f, item));
        rest = after;
        if marker & 0x80 == 0 {
            assert!(rest.is_empty(), "the entry without the bit is the last");
            return entries;
        }
    }
}
