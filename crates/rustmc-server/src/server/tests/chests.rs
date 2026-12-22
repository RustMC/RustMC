//! End-to-end tests of chests, double chests, and barrels over real loopback
//! connections: opening, two-player synchronization, Block Event lid counts,
//! blocked lids, barrel `open` state, breaking drops, explosions, and
//! persistence across restart.
//!
//! Why: two players in one chest are the usual way to double items.

use super::*;
use crate::discovery_java::actions::{
    PlayerAction, PlayerActionStatus, UseItemOn, encode_player_action, encode_use_item_on,
};
use crate::java_wire::unpack_block_position;
use crate::storage::journal::{BlockEdit, Edit, Journal};

fn chest_registry_table() -> (String, std::collections::HashMap<String, u32>) {
    use crate::server::world::flat::Block;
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
        "minecraft:chest[facing=north,type=single,waterlogged=false]",
        "minecraft:chest[facing=north,type=right,waterlogged=false]",
        "minecraft:chest[facing=north,type=left,waterlogged=false]",
        "minecraft:barrel[facing=up,open=false]",
        "minecraft:barrel[facing=up,open=true]",
        "minecraft:oak_slab[type=double,waterlogged=false]",
    ] {
        states.insert(name.to_owned(), serde_json::json!(next_id));
        ids.insert(name.to_owned(), next_id);
        next_id += 1;
    }
    let single = ids["minecraft:chest[facing=north,type=single,waterlogged=false]"];
    states.insert("minecraft:chest".to_owned(), serde_json::json!(single));
    let biomes = crate::server::world::flat::biome_ids();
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

const CHEST_REGISTRIES: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 },
        "minecraft:dirt": { "protocol_id": 28 },
        "minecraft:chest": { "protocol_id": 245 }
    } },
    "minecraft:block": { "entries": {
        "minecraft:chest": { "protocol_id": 245 }
    } },
    "minecraft:menu": { "entries": {
        "minecraft:generic_9x3": { "protocol_id": 2 },
        "minecraft:generic_9x6": { "protocol_id": 5 }
    } },
    "minecraft:sound_event": { "entries": {
        "minecraft:block.chest.open": { "protocol_id": 310 },
        "minecraft:block.chest.close": { "protocol_id": 309 },
        "minecraft:block.barrel.open": { "protocol_id": 120 },
        "minecraft:block.barrel.close": { "protocol_id": 119 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:creeper": { "protocol_id": 32 },
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } }
}"#;

