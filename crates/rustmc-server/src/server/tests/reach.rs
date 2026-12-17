//! End-to-end loopback tests of wall reach and line-of-sight enforcement (#174):
//! breaking, placing (including back-face clicks), and toggling switchable blocks
//! behind solid walls vs peeking around corners and reaching through partial blocks.

use super::*;
use crate::discovery_java::actions::{
    PlayerAction, PlayerActionStatus, UseItemOn, encode_player_action, encode_use_item_on,
};
use crate::java_wire::unpack_block_position;
use crate::storage::journal::{BlockEdit, Journal};

const REACTION_MS: u64 = 600;

fn reach_registry_table() -> (String, std::collections::HashMap<String, u32>) {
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
    let extra = [
        "minecraft:lever[face=floor,facing=north,powered=false]",
        "minecraft:lever[face=floor,facing=north,powered=true]",
        "minecraft:stone_slab[type=bottom,waterlogged=false]",
    ];
    for name in extra {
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

const REACH_REGISTRIES: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 }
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
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } },
    "minecraft:sound_event": { "entries": {
        "minecraft:block.lever.click": { "protocol_id": 939 }
    } }
}"#;

fn start_reach_server(
    dir: &std::path::Path,
    edits: &[(i32, i32, i32, u32)],
) -> (TestServer, std::collections::HashMap<String, u32>) {
    let (table_json, ids) = reach_registry_table();
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, table_json).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, REACH_REGISTRIES).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    std::fs::write(
        items.join("stone.json"),
        r#"{"components":{"minecraft:max_stack_size":64}}"#,
    )
    .expect("item");
    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).expect("world dir");
    {
        let (mut journal, _) =
            Journal::open(&crate::storage::world_files::WorldFiles::new(&world_dir).journal_path())
                .expect("journal");
        for &(x, y, z, state) in edits {
            journal
                .append(BlockEdit { x, y, z, state })
                .expect("append edit");
        }
        journal.sync().expect("sync journal");
    }
    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.world_dir = world_dir;
    config.game_mode = crate::server::join::GameMode::Creative;
    config.generation_workers = 2;
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 2;
    config.motd = "reach-test".to_owned();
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
            dir: None,
        },
        ids,
    )
}

fn decode_block_update(body: &[u8]) -> ((i32, i32, i32), u32) {
    let packed = i64::from_be_bytes(body[..8].try_into().expect("pos"));
    let (state, _) = read_varint(&body[8..]).expect("varint").expect("state");
    (unpack_block_position(packed), state)
}

fn collect_for(client: &mut Client, duration: Duration) -> Vec<Packet> {
    let mut out = Vec::new();
    let deadline = std::time::Instant::now() + duration;
    let _ = client
        .stream
        .set_read_timeout(Some(Duration::from_millis(40)));
    while std::time::Instant::now() < deadline {
        if let Some(packet) = client.try_recv() {
            out.push(packet);
        }
    }
    let _ = client
        .stream
        .set_read_timeout(Some(Duration::from_secs(10)));
    out
}

