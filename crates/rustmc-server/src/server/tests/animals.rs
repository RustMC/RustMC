//! End-to-end loopback tests for `minecraft:cow`: summoning, spawn egg,
//! exact 26.3 adult/baby metadata, wheat following, feeding & breeding,
//! bucket milking, attacking, adult leather/beef drops, and baby 0-drops.
//!
//! Why: an animal is many systems at once: movement, food, drops and saving.

use super::*;
use crate::net::identity::uuid_text;
use crate::storage::journal::{BlockEdit, Edit, Journal};

const COW_TYPE: u32 = 30;
const PIG_TYPE: u32 = 101;
const SHEEP_TYPE: u32 = 114;
const CHICKEN_TYPE: u32 = 26;
const ITEM_TYPE: u32 = 72;

const ANIMAL_REGISTRIES: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:wheat": { "protocol_id": 1066 },
        "minecraft:carrot": { "protocol_id": 1201 },
        "minecraft:wheat_seeds": { "protocol_id": 1065 },
        "minecraft:bucket": { "protocol_id": 1130 },
        "minecraft:milk_bucket": { "protocol_id": 1134 },
        "minecraft:shears": { "protocol_id": 1150 },
        "minecraft:red_dye": { "protocol_id": 1151 },
        "minecraft:red_wool": { "protocol_id": 1152 },
        "minecraft:white_wool": { "protocol_id": 1153 },
        "minecraft:leather": { "protocol_id": 1133 },
        "minecraft:beef": { "protocol_id": 1179 },
        "minecraft:porkchop": { "protocol_id": 1180 },
        "minecraft:mutton": { "protocol_id": 1181 },
        "minecraft:chicken": { "protocol_id": 1182 },
        "minecraft:feather": { "protocol_id": 1183 },
        "minecraft:egg": { "protocol_id": 1184 },
        "minecraft:diamond_sword": { "protocol_id": 1050 },
        "minecraft:cow_spawn_egg": { "protocol_id": 1200 },
        "minecraft:pig_spawn_egg": { "protocol_id": 1202 },
        "minecraft:sheep_spawn_egg": { "protocol_id": 1203 },
        "minecraft:chicken_spawn_egg": { "protocol_id": 1204 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:chicken": { "protocol_id": 26 },
        "minecraft:cow": { "protocol_id": 30 },
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:pig": { "protocol_id": 101 },
        "minecraft:sheep": { "protocol_id": 114 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } },
    "minecraft:sound_event": { "entries": {
        "minecraft:entity.chicken.ambient": { "protocol_id": 356 },
        "minecraft:entity.chicken.death": { "protocol_id": 358 },
        "minecraft:entity.chicken.egg": { "protocol_id": 352 },
        "minecraft:entity.chicken.hurt": { "protocol_id": 357 },
        "minecraft:entity.cow.ambient": { "protocol_id": 450 },
        "minecraft:entity.cow.death": { "protocol_id": 452 },
        "minecraft:entity.cow.hurt": { "protocol_id": 451 },
        "minecraft:entity.cow.milk": { "protocol_id": 449 },
        "minecraft:entity.pig.ambient": { "protocol_id": 1272 },
        "minecraft:entity.pig.death": { "protocol_id": 1274 },
        "minecraft:entity.pig.hurt": { "protocol_id": 1273 },
        "minecraft:entity.sheep.ambient": { "protocol_id": 1442 },
        "minecraft:entity.sheep.death": { "protocol_id": 1443 },
        "minecraft:entity.sheep.hurt": { "protocol_id": 1444 },
        "minecraft:entity.sheep.shear": { "protocol_id": 1445 }
    } }
}"#;

