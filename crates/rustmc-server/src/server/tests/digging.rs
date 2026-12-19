//! Real-connection loopback tests for Part 1 digging: break-time validation,
//! early-finish refusal, Block Destroy Stage cracks for onlookers, harvest
//! drop gating, tool durability wear, Entity Event 47 item break, and
//! unbreakable blocks.

use super::*;
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::encode_slot;

const ENTITY_EVENT_MAINHAND_BREAK: u8 = 47;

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

fn digging_registry_table() -> String {
    use crate::world::{Biome, Block};
    let mut states: serde_json::Map<String, serde_json::Value> = Block::ALL
        .iter()
        .map(|b| (b.state_name().to_owned(), serde_json::json!(*b as u32)))
        .collect();
    let mut next = states.len() as u32;
    let mut add = |name: &str| {
        if !states.contains_key(name) {
            states.insert(name.to_owned(), serde_json::json!(next));
            next += 1;
        }
    };
    add("minecraft:torch");
    add("minecraft:cobblestone");
    let biomes: serde_json::Map<String, serde_json::Value> = Biome::ALL
        .iter()
        .enumerate()
        .map(|(id, b)| (b.identifier().to_owned(), serde_json::json!(id)))
        .collect();
    serde_json::json!({
        "version": crate::chunk_adapter::SUPPORTED_VERSION,
        "protocol": crate::chunk_adapter::SUPPORTED_PROTOCOL,
        "block_state_count": next,
        "block_states": states,
        "biome_count": biomes.len(),
        "biomes": biomes,
    })
    .to_string()
}

const DIGGING_REGISTRIES_REPORT: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 },
        "minecraft:dirt": { "protocol_id": 28 },
        "minecraft:cobblestone": { "protocol_id": 35 },
        "minecraft:bedrock": { "protocol_id": 40 },
        "minecraft:torch": { "protocol_id": 50 },
        "minecraft:wooden_pickaxe": { "protocol_id": 800 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 },
        "minecraft:damage": { "protocol_id": 3 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } }
}"#;

fn start_digging_server(dir: &std::path::Path) -> TestServer {
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, digging_registry_table()).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, DIGGING_REGISTRIES_REPORT).expect("report");

    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for (item, json) in [
        ("stone", r#"{"components":{"minecraft:max_stack_size":64}}"#),
        ("dirt", r#"{"components":{"minecraft:max_stack_size":64}}"#),
        (
            "cobblestone",
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        ),
        (
            "bedrock",
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        ),
        ("torch", r#"{"components":{"minecraft:max_stack_size":64}}"#),
        (
            "wooden_pickaxe",
            r##"{"components":{
                "minecraft:max_stack_size":1,
                "minecraft:max_damage":2,
                "minecraft:tool":{
                    "rules":[
                        {"blocks":"#minecraft:mineable/pickaxe","correct_for_drops":true,"speed":2.0}
                    ]
                }
            }}"##,
        ),
    ] {
        std::fs::write(items.join(format!("{item}.json")), json).expect("item json");
    }

    // Minimal block tag + loot table under `data/minecraft/...` (parent of `loot_data` = `dir`)
    let data = dir.join("data/minecraft");
    std::fs::create_dir_all(data.join("tags/block/mineable")).expect("tags dir");
    std::fs::write(
        data.join("tags/block/mineable/pickaxe.json"),
        r#"{"values":["minecraft:stone","minecraft:cobblestone"]}"#,
    )
    .expect("pickaxe tag");
    std::fs::create_dir_all(data.join("loot_table/blocks")).expect("loot dir");
    std::fs::write(
        data.join("loot_table/blocks/stone.json"),
        r#"{"type":"minecraft:block","pools":[{"rolls":1.0,"entries":[{"type":"minecraft:item","name":"minecraft:cobblestone"}]}]}"#,
    )
    .expect("stone loot");
    std::fs::write(
        data.join("loot_table/blocks/dirt.json"),
        r#"{"type":"minecraft:block","pools":[{"rolls":1.0,"entries":[{"type":"minecraft:item","name":"minecraft:dirt"}]}]}"#,
    )
    .expect("dirt loot");

    let ops_json = format!(
        r#"[{{"uuid":"{}","name":"Miner","level":4,"bypassesPlayerLimit":false}},{{"uuid":"{}","name":"Watcher","level":4,"bypassesPlayerLimit":false}}]"#,
        crate::net::identity::uuid_text(&offline_uuid("Miner")),
        crate::net::identity::uuid_text(&offline_uuid("Watcher")),
    );
    std::fs::write(dir.join("ops.json"), ops_json).expect("ops");

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.loot_data = dir.join("data");
    config.ops_file = dir.join("ops.json");
    config.game_mode = crate::server::join::GameMode::Creative;
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 4;
    config.motd = "dig-test".to_owned();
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
    TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: None,
    }
}

