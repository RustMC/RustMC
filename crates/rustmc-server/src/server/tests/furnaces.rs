//! End-to-end tests of furnaces, smokers, and blast furnaces over real
//! loopback connections: opening, clicking/shift-clicking, lit state,
//! autonomous smelting while closed, persistence across restart, and break
//! drops.

use super::*;
use crate::discovery_java::actions::{
    PlayerAction, PlayerActionStatus, UseItemOn, encode_player_action, encode_use_item_on,
};
use crate::storage::journal::{BlockEdit, Journal};

fn furnace_registry_table() -> (String, std::collections::HashMap<String, u32>) {
    use crate::world::{Biome, Block};
    let mut states = serde_json::Map::new();
    let mut ids = std::collections::HashMap::new();
    let mut next_id: u32 = 0;
    for b in Block::ALL {
        let id = b as u32;
        states.insert(b.state_name().to_owned(), serde_json::json!(id));
        ids.insert(b.state_name().to_owned(), id);
        next_id = next_id.max(id + 1);
    }
    for name in [
        "minecraft:blast_furnace[facing=north,lit=false]",
        "minecraft:blast_furnace[facing=north,lit=true]",
    ] {
        states.insert(name.to_owned(), serde_json::json!(next_id));
        ids.insert(name.to_owned(), next_id);
        next_id += 1;
    }
    let biomes: serde_json::Map<String, serde_json::Value> = Biome::ALL
        .iter()
        .enumerate()
        .map(|(id, b)| (b.identifier().to_owned(), serde_json::json!(id)))
        .collect();
    let json = serde_json::json!({
        "version": crate::chunk_adapter::SUPPORTED_VERSION,
        "protocol": crate::chunk_adapter::SUPPORTED_PROTOCOL,
        "block_state_count": next_id,
        "block_states": states,
        "biome_count": biomes.len(),
        "biomes": biomes,
    })
    .to_string();
    (json, ids)
}

