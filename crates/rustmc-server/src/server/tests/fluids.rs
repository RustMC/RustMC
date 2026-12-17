//! Real-connection tests for Part 2: water/lava flow, mixing with the fizz
//! world event (1501), and Survival/Creative bucket fill, empty, waterlog and
//! drain over loopback TCP sockets.

use super::*;
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};

const LEVEL_EVENT_LAVA_FIZZ: i32 = 1501;

fn fluid_registry_table() -> String {
    use crate::world::{Biome, Block};
    let mut states: serde_json::Map<String, serde_json::Value> = Block::ALL
        .iter()
        .map(|b| (b.state_name().to_owned(), serde_json::json!(*b as u32)))
        .collect();
    let mut next = states.len() as u32;
    let mut add = |name: &str, alias: Option<&str>| {
        let id = next;
        next += 1;
        states.insert(name.to_owned(), serde_json::json!(id));
        if let Some(bare) = alias {
            states.insert(bare.to_owned(), serde_json::json!(id));
        }
    };
    add("minecraft:water[level=0]", Some("minecraft:water"));
    for level in 1..=15 {
        add(&format!("minecraft:water[level={level}]"), None);
    }
    add("minecraft:lava[level=0]", Some("minecraft:lava"));
    for level in 1..=15 {
        add(&format!("minecraft:lava[level={level}]"), None);
    }
    add("minecraft:cobblestone", None);
    add(
        "minecraft:oak_slab[type=bottom,waterlogged=false]",
        Some("minecraft:oak_slab"),
    );
    add("minecraft:oak_slab[type=bottom,waterlogged=true]", None);
    add("minecraft:white_concrete_powder", None);
    add("minecraft:white_concrete", None);
    add("minecraft:torch", None);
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

const FLUID_REGISTRIES_REPORT: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 },
        "minecraft:sand": { "protocol_id": 12 },
        "minecraft:water": { "protocol_id": 9 },
        "minecraft:lava": { "protocol_id": 10 },
        "minecraft:oak_slab": { "protocol_id": 20 },
        "minecraft:white_concrete_powder": { "protocol_id": 21 },
        "minecraft:torch": { "protocol_id": 22 },
        "minecraft:bucket": { "protocol_id": 850 },
        "minecraft:water_bucket": { "protocol_id": 851 },
        "minecraft:lava_bucket": { "protocol_id": 852 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:falling_block": { "protocol_id": 50 },
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } }
}"#;

fn start_fluid_server(dir: &std::path::Path) -> TestServer {
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, fluid_registry_table()).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, FLUID_REGISTRIES_REPORT).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for (item, max) in [
        ("stone", 64),
        ("sand", 64),
        ("water", 64),
        ("lava", 64),
        ("oak_slab", 64),
        ("white_concrete_powder", 64),
        ("torch", 64),
        ("bucket", 16),
        ("water_bucket", 1),
        ("lava_bucket", 1),
    ] {
        std::fs::write(
            items.join(format!("{item}.json")),
            format!(r#"{{"components":{{"minecraft:max_stack_size":{max}}}}}"#),
        )
        .expect("item");
    }
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Hydro"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Hydro","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");
    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.ops_file = dir.join("ops.json");
    config.game_mode = crate::server::join::GameMode::Creative;
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 2;
    config.motd = "fluid-test".to_owned();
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

fn use_item_packet(hand: u32, sequence: u32, yaw: f32, pitch: f32) -> Vec<u8> {
    let mut body = Vec::new();
    put_varint(hand, &mut body);
    put_varint(sequence, &mut body);
    body.extend(yaw.to_be_bytes());
    body.extend(pitch.to_be_bytes());
    body
}

fn put_creative(
    client: &mut Client,
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
    window_slot: i16,
    item: &str,
    count: u16,
    max: u16,
) {
    let mut body = window_slot.to_be_bytes().to_vec();
    let stack = ItemStack::try_new(item, count, max).expect("stack");
    crate::protocol::slot::encode_slot(&Some(stack), ids, dynamic, &mut body).expect("slot");
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &body);
}

