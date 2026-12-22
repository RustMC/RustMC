//! End-to-end block-placement tests over real loopback connections: what
//! builders and watchers actually receive in Block Update and Ack packets.
//!
//! Why: the player who builds and the one who watches must see the same.

use super::*;
use crate::chunk_adapter::RegistryTables;
use crate::server::world::flat::Block;

const PLACEMENT_REGISTRIES_REPORT: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 },
        "minecraft:oak_log": { "protocol_id": 2 },
        "minecraft:oak_stairs": { "protocol_id": 3 },
        "minecraft:oak_slab": { "protocol_id": 4 },
        "minecraft:torch": { "protocol_id": 5 },
        "minecraft:short_grass": { "protocol_id": 6 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } }
}"#;

fn placement_registry_table() -> (String, RegistryTables) {
    let mut states = serde_json::Map::new();
    let mut next_id = 0u32;
    for b in Block::ALL {
        let id = b as u32;
        states.insert(b.state_name().to_owned(), serde_json::json!(id));
        next_id = next_id.max(id + 1);
    }
    let mut add = |key: &str, default_for: Option<&str>| {
        let id = next_id;
        next_id += 1;
        states.insert(key.to_owned(), serde_json::json!(id));
        if let Some(base) = default_for {
            states.insert(base.to_owned(), serde_json::json!(id));
        }
    };
    for (i, axis) in ["y", "x", "z"].into_iter().enumerate() {
        add(
            &format!("minecraft:oak_log[axis={axis}]"),
            (i == 0).then_some("minecraft:oak_log"),
        );
    }
    let mut first_stair = true;
    for facing in ["north", "south", "west", "east"] {
        for half in ["bottom", "top"] {
            for wl in ["false", "true"] {
                add(
                    &format!(
                        "minecraft:oak_stairs[facing={facing},half={half},shape=straight,waterlogged={wl}]"
                    ),
                    first_stair.then_some("minecraft:oak_stairs"),
                );
                first_stair = false;
            }
        }
    }
    let mut first_slab = true;
    for ty in ["bottom", "top", "double"] {
        for wl in ["false", "true"] {
            add(
                &format!("minecraft:oak_slab[type={ty},waterlogged={wl}]"),
                first_slab.then_some("minecraft:oak_slab"),
            );
            first_slab = false;
        }
    }
    add("minecraft:torch", None);
    for (i, facing) in ["north", "south", "west", "east"].into_iter().enumerate() {
        add(
            &format!("minecraft:wall_torch[facing={facing}]"),
            (i == 0).then_some("minecraft:wall_torch"),
        );
    }
    add("minecraft:short_grass", None);
    add("minecraft:water[level=0]", Some("minecraft:water"));

    let biomes = crate::server::world::flat::biome_ids();
    let json = serde_json::json!({
        "version": crate::chunk_adapter::SUPPORTED_VERSION,
        "protocol": crate::chunk_adapter::SUPPORTED_PROTOCOL,
        "block_state_count": next_id + 1,
        "block_states": states,
        "biome_count": biomes.len(),
        "biomes": biomes,
    })
    .to_string();
    let tables = RegistryTables::from_provisioned(&json).expect("tables");
    (json, tables)
}

fn start_placement_server() -> (TestServer, RegistryTables) {
    let dir = temp_dir();
    let (table_json, tables) = placement_registry_table();
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, table_json).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, PLACEMENT_REGISTRIES_REPORT).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for item in [
        "stone",
        "oak_log",
        "oak_stairs",
        "oak_slab",
        "torch",
        "short_grass",
    ] {
        std::fs::write(
            items.join(format!("{item}.json")),
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        )
        .expect("item");
    }
    let tag_dir = dir.join("data/minecraft/tags/block");
    std::fs::create_dir_all(&tag_dir).expect("tags");
    for (name, body) in [
        (
            "replaceable",
            r#"{"values":["minecraft:air","minecraft:water","minecraft:short_grass"]}"#,
        ),
        ("stairs", r#"{"values":["minecraft:oak_stairs"]}"#),
        ("slabs", r#"{"values":["minecraft:oak_slab"]}"#),
    ] {
        std::fs::write(tag_dir.join(format!("{name}.json")), body).expect("tag");
    }
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Builder"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Builder","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.ops_file = dir.join("ops.json");
    config.loot_data = dir.join("data");
    config.worldgen_data = dir.clone();
    config.game_mode = crate::server::join::GameMode::Creative;
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 2;
    config.motd = "placement-test".to_owned();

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
    (
        TestServer {
            address,
            shutdown,
            thread: Some(thread),
            dir: Some(TempDir(dir)),
        },
        tables,
    )
}

fn hold_item(client: &mut Client, item_protocol_id: u32, count: u32) {
    client.send(play::serverbound::SET_CARRIED_ITEM, &0i16.to_be_bytes());
    let mut slot = 36i16.to_be_bytes().to_vec();
    put_varint(count, &mut slot);
    put_varint(item_protocol_id, &mut slot);
    slot.extend([0, 0]);
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &slot);
}