fn send_dig(client: &mut Client, status: u32, pos: (i32, i32, i32), seq: u32) {
    let mut body = Vec::new();
    put_varint(status, &mut body);
    body.extend(crate::java_wire::pack_block_position(pos.0, pos.1, pos.2).to_be_bytes());
    body.push(1);
    put_varint(seq, &mut body);
    client.send(play::serverbound::PLAYER_ACTION, &body);
}

#[test]
fn survival_digging_validates_time_broadcasts_cracks_gates_drops_and_breaks_tools() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let server = start_digging_server(&dir);
    let mut miner = join_playing(server.address, "Miner");
    let mut watcher = join_playing(server.address, "Watcher");
    receive_until(&mut miner, play::clientbound::CHUNK_BATCH_FINISHED);
    receive_until(&mut watcher, play::clientbound::CHUNK_BATCH_FINISHED);

    let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), DIGGING_REGISTRIES_REPORT)
        .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    let tables = crate::chunk_adapter::RegistryTables::from_provisioned(&digging_registry_table())
        .expect("t");
    let stone_id = tables.state("minecraft:stone").expect("stone").id;
    let bedrock_id = tables.state("minecraft:bedrock").expect("bedrock").id;
    let air_id = tables.air_state();

    let generator = crate::world::Generator::new(0);
    let top0 = crate::server::world::terrain::surface_y(generator, 2, 0);
    let top1 = crate::server::world::terrain::surface_y(generator, 2, 1);
    let top2 = crate::server::world::terrain::surface_y(generator, 2, 2);
    let pos1 = (2, top0, 0);
    let pos2 = (2, top1, 1);
    let pos_bed = (2, top2, 2);

    // Place two stone blocks and one bedrock in Creative.
    move_to(&mut miner, [0.5, f64::from(top0), 0.5], true);
    move_to(&mut watcher, [0.5, f64::from(top0), 3.5], true);
    put_creative(&mut miner, &ids, &dynamic, 36, "minecraft:stone", 64, 64);
    miner.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top0 - 1, 0), 1, 1),
    );
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    miner.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top1 - 1, 1), 1, 2),
    );
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    put_creative(&mut miner, &ids, &dynamic, 36, "minecraft:bedrock", 64, 64);
    miner.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top2 - 1, 2), 1, 3),
    );
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);

    // Equip wooden_pickaxe (max_damage = 2 -> wears on 1st stone, breaks on 2nd stone!)
    put_creative(
        &mut miner,
        &ids,
        &dynamic,
        36,
        "minecraft:wooden_pickaxe",
        1,
        1,
    );
    run_command(&mut miner, "gamemode survival");
    expect_message(&mut miner, "Set game mode to Survival Mode for Miner");

    // 1. Premature FinishedDigging on stone is refused and block restored to stone!
    send_dig(&mut miner, 0, pos1, 10);
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    send_dig(&mut miner, 3, pos1, 11);
    let mut restored = false;
    for _ in 0..30 {
        let p = miner.receive();
        if p.id == play::clientbound::BLOCK_UPDATE && block_update_of(&p) == (pos1, stone_id) {
            restored = true;
            break;
        }
    }
    assert!(restored, "too-early finish must refuse and restore stone");

    // 2. Bedrock cannot be broken even after waiting.
    send_dig(&mut miner, 0, pos_bed, 12);
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    std::thread::sleep(Duration::from_millis(200).mul_f64(time_scale()));
    send_dig(&mut miner, 3, pos_bed, 13);
    let mut bed_restored = false;
    for _ in 0..30 {
        let p = miner.receive();
        if p.id == play::clientbound::BLOCK_UPDATE && block_update_of(&p) == (pos_bed, bedrock_id) {
            bed_restored = true;
            break;
        }
    }
    assert!(bed_restored, "bedrock must remain unbreakable in Survival");

    // 3. Dig pos1 with wooden_pickaxe (23 ticks -> wait 1,000ms = 20t >= 0.7*23=16.1t):
    // Watcher sees Block Destruction cracks and clear; stone breaks into cobblestone drop; pick wears to damage=1!
    send_dig(&mut miner, 0, pos1, 14);
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    std::thread::sleep(Duration::from_millis(1050).mul_f64(time_scale()));
    send_dig(&mut miner, 3, pos1, 15);

    let mut broke_pos1 = false;
    let mut saw_drop = false;
    for _ in 0..80 {
        let p = miner.receive();
        if p.id == play::clientbound::BLOCK_UPDATE && block_update_of(&p) == (pos1, air_id) {
            broke_pos1 = true;
        }
        if p.id == play::clientbound::ADD_ENTITY {
            let (_, n) = read_varint(&p.body).unwrap().unwrap();
            let (etype, _) = read_varint(&p.body[n + 16..]).unwrap().unwrap();
            if etype == 72 {
                saw_drop = true;
            }
        }
        if broke_pos1 && saw_drop {
            break;
        }
    }
    assert!(broke_pos1, "stone broke after holding long enough");
    assert!(
        saw_drop,
        "stone harvested with wooden pickaxe dropped cobblestone"
    );

    let mut saw_crack = false;
    let mut saw_clear = false;
    for _ in 0..120 {
        let p = watcher.receive();
        if p.id == play::clientbound::BLOCK_DESTRUCTION {
            let (_, n) = read_varint(&p.body).unwrap().unwrap();
            let stage = p.body[n + 8];
            if stage <= 9 {
                saw_crack = true;
            } else if stage == 255 {
                saw_clear = true;
            }
        }
        if saw_crack && saw_clear {
            break;
        }
    }
    assert!(saw_crack, "watcher received Block Destruction crack stage");
    assert!(saw_clear, "watcher received Block Destruction clear (255)");

    // 4. Dig pos2 with the same wooden_pickaxe (1 use left -> breaks and sends Entity Event 47!).
    send_dig(&mut miner, 0, pos2, 16);
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    std::thread::sleep(Duration::from_millis(1050).mul_f64(time_scale()));
    send_dig(&mut miner, 3, pos2, 17);

    let mut miner_ev47 = false;
    for _ in 0..80 {
        let p = miner.receive();
        if p.id == play::clientbound::ENTITY_EVENT
            && p.body.len() == 5
            && p.body[4] == ENTITY_EVENT_MAINHAND_BREAK
        {
            miner_ev47 = true;
            break;
        }
    }
    assert!(
        miner_ev47,
        "miner received Entity Event 47 when pickaxe broke"
    );

    drop(miner);
    drop(watcher);
    drop(server);
}