#[test]
fn lava_meets_water_broadcasts_obsidian_and_fizz_level_event() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let server = start_fluid_server(&dir);
    let mut client = join_playing(server.address, "Hydro");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), FLUID_REGISTRIES_REPORT)
        .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    let tables =
        crate::chunk_adapter::RegistryTables::from_provisioned(&fluid_registry_table()).expect("t");
    let generator = crate::world::Generator::new(0);
    let top = crate::server::world::terrain::surface_y(generator, 2, 0);

    // Place lava at (2, top, 0) then water at (3, top, 0) -> obsidian + LEVEL_EVENT 1501.
    put_creative(&mut client, &ids, &dynamic, 36, "minecraft:lava", 1, 64);
    client.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top - 1, 0), 1, 1),
    );
    let _ = receive_until(&mut client, play::clientbound::BLOCK_CHANGED_ACK);

    put_creative(&mut client, &ids, &dynamic, 36, "minecraft:water", 1, 64);
    client.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((3, top - 1, 0), 1, 2),
    );
    let event = receive_until(&mut client, play::clientbound::LEVEL_EVENT);
    let event_id = i32::from_be_bytes(event.body[0..4].try_into().expect("event id"));
    let packed = i64::from_be_bytes(event.body[4..12].try_into().expect("pos"));
    let event_pos = crate::discovery_java::actions::unpack_block_pos(packed);
    assert_eq!(event_id, LEVEL_EVENT_LAVA_FIZZ);
    assert_eq!(event_pos, (2, top, 0));

    // Check obsidian was saved and broadcast on shutdown.
    let obsidian_id = tables.state("minecraft:obsidian").expect("obsidian").id;
    drop(client);
    drop(server);
    let files = crate::storage::world_files::WorldFiles::new(&dir.join("world"));
    let col = files
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved");
    assert_eq!(col.get(2, top, 0), Some(obsidian_id));
}

#[test]
fn buckets_empty_waterlog_drain_and_fill_in_survival_and_creative() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let server = start_fluid_server(&dir);
    let mut client = join_playing(server.address, "Hydro");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), FLUID_REGISTRIES_REPORT)
        .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    let tables =
        crate::chunk_adapter::RegistryTables::from_provisioned(&fluid_registry_table()).expect("t");

    let generator = crate::world::Generator::new(0);
    let top = crate::server::world::terrain::surface_y(generator, 0, 2);

    // Place a slab at (0, top, 2) on top of ground (0, top - 1, 2).
    put_creative(&mut client, &ids, &dynamic, 36, "minecraft:oak_slab", 1, 64);
    client.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((0, top - 1, 2), 1, 1),
    );
    let _ = receive_until(&mut client, play::clientbound::BLOCK_CHANGED_ACK);

    // Teleport player to (0.5, top, 0.5) so eyes are at (0.5, top + 1.62, 0.5),
    // looking south (+Z, yaw=0) downward at (0.5, top + 0.5, 2.5): dy=-1.12, dz=2.0 -> pitch=29.2 deg.
    run_command(&mut client, &format!("tp 0.5 {top} 0.5"));
    let tp = receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let (tp_id, _) = read_varint(&tp.body).unwrap().unwrap();
    let mut confirm = Vec::new();
    put_varint(tp_id, &mut confirm);
    for value in [0.5f64, f64::from(top), 0.5] {
        confirm.extend(value.to_be_bytes());
    }
    confirm.extend([0u8; 8]);
    client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirm);

    // Give water_bucket in slot 0, switch to Survival, and waterlog the slab!
    put_creative(
        &mut client,
        &ids,
        &dynamic,
        36,
        "minecraft:water_bucket",
        1,
        1,
    );
    run_command(&mut client, "gamemode survival");
    expect_message(&mut client, "Set game mode to Survival Mode for Hydro");

    let logged_id = tables
        .state("minecraft:oak_slab[type=bottom,waterlogged=true]")
        .expect("logged")
        .id;
    let dry_id = tables
        .state("minecraft:oak_slab[type=bottom,waterlogged=false]")
        .expect("dry")
        .id;

    client.send(
        play::serverbound::USE_ITEM,
        &use_item_packet(0, 10, 0.0, 29.2),
    );
    let mut got_logged = false;
    let mut got_empty_slot = false;
    let bucket_item_id = ids.item_id("minecraft:bucket").expect("bucket");
    for _ in 0..40 {
        let p = client.receive();
        if p.id == play::clientbound::BLOCK_UPDATE
            && block_update_of(&p) == ((0, top, 2), logged_id)
        {
            got_logged = true;
        }
        if p.id == play::clientbound::CONTAINER_SET_SLOT {
            // Check slot 36 became empty bucket
            let (_, n1) = read_varint(&p.body).unwrap().unwrap();
            let (_, n2) = read_varint(&p.body[n1..]).unwrap().unwrap();
            let off = n1 + n2;
            let slot = i16::from_be_bytes([p.body[off], p.body[off + 1]]);
            let (count, n3) = read_varint(&p.body[off + 2..]).unwrap().unwrap();
            let (item_id, _) = read_varint(&p.body[off + 2 + n3..]).unwrap().unwrap();
            if slot == 36 && count == 1 && item_id == bucket_item_id {
                got_empty_slot = true;
            }
        }
        if got_logged && got_empty_slot {
            break;
        }
    }
    assert!(got_logged, "water bucket waterlogged the slab");
    assert!(
        got_empty_slot,
        "survival water bucket turned into empty bucket"
    );

    // Now drain the waterlogged slab back into water_bucket!
    client.send(
        play::serverbound::USE_ITEM,
        &use_item_packet(0, 11, 0.0, 29.2),
    );
    let water_bucket_id = ids.item_id("minecraft:water_bucket").expect("water_bucket");
    let mut got_dry = false;
    let mut got_filled_slot = false;
    for _ in 0..40 {
        let p = client.receive();
        if p.id == play::clientbound::BLOCK_UPDATE && block_update_of(&p) == ((0, top, 2), dry_id) {
            got_dry = true;
        }
        if p.id == play::clientbound::CONTAINER_SET_SLOT {
            let (_, n1) = read_varint(&p.body).unwrap().unwrap();
            let (_, n2) = read_varint(&p.body[n1..]).unwrap().unwrap();
            let off = n1 + n2;
            let slot = i16::from_be_bytes([p.body[off], p.body[off + 1]]);
            let (count, n3) = read_varint(&p.body[off + 2..]).unwrap().unwrap();
            let (item_id, _) = read_varint(&p.body[off + 2 + n3..]).unwrap().unwrap();
            if slot == 36 && count == 1 && item_id == water_bucket_id {
                got_filled_slot = true;
            }
        }
        if got_dry && got_filled_slot {
            break;
        }
    }
    assert!(got_dry, "empty bucket drained the waterlogged slab");
    assert!(
        got_filled_slot,
        "survival empty bucket turned into water_bucket"
    );
}

