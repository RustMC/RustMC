//! Unit tests and official 26.3 oracle comparison for falling blocks and
//! combined random fluid + falling-block scenes.
//!
//! Why: falling blocks are used in machines that count on exact ticks.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::sync_channel;

use crate::chunk_adapter::RegistryTables;
use crate::protocol::ids::ProtocolIds;
use crate::server::config::ServerConfig;
use crate::server::game::{Game, Rules, World};
use crate::server::items::ItemTable;
use crate::server::ops::Ops;
use crate::server::world::column::Column;
use crate::server::world::flat::Block;
use crate::server::world::flat::Flat;
use crate::server::world::store::{ChunkStore, ReadyChunk};
use crate::server::world::workers::{ChunkWorkers, ColumnSource};
use crate::storage::journal::Journal;
use crate::storage::world_files::{LevelData, WorldFiles};
use crate::vanilla::feature::BlockTags;

fn test_tables() -> Arc<RegistryTables> {
    let mut states = serde_json::Map::new();
    let mut next_id = 0u32;
    for b in Block::ALL {
        let id = b as u32;
        states.insert(b.state_name().to_owned(), serde_json::json!(id));
        next_id = next_id.max(id + 1);
    }
    let mut add = |key: &str, alias: Option<&str>| {
        let id = next_id;
        next_id += 1;
        states.insert(key.to_owned(), serde_json::json!(id));
        if let Some(a) = alias {
            states.insert(a.to_owned(), serde_json::json!(id));
        }
    };
    add("minecraft:red_sand", None);
    add("minecraft:gravel", None);
    add("minecraft:white_concrete_powder", None);
    add("minecraft:white_concrete", None);
    add("minecraft:anvil[facing=north]", Some("minecraft:anvil"));
    add("minecraft:dragon_egg", None);
    add("minecraft:torch", None);
    add("minecraft:short_grass", None);
    add("minecraft:white_carpet", None);
    add("minecraft:white_wall_banner[facing=east]", None);
    add("minecraft:snow[layers=1]", Some("minecraft:snow"));
    add("minecraft:snow[layers=2]", None);
    add("minecraft:snow[layers=8]", None);
    add(
        "minecraft:oak_slab[type=bottom,waterlogged=false]",
        Some("minecraft:oak_slab"),
    );
    add("minecraft:oak_slab[type=top,waterlogged=false]", None);
    add("minecraft:oak_fence", None);
    for l in 0..=8 {
        add(
            &format!("minecraft:water[level={l}]"),
            (l == 0).then_some("minecraft:water"),
        );
        add(
            &format!("minecraft:lava[level={l}]"),
            (l == 0).then_some("minecraft:lava"),
        );
    }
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
    Arc::new(RegistryTables::from_provisioned(&json).expect("falling tables"))
}

/// A game without players or terrain, for tests of other parts of it.
pub(in crate::server::game) fn test_game(chunks: &[(i32, i32)]) -> (Game, PathBuf) {
    empty_game(test_tables(), BlockTags::for_tests(), chunks)
}