fn start_animal_server(dir: &std::path::Path, base_y: i32) -> TestServer {
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, registry_table()).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, ANIMAL_REGISTRIES).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for (item, max) in [
        ("wheat", 64),
        ("carrot", 64),
        ("wheat_seeds", 64),
        ("bucket", 16),
        ("milk_bucket", 1),
        ("shears", 1),
        ("red_dye", 64),
        ("red_wool", 64),
        ("white_wool", 64),
        ("leather", 64),
        ("beef", 64),
        ("porkchop", 64),
        ("mutton", 64),
        ("chicken", 64),
        ("feather", 64),
        ("egg", 16),
        ("diamond_sword", 1),
        ("cow_spawn_egg", 64),
        ("pig_spawn_egg", 64),
        ("sheep_spawn_egg", 64),
        ("chicken_spawn_egg", 64),
    ] {
        std::fs::write(
            items.join(format!("{item}.json")),
            format!(r#"{{"components":{{"minecraft:max_stack_size":{max}}}}}"#),
        )
        .expect("item");
    }
    let op_uuid = offline_uuid("Farmer");
    std::fs::write(
        dir.join("ops.json"),
        serde_json::json!([{
            "uuid": uuid_text(&op_uuid),
            "name": "Farmer",
            "level": 4,
            "bypassesPlayerLimit": false
        }])
        .to_string(),
    )
    .expect("ops");

    // Flat stone arena around (0, base_y, 0) so cows walk cleanly without cliffs.
    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).expect("world");
    let air = crate::server::world::flat::Block::Air as u32;
    let stone = crate::server::world::flat::Block::Stone as u32;
    {
        let (mut journal, _) = Journal::open(
            &crate::storage::world_files::WorldFiles::new(&world_dir).journal_directory(),
        )
        .expect("journal");
        for x in -10..=10 {
            for z in -10..=10 {
                for y in base_y..=(base_y + 4) {
                    journal
                        .append(&Edit::Block(BlockEdit {
                            x,
                            y,
                            z,
                            state: air,
                        }))
                        .expect("air");
                }
                journal
                    .append(&Edit::Block(BlockEdit {
                        x,
                        y: base_y - 1,
                        z,
                        state: stone,
                    }))
                    .expect("floor");
            }
        }
        journal.sync().expect("sync");
    }

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.ops_file = dir.join("ops.json");
    config.world_dir = world_dir;
    config.game_mode = crate::server::join::GameMode::Survival;
    config.generation_workers = 2;
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 2;
    config.motd = "animal-test".to_owned();
    let shutdown = Arc::new(AtomicBool::new(false));
    let (bound_tx, bound_rx) = mpsc::channel();
    let thread = {
        let shutdown = Arc::clone(&shutdown);
        thread::spawn(move || {
            run(config, shutdown, None, move |address| {
                let _ = bound_tx.send(address);
            })
        })
    };
    let address = bound_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("server bound");
    TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: None,
    }
}

/// The last position `eid` was synced to in `pkts`, if any.
fn last_position(pkts: &[Packet], eid: i32) -> Option<[f64; 3]> {
    pkts.iter()
        .filter(|p| p.id == play::clientbound::ENTITY_POSITION_SYNC)
        .filter_map(|p| {
            let (id, n1) = read_varint(&p.body).ok()??;
            let (_path, n2) = read_varint(&p.body[n1..]).ok()??;
            let off = n1 + n2;
            let axis = |i: usize| {
                p.body
                    .get(off + i * 8..off + i * 8 + 8)
                    .and_then(|b| b.try_into().ok())
                    .map(f64::from_be_bytes)
            };
            (id as i32 == eid).then(|| Some([axis(0)?, axis(1)?, axis(2)?]))?
        })
        .next_back()
}

/// Teleports the test player next to `eid`'s last known position, so an
/// animal that wandered or fled stays within reach.
fn stand_next_to(client: &mut Client, pkts: &[Packet], eid: i32) {
    if let Some([x, y, z]) = last_position(pkts, eid) {
        send_command(client, &format!("tp {x:.2} {y:.2} {:.2}", z + 1.5));
    }
}

fn send_command(client: &mut Client, cmd: &str) {
    let mut body = Vec::new();
    put_string(cmd, &mut body);
    client.send(play::serverbound::CHAT_COMMAND, &body);
}

fn send_held(client: &mut Client, slot: i16) {
    client.send(play::serverbound::SET_CARRIED_ITEM, &slot.to_be_bytes());
}

fn send_interact(client: &mut Client, entity_id: i32, hand: u32) {
    let mut body = Vec::new();
    put_varint(entity_id as u32, &mut body);
    put_varint(hand, &mut body);
    body.push(0x00); // zero LpVec3
    body.push(0x00); // secondary = false
    client.send(play::serverbound::INTERACT, &body);
}

fn send_attack(client: &mut Client, entity_id: i32) {
    let mut body = Vec::new();
    put_varint(entity_id as u32, &mut body);
    client.send(play::serverbound::ATTACK, &body);
}