#[test]
fn solid_walls_block_break_place_and_lever_use_while_partial_blocks_allow_reach() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let (_, ids) = reach_registry_table();
    let air = ids["minecraft:air"];
    let stone = ids["minecraft:stone"];
    let dirt = ids["minecraft:dirt"];
    let slab = ids["minecraft:stone_slab[type=bottom,waterlogged=false]"];
    let lever_off = ids["minecraft:lever[face=floor,facing=north,powered=false]"];
    let lever_on = ids["minecraft:lever[face=floor,facing=north,powered=true]"];

    let base_y = crate::server::world::terrain::surface_y(crate::world::Generator::new(0), 0, 0);
    let mut edits = Vec::new();
    for x in -4..=6 {
        for z in -4..=6 {
            for y in base_y..=(base_y + 5) {
                edits.push((x, y, z, air));
            }
            edits.push((x, base_y - 1, z, stone));
        }
    }
    // 3x3 stone wall at x = 2 (directly east of spawn at (0.5, base_y, 0.5)).
    for y in base_y..=(base_y + 2) {
        for z in -1..=1 {
            edits.push((2, y, z, stone));
        }
    }
    // Target dirt and lever behind the wall at x = 3.
    let wall_dirt = (3, base_y + 1, 0);
    let wall_lever = (3, base_y, 0);
    edits.push((wall_dirt.0, wall_dirt.1, wall_dirt.2, dirt));
    edits.push((wall_lever.0, wall_lever.1, wall_lever.2, lever_off));
    // Partial slab window to the west at x = -1 with target dirt behind it at x = -2.
    let slab_pos = (-1, base_y + 1, 0);
    let past_slab = (-2, base_y + 1, 0);
    edits.push((slab_pos.0, slab_pos.1, slab_pos.2, slab));
    edits.push((past_slab.0, past_slab.1, past_slab.2, dirt));

    let (server, _) = start_reach_server(&dir, &edits);
    let mut client = join_playing(server.address, "WallBot");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    let _ = collect_for(&mut client, Duration::from_millis(150));

    // 1. Breaking behind the 3x3 stone wall must be REFUSED (corrective dirt update).
    let act = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos: wall_dirt,
        face: 4,
        sequence: 1,
    });
    client.send(play::serverbound::PLAYER_ACTION, &act);
    let pkts = collect_for(&mut client, Duration::from_millis(REACTION_MS));
    let updates: Vec<_> = pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(
        updates.contains(&(wall_dirt, dirt)),
        "breaking behind wall must be refused with corrective dirt update; got {updates:?}"
    );
    assert!(
        !updates.contains(&(wall_dirt, air)),
        "block behind wall must not become air"
    );

    // 2. Toggling the lever behind the wall must be REFUSED.
    let use_lever = encode_use_item_on(&UseItemOn {
        hand: 0,
        pos: wall_lever,
        face: 4,
        cursor_x: 0.0,
        cursor_y: 0.5,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 2,
    });
    client.send(play::serverbound::USE_ITEM_ON, &use_lever);
    let pkts = collect_for(&mut client, Duration::from_millis(REACTION_MS));
    let updates: Vec<_> = pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(
        !updates.contains(&(wall_lever, lever_on)),
        "lever behind wall must not toggle; got {updates:?}"
    );

    // 3. Give stone in hotbar slot 0 and attempt placing on the BACK face (East, face 5) of wall block.
    let mut slot_pkt = Vec::new();
    slot_pkt.extend_from_slice(&36i16.to_be_bytes()); // hotbar 0
    put_varint(64, &mut slot_pkt);
    put_varint(1, &mut slot_pkt); // minecraft:stone
    slot_pkt.extend([0, 0]);
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &slot_pkt);
    let _ = collect_for(&mut client, Duration::from_millis(100));

    let back_target = (3, base_y + 2, 0);
    let back_place_air = encode_use_item_on(&UseItemOn {
        hand: 0,
        pos: (2, base_y + 2, 0),
        face: 5, // East back face -> target is air behind wall!
        cursor_x: 1.0,
        cursor_y: 0.5,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 3,
    });
    client.send(play::serverbound::USE_ITEM_ON, &back_place_air);
    let pkts = collect_for(&mut client, Duration::from_millis(REACTION_MS));
    let updates: Vec<_> = pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(
        updates.contains(&(back_target, air)) && !updates.contains(&(back_target, stone)),
        "placing on back face of wall must be refused; got {updates:?}"
    );

    // 4. Breaking behind the partial bottom slab must SUCCEED.
    let break_past_slab = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::StartedDigging,
        pos: past_slab,
        face: 5,
        sequence: 4,
    });
    client.send(play::serverbound::PLAYER_ACTION, &break_past_slab);
    let pkts = collect_for(&mut client, Duration::from_millis(REACTION_MS));
    let updates: Vec<_> = pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(
        updates.contains(&(past_slab, air)),
        "breaking behind a partial bottom slab must succeed; got {updates:?}"
    );

    drop(client);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
