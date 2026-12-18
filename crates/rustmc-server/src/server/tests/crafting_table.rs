//! End-to-end tests of the 3x3 crafting table window and recipe book over real
//! loopback connections.

use super::*;
use crate::discovery_java::actions::{
    PlayerAction, PlayerActionStatus, UseItemOn, encode_player_action, encode_use_item_on,
};
use crate::storage::journal::{BlockEdit, Journal};

fn ct_registry_table() -> (String, u32) {
    use crate::world::{Biome, Block};
    let mut states = serde_json::Map::new();
    let mut next_id: u32 = 0;
    for b in Block::ALL {
        let id = b as u32;
        states.insert(b.state_name().to_owned(), serde_json::json!(id));
        next_id = next_id.max(id + 1);
    }
    let ct_id = next_id;
    states.insert(
        "minecraft:crafting_table".to_owned(),
        serde_json::json!(ct_id),
    );
    next_id += 1;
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
    (json, ct_id)
}

const CT_REGISTRIES: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:oak_planks": { "protocol_id": 63 },
        "minecraft:crafting_table": { "protocol_id": 405 },
        "minecraft:iron_ingot": { "protocol_id": 1020 },
        "minecraft:iron_pickaxe": { "protocol_id": 1047 },
        "minecraft:stick": { "protocol_id": 1060 }
    } },
    "minecraft:menu": { "entries": {
        "minecraft:crafting": { "protocol_id": 12 }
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

fn start_ct_server(dir: &std::path::Path, table_pos: (i32, i32, i32)) -> TestServer {
    let (table_json, ct_id) = ct_registry_table();
    let reports_dir = dir.join("reports");
    std::fs::create_dir_all(&reports_dir).expect("reports");
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, table_json).expect("table");
    let report = reports_dir.join("registries.json");
    std::fs::write(&report, CT_REGISTRIES).expect("report");

    let items = reports_dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for (name, max) in [
        ("oak_planks", 64),
        ("crafting_table", 64),
        ("iron_ingot", 64),
        ("iron_pickaxe", 1),
        ("stick", 64),
    ] {
        std::fs::write(
            items.join(format!("{name}.json")),
            format!(r#"{{"components":{{"minecraft:max_stack_size":{max}}}}}"#),
        )
        .expect("item");
    }

    let recipes_dir = dir.join("data/minecraft/recipe");
    std::fs::create_dir_all(&recipes_dir).expect("recipes");
    std::fs::write(
        recipes_dir.join("iron_pickaxe.json"),
        r##"{
            "type": "minecraft:crafting_shaped",
            "category": "equipment",
            "pattern": ["XXX", " # ", " # "],
            "key": {"X": "minecraft:iron_ingot", "#": "minecraft:stick"},
            "result": {"id": "minecraft:iron_pickaxe", "count": 1}
        }"##,
    )
    .expect("pickaxe recipe");
    std::fs::write(
        recipes_dir.join("stick.json"),
        r##"{
            "type": "minecraft:crafting_shaped",
            "category": "misc",
            "pattern": ["#", "#"],
            "key": {"#": "minecraft:oak_planks"},
            "result": {"id": "minecraft:stick", "count": 4}
        }"##,
    )
    .expect("stick recipe");

    std::fs::write(
        dir.join("ops.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Crafter","level":4,"bypassesPlayerLimit":false}},{{"uuid":"{}","name":"Breaker","level":4,"bypassesPlayerLimit":false}}]"#,
            crate::net::identity::uuid_text(&offline_uuid("Crafter")),
            crate::net::identity::uuid_text(&offline_uuid("Breaker")),
        ),
    )
    .expect("ops");

    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).expect("world dir");
    {
        let (mut journal, _) =
            Journal::open(&crate::storage::world_files::WorldFiles::new(&world_dir).journal_path())
                .expect("journal");
        journal
            .append(BlockEdit {
                x: table_pos.0,
                y: table_pos.1,
                z: table_pos.2,
                state: ct_id,
            })
            .expect("append ct");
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
    TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: Some(TempDir(dir.to_path_buf())),
    }
}