const FURNACE_REGISTRIES: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:coal": { "protocol_id": 1010 },
        "minecraft:raw_iron": { "protocol_id": 1016 },
        "minecraft:iron_ingot": { "protocol_id": 1018 }
    } },
    "minecraft:menu": { "entries": {
        "minecraft:blast_furnace": { "protocol_id": 10 }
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

fn start_furnace_server(
    dir: &std::path::Path,
    edits: &[(i32, i32, i32, u32)],
) -> (TestServer, std::collections::HashMap<String, u32>) {
    let (table_json, ids) = furnace_registry_table();
    let reports_dir = dir.join("reports");
    std::fs::create_dir_all(&reports_dir).expect("reports");
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, table_json).expect("table");
    let report = reports_dir.join("registries.json");
    std::fs::write(&report, FURNACE_REGISTRIES).expect("report");

    let items = reports_dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for name in ["raw_iron", "iron_ingot"] {
        std::fs::write(
            items.join(format!("{name}.json")),
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        )
        .expect("item");
    }
    // Coal burns 1,600 ticks, halved in a blast furnace, as the official data says.
    std::fs::write(
        items.join("coal.json"),
        r#"{"components":{"minecraft:max_stack_size":64,"minecraft:cooking_fuel":{"burn_time":"minecraft:cooking/time_coal","speed_multiplier":"minecraft:cooking/speed_default"}}}"#,
    )
    .expect("coal");
    let data = dir.join("data/minecraft");
    for (path, text) in [
        (
            "context_int_provider/cooking/time_coal.json",
            r#"{"type":"minecraft:div","left":1600,"right":{"type":"minecraft:conditional","condition":"minecraft:block/fast_cooking","on_false":1,"on_true":2}}"#,
        ),
        (
            "context_float_provider/cooking/speed_default.json",
            r#"{"type":"minecraft:conditional","condition":"minecraft:block/fast_cooking","on_false":1.0,"on_true":2.0}"#,
        ),
        (
            "predicate/block/fast_cooking.json",
            r#"{"type":"minecraft:match_block","blocks":["minecraft:smoker","minecraft:blast_furnace"]}"#,
        ),
    ] {
        let file = data.join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
        std::fs::write(file, text).expect("formula");
    }

    let recipes_dir = dir.join("data/minecraft/recipe");
    std::fs::create_dir_all(&recipes_dir).expect("recipes");
    // Fast 10-tick recipe (5 ticks in blast furnace) so the integration test finishes quickly.
    std::fs::write(
        recipes_dir.join("fast_blast_iron.json"),
        r#"{
            "type": "minecraft:blasting",
            "cookingtime": 10,
            "experience": 0.7,
            "ingredient": "minecraft:raw_iron",
            "result": {"id": "minecraft:iron_ingot"}
        }"#,
    )
    .expect("blast recipe");
    // Keep at least one crafting recipe so Recipes::load treats the directory as non-empty.
    std::fs::write(
        recipes_dir.join("dummy_craft.json"),
        r#"{
            "type": "minecraft:crafting_shapeless",
            "ingredients": ["minecraft:coal"],
            "result": {"id": "minecraft:coal", "count": 1}
        }"#,
    )
    .expect("dummy recipe");

    std::fs::write(
        dir.join("ops.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Smelter","level":4,"bypassesPlayerLimit":false}}]"#,
            crate::net::identity::uuid_text(&offline_uuid("Smelter")),
        ),
    )
    .expect("ops");

    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).expect("world dir");
    if !edits.is_empty() {
        let (mut journal, _) =
            Journal::open(&crate::storage::world_files::WorldFiles::new(&world_dir).journal_path())
                .expect("journal");
        for &(x, y, z, state) in edits {
            journal
                .append(BlockEdit { x, y, z, state })
                .expect("append");
        }
        journal.sync().expect("sync");
    }

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.world_dir = world_dir;
    config.ops_file = dir.join("ops.json");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.game_mode = crate::server::join::GameMode::Survival;
    config.generation_workers = 2;
    config.online_mode = false;
    config.view_distance = 2;
    let shutdown = Arc::new(AtomicBool::new(false));
    let running = Arc::clone(&shutdown);
    let (ready_tx, ready_rx) = mpsc::channel();
    let thread = thread::spawn(move || {
        crate::server::run(config, running, None, move |addr| {
            let _ = ready_tx.send(addr);
        })
    });
    let address = ready_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("server started");
    (
        TestServer {
            address,
            shutdown,
            thread: Some(thread),
            dir: None,
        },
        ids,
    )
}

type FSlot = Option<(u32, u32)>;

fn parse_content(body: &[u8]) -> (u32, Vec<FSlot>) {
    let (wid, mut i) = read_varint(body).unwrap().unwrap();
    let (_, n) = read_varint(&body[i..]).unwrap().unwrap();
    i += n;
    let (count, n) = read_varint(&body[i..]).unwrap().unwrap();
    i += n;
    let mut slots = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let (c, n) = read_varint(&body[i..]).unwrap().unwrap();
        i += n;
        if c == 0 {
            slots.push(None);
        } else {
            let (item, n) = read_varint(&body[i..]).unwrap().unwrap();
            i += n;
            let (_, n) = read_varint(&body[i..]).unwrap().unwrap();
            i += n;
            let (_, n) = read_varint(&body[i..]).unwrap().unwrap();
            i += n;
            slots.push(Some((item, c)));
        }
    }
    (wid, slots)
}

fn next_content(client: &mut Client, wid: u32) -> Vec<FSlot> {
    loop {
        let pkt = receive_until(client, play::clientbound::CONTAINER_SET_CONTENT);
        let (got, slots) = parse_content(&pkt.body);
        if got == wid {
            return slots;
        }
    }
}

fn send_click(client: &mut Client, wid: u32, slot: i16, button: i8, mode: u32) {
    let mut body = Vec::new();
    put_varint(wid, &mut body);
    put_varint(0x7ffe, &mut body);
    body.extend(slot.to_be_bytes());
    body.push(button as u8);
    put_varint(mode, &mut body);
    put_varint(0, &mut body);
    body.push(0);
    client.send(play::serverbound::CONTAINER_CLICK, &body);
}