fn start_chest_server(
    dir: &std::path::Path,
    edits: &[(i32, i32, i32, u32)],
) -> (TestServer, std::collections::HashMap<String, u32>) {
    let (table_json, ids) = chest_registry_table();
    let reports_dir = dir.join("reports");
    std::fs::create_dir_all(&reports_dir).expect("reports");
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, table_json).expect("table");
    let report = reports_dir.join("registries.json");
    std::fs::write(&report, CHEST_REGISTRIES).expect("report");

    let items = reports_dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for name in ["stone", "dirt", "chest"] {
        std::fs::write(
            items.join(format!("{name}.json")),
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        )
        .expect("item");
    }

    std::fs::write(
        dir.join("ops.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Alpha","level":4,"bypassesPlayerLimit":false}},{{"uuid":"{}","name":"Beta","level":4,"bypassesPlayerLimit":false}}]"#,
            crate::net::identity::uuid_text(&offline_uuid("Alpha")),
            crate::net::identity::uuid_text(&offline_uuid("Beta")),
        ),
    )
    .expect("ops");

    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).expect("world dir");
    if !edits.is_empty() {
        let (mut journal, _) = Journal::open(
            &crate::storage::world_files::WorldFiles::new(&world_dir).journal_directory(),
        )
        .expect("journal");
        for &(x, y, z, state) in edits {
            journal
                .append(&Edit::Block(BlockEdit { x, y, z, state }))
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

type SlotItem = Option<(u32, u32)>;

fn parse_content(body: &[u8]) -> (u32, Vec<SlotItem>) {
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

fn next_content(client: &mut Client, wid: u32) -> Vec<SlotItem> {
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
fn chests_sync_between_two_players_block_lids_persist_and_drop_on_break() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let _cleanup = TempDir(dir.clone());
    let (_, ids) = chest_registry_table();
    let y = crate::server::world::flat::SURFACE_Y;
    let single_pos = (2, y, 0);
    let blocked_pos = (2, y, 2);
    let double_right = (1, y, 2);
    let double_left = (0, y, 2);
    let barrel_pos = (0, y, 3);

    let edits = [
        (
            single_pos.0,
            single_pos.1,
            single_pos.2,
            ids["minecraft:chest[facing=north,type=single,waterlogged=false]"],
        ),
        (
            single_pos.0,
            single_pos.1 + 1,
            single_pos.2,
            ids["minecraft:air"],
        ),
        (
            blocked_pos.0,
            blocked_pos.1,
            blocked_pos.2,
            ids["minecraft:chest[facing=north,type=single,waterlogged=false]"],
        ),
        (
            blocked_pos.0,
            blocked_pos.1 + 1,
            blocked_pos.2,
            ids["minecraft:oak_slab[type=double,waterlogged=false]"],
        ),
        (
            double_right.0,
            double_right.1,
            double_right.2,
            ids["minecraft:chest[facing=north,type=right,waterlogged=false]"],
        ),
        (
            double_left.0,
            double_left.1,
            double_left.2,
            ids["minecraft:chest[facing=north,type=left,waterlogged=false]"],
        ),
        (
            double_right.0,
            double_right.1 + 1,
            double_right.2,
            ids["minecraft:air"],
        ),
        (
            double_left.0,
            double_left.1 + 1,
            double_left.2,
            ids["minecraft:air"],
        ),
        (
            barrel_pos.0,
            barrel_pos.1,
            barrel_pos.2,
            ids["minecraft:barrel[facing=up,open=false]"],
        ),
    ];

    {
        let (server, _) = start_chest_server(&dir, &edits);
        let mut alpha = join_playing(server.address, "Alpha");
        let _ = spawn_position(&mut alpha);
        receive_until(&mut alpha, play::clientbound::LEVEL_CHUNK_WITH_LIGHT);
        let mut beta = join_playing(server.address, "Beta");
        let _ = spawn_position(&mut beta);
        receive_until(&mut beta, play::clientbound::LEVEL_CHUNK_WITH_LIGHT);

        // Give Alpha 12 stone.
        run_command(&mut alpha, "give @s stone 12");
        receive_until(&mut alpha, play::clientbound::CONTAINER_SET_SLOT);

        // Blocked chest (double slab above) must NOT open (only acknowledges sequence).
        use_at(&mut alpha, blocked_pos, 1);
        let ack = receive_until(&mut alpha, play::clientbound::BLOCK_CHANGED_ACK);
        assert_eq!(read_varint(&ack.body).unwrap().unwrap().0, 1);

        // Both Alpha and Beta open the single chest; lid event goes 1 -> 2.
        use_at(&mut alpha, single_pos, 2);
        let open_a = receive_until(&mut alpha, play::clientbound::OPEN_SCREEN);
        let (wid_a, n1) = read_varint(&open_a.body).unwrap().unwrap();
        let (menu_a, _) = read_varint(&open_a.body[n1..]).unwrap().unwrap();
        assert_eq!(menu_a, 2); // generic_9x3
        let _ = next_content(&mut alpha, wid_a);
        let ev1_a = receive_until(&mut alpha, play::clientbound::BLOCK_EVENT);
        assert_eq!(
            ev1_a.body[8..10],
            [1, 1],
            "alpha sees 1 viewer on chest lid"
        );
        let ev1_b = receive_until(&mut beta, play::clientbound::BLOCK_EVENT);
        assert_eq!(ev1_b.body[8..10], [1, 1], "beta sees 1 viewer on chest lid");

        use_at(&mut beta, single_pos, 1);
        let open_b = receive_until(&mut beta, play::clientbound::OPEN_SCREEN);
        let (wid_b, _) = read_varint(&open_b.body).unwrap().unwrap();
        let _ = next_content(&mut beta, wid_b);
        let ev2 = receive_until(&mut alpha, play::clientbound::BLOCK_EVENT);
        assert_eq!(ev2.body[8..10], [1, 2], "2 viewers on chest lid");

        // Alpha shift-clicks 12 stone from hotbar 0 (slot 54) into chest slot 0.
        send_click(&mut alpha, wid_a, 54, 0, 1);
        let slots_a = next_content(&mut alpha, wid_a);
        assert_eq!(slots_a[0], Some((1, 12)));
        // Beta receives a Set Container Slot update for slot 0!
        let sync_b = receive_until(&mut beta, play::clientbound::CONTAINER_SET_SLOT);
        let (got_w, n1) = read_varint(&sync_b.body).unwrap().unwrap();
        let (_, n2) = read_varint(&sync_b.body[n1..]).unwrap().unwrap();
        let got_slot = i16::from_be_bytes([sync_b.body[n1 + n2], sync_b.body[n1 + n2 + 1]]);
        assert_eq!((got_w, got_slot), (wid_b, 0));

        // Double chest opens as 54-slot generic_9x6 (menu 5).
        use_at(&mut beta, double_left, 2);
        let open_dbl = receive_until(&mut beta, play::clientbound::OPEN_SCREEN);
        let (wid_dbl, n1) = read_varint(&open_dbl.body).unwrap().unwrap();
        let (menu_dbl, _) = read_varint(&open_dbl.body[n1..]).unwrap().unwrap();
        assert_eq!(menu_dbl, 5);
        assert_eq!(next_content(&mut beta, wid_dbl).len(), 90);

        // Barrel toggles open=true on open and open=false on close.
        use_at(&mut beta, barrel_pos, 3);
        let open_bar = receive_until(&mut beta, play::clientbound::OPEN_SCREEN);
        let (wid_bar, _) = read_varint(&open_bar.body).unwrap().unwrap();
        let _ = next_content(&mut beta, wid_bar);
        let upd_open = receive_until(&mut alpha, play::clientbound::BLOCK_UPDATE);
        let pos_u =
            unpack_block_position(i64::from_be_bytes(upd_open.body[..8].try_into().unwrap()));
        let (state_u, _) = read_varint(&upd_open.body[8..]).unwrap().unwrap();
        assert_eq!(pos_u, barrel_pos);
        assert_eq!(state_u, ids["minecraft:barrel[facing=up,open=true]"]);

        let mut close_bar = Vec::new();
        put_varint(wid_bar, &mut close_bar);
        beta.send(play::serverbound::CONTAINER_CLOSE, &close_bar);
        let upd_close = receive_until(&mut alpha, play::clientbound::BLOCK_UPDATE);
        let (state_c, _) = read_varint(&upd_close.body[8..]).unwrap().unwrap();
        assert_eq!(state_c, ids["minecraft:barrel[facing=up,open=false]"]);
    }

    // Restart server on the same world dir -> verify 12 stone persisted, then break and check drop!
    let (server2, _) = start_chest_server(&dir, &[]);
    let mut alpha = join_playing(server2.address, "Alpha");
    let _ = spawn_position(&mut alpha);
    receive_until(&mut alpha, play::clientbound::LEVEL_CHUNK_WITH_LIGHT);
    use_at(&mut alpha, single_pos, 1);
    let open = receive_until(&mut alpha, play::clientbound::OPEN_SCREEN);
    let (wid, _) = read_varint(&open.body).unwrap().unwrap();
    let slots = next_content(&mut alpha, wid);
    assert_eq!(slots[0], Some((1, 12)), "chest contents survived restart");

    let mut close = Vec::new();
    put_varint(wid, &mut close);
    alpha.send(play::serverbound::CONTAINER_CLOSE, &close);
    run_command(&mut alpha, "gamemode creative");
    receive_until(&mut alpha, play::clientbound::GAME_EVENT);
    let dig = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos: single_pos,
        face: 1,
        sequence: 2,
    });
    alpha.send(play::serverbound::PLAYER_ACTION, &dig);
    let drop_pkt = receive_until(&mut alpha, play::clientbound::ADD_ENTITY);
    assert!(
        !drop_pkt.body.is_empty(),
        "breaking chest drops stored items"
    );
}

#[test]
fn a_chest_with_an_unreadable_stack_does_not_break() {
    use crate::storage::nbt::{Tag, compound};
    let dir = temp_dir();
    let guard = TempDir(dir.clone());
    std::fs::create_dir_all(&dir).expect("dir");
    let (_, ids) = chest_registry_table();
    let chest = ids["minecraft:chest[facing=north,type=single,waterlogged=false]"];
    let top = crate::server::world::flat::SURFACE_Y;
    let pos = (2, top, 0);
    let unknown = compound(&[
        ("Slot", Tag::Byte(4)),
        ("id", Tag::String("minecraft:from_the_future".to_owned())),
        ("count", Tag::Int(3)),
    ]);
    let entity = compound(&[
        ("id", Tag::String("minecraft:chest".to_owned())),
        ("x", Tag::Int(pos.0)),
        ("y", Tag::Int(pos.1)),
        ("z", Tag::Int(pos.2)),
        ("Items", Tag::List(vec![unknown.clone()])),
    ]);
    let files = crate::storage::world_files::WorldFiles::new(&dir.join("world"));
    let (mut journal, _) = Journal::open(&files.journal_directory()).expect("journal");
    let edit = BlockEdit {
        x: pos.0,
        y: pos.1,
        z: pos.2,
        state: chest,
    };
    journal.append(&Edit::Block(edit)).expect("block");
    journal
        .append(&Edit::Set { pos, tag: entity })
        .expect("chest");
    journal.sync().expect("sync");
    drop(journal);

    let (server, _) = start_chest_server(&dir, &[]);
    let mut client = join_playing(server.address, "Alpha");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    run_command(&mut client, "gamemode creative");
    move_to(&mut client, [0.5, f64::from(top), 0.5], true);
    let dig = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos,
        face: 1,
        sequence: 9,
    });
    client.send(play::serverbound::PLAYER_ACTION, &dig);
    while !next_message(&mut client).contains("cannot be broken") {}
    drop(client);
    drop(server);

    let tables = crate::chunk_adapter::RegistryTables::from_provisioned(&chest_registry_table().0)
        .expect("tables");
    let column = files.load_column(0, 0, &tables).expect("load");
    assert_eq!(column.expect("saved").get(2, top, 0), Some(chest));
    let saved = files.load_chunk_containers(0, 0, |_| None).expect("load");
    let kept = saved.into_iter().find(|(at, _)| *at == pos).expect("chest");
    assert_eq!(kept.1.kept[0].tag, unknown);
    drop(guard);
}