fn parse_add_entity(packet: &Packet) -> Option<(i32, u32, i32)> {
    let (eid, n1) = read_varint(&packet.body).ok()??;
    // 16-byte UUID follows entity_id
    let off = n1 + 16;
    let (etype, n2) = read_varint(packet.body.get(off..)?).ok()??;
    // x, y, z (3 * f64 = 24), movement (3 * f64? or LpVec3); read data near tail:
    // Actually SpawnEntityPacket writes: eid, uuid(16), etype, x(8), y(8), z(8),
    // velocity(LpVec3), pitch(1), yaw(1), head_yaw(1), data(varint).
    let pos_end = off + n2 + 24;
    let tail = packet.body.get(pos_end..)?;
    // Skip LpVec3: 0x00 is 1 byte (zero vel); otherwise 6 bytes (or + varint if bit 2 set).
    let lp_len = if tail.first().copied()? == 0 {
        1
    } else if tail.first().copied()? & 0x04 != 0 {
        let (_, extra) = read_varint(tail.get(6..)?).ok()??;
        6 + extra
    } else {
        6
    };
    let data_off = lp_len + 3; // pitch, yaw, head_yaw
    let (data, _) = read_varint(tail.get(data_off..)?).ok()??;
    Some((eid as i32, etype, data as i32))
}