type SlotEntry = Option<(u32, u32)>;

fn parse_container_content(body: &[u8]) -> (u32, Vec<SlotEntry>, SlotEntry) {
    let (wid, mut i) = read_varint(body).unwrap().unwrap();
    let (_state, n) = read_varint(&body[i..]).unwrap().unwrap();
    i += n;
    let (count, n) = read_varint(&body[i..]).unwrap().unwrap();
    i += n;
    let mut slots = Vec::with_capacity(count as usize + 1);
    for _ in 0..=count {
        let (c, n) = read_varint(&body[i..]).unwrap().unwrap();
        i += n;
        if c == 0 {
            slots.push(None);
        } else {
            let (item, n) = read_varint(&body[i..]).unwrap().unwrap();
            i += n;
            let (add, n) = read_varint(&body[i..]).unwrap().unwrap();
            i += n;
            let (rem, n) = read_varint(&body[i..]).unwrap().unwrap();
            i += n;
            assert_eq!((add, rem), (0, 0));
            slots.push(Some((item, c)));
        }
    }
    let cursor = slots.pop().flatten();
    (wid, slots, cursor)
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

fn next_window(client: &mut Client, wid: u32) -> (Vec<SlotEntry>, SlotEntry) {
    loop {
        let pkt = receive_until(client, play::clientbound::CONTAINER_SET_CONTENT);
        let (got_wid, slots, cursor) = parse_container_content(&pkt.body);
        if got_wid == wid {
            return (slots, cursor);
        }
    }
}

fn use_block(client: &mut Client, pos: (i32, i32, i32), seq: u32) {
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
fn crafting_table_crafts_places_recipes_and_returns_items_on_close_distance_and_break() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let base_y = crate::server::world::terrain::surface_y(crate::world::Generator::new(0), 0, 0);
    let table_pos = (2, base_y, 0);
    let server = start_ct_server(&dir, table_pos);
    let mut client = join_playing(server.address, "Crafter");
    let spawn = spawn_position(&mut client);
    receive_until(&mut client, play::clientbound::LEVEL_CHUNK_WITH_LIGHT);

    // Give Crafter items via /give (join-time window 0 content was already sent before chunks).
    run_command(&mut client, "give @s iron_ingot 6");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
    run_command(&mut client, "give @s stick 4");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
    run_command(&mut client, "give @s oak_planks 4");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);

    // 1. Open crafting table -> Open Screen (menu 12, container.crafting) + 46-slot Content.
    use_block(&mut client, table_pos, 1);
    let open = receive_until(&mut client, play::clientbound::OPEN_SCREEN);
    let (wid, n1) = read_varint(&open.body).unwrap().unwrap();
    let (menu, n2) = read_varint(&open.body[n1..]).unwrap().unwrap();
    assert_eq!(menu, 12);
    assert!(
        open.body[n1 + n2..]
            .windows(18)
            .any(|w| w == b"container.crafting")
    );

    let (slots, _) = next_window(&mut client, wid);
    assert_eq!(slots.len(), 46);

    // 2. Place Recipe: display_id 1 is iron_pickaxe (alphabetically first: iron_pickaxe, stick).
    let mut pr = Vec::new();
    put_varint(wid, &mut pr);
    put_varint(1, &mut pr);
    pr.push(0); // single craft
    client.send(play::serverbound::PLACE_RECIPE, &pr);
    let (slots, _) = next_window(&mut client, wid);
    assert_eq!(slots[0], Some((1047, 1)), "iron_pickaxe preview in slot 0");
    assert_eq!(slots[1], Some((1020, 1)));
    assert_eq!(slots[2], Some((1020, 1)));
    assert_eq!(slots[3], Some((1020, 1)));
    assert_eq!(slots[5], Some((1060, 1)));
    assert_eq!(slots[8], Some((1060, 1)));

    // Take crafted iron_pickaxe with shift-click on slot 0.
    send_click(&mut client, wid, 0, 0, 1);
    let (slots, _) = next_window(&mut client, wid);
    assert_eq!(slots[0], None);
    assert!(
        slots[10..46].contains(&Some((1047, 1))),
        "pickaxe in inventory"
    );

    // 3. Place Recipe for stick (display_id 2, 1x2 centered at slots 2 & 5 in 3x3).
    let mut pr = Vec::new();
    put_varint(wid, &mut pr);
    put_varint(2, &mut pr);
    pr.push(0);
    client.send(play::serverbound::PLACE_RECIPE, &pr);
    let (slots, _) = next_window(&mut client, wid);
    assert_eq!(slots[0], Some((1060, 4)), "4 sticks preview");
    assert_eq!(slots[2], Some((63, 1)));
    assert_eq!(slots[5], Some((63, 1)));

    // 4. Close crafting table -> 2 oak planks in grid return to inventory (total 4).
    let mut close_body = Vec::new();
    put_varint(wid, &mut close_body);
    client.send(play::serverbound::CONTAINER_CLOSE, &close_body);
    let (inv_slots, _) = next_window(&mut client, 0);
    let plank_total: u32 = inv_slots
        .iter()
        .flatten()
        .filter(|(item, _)| *item == 63)
        .map(|(_, c)| *c)
        .sum();
    assert_eq!(plank_total, 4, "grid planks returned on close");

    // 5. Walk past auto-close distance -> server sends Close Container and returns grid items.
    use_block(&mut client, table_pos, 2);
    let open2 = receive_until(&mut client, play::clientbound::OPEN_SCREEN);
    let (wid2, _) = read_varint(&open2.body).unwrap().unwrap();
    let _ = next_window(&mut client, wid2);
    let mut pr2 = Vec::new();
    put_varint(wid2, &mut pr2);
    put_varint(2, &mut pr2);
    pr2.push(0);
    client.send(play::serverbound::PLACE_RECIPE, &pr2);
    let _ = next_window(&mut client, wid2);
    for step in 1..=6 {
        move_to(
            &mut client,
            [spawn[0], spawn[1], spawn[2] + 2.0 * f64::from(step)],
            true,
        );
    }
    let closed = receive_until(&mut client, play::clientbound::CONTAINER_CLOSE);
    let (closed_wid, _) = read_varint(&closed.body).unwrap().unwrap();
    assert_eq!(closed_wid, wid2);
    let _ = next_window(&mut client, 0);

    // Move back, reopen, put items in grid, and have a second player break the table.
    for step in (0..6).rev() {
        move_to(
            &mut client,
            [spawn[0], spawn[1], spawn[2] + 2.0 * f64::from(step)],
            true,
        );
    }
    use_block(&mut client, table_pos, 3);
    let open3 = receive_until(&mut client, play::clientbound::OPEN_SCREEN);
    let (wid3, _) = read_varint(&open3.body).unwrap().unwrap();
    let _ = next_window(&mut client, wid3);
    let mut pr3 = Vec::new();
    put_varint(wid3, &mut pr3);
    put_varint(2, &mut pr3);
    pr3.push(0);
    client.send(play::serverbound::PLACE_RECIPE, &pr3);
    let _ = next_window(&mut client, wid3);

    let mut breaker = join_playing(server.address, "Breaker");
    let _ = spawn_position(&mut breaker);
    receive_until(&mut breaker, play::clientbound::LEVEL_CHUNK_WITH_LIGHT);
    run_command(&mut breaker, "gamemode creative");
    receive_until(&mut breaker, play::clientbound::GAME_EVENT);
    let dig = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos: table_pos,
        face: 1,
        sequence: 1,
    });
    breaker.send(play::serverbound::PLAYER_ACTION, &dig);
    let closed3 = receive_until(&mut client, play::clientbound::CONTAINER_CLOSE);
    let (closed_wid3, _) = read_varint(&closed3.body).unwrap().unwrap();
    assert_eq!(closed_wid3, wid3);
    let (inv_after_break, _) = next_window(&mut client, 0);
    let plank_after: u32 = inv_after_break
        .iter()
        .flatten()
        .filter(|(item, _)| *item == 63)
        .map(|(_, c)| *c)
        .sum();
    assert_eq!(plank_after, 4, "grid planks returned when table broken");
}