#[test]
fn a_creeper_blows_what_a_chest_holds_out_of_it() {
    use crate::storage::containers::{ContainerData, container_tag};
    let dir = temp_dir();
    let guard = TempDir(dir.clone());
    std::fs::create_dir_all(&dir).expect("dir");
    let (table, ids) = chest_registry_table();
    let state = ids["minecraft:chest[facing=north,type=single,waterlogged=false]"];
    let top = crate::server::world::flat::SURFACE_Y;
    let pos = (4, top, 4);
    let mut data = ContainerData::empty("minecraft:chest");
    data.slots[3] = crate::item::ItemStack::try_new("minecraft:stone", 12, 64).ok();
    let files = crate::storage::world_files::WorldFiles::new(&dir.join("world"));
    let (mut journal, _) = Journal::open(&files.journal_directory()).expect("journal");
    let (x, y, z) = pos;
    for edit in [
        Edit::Block(BlockEdit { x, y, z, state }),
        Edit::Set {
            pos,
            tag: container_tag(pos, &data),
        },
    ] {
        journal.append(&edit).expect("append");
    }
    journal.sync().expect("sync");
    drop(journal);

    let (server, _) = start_chest_server(&dir, &[]);
    let mut client = join_playing(server.address, "Alpha");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    move_to(&mut client, [1.5, f64::from(top), 4.5], true);
    run_command(&mut client, &format!("summon creeper 3.0 {top} 4.5"));
    receive_until(&mut client, play::clientbound::EXPLODE);
    drop(client);
    drop(server);

    let tables = crate::chunk_adapter::RegistryTables::from_provisioned(&table).expect("tables");
    let column = files.load_column(0, 0, &tables).expect("load");
    let left = column.expect("saved").get(4, top, 4);
    assert_eq!(left, Some(tables.air_state()));
    let chests = files.load_chunk_containers(0, 0, |_| Some(64));
    assert_eq!(chests.expect("load").len(), 0, "nothing stays in the file");
    let mut stones = 0;
    for chunk in [(0, 0), (-1, 0), (0, -1), (-1, -1)] {
        for item in files
            .load_entities(chunk)
            .expect("load")
            .unwrap_or_default()
        {
            let stack = item.get("Item").expect("an item");
            assert_eq!(
                stack.get("id").and_then(|id| id.as_str()),
                Some("minecraft:stone")
            );
            stones += stack
                .get("count")
                .and_then(|count| count.as_i32())
                .unwrap_or(1);
        }
    }
    assert_eq!(stones, 12);
    drop(guard);
}