fn empty_game(
    tables: Arc<RegistryTables>,
    block_tags: BlockTags,
    chunks: &[(i32, i32)],
) -> (Game, PathBuf) {
    // A counter, not the clock: parallel tests can read the same time (macOS
    // clocks tick in microseconds) and would then share, and delete, one folder.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rustmc-falling-test-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let manifest_path = dir.join("registries.toml");
    std::fs::write(
        &manifest_path,
        r#"version = "26.3"
[registries]
"minecraft:dimension_type" = ["minecraft:overworld"]
"minecraft:worldgen/biome" = ["minecraft:plains"]
"minecraft:damage_type" = ["minecraft:generic"]
"minecraft:chat_type" = ["minecraft:chat", "minecraft:say_command"]
"minecraft:world_clock" = ["minecraft:overworld"]
"#,
    )
    .expect("manifest");
    std::fs::write(dir.join("ops.json"), "[]").expect("ops");

    let manifest = Arc::new(crate::registry_manifest::load(&manifest_path).expect("manifest"));
    let ids = Arc::new(
        ProtocolIds::from_json_str(
            std::path::Path::new("r.json"),
            r#"{
                "minecraft:item": { "entries": {
                    "minecraft:air": { "protocol_id": 0 },
                    "minecraft:sand": { "protocol_id": 1 },
                    "minecraft:gravel": { "protocol_id": 2 },
                    "minecraft:white_concrete_powder": { "protocol_id": 3 },
                    "minecraft:anvil": { "protocol_id": 4 },
                    "minecraft:dragon_egg": { "protocol_id": 5 }
                } },
                "minecraft:data_component_type": { "entries": {} },
                "minecraft:potion": { "entries": {} },
                "minecraft:mob_effect": { "entries": {} },
                "minecraft:entity_type": { "entries": {
                    "minecraft:item": { "protocol_id": 72 },
                    "minecraft:falling_block": { "protocol_id": 50 },
                    "minecraft:player": { "protocol_id": 159 }
                } },
                "minecraft:attribute": { "entries": {} }
            }"#,
        )
        .expect("ids"),
    );
    let files = WorldFiles::new(&dir.join("world"));
    let (journal, _) = Journal::open(&files.journal_directory()).expect("journal");
    let flat = Flat::resolve(&tables).expect("flat ground");
    let source = Arc::new(ColumnSource {
        files,
        flat,
        tables: Arc::clone(&tables),
    });
    let (tx, _rx) = sync_channel(16);
    let workers = ChunkWorkers::spawn(1, Arc::clone(&source), tx).expect("workers");
    let mut store = ChunkStore::new(workers, Arc::clone(&tables));
    let air = tables.air_state();
    for &(cx, cz) in chunks {
        store.insert(ReadyChunk {
            column: Column::filled(cx, cz, air, 0),
            packet: None,
            damaged: false,
            saved: false,
            block_entities: Default::default(),
            entities: Vec::new(),
        });
    }
    let config = Arc::new(ServerConfig::with_registries(
        dir.join("m"),
        dir.join("t"),
        dir.join("r"),
    ));
    let game = Game::new(
        config,
        manifest,
        Arc::new(AtomicUsize::new(0)),
        World {
            source,
            store,
            journal,
            level: LevelData {
                seed: 0,
                world_age: 0,
                day_time: 0,
                spawn: None,
            },
            new_world: true,
        },
        Rules {
            ops: Ops::load(&dir.join("ops.json")).expect("ops"),
            items: ItemTable::default(),
            loot: None,
            block_tags,
            recipes: None,
            profiles: crate::server::profiles::Profiles::unanswered(),
            access: crate::server::access::SharedAccess::new(
                crate::server::access::AccessControl::load(
                    &dir.join("whitelist.json"),
                    &dir.join("banned-players.json"),
                    &dir.join("banned-ips.json"),
                    false,
                    false,
                    [],
                )
                .expect("lists"),
            ),
        },
        ids,
    );
    (game, dir)
}

fn step_ticks(game: &mut Game, count: u64) {
    for _ in 0..count {
        game.tick += 1;
        game.tick_scheduled();
        game.tick_falling();
        game.tick_drops();
    }
}

fn block_name(game: &Game, pos: (i32, i32, i32)) -> String {
    let id = game.store.block(pos.0, pos.1, pos.2).expect("loaded");
    game.source
        .tables
        .state_name(id)
        .expect("state name")
        .to_owned()
}