fn rotate(client: &mut Client, yaw: f32, pitch: f32) {
    let mut body = Vec::new();
    body.extend(yaw.to_be_bytes());
    body.extend(pitch.to_be_bytes());
    body.push(1);
    client.send(play::serverbound::MOVE_PLAYER_ROT, &body);
}

fn click_block(client: &mut Client, pos: (i32, i32, i32), face: u32, cursor_y: f32, sequence: u32) {
    let mut body = Vec::new();
    put_varint(0, &mut body);
    body.extend(crate::java_wire::pack_block_position(pos.0, pos.1, pos.2).to_be_bytes());
    put_varint(face, &mut body);
    for c in [0.5f32, cursor_y, 0.5] {
        body.extend(c.to_be_bytes());
    }
    body.extend([0, 0]);
    put_varint(sequence, &mut body);
    client.send(play::serverbound::USE_ITEM_ON, &body);
}

fn wait_ack(client: &mut Client, expected: u32) {
    loop {
        let ack = receive_until(client, play::clientbound::BLOCK_CHANGED_ACK);
        if read_varint(&ack.body).unwrap().unwrap().0 == expected {
            return;
        }
    }
}

#[test]
fn placed_blocks_get_oriented_states_slabs_wall_torches_and_replace_grass() {
    let (server, tables) = start_placement_server();
    let mut builder = join_playing(server.address, "Builder");
    let mut watcher = join_playing(server.address, "Watcher");
    receive_until(&mut builder, play::clientbound::CHUNK_BATCH_FINISHED);
    receive_until(&mut watcher, play::clientbound::CHUNK_BATCH_FINISHED);

    let top = crate::server::world::flat::SURFACE_Y;
    let ground = (2, top - 1, 0);

    // A click too far from the block does nothing and does not disconnect: the
    // next thing the watcher sees is the log placed after it.
    hold_item(&mut builder, 2, 1);
    for (sequence, far) in [(1, 1.6), (2, -0.6), (3, f32::NAN)] {
        click_block(&mut builder, ground, 1, far, sequence);
        wait_ack(&mut builder, sequence);
    }

    // 1. Place oak_log on top, then a second oak_log on its east face -> axis=x.
    hold_item(&mut builder, 2, 1);
    click_block(&mut builder, ground, 1, 1.0, 1);
    wait_ack(&mut builder, 1);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        (
            (2, top, 0),
            tables.state("minecraft:oak_log[axis=y]").unwrap().id
        )
    );
    click_block(&mut builder, (2, top, 0), 5, 0.5, 2);
    wait_ack(&mut builder, 2);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        (
            (3, top, 0),
            tables.state("minecraft:oak_log[axis=x]").unwrap().id
        )
    );

    // 2. Rotate yaw=90 (west) and place oak_stairs on south face with cursor_y=0.75 -> west, top.
    hold_item(&mut builder, 3, 1);
    rotate(&mut builder, 90.0, 0.0);
    click_block(&mut builder, (2, top, 0), 3, 0.75, 3);
    wait_ack(&mut builder, 3);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        (
            (2, top, 1),
            tables
                .state(
                    "minecraft:oak_stairs[facing=west,half=top,shape=straight,waterlogged=false]"
                )
                .unwrap()
                .id
        )
    );

    // 3. Place oak_slab on top of log, then click top of slab -> double slab.
    hold_item(&mut builder, 4, 1);
    click_block(&mut builder, (2, top, 0), 1, 1.0, 4);
    wait_ack(&mut builder, 4);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        (
            (2, top + 1, 0),
            tables
                .state("minecraft:oak_slab[type=bottom,waterlogged=false]")
                .unwrap()
                .id
        )
    );
    click_block(&mut builder, (2, top + 1, 0), 1, 0.5, 5);
    wait_ack(&mut builder, 5);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        (
            (2, top + 1, 0),
            tables
                .state("minecraft:oak_slab[type=double,waterlogged=false]")
                .unwrap()
                .id
        )
    );

    // 4. Place torch on west face -> wall_torch[facing=west]; refused on bottom face.
    hold_item(&mut builder, 5, 1);
    click_block(&mut builder, (2, top, 0), 4, 0.5, 6);
    wait_ack(&mut builder, 6);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        (
            (1, top, 0),
            tables
                .state("minecraft:wall_torch[facing=west]")
                .unwrap()
                .id
        )
    );
    click_block(&mut builder, (2, top + 1, 0), 0, 0.0, 7);
    wait_ack(&mut builder, 7);

    // 5. Place short_grass on top of the double slab, then replace it in place with stone.
    hold_item(&mut builder, 6, 1);
    click_block(&mut builder, (2, top + 1, 0), 1, 1.0, 8);
    wait_ack(&mut builder, 8);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        (
            (2, top + 2, 0),
            tables.state("minecraft:short_grass").unwrap().id
        )
    );
    hold_item(&mut builder, 1, 1);
    click_block(&mut builder, (2, top + 2, 0), 1, 0.5, 9);
    wait_ack(&mut builder, 9);
    let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
    assert_eq!(
        block_update_of(&seen),
        ((2, top + 2, 0), tables.state("minecraft:stone").unwrap().id)
    );
}