#[test]
fn two_placed_chests_are_one_until_one_breaks() {
    let dir = temp_dir();
    let guard = TempDir(dir.clone());
    std::fs::create_dir_all(&dir).expect("dir");
    let (server, ids) = start_chest_server(&dir, &[]);
    let chest =
        |kind: &str| ids[&format!("minecraft:chest[facing=north,type={kind},waterlogged=false]")];
    let top = crate::server::world::flat::SURFACE_Y;
    let (west, east) = ((2, top, 2), (3, top, 2));
    let mut client = join_playing(server.address, "Alpha");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    move_to(&mut client, [2.5, f64::from(top), 0.5], true);
    run_command(&mut client, "give @s chest 2");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
    let next_block = |client: &mut Client| {
        let update = receive_until(client, play::clientbound::BLOCK_UPDATE).body;
        let pos = i64::from_be_bytes(update[..8].try_into().expect("position"));
        let (state, _) = read_varint(&update[8..]).unwrap().unwrap();
        (unpack_block_position(pos), state)
    };

    use_at(&mut client, (2, top - 1, 2), 1);
    assert_eq!(next_block(&mut client), (west, chest("single")));
    use_at(&mut client, (3, top - 1, 2), 2);
    // The other is counter-clockwise of the way both face: this is the right half.
    assert_eq!(next_block(&mut client), (east, chest("right")));
    assert_eq!(next_block(&mut client), (west, chest("left")));

    use_at(&mut client, west, 3);
    let open = receive_until(&mut client, play::clientbound::OPEN_SCREEN).body;
    let (window, _) = read_varint(&open).unwrap().unwrap();
    const PLAYER_SLOTS: usize = 36;
    let slots = next_content(&mut client, window);
    assert_eq!(slots.len(), 2 * 27 + PLAYER_SLOTS);
    let mut close = Vec::new();
    put_varint(window, &mut close);
    client.send(play::serverbound::CONTAINER_CLOSE, &close);

    run_command(&mut client, "gamemode creative");
    receive_until(&mut client, play::clientbound::GAME_EVENT);
    let dig = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos: east,
        face: 1,
        sequence: 4,
    });
    client.send(play::serverbound::PLAYER_ACTION, &dig);
    assert_eq!(next_block(&mut client).0, east);
    assert_eq!(next_block(&mut client), (west, chest("single")));
    drop((client, server));
    drop(guard);
}