/// The official server decides reach on the Start and Finish packets only: a
/// player who drifts out of reach mid-dig and comes back still breaks the
/// block when they finish.
#[test]
fn drifting_out_of_reach_mid_dig_and_back_still_breaks_the_block() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let server = start_digging_server(&dir);
    let mut miner = join_playing(server.address, "Miner");
    receive_until(&mut miner, play::clientbound::CHUNK_BATCH_FINISHED);

    let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), DIGGING_REGISTRIES_REPORT)
        .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    let tables = crate::chunk_adapter::RegistryTables::from_provisioned(&digging_registry_table())
        .expect("t");
    let air_id = tables.air_state();

    let generator = crate::world::Generator::new(0);
    let top = crate::server::world::terrain::surface_y(generator, 2, 0);
    let pos = (2, top, 0);
    let home = [0.5, f64::from(top), 0.5];
    move_to(&mut miner, home, true);
    put_creative(&mut miner, &ids, &dynamic, 36, "minecraft:stone", 64, 64);
    miner.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top - 1, 0), 1, 1),
    );
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    put_creative(
        &mut miner,
        &ids,
        &dynamic,
        36,
        "minecraft:wooden_pickaxe",
        1,
        1,
    );
    run_command(&mut miner, "gamemode survival");
    expect_message(&mut miner, "Set game mode to Survival Mode for Miner");

    // Start in reach, step 8 blocks away (about 7.6 from the block, past the
    // 5.5 limit) for a while, come back, then finish after the dig time.
    send_dig(&mut miner, 0, pos, 2);
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    move_to(&mut miner, [0.5, f64::from(top), 4.5], true);
    move_to(&mut miner, [0.5, f64::from(top), 8.5], true);
    std::thread::sleep(Duration::from_millis(400).mul_f64(time_scale()));
    move_to(&mut miner, [0.5, f64::from(top), 4.5], true);
    move_to(&mut miner, home, true);
    std::thread::sleep(Duration::from_millis(650).mul_f64(time_scale()));
    send_dig(&mut miner, 3, pos, 3);

    let mut broke = false;
    for _ in 0..80 {
        let p = miner.receive();
        if p.id == play::clientbound::BLOCK_UPDATE && block_update_of(&p) == (pos, air_id) {
            broke = true;
            break;
        }
    }
    assert!(broke, "a dig survives a trip out of reach and back");
}