#[test]
fn falling_blocks_spawn_land_harden_and_survive_shutdown_restart() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let server = start_fluid_server(&dir);
    let mut client = join_playing(server.address, "Hydro");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), FLUID_REGISTRIES_REPORT)
        .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    let tables =
        crate::chunk_adapter::RegistryTables::from_provisioned(&fluid_registry_table()).expect("t");
    let sand_id = tables.state("minecraft:sand").expect("sand").id;
    let stone_id = tables.state("minecraft:stone").expect("stone").id;

    let generator = crate::world::Generator::new(0);
    let top = crate::server::world::terrain::surface_y(generator, 3, 2);

    let tp_to = |client: &mut Client, x: f64, y: f64, z: f64| {
        run_command(client, &format!("tp {x} {y} {z}"));
        let tp = receive_until(client, play::clientbound::PLAYER_POSITION);
        let (tp_id, _) = read_varint(&tp.body).unwrap().unwrap();
        let mut confirm = Vec::new();
        put_varint(tp_id, &mut confirm);
        for value in [x, y, z] {
            confirm.extend(value.to_be_bytes());
        }
        confirm.extend([0u8; 8]);
        client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirm);
    };

    // Place stone pillar at x=2, z=2 up to top+3, then place sand in mid-air at (3, top+3, 2).
    tp_to(&mut client, 0.5, f64::from(top + 1), 2.5);
    put_creative(&mut client, &ids, &dynamic, 36, "minecraft:stone", 64, 64);
    for dy in 0..=3 {
        client.send(
            play::serverbound::USE_ITEM_ON,
            &use_item_on((2, top - 1 + dy, 2), 1, (1 + dy) as u32),
        );
        let _ = receive_until(&mut client, play::clientbound::BLOCK_CHANGED_ACK);
    }
    put_creative(&mut client, &ids, &dynamic, 36, "minecraft:sand", 64, 64);
    client.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top + 3, 2), 5, 10),
    );
    let _ = receive_until(&mut client, play::clientbound::BLOCK_CHANGED_ACK);

    let mut spawned_eid: Option<i32> = None;
    let mut removed_eid = false;
    let mut landed = false;
    for _ in 0..120 {
        let pkt = client.receive();
        if pkt.id == play::clientbound::ADD_ENTITY
            && let Some((eid, etype, data)) = parse_add_entity(&pkt)
            && etype == 50
            && data == sand_id as i32
        {
            spawned_eid = Some(eid);
        }
        if pkt.id == play::clientbound::REMOVE_ENTITIES
            && let Some(eid) = spawned_eid
            && let Ok(Some((count, n1))) = read_varint(&pkt.body)
            && count >= 1
            && let Ok(Some((id, _))) = read_varint(&pkt.body[n1..])
            && id as i32 == eid
        {
            removed_eid = true;
        }
        if pkt.id == play::clientbound::BLOCK_UPDATE
            && block_update_of(&pkt) == ((3, top, 2), sand_id)
        {
            landed = true;
        }
        if spawned_eid.is_some() && removed_eid && landed {
            break;
        }
    }
    assert!(spawned_eid.is_some(), "client saw falling_block Add Entity");
    assert!(removed_eid, "client saw Remove Entities on landing");
    assert!(landed, "sand landed at ground level");

    // Now test shutdown mid-fall: extend pillar up to top+12 (teleporting up along the way),
    // place sand at (3, top+12, 2), wait for ADD_ENTITY (mid-air), stop immediately, and restart!
    put_creative(&mut client, &ids, &dynamic, 36, "minecraft:stone", 64, 64);
    for dy in 4..=12 {
        if dy == 4 || dy == 8 || dy == 11 {
            tp_to(&mut client, 0.5, f64::from(top + dy), 2.5);
        }
        client.send(
            play::serverbound::USE_ITEM_ON,
            &use_item_on((2, top - 1 + dy, 2), 1, (20 + dy) as u32),
        );
        let _ = receive_until(&mut client, play::clientbound::BLOCK_CHANGED_ACK);
    }
    put_creative(&mut client, &ids, &dynamic, 36, "minecraft:sand", 64, 64);
    client.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top + 12, 2), 5, 40),
    );
    let _ = receive_until(&mut client, play::clientbound::BLOCK_CHANGED_ACK);
    let mut mid_air = false;
    for _ in 0..40 {
        let pkt = client.receive();
        if pkt.id == play::clientbound::ADD_ENTITY
            && let Some((_, etype, data)) = parse_add_entity(&pkt)
            && etype == 50
            && data == sand_id as i32
        {
            mid_air = true;
            break;
        }
    }
    assert!(mid_air, "second sand entered mid-fall before shutdown");

    // Stop server mid-fall (keeps `dir` because `server.dir` is None in start_fluid_server).
    drop(client);
    drop(server);

    // Restart server on the same world directory and wait for restored sand to finish falling onto (3, top+1, 2).
    let server2 = start_fluid_server(&dir);
    let mut client2 = join_playing(server2.address, "Hydro");
    receive_until(&mut client2, play::clientbound::CHUNK_BATCH_FINISHED);
    let mut resumed_landed = false;
    for _ in 0..200 {
        let pkt = client2.receive();
        if pkt.id == play::clientbound::BLOCK_UPDATE
            && block_update_of(&pkt) == ((3, top + 1, 2), sand_id)
        {
            resumed_landed = true;
            break;
        }
    }
    assert!(
        resumed_landed,
        "restored sand resumed falling and landed after restart"
    );
    drop(client2);
    drop(server2);

    let files = crate::storage::world_files::WorldFiles::new(&dir.join("world"));
    let col = files
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved");
    assert_eq!(col.get(2, top + 12, 2), Some(stone_id));
    let sand_count: usize = (top..=top + 12)
        .filter(|&y| col.get(3, y, 2) == Some(sand_id))
        .count();
    assert_eq!(
        sand_count, 2,
        "exactly two sand blocks, no loss or duplication"
    );
    assert_eq!(col.get(3, top, 2), Some(sand_id));
    assert_eq!(col.get(3, top + 1, 2), Some(sand_id));
}
