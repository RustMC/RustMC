//! Real-connection test for Part 1: placing a block that schedules a tick
//! writes `fluid_ticks` to the saved chunk NBT in the official 26.3 format,
//! and restarting the server loads and runs the saved tick.

use super::*;
use crate::chunk_adapter::RegistryTables;
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::storage::world_files::WorldFiles;
use std::time::Instant;

fn tick_registry_table() -> String {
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
    add("minecraft:lava[level=0]", Some("minecraft:lava"));
    for level in 1..=15 {
        add(&format!("minecraft:lava[level={level}]"), None);
    }
    add("minecraft:water[level=0]", Some("minecraft:water"));
    for level in 1..=15 {
        add(&format!("minecraft:water[level={level}]"), None);
    }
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

const TICK_REGISTRIES_REPORT: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 },
        "minecraft:lava": { "protocol_id": 10 },
        "minecraft:sand": { "protocol_id": 12 }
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

fn start_tick_server(dir: &std::path::Path) -> TestServer {
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, tick_registry_table()).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, TICK_REGISTRIES_REPORT).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for item in ["stone", "lava", "sand"] {
        std::fs::write(
            items.join(format!("{item}.json")),
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        )
        .expect("item");
    }
    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.ops_file = dir.join("ops.json");
    config.game_mode = game_mode_for_tests();
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 2;
    config.motd = "tick-test".to_owned();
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

#[test]
fn scheduled_fluid_tick_persists_across_shutdown_and_runs_after_restart() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let tables = RegistryTables::from_provisioned(&tick_registry_table()).expect("tables");
    let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), TICK_REGISTRIES_REPORT)
        .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    let generator = crate::world::Generator::new(0);
    let top = crate::server::world::terrain::surface_y(generator, 2, 0);
    let ground = (2, top - 1, 0);
    let target = (2, top, 0);

    {
        let server = start_tick_server(&dir);
        let mut client = join_playing(server.address, "Ticker");
        receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
        let mut slot = 36i16.to_be_bytes().to_vec();
        let lava = ItemStack::try_new("minecraft:lava", 1, 64).expect("stack");
        crate::protocol::slot::encode_slot(&Some(lava), &ids, &dynamic, &mut slot).expect("slot");
        client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &slot);
        client.send(play::serverbound::USE_ITEM_ON, &use_item_on(ground, 1, 5));
        let update = receive_until(&mut client, play::clientbound::BLOCK_UPDATE);
        assert_eq!(block_update_of(&update).0, target);
        // Shut down well before the 30-tick (1.5 s) lava delay elapses.
        drop(client);
        drop(server);
    }

    let files = WorldFiles::new(&dir.join("world"));
    let saved = files
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved chunk");
    assert!(
        saved
            .fluid_ticks()
            .iter()
            .any(|tick| tick.target == "minecraft:lava"
                && (tick.x, tick.y, tick.z) == target
                && tick.delay > 0
                && tick.delay <= 30),
        "expected pending lava fluid_tick in saved chunk, got {:?}",
        saved.fluid_ticks()
    );

    {
        // Restart and wait until the saved tick runs: the client sees lava
        // appear next to the source. Waiting on the event, not a fixed sleep,
        // keeps slow CI runners from failing.
        let server = start_tick_server(&dir);
        let mut client = join_playing(server.address, "Ticker");
        receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
        let neighbours = [
            (target.0 - 1, target.1, target.2),
            (target.0 + 1, target.1, target.2),
            (target.0, target.1, target.2 - 1),
            (target.0, target.1, target.2 + 1),
            (target.0, target.1 - 1, target.2),
        ];
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut spread_seen = false;
        while !spread_seen && Instant::now() < deadline {
            let packet = client.receive();
            if packet.id == play::clientbound::BLOCK_UPDATE {
                let (pos, state) = block_update_of(&packet);
                spread_seen = neighbours.contains(&pos)
                    && tables
                        .state_name(state)
                        .is_some_and(|name| name.starts_with("minecraft:lava"));
            }
        }
        assert!(
            spread_seen,
            "the saved lava tick did not run within 15 s after restart"
        );
        drop(client);
        drop(server);
    }

    let after = files
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved chunk");
    let lava_spread = [
        (target.0 - 1, target.1, target.2),
        (target.0 + 1, target.1, target.2),
        (target.0, target.1, target.2 - 1),
        (target.0, target.1, target.2 + 1),
        (target.0, target.1 - 1, target.2),
    ]
    .into_iter()
    .any(|(x, y, z)| {
        x >= 0
            && z >= 0
            && after
                .get(x as usize, y, z as usize)
                .and_then(|id| tables.state_name(id))
                .is_some_and(|name| name.starts_with("minecraft:lava"))
    });
    assert!(
        lava_spread,
        "expected saved lava tick to have run and spread after restart, ticks={:?}",
        after.fluid_ticks()
    );
}