fn use_at(client: &mut Client, pos: (i32, i32, i32), seq: u32) {
    let body = encode_use_item_on(&UseItemOn {
        hand: 0,
        pos,
        face: 1,
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: seq,
    });
    client.send(play::serverbound::USE_ITEM_ON, &body);
}

#[test]
fn blast_furnace_smelts_autonomously_persists_and_drops_on_break() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let _cleanup = TempDir(dir.clone());
    let (_, ids) = furnace_registry_table();
    let y = crate::server::world::terrain::surface_y(crate::world::Generator::new(0), 0, 0);
    let pos = (2, y, 0);
    let edits = [(
        pos.0,
        pos.1,
        pos.2,
        ids["minecraft:blast_furnace[facing=north,lit=false]"],
    )];

    {
        let (server, _) = start_furnace_server(&dir, &edits);
        let mut client = join_playing(server.address, "Smelter");
        let _ = spawn_position(&mut client);
        receive_until(&mut client, play::clientbound::LEVEL_CHUNK_WITH_LIGHT);

        run_command(&mut client, "give @s raw_iron 1");
        receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
        run_command(&mut client, "give @s coal 1");
        receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);

        use_at(&mut client, pos, 1);
        let open = receive_until(&mut client, play::clientbound::OPEN_SCREEN);
        let (wid, n1) = read_varint(&open.body).unwrap().unwrap();
        let (menu, _) = read_varint(&open.body[n1..]).unwrap().unwrap();
        assert_eq!(menu, 10, "minecraft:blast_furnace");
        assert_eq!(next_content(&mut client, wid).len(), 39);

        // Shift-click raw_iron (slot 30 -> input 0) and coal (slot 31 -> fuel 1), then close immediately!
        send_click(&mut client, wid, 30, 0, 1);
        let _ = next_content(&mut client, wid);
        send_click(&mut client, wid, 31, 0, 1);
        let _ = next_content(&mut client, wid);
        let mut close = Vec::new();
        put_varint(wid, &mut close);
        client.send(play::serverbound::CONTAINER_CLOSE, &close);

        // Wait for lit=true block update and >5 ticks (400ms) while closed!
        let lit_upd = receive_until(&mut client, play::clientbound::BLOCK_UPDATE);
        let (lit_state, _) = read_varint(&lit_upd.body[8..]).unwrap().unwrap();
        assert_eq!(
            lit_state,
            ids["minecraft:blast_furnace[facing=north,lit=true]"]
        );
        thread::sleep(Duration::from_millis(500));

        // Reopen -> iron_ingot must already be finished in slot 2!
        use_at(&mut client, pos, 2);
        let open2 = receive_until(&mut client, play::clientbound::OPEN_SCREEN);
        let (wid2, _) = read_varint(&open2.body).unwrap().unwrap();
        let slots = next_content(&mut client, wid2);
        assert_eq!(slots[0], None);
        assert_eq!(slots[2], Some((1018, 1)), "iron_ingot smelted while closed");
    }

    // Restart server -> verify iron_ingot persisted, then break and check drop!
    let (server2, _) = start_furnace_server(&dir, &[]);
    let mut client = join_playing(server2.address, "Smelter");
    let _ = spawn_position(&mut client);
    receive_until(&mut client, play::clientbound::LEVEL_CHUNK_WITH_LIGHT);
    use_at(&mut client, pos, 1);
    let open = receive_until(&mut client, play::clientbound::OPEN_SCREEN);
    let (wid, _) = read_varint(&open.body).unwrap().unwrap();
    let slots = next_content(&mut client, wid);
    assert_eq!(slots[2], Some((1018, 1)), "smelted output survived restart");

    let mut close = Vec::new();
    put_varint(wid, &mut close);
    client.send(play::serverbound::CONTAINER_CLOSE, &close);
    run_command(&mut client, "gamemode creative");
    receive_until(&mut client, play::clientbound::GAME_EVENT);
    let dig = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos,
        face: 1,
        sequence: 2,
    });
    client.send(play::serverbound::PLAYER_ACTION, &dig);
    let drop_pkt = receive_until(&mut client, play::clientbound::ADD_ENTITY);
    assert!(!drop_pkt.body.is_empty(), "breaking furnace drops contents");
}