#[test]
fn landing_ticks_match_official_26_3_measurements_for_heights_1_to_16() {
    let tables = test_tables();
    let (mut game, dir) = empty_game(
        Arc::clone(&tables),
        BlockTags::for_tests(),
        &[(0, 0), (1, 0), (2, 0)],
    );
    let stone = tables.state("minecraft:stone").unwrap().id;
    let sand = tables.state("minecraft:sand").unwrap().id;
    let egg = tables.state("minecraft:dragon_egg").unwrap().id;
    let anvil = tables.state("minecraft:anvil").unwrap().id;

    let heights: [(i32, u64); 9] = [
        (1, 8),
        (2, 11),
        (3, 14),
        (4, 16),
        (5, 18),
        (6, 19),
        (8, 22),
        (12, 28),
        (16, 32),
    ];
    for x in 0..40 {
        game.set_block((x, 10, 2), stone);
    }
    for (idx, &(h, _)) in heights.iter().enumerate() {
        game.set_block((idx as i32 * 3, 11 + h, 2), sand);
    }
    game.set_block((30, 12, 2), egg); // h=1 -> t=11
    game.set_block((33, 15, 2), egg); // h=4 -> t=19
    game.set_block((36, 13, 2), anvil); // h=2 -> t=11

    let mut landed: HashMap<&str, u64> = HashMap::new();
    let mut sand_landed: HashMap<i32, u64> = HashMap::new();
    for t in 1..=35 {
        step_ticks(&mut game, 1);
        for (idx, &(h, _)) in heights.iter().enumerate() {
            if !sand_landed.contains_key(&h)
                && block_name(&game, (idx as i32 * 3, 11, 2)) == "minecraft:sand"
            {
                sand_landed.insert(h, t);
            }
        }
        if !landed.contains_key("egg1") && block_name(&game, (30, 11, 2)) == "minecraft:dragon_egg"
        {
            landed.insert("egg1", t);
        }
        if !landed.contains_key("egg4") && block_name(&game, (33, 11, 2)) == "minecraft:dragon_egg"
        {
            landed.insert("egg4", t);
        }
        if !landed.contains_key("anvil2")
            && block_name(&game, (36, 11, 2)).starts_with("minecraft:anvil")
        {
            landed.insert("anvil2", t);
        }
    }
    for &(h, expected) in &heights {
        assert_eq!(sand_landed.get(&h).copied(), Some(expected), "sand h={h}");
    }
    assert_eq!(landed.get("egg1").copied(), Some(11));
    assert_eq!(landed.get("egg4").copied(), Some(19));
    assert_eq!(landed.get("anvil2").copied(), Some(11));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn concrete_powder_hardens_in_water_and_occupied_blocks_drop_items() {
    let tables = test_tables();
    let (mut game, dir) = empty_game(
        Arc::clone(&tables),
        BlockTags::for_tests(),
        &[(0, 0), (1, 0)],
    );
    let stone = tables.state("minecraft:stone").unwrap().id;
    let water = tables.state("minecraft:water[level=0]").unwrap().id;
    let powder = tables.state("minecraft:white_concrete_powder").unwrap().id;
    let gravel = tables.state("minecraft:gravel").unwrap().id;
    let torch = tables.state("minecraft:torch").unwrap().id;
    let slab_bot = tables
        .state("minecraft:oak_slab[type=bottom,waterlogged=false]")
        .unwrap()
        .id;
    let short_grass = tables.state("minecraft:short_grass").unwrap().id;
    let snow1 = tables.state("minecraft:snow[layers=1]").unwrap().id;
    let snow2 = tables.state("minecraft:snow[layers=2]").unwrap().id;

    for x in 0..24 {
        for z in 0..8 {
            game.set_block((x, 10, z), stone);
        }
    }
    // 1. Concrete powder placed beside water (in a walled cell at z=6) hardens immediately.
    for &(wx, wz) in &[(0, 6), (1, 5), (1, 7), (2, 6)] {
        game.set_block((wx, 11, wz), stone);
    }
    game.set_block((1, 11, 6), water);
    game.set_block((2, 11, 6), powder);
    assert_eq!(block_name(&game, (2, 11, 6)), "minecraft:white_concrete");

    // 2. Concrete powder dropped into walled water hardens into white_concrete.
    for &(wx, wz) in &[(5, 6), (7, 6), (6, 5), (6, 7)] {
        game.set_block((wx, 11, wz), stone);
    }
    game.set_block((6, 11, 6), water);
    game.set_block((6, 14, 6), powder);

    // 3. Gravel dropped onto torch, bottom slab, and snow[2] breaks into gravel item drops.
    game.set_block((10, 11, 2), torch);
    game.set_block((10, 14, 2), gravel);
    game.set_block((13, 11, 2), slab_bot);
    game.set_block((13, 14, 2), gravel);
    game.set_block((16, 11, 2), snow2);
    game.set_block((16, 14, 2), gravel);

    // 4. Gravel dropped onto short_grass and snow[1] replaces them and lands as block.
    game.set_block((19, 11, 2), short_grass);
    game.set_block((19, 14, 2), gravel);
    game.set_block((22, 11, 2), snow1);
    game.set_block((22, 14, 2), gravel);

    step_ticks(&mut game, 20);
    assert_eq!(block_name(&game, (6, 11, 6)), "minecraft:white_concrete");
    assert_eq!(block_name(&game, (10, 11, 2)), "minecraft:torch");
    assert_eq!(
        block_name(&game, (13, 11, 2)),
        "minecraft:oak_slab[type=bottom,waterlogged=false]"
    );
    assert_eq!(block_name(&game, (16, 11, 2)), "minecraft:snow[layers=2]");
    assert_eq!(block_name(&game, (19, 11, 2)), "minecraft:gravel");
    assert_eq!(block_name(&game, (22, 11, 2)), "minecraft:gravel");
    let gravel_drops = game
        .drops
        .values()
        .filter(|d| d.item.stack.item() == "minecraft:gravel")
        .count();
    assert_eq!(gravel_drops, 3);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn what_a_falling_block_lands_on_decides_block_or_item() {
    let tables = test_tables();
    let (mut game, dir) = empty_game(Arc::clone(&tables), BlockTags::for_tests(), &[(0, 0)]);
    let state = |name: &str| tables.state(name).expect(name).id;
    let gravel = state("minecraft:gravel");
    // On the fence alone it becomes a block. The carpet and the full pile of
    // snow, 14/16 high, are in the way of one.
    let ground = [
        (2, "minecraft:oak_fence", None),
        (5, "minecraft:oak_fence", Some("minecraft:white_carpet")),
        (8, "minecraft:stone", Some("minecraft:snow[layers=8]")),
    ];
    for (x, below, above) in ground {
        game.set_block((x, 10, 2), state(below));
        if let Some(above) = above {
            game.set_block((x, 11, 2), state(above));
        }
        game.set_block((x, 14, 2), gravel);
    }
    step_ticks(&mut game, 30);
    assert!(game.falling.is_empty());
    assert_eq!(block_name(&game, (2, 11, 2)), "minecraft:gravel");
    assert_eq!(block_name(&game, (5, 11, 2)), "minecraft:white_carpet");
    assert_eq!(block_name(&game, (8, 11, 2)), "minecraft:snow[layers=8]");
    let items = game
        .drops
        .values()
        .filter(|drop| drop.item.stack.item() == "minecraft:gravel");
    assert_eq!(items.count(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn shutdown_mid_fall_restores_block_and_resumes_without_loss_or_duplication() {
    let tables = test_tables();
    let (mut game, dir) = empty_game(Arc::clone(&tables), BlockTags::for_tests(), &[(0, 0)]);
    let stone = tables.state("minecraft:stone").unwrap().id;
    let sand = tables.state("minecraft:sand").unwrap().id;

    game.set_block((4, 10, 4), stone);
    game.set_block((4, 25, 4), sand);
    // Advance until sand is mid-air (spawned at t=2, mid-fall at t=8).
    step_ticks(&mut game, 8);
    assert_eq!(game.falling.len(), 1);
    assert_eq!(block_name(&game, (4, 25, 4)), "minecraft:air");
    assert_eq!(block_name(&game, (4, 11, 4)), "minecraft:air");

    // Simulate server shutdown: restores block and persists its falling tick.
    game.persist_falling_on_shutdown();
    assert!(game.falling.is_empty());
    let sand_count_mid: usize = (11..=25)
        .filter(|&y| block_name(&game, (4, y, 4)) == "minecraft:sand")
        .count();
    assert_eq!(sand_count_mid, 1, "restored exactly once");

    // After restart (stepping forward), the restored block finishes falling to y=11.
    step_ticks(&mut game, 40);
    assert!(game.falling.is_empty());
    assert_eq!(block_name(&game, (4, 11, 4)), "minecraft:sand");
    let sand_count_end: usize = (11..=25)
        .filter(|&y| block_name(&game, (4, y, 4)) == "minecraft:sand")
        .count();
    assert_eq!(sand_count_end, 1, "neither lost nor duplicated");
    let _ = std::fs::remove_dir_all(dir);
}

fn resolve_state(tables: &RegistryTables, raw: &str) -> u32 {
    tables
        .state(raw)
        .or_else(|_| {
            let base = raw.split_once('[').map_or(raw, |(b, _)| b);
            tables.state(base)
        })
        .unwrap_or_else(|_| panic!("unknown state {raw}"))
        .id
}

/// Compares falling-block scenes and 200 random fluid+falling scenes against
/// snapshots captured on the official 26.3 server.
#[test]
#[ignore = "requires operator-provisioned local data"]
fn compare_falling_and_random_scenes() {
    let oracle_path =
        std::env::var("RUSTMC_FALLING_ORACLE_JSON").expect("RUSTMC_FALLING_ORACLE_JSON");
    let table_path = std::env::var("RUSTMC_CHUNK_REGISTRY").expect("RUSTMC_CHUNK_REGISTRY");
    let data_path = std::env::var("RUSTMC_VANILLA_DATA").expect("RUSTMC_VANILLA_DATA");
    let tables = Arc::new(
        RegistryTables::from_provisioned(&std::fs::read_to_string(&table_path).expect("table"))
            .expect("tables"),
    );
    let tags = BlockTags::load(std::path::Path::new(&data_path)).expect("block tags");
    let scenes: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(&oracle_path).expect("oracle json"))
            .expect("parse oracle");

    let mut total_scenes = 0usize;
    let mut differed_scenes = 0usize;
    let mut report = Vec::new();

    for scene in &scenes {
        total_scenes += 1;
        let name = scene["name"].as_str().expect("name");
        let size = scene["size"].as_array().expect("size");
        let (sx, sy, sz) = (
            size[0].as_i64().unwrap() as i32,
            size[1].as_i64().unwrap() as i32,
            size[2].as_i64().unwrap() as i32,
        );
        let chunk_border = scene["chunk_border"].as_bool().unwrap_or(false);
        let ox = if chunk_border { 7 } else { 0 };
        let oz = 0;
        let y0 = 10;

        let mut chunks = Vec::new();
        for cx in -1..=2 {
            for cz in -1..=2 {
                chunks.push((cx, cz));
            }
        }
        let (mut game, dir) = empty_game(Arc::clone(&tables), tags.clone(), &chunks);
        let stone_id = tables.state("minecraft:stone").unwrap().id;
        for x in 0..sx {
            for z in 0..sz {
                game.store.set_block(ox + x, y0, oz + z, stone_id);
                game.store.set_block(ox + x, y0 + 1, oz + z, stone_id);
            }
        }
        let mut setup_entries: Vec<((i32, i32, i32), String)> = Vec::new();
        let mut setup_coords: std::collections::HashSet<(i32, i32, i32)> =
            std::collections::HashSet::new();
        for entry in scene["setup"].as_array().expect("setup") {
            let arr = entry.as_array().unwrap();
            let p = (
                arr[0].as_i64().unwrap() as i32,
                arr[1].as_i64().unwrap() as i32,
                arr[2].as_i64().unwrap() as i32,
            );
            setup_coords.insert(p);
            setup_entries.push((p, arr[3].as_str().unwrap().to_owned()));
        }
        let air_id = tables.air_state();
        for x in 0..sx {
            for y in 0..=1 {
                for z in 0..sz {
                    if !setup_coords.contains(&(x, y, z)) {
                        game.set_block((ox + x, y0 + y, oz + z), air_id);
                    }
                }
            }
        }
        for &((x, y, z), ref blk) in &setup_entries {
            if (y == 0 || y == 1) && blk == "minecraft:stone" {
                continue;
            }
            let id = resolve_state(&tables, blk);
            game.set_block((ox + x, y0 + y, oz + z), id);
        }

        let checkpoints: Vec<u64> = scene["checkpoints"]
            .as_array()
            .expect("checkpoints")
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect();
        let events_obj = scene["events"].as_object().expect("events");
        let mut all_ticks: Vec<u64> = checkpoints.clone();
        for k in events_obj.keys() {
            let t: u64 = k.parse().unwrap();
            if !all_ticks.contains(&t) {
                all_ticks.push(t);
            }
        }
        all_ticks.sort();

        let mut cur = 0u64;
        let mut scene_diffs = Vec::new();
        for target in all_ticks {
            step_ticks(&mut game, target - cur);
            cur = target;
            if let Some(expected_map) = scene["snapshots"]
                .get(target.to_string())
                .and_then(|v| v.as_object())
            {
                let mut diffs = Vec::new();
                for x in 0..sx {
                    for y in 0..sy {
                        for z in 0..sz {
                            let key = format!("{x},{y},{z}");
                            let exp_raw = expected_map
                                .get(&key)
                                .and_then(|v| v.as_str())
                                .unwrap_or("minecraft:air");
                            let exp_id = tables.state(exp_raw).map(|e| e.id).unwrap_or(u32::MAX);
                            let got_id =
                                game.store.block(ox + x, y0 + y, oz + z).unwrap_or(u32::MAX);
                            if exp_id != got_id {
                                let got_name = tables.state_name(got_id).unwrap_or("?");
                                diffs.push(format!(
                                    "({x},{y},{z}): official={exp_raw} rustmc={got_name}"
                                ));
                            }
                        }
                    }
                }
                if !diffs.is_empty() {
                    scene_diffs.push(format!(
                        "t={target} ({} diffs): {}",
                        diffs.len(),
                        diffs.iter().take(6).cloned().collect::<Vec<_>>().join("; ")
                    ));
                }
            }
            if let Some(ev_list) = events_obj
                .get(&target.to_string())
                .and_then(|v| v.as_array())
            {
                for entry in ev_list {
                    let arr = entry.as_array().unwrap();
                    let p = (
                        arr[0].as_i64().unwrap() as i32,
                        arr[1].as_i64().unwrap() as i32,
                        arr[2].as_i64().unwrap() as i32,
                    );
                    let blk = arr[3].as_str().unwrap();
                    let id = resolve_state(&tables, blk);
                    game.set_block((ox + p.0, y0 + p.1, oz + p.2), id);
                }
            }
        }
        if !scene_diffs.is_empty() {
            differed_scenes += 1;
            if report.len() < 30 {
                report.push(format!("DIFF {name}:\n  {}", scene_diffs.join("\n  ")));
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    eprintln!(
        "Falling & random oracle comparison: {total_scenes} scenes, {} matched, {differed_scenes} differed",
        total_scenes - differed_scenes
    );
    for line in &report {
        eprintln!("{line}");
    }
    assert_eq!(differed_scenes, 0, "scenes differed from official 26.3");
}