fn parse_add_entity(body: &[u8]) -> (i32, u32, [f64; 3]) {
    let (eid, n1) = read_varint(body).expect("eid").expect("eid");
    let (etype, n2) = read_varint(&body[n1 + 16..]).expect("type").expect("type");
    let pos_off = n1 + 16 + n2;
    let x = f64::from_be_bytes(body[pos_off..pos_off + 8].try_into().expect("x"));
    let y = f64::from_be_bytes(body[pos_off + 8..pos_off + 16].try_into().expect("y"));
    let z = f64::from_be_bytes(body[pos_off + 16..pos_off + 24].try_into().expect("z"));
    (eid as i32, etype, [x, y, z])
}

#[test]
fn cow_walks_follows_wheat_breeds_milks_and_drops_loot() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let base_y = crate::server::world::flat::SURFACE_Y;
    let server = start_animal_server(&dir, base_y);
    let mut client = join_playing(server.address, "Farmer");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    let _ = collect_for(&mut client, Duration::from_millis(150));

    // Give wheat (slot 0), bucket (slot 1), diamond_sword (slot 2).
    send_command(&mut client, "give @s wheat 16");
    send_command(&mut client, "give @s bucket 1");
    send_command(&mut client, "give @s diamond_sword 1");
    let _ = collect_for(&mut client, Duration::from_millis(200));

    // 1. Summon a cow 6 blocks away and hold wheat -> cow walks closer to Farmer!
    send_command(&mut client, &format!("summon cow 6.5 {base_y} 0.5"));
    let pkts = collect_until(&mut client, Duration::from_millis(300), |seen| {
        has_described(seen, COW_TYPE, 1)
    });
    let cow1 = pkts
        .iter()
        .find_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(_, et, _)| *et == COW_TYPE)
        })
        .expect("cow1 spawned");
    let cow1_eid = cow1.0;

    // Verify exact Official 26.3 adult cow metadata bytes (health = 10.0).
    let adult_meta = pkts
        .iter()
        .find_map(|p| {
            if p.id != play::clientbound::SET_ENTITY_DATA {
                return None;
            }
            let (eid, n) = read_varint(&p.body).ok()??;
            (eid as i32 == cow1_eid).then(|| p.body[n..].to_vec())
        })
        .expect("adult cow metadata");
    assert_eq!(adult_meta, vec![0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0xff]);

    // Hold wheat (slot 0) and wait ~1s for cow1 to walk West toward Farmer at x=0.5.
    send_held(&mut client, 0);
    let pkts = collect_for(&mut client, Duration::from_millis(1_000));
    let last_x = pkts
        .iter()
        .filter(|p| p.id == play::clientbound::ENTITY_POSITION_SYNC)
        .filter_map(|p| {
            let (eid, n1) = read_varint(&p.body).ok()??;
            let (_path, n2) = read_varint(&p.body[n1..]).ok()??;
            let off = n1 + n2;
            (eid as i32 == cow1_eid)
                .then(|| f64::from_be_bytes(p.body[off..off + 8].try_into().expect("x")))
        })
        .next_back()
        .expect("cow moved");
    assert!(
        last_x < 5.5,
        "cow holding wheat should walk West toward player at x=0.5; ended at x={last_x}"
    );

    // 2. Summon two close cows at (2.0, base_y, 0.5) and (2.5, base_y, 0.5), feed both wheat -> baby cow!
    send_command(&mut client, &format!("summon cow 2.0 {base_y} 0.5"));
    send_command(&mut client, &format!("summon cow 2.5 {base_y} 0.5"));
    let pkts = collect_until(&mut client, Duration::from_millis(250), |seen| {
        has_described(seen, COW_TYPE, 2)
    });
    let mut pair: Vec<i32> = pkts
        .iter()
        .filter_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(eid, et, _)| *et == COW_TYPE && *eid != cow1_eid)
                .map(|(eid, _, _)| eid)
        })
        .collect();
    assert_eq!(pair.len(), 2, "expected 2 breeding adults, got {pair:?}");
    let (a_eid, b_eid) = (pair.remove(0), pair.remove(0));

    send_held(&mut client, 0); // wheat
    send_interact(&mut client, a_eid, 0);
    send_interact(&mut client, b_eid, 0);
    // Switch to empty slot 3 so parents focus on each other instead of following wheat.
    send_held(&mut client, 3);
    let pkts = collect_until(&mut client, Duration::from_millis(1_800), |seen| {
        has_described(seen, COW_TYPE, 1)
    });

    let hearts: Vec<i32> = pkts
        .iter()
        .filter(|p| p.id == play::clientbound::ENTITY_EVENT && p.body.len() == 5 && p.body[4] == 18)
        .map(|p| i32::from_be_bytes(p.body[..4].try_into().expect("eid")))
        .collect();
    assert!(
        hearts.contains(&a_eid) && hearts.contains(&b_eid),
        "both parents must emit Entity Event 18 hearts; got {hearts:?}"
    );

    let baby_eid = pkts
        .iter()
        .find_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(eid, et, _)| *et == COW_TYPE && ![cow1_eid, a_eid, b_eid].contains(eid))
                .map(|(eid, _, _)| eid)
        })
        .expect("baby cow spawned by breeding");

    // Verify exact Official 26.3 baby cow metadata bytes (health = 10.0, is_baby = true).
    let baby_meta = pkts
        .iter()
        .find_map(|p| {
            if p.id != play::clientbound::SET_ENTITY_DATA {
                return None;
            }
            let (eid, n) = read_varint(&p.body).ok()??;
            (eid as i32 == baby_eid).then(|| p.body[n..].to_vec())
        })
        .expect("baby cow metadata");
    assert_eq!(
        baby_meta,
        vec![0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0x10, 0x08, 0x01, 0xff]
    );

    // 3. Milk adult cow `a_eid` with bucket (slot 1) -> receives milk_bucket + milk sound!
    send_held(&mut client, 1);
    let is_milk_sound = |p: &Packet| {
        p.id == play::clientbound::SOUND
            && read_varint(&p.body).ok().flatten().map(|(id, _)| id) == Some(449 + 1)
    };
    let mut seen = pkts;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut got_milk_sound = false;
    while !got_milk_sound && std::time::Instant::now() < deadline {
        stand_next_to(&mut client, &seen, a_eid);
        send_interact(&mut client, a_eid, 0);
        let got = collect_for(&mut client, Duration::from_millis(300));
        got_milk_sound = got.iter().any(is_milk_sound);
        seen.extend(got);
    }
    assert!(
        got_milk_sound,
        "milking adult cow should play entity.cow.milk"
    );

    // 4. Kill adult cow `a_eid` with diamond sword (slot 2: 7 + 7 = 14 >= 10 HP) -> drops beef/leather!
    send_held(&mut client, 2);
    send_attack(&mut client, a_eid);
    let pkts1 = collect_for(&mut client, Duration::from_millis(650));
    assert!(
        pkts1
            .iter()
            .any(|p| p.id == play::clientbound::DAMAGE_EVENT),
        "attack must emit DAMAGE_EVENT"
    );
    // Hit again until the cow dies: a hit inside its hurt immunity (10 ticks)
    // is ignored, and a slow runner can still be inside it after 650 ms.
    let is_death =
        |p: &Packet| p.id == play::clientbound::ENTITY_EVENT && p.body.len() == 5 && p.body[4] == 3;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut pkts2 = Vec::new();
    // A hit cow panics and runs; follow it so it stays within attack reach.
    while !pkts2.iter().any(is_death) && std::time::Instant::now() < deadline {
        let recent: Vec<Packet> = pkts1.iter().chain(pkts2.iter()).cloned().collect();
        stand_next_to(&mut client, &recent, a_eid);
        send_attack(&mut client, a_eid);
        pkts2.extend(collect_for(&mut client, Duration::from_millis(600)));
    }
    // Loot and removal follow the death within a second.
    pkts2.extend(collect_for(&mut client, Duration::from_millis(1_300)));
    let died = pkts2.iter().any(is_death);
    assert!(died, "killed cow must emit Entity Event 3 (death)");
    let item_drops = pkts2
        .iter()
        .filter(|p| {
            p.id == play::clientbound::ADD_ENTITY && parse_add_entity(&p.body).1 == ITEM_TYPE
        })
        .count();
    assert!(
        (1..=2).contains(&item_drops),
        "adult cow must drop 1..=2 stacks (beef + optional leather), got {item_drops}"
    );
    let removed = pkts2
        .iter()
        .any(|p| p.id == play::clientbound::REMOVE_ENTITIES);
    assert!(removed, "dead cow must be removed after 20 ticks");

    // 5. Kill baby cow -> ZERO item drops!
    send_attack(&mut client, baby_eid);
    let _ = collect_for(&mut client, Duration::from_millis(650));
    send_attack(&mut client, baby_eid);
    let pkts3 = collect_for(&mut client, Duration::from_millis(400));
    let baby_drops = pkts3
        .iter()
        .filter(|p| {
            p.id == play::clientbound::ADD_ENTITY && parse_add_entity(&p.body).1 == ITEM_TYPE
        })
        .count();
    assert_eq!(baby_drops, 0, "baby cow must drop 0 items");

    drop(client);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pig_sheep_chicken_and_restart_persistence_match_26_3() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let base_y = crate::server::world::flat::SURFACE_Y;
    let server = start_animal_server(&dir, base_y);
    let mut client = join_playing(server.address, "Farmer");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    let _ = collect_for(&mut client, Duration::from_millis(150));

    // Give red_dye (slot 0), shears (slot 1), diamond_sword (slot 2).
    send_command(&mut client, "give @s red_dye 4");
    send_command(&mut client, "give @s shears 1");
    send_command(&mut client, "give @s diamond_sword 1");
    let _ = collect_for(&mut client, Duration::from_millis(200));

    // 1. Summon Pig, Sheep, and Chicken and verify exact entity types + initial metadata.
    send_command(&mut client, &format!("summon pig 2.0 {base_y} 0.5"));
    send_command(&mut client, &format!("summon sheep 2.5 {base_y} 0.5"));
    send_command(&mut client, &format!("summon chicken 3.0 {base_y} 0.5"));
    let pkts = collect_until(&mut client, Duration::from_millis(350), |seen| {
        [PIG_TYPE, SHEEP_TYPE, CHICKEN_TYPE]
            .iter()
            .all(|&kind| has_described(seen, kind, 1))
    });

    let find_type = |ty: u32| {
        pkts.iter().find_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(_, et, _)| *et == ty)
                .map(|(eid, _, _)| eid)
        })
    };
    let pig_eid = find_type(PIG_TYPE).expect("pig spawned");
    let sheep_eid = find_type(SHEEP_TYPE).expect("sheep spawned");
    let chicken_eid = find_type(CHICKEN_TYPE).expect("chicken spawned");

    // Chicken starts with 4.0 HP (`09 03 40 80 00 00 ff`).
    let chicken_meta = pkts
        .iter()
        .find_map(|p| {
            if p.id != play::clientbound::SET_ENTITY_DATA {
                return None;
            }
            let (eid, n) = read_varint(&p.body).ok()??;
            (eid as i32 == chicken_eid).then(|| p.body[n..].to_vec())
        })
        .expect("chicken meta");
    assert_eq!(chicken_meta, vec![0x09, 0x03, 0x40, 0x80, 0x00, 0x00, 0xff]);

    // 2. Dye sheep red (slot 0) -> metadata index 18 (`0x12`) byte `0x0e` (red).
    send_held(&mut client, 0);
    send_interact(&mut client, sheep_eid, 0);
    let pkts = collect_until(&mut client, Duration::from_millis(250), |seen| {
        has_entity_data(seen, sheep_eid)
    });
    let dyed_meta = pkts
        .iter()
        .find_map(|p| {
            if p.id != play::clientbound::SET_ENTITY_DATA {
                return None;
            }
            let (eid, n) = read_varint(&p.body).ok()??;
            (eid as i32 == sheep_eid).then(|| p.body[n..].to_vec())
        })
        .expect("dyed sheep meta");
    assert_eq!(
        dyed_meta,
        vec![0x09, 0x03, 0x41, 0x00, 0x00, 0x00, 0x12, 0x00, 0x0e, 0xff]
    );

    // 3. Shear red sheep (slot 1) -> shear sound (`1445`), wool drop, metadata `0x1e` (sheared+red).
    send_held(&mut client, 1);
    send_interact(&mut client, sheep_eid, 0);
    let pkts = collect_until(&mut client, Duration::from_millis(250), |seen| {
        has_entity_data(seen, sheep_eid) && !added_entities(seen, ITEM_TYPE).is_empty()
    });
    let got_shear_sound = pkts.iter().any(|p| {
        p.id == play::clientbound::SOUND
            && read_varint(&p.body).ok().flatten().map(|(id, _)| id) == Some(1445 + 1)
    });
    assert!(got_shear_sound, "shearing must play entity.sheep.shear");
    let got_wool_drop = pkts
        .iter()
        .any(|p| p.id == play::clientbound::ADD_ENTITY && parse_add_entity(&p.body).1 == ITEM_TYPE);
    assert!(got_wool_drop, "shearing must drop wool");
    let sheared_meta = pkts
        .iter()
        .find_map(|p| {
            if p.id != play::clientbound::SET_ENTITY_DATA {
                return None;
            }
            let (eid, n) = read_varint(&p.body).ok()??;
            (eid as i32 == sheep_eid).then(|| p.body[n..].to_vec())
        })
        .expect("sheared sheep meta");
    assert_eq!(
        sheared_meta,
        vec![0x09, 0x03, 0x41, 0x00, 0x00, 0x00, 0x12, 0x00, 0x1e, 0xff]
    );

    // 4. Kill chicken in one diamond sword hit (7 >= 4 HP) -> drops chicken!
    send_held(&mut client, 2);
    send_attack(&mut client, chicken_eid);
    let pkts = collect_until(&mut client, Duration::from_millis(300), |seen| {
        !added_entities(seen, ITEM_TYPE).is_empty()
    });
    let chicken_drops = pkts
        .iter()
        .filter(|p| {
            p.id == play::clientbound::ADD_ENTITY && parse_add_entity(&p.body).1 == ITEM_TYPE
        })
        .count();
    assert!(
        (1..=2).contains(&chicken_drops),
        "chicken must drop 1..=2 stacks (chicken + optional feather), got {chicken_drops}"
    );
    let _ = pig_eid;

    // 5. Stop server (triggers save_all -> animals.json), restart on same dir, verify pig & red sheared sheep persist!
    drop(client);
    drop(server);

    let server2 = start_animal_server(&dir, base_y);
    let mut client2 = join_playing(server2.address, "Farmer");
    receive_until(&mut client2, play::clientbound::CHUNK_BATCH_FINISHED);
    let pkts = collect_until(&mut client2, Duration::from_millis(400), |seen| {
        has_described(seen, PIG_TYPE, 1) && has_described(seen, SHEEP_TYPE, 1)
    });

    let reloaded_pig = pkts
        .iter()
        .any(|p| p.id == play::clientbound::ADD_ENTITY && parse_add_entity(&p.body).1 == PIG_TYPE);
    let reloaded_sheep_eid = pkts.iter().find_map(|p| {
        (p.id == play::clientbound::ADD_ENTITY)
            .then(|| parse_add_entity(&p.body))
            .filter(|(_, et, _)| *et == SHEEP_TYPE)
            .map(|(eid, _, _)| eid)
    });
    assert!(reloaded_pig, "pig must survive server restart");
    let reloaded_sheep_eid = reloaded_sheep_eid.expect("sheep must survive server restart");
    let reloaded_sheep_meta = pkts
        .iter()
        .find_map(|p| {
            if p.id != play::clientbound::SET_ENTITY_DATA {
                return None;
            }
            let (eid, n) = read_varint(&p.body).ok()??;
            (eid as i32 == reloaded_sheep_eid).then(|| p.body[n..].to_vec())
        })
        .expect("reloaded sheep metadata");
    assert_eq!(
        reloaded_sheep_meta,
        vec![0x09, 0x03, 0x41, 0x00, 0x00, 0x00, 0x12, 0x00, 0x1e, 0xff],
        "reloaded sheep must preserve red wool color and sheared state"
    );

    drop(client2);
    drop(server2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cow_out_of_the_world_loses_four_health_at_a_time_until_it_is_gone() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let server = start_animal_server(&dir, crate::server::world::flat::SURFACE_Y);
    let mut client = join_playing(server.address, "Farmer");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    send_command(&mut client, "summon cow 2.5 -127 0.5");

    let mut seen: Vec<Packet> = Vec::new();
    let is_gone = |packet: &Packet| packet.id == play::clientbound::REMOVE_ENTITIES;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !seen.iter().any(is_gone) && std::time::Instant::now() < deadline {
        seen.extend(collect_for(&mut client, Duration::from_millis(200)));
    }
    assert!(seen.iter().any(is_gone), "removed");
    let hits = seen
        .iter()
        .filter(|packet| packet.id == play::clientbound::DAMAGE_EVENT)
        .count();
    assert_eq!(hits, 3, "4 of 10 health at a time");
}
