//! Unit tests and official-server oracle comparison for fluid simulation.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;

use super::*;
use crate::chunk_adapter::RegistryTables;
use crate::protocol::ids::ProtocolIds;
use crate::server::config::ServerConfig;
use crate::server::game::{Rules, World};
use crate::server::items::ItemTable;
use crate::server::ops::Ops;
use crate::server::world::column::Column;
use crate::server::world::store::{ChunkStore, ReadyChunk};
use crate::server::world::terrain::TerrainPalette;
use crate::server::world::workers::{ChunkWorkers, ColumnSource};
use crate::storage::container_journal::ContainerJournal;
use crate::storage::journal::Journal;
use crate::storage::world_files::{LevelData, WorldFiles};
use crate::world::Generator;

fn temp_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "rustmc-fluid-unit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn minimal_tables() -> Arc<RegistryTables> {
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
    add("minecraft:torch", None);
    add("minecraft:oak_slab[type=bottom,waterlogged=false]", None);
    add("minecraft:oak_slab[type=bottom,waterlogged=true]", None);
    add("minecraft:oak_slab[type=top,waterlogged=true]", None);
    add(
        "minecraft:oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=true]",
        None,
    );
    let biomes: serde_json::Map<String, serde_json::Value> = Biome::ALL
        .iter()
        .enumerate()
        .map(|(id, b)| (b.identifier().to_owned(), serde_json::json!(id)))
        .collect();
    let json = serde_json::json!({
        "version": crate::chunk_adapter::SUPPORTED_VERSION,
        "protocol": crate::chunk_adapter::SUPPORTED_PROTOCOL,
        "block_state_count": next,
        "block_states": states,
        "biome_count": biomes.len(),
        "biomes": biomes,
    })
    .to_string();
    Arc::new(RegistryTables::from_provisioned(&json).expect("tables"))
}

fn make_game(
    tables: Arc<RegistryTables>,
    block_tags: BlockTags,
    chunks: &[(i32, i32)],
) -> (Game, PathBuf) {
    let dir = temp_dir();
    let manifest_path = dir.join("registries.toml");
    std::fs::write(
        &manifest_path,
        r#"version = "26.3"
[registries]
"minecraft:dimension_type" = ["minecraft:overworld"]
"minecraft:worldgen/biome" = ["minecraft:plains"]
"minecraft:damage_type" = ["minecraft:generic"]
"minecraft:world_clock" = ["minecraft:overworld"]
"#,
    )
    .expect("manifest");
    let manifest = Arc::new(crate::registry_manifest::load(&manifest_path).expect("manifest"));
    let ids = Arc::new(
        ProtocolIds::from_json_str(
            std::path::Path::new("r.json"),
            r#"{
                "minecraft:item": { "entries": { "minecraft:air": { "protocol_id": 0 } } },
                "minecraft:data_component_type": { "entries": {} },
                "minecraft:potion": { "entries": {} },
                "minecraft:mob_effect": { "entries": {} },
                "minecraft:entity_type": { "entries": { "minecraft:player": { "protocol_id": 159 } } },
                "minecraft:attribute": { "entries": {} }
            }"#,
        )
        .expect("ids"),
    );
    let files = WorldFiles::new(&dir.join("world"));
    let (journal, _) = Journal::open(&files.journal_path()).expect("journal");
    let (container_journal, _) =
        ContainerJournal::open(&files.container_journal_path()).expect("container journal");
    let palette = TerrainPalette::resolve(&tables).expect("palette");
    let source = Arc::new(ColumnSource {
        files,
        generator: Generator::new(0),
        palette,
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
            container_journal,
            level: LevelData {
                seed: 0,
                world_age: 0,
                day_time: 0,
            },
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
                    false,
                    false,
                    [],
                ),
            ),
        },
        ids,
    );
    (game, dir)
}

fn fill_floor(
    game: &mut Game,
    y: i32,
    x_range: std::ops::Range<i32>,
    z_range: std::ops::Range<i32>,
) {
    let stone = game
        .source
        .tables
        .state("minecraft:stone")
        .expect("stone")
        .id;
    for x in x_range {
        for z in z_range.clone() {
            game.store.set_block(x, y, z, stone);
        }
    }
}

fn set_named(game: &mut Game, pos: (i32, i32, i32), name: &str) {
    let id = game
        .source
        .tables
        .state(name)
        .unwrap_or_else(|e| panic!("state {name}: {e}"))
        .id;
    assert!(game.set_block(pos, id), "set_block failed at {pos:?}");
}

fn name_at(game: &Game, pos: (i32, i32, i32)) -> String {
    game.state_name_at(pos).unwrap_or("unloaded").to_owned()
}

fn step_ticks(game: &mut Game, count: u64) {
    for _ in 0..count {
        game.tick();
    }
}

#[test]
fn parses_water_lava_and_waterlogged_states() {
    assert_eq!(
        fluid_state_of_name("minecraft:water"),
        Some(FluidState::source(FluidKind::Water))
    );
    assert_eq!(
        fluid_state_of_name("minecraft:water[level=0]"),
        Some(FluidState::source(FluidKind::Water))
    );
    assert_eq!(
        fluid_state_of_name("minecraft:water[level=3]"),
        Some(FluidState::flowing(FluidKind::Water, 5))
    );
    assert_eq!(
        fluid_state_of_name("minecraft:water[level=8]"),
        Some(FluidState::falling(FluidKind::Water))
    );
    assert_eq!(
        fluid_state_of_name("minecraft:lava[level=2]"),
        Some(FluidState::flowing(FluidKind::Lava, 6))
    );
    assert_eq!(
        fluid_state_of_name("minecraft:oak_slab[type=bottom,waterlogged=true]"),
        Some(FluidState::source(FluidKind::Water))
    );
    assert_eq!(
        fluid_state_of_name("minecraft:oak_slab[type=bottom,waterlogged=false]"),
        None
    );
    assert_eq!(fluid_state_of_name("minecraft:stone"), None);
}

#[test]
fn rewrites_waterlogged_property_preserving_sorted_order() {
    assert_eq!(
        with_waterlogged("minecraft:oak_slab[type=bottom,waterlogged=false]", true).as_deref(),
        Some("minecraft:oak_slab[type=bottom,waterlogged=true]")
    );
    assert_eq!(
        with_waterlogged("minecraft:oak_slab[type=bottom,waterlogged=true]", false).as_deref(),
        Some("minecraft:oak_slab[type=bottom,waterlogged=false]")
    );
    assert_eq!(with_waterlogged("minecraft:stone", true), None);
}

#[test]
fn slab_stair_and_trapdoor_face_occlusion_matches_official_measurements() {
    let bottom_slab = "minecraft:oak_slab[type=bottom,waterlogged=true]";
    assert!(occludes_face(bottom_slab, Dir::Down));
    assert!(!occludes_face(bottom_slab, Dir::East));
    assert!(!occludes_face(bottom_slab, Dir::Up));

    let top_slab = "minecraft:oak_slab[type=top,waterlogged=true]";
    assert!(!occludes_face(top_slab, Dir::Down));
    assert!(occludes_face(top_slab, Dir::Up));

    let east_stairs =
        "minecraft:oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=true]";
    assert!(occludes_face(east_stairs, Dir::Down));
    assert!(occludes_face(east_stairs, Dir::East));
    assert!(!occludes_face(east_stairs, Dir::West));
    assert!(!occludes_face(east_stairs, Dir::North));
    assert!(!occludes_face(east_stairs, Dir::South));

    let bottom_trapdoor =
        "minecraft:oak_trapdoor[facing=north,half=bottom,open=false,waterlogged=true]";
    assert!(occludes_face(bottom_trapdoor, Dir::Down));
    assert!(!occludes_face(bottom_trapdoor, Dir::East));

    let fence = "minecraft:oak_fence[waterlogged=true]";
    assert!(!occludes_face(fence, Dir::Down));
    assert!(!occludes_face(fence, Dir::East));
}

#[test]
fn lava_fizz_level_event_matches_captured_packet_bytes() {
    let packet = level_event_packet(LEVEL_EVENT_LAVA_FIZZ, (6, -60, 6), 0, false);
    assert_eq!(packet.id, clientbound::LEVEL_EVENT);
    let expected: [u8; 17] = [
        0x00, 0x00, 0x05, 0xdd, 0x00, 0x00, 0x01, 0x80, 0x00, 0x00, 0x6f, 0xc4, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];
    assert_eq!(packet.body, expected);
}

#[test]
fn water_slope_search_finds_hole_at_distance_5_but_not_6() {
    let (mut game, dir) = make_game(minimal_tables(), BlockTags::for_tests(), &[(0, 0)]);
    fill_floor(&mut game, 10, 0..16, 0..16);
    // Hole at x=13 (dist 5 from x=8)
    let air = game.source.tables.air_state();
    game.store.set_block(13, 10, 4, air);
    set_named(&mut game, (8, 11, 4), "minecraft:water[level=0]");
    step_ticks(&mut game, 5);
    assert_eq!(name_at(&game, (9, 11, 4)), "minecraft:water[level=1]");
    assert_eq!(name_at(&game, (7, 11, 4)), "minecraft:air");
    assert_eq!(name_at(&game, (8, 11, 3)), "minecraft:air");
    assert_eq!(name_at(&game, (8, 11, 5)), "minecraft:air");

    // Hole at x=14 (dist 6 from x=8) -> spreads all 4 directions
    game.store.set_block(14, 10, 11, air);
    set_named(&mut game, (8, 11, 11), "minecraft:water[level=0]");
    step_ticks(&mut game, 5);
    for p in [(9, 11, 11), (7, 11, 11), (8, 11, 10), (8, 11, 12)] {
        assert_eq!(name_at(&game, p), "minecraft:water[level=1]");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn lava_source_conversion_obeys_rule_and_mixing_makes_obsidian_cobblestone_stone() {
    let (mut game, dir) = make_game(minimal_tables(), BlockTags::for_tests(), &[(0, 0)]);
    fill_floor(&mut game, 10, 0..16, 0..16);

    // Default rule: lava_source_conversion = false -> middle stays level=2, not source
    set_named(&mut game, (3, 11, 3), "minecraft:lava[level=0]");
    set_named(&mut game, (5, 11, 3), "minecraft:lava[level=0]");
    step_ticks(&mut game, 60);
    assert_eq!(name_at(&game, (4, 11, 3)), "minecraft:lava[level=2]");

    // Enable lava_source_conversion -> two lava sources create a new source!
    game.fluid_rules.lava_source_conversion = true;
    set_named(&mut game, (3, 11, 8), "minecraft:lava[level=0]");
    set_named(&mut game, (5, 11, 8), "minecraft:lava[level=0]");
    step_ticks(&mut game, 60);
    assert_eq!(name_at(&game, (4, 11, 8)), "minecraft:lava[level=0]");

    // Mixing: lava source + water -> obsidian; flowing lava + water -> cobblestone
    set_named(&mut game, (10, 11, 3), "minecraft:lava[level=0]");
    set_named(&mut game, (11, 11, 3), "minecraft:water[level=0]");
    assert_eq!(name_at(&game, (10, 11, 3)), "minecraft:obsidian");

    set_named(&mut game, (10, 11, 7), "minecraft:lava[level=2]");
    set_named(&mut game, (11, 11, 7), "minecraft:water[level=0]");
    assert_eq!(name_at(&game, (10, 11, 7)), "minecraft:cobblestone");

    // Lava above water -> stone after 30t
    set_named(&mut game, (10, 11, 12), "minecraft:water[level=0]");
    set_named(&mut game, (10, 12, 12), "minecraft:lava[level=0]");
    step_ticks(&mut game, 30);
    assert_eq!(name_at(&game, (10, 11, 12)), "minecraft:stone");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn flow_crosses_loaded_chunk_border_and_never_loads_unloaded_chunks() {
    // Load (0, 0) and (1, 0), leave (-1, 0) unloaded
    let (mut game, dir) = make_game(minimal_tables(), BlockTags::for_tests(), &[(0, 0), (1, 0)]);
    fill_floor(&mut game, 10, 0..32, 0..16);
    set_named(&mut game, (15, 11, 8), "minecraft:water[level=0]");
    set_named(&mut game, (0, 11, 8), "minecraft:water[level=0]");
    step_ticks(&mut game, 10);
    // Crosses loaded border 15 -> 16 -> 17
    assert_eq!(name_at(&game, (16, 11, 8)), "minecraft:water[level=1]");
    assert_eq!(name_at(&game, (17, 11, 8)), "minecraft:water[level=2]");
    // Unloaded chunk (-1, 0) stays unloaded
    assert!(!game.store.is_loaded((-1, 0)));
    assert!(!game.store.is_known((-1, 0)));
    let _ = std::fs::remove_dir_all(dir);
}

fn resolve_state(tables: &RegistryTables, spec: &str) -> u32 {
    if let Ok(entry) = tables.state(spec) {
        return entry.id;
    }
    let (base, raw_props) = split_state(spec);
    let default_id = tables
        .state(base)
        .unwrap_or_else(|e| panic!("default state for {base}: {e}"))
        .id;
    let default_name = tables.state_name(default_id).expect("default name");
    let (_, def_props) = split_state(default_name);
    let mut map: BTreeMap<&str, &str> = BTreeMap::new();
    for pair in def_props.split(',').filter(|s| !s.is_empty()) {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k, v);
        }
    }
    for pair in raw_props.split(',').filter(|s| !s.is_empty()) {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k, v);
        }
    }
    let full = if map.is_empty() {
        base.to_owned()
    } else {
        let joined = map
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{base}[{joined}]")
    };
    tables
        .state(&full)
        .unwrap_or_else(|e| panic!("resolved {spec} -> {full}: {e}"))
        .id
}

/// Replays a JSON suite captured from the official 26.3 server and compares
/// every block at every checkpoint tick.
#[test]
#[ignore = "requires operator-provisioned local data"]
fn compare_oracle_scenes() {
    let oracle_path = std::env::var("RUSTMC_ORACLE_JSON").expect("RUSTMC_ORACLE_JSON");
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
        let chunk_border = scene["chunk_border"].as_bool().unwrap_or(false);
        let size = scene["size"].as_array().expect("size");
        let (sx, sy, sz) = (
            size[0].as_i64().unwrap() as i32,
            size[1].as_i64().unwrap() as i32,
            size[2].as_i64().unwrap() as i32,
        );
        let ox = if chunk_border { 7 } else { 0 };
        let oz = 0;
        let y0 = 60;
        let mut chunks = Vec::new();
        for cx in -1..=2 {
            for cz in -1..=2 {
                chunks.push((cx, cz));
            }
        }
        let (mut game, dir) = make_game(Arc::clone(&tables), tags.clone(), &chunks);
        // Flat ground at y0 - 1 everywhere, matching the official flat world.
        let stone_id = tables.state("minecraft:stone").expect("stone").id;
        for x in -16..48 {
            for z in -16..48 {
                game.store.set_block(x, y0 - 1, z, stone_id);
            }
        }

        // Build floor / setup silently for y=0..1 stone, then place active blocks via set_block
        // just like vanref setup (which ran fill stone then setblock for non-stone)!
        for x in 0..sx {
            for z in 0..sz {
                game.store.set_block(ox + x, y0, oz + z, stone_id);
                game.store.set_block(ox + x, y0 + 1, oz + z, stone_id);
            }
        }
        let mut setup_map = BTreeMap::new();
        for entry in scene["setup"].as_array().expect("setup") {
            let arr = entry.as_array().unwrap();
            let p = (
                arr[0].as_i64().unwrap() as i32,
                arr[1].as_i64().unwrap() as i32,
                arr[2].as_i64().unwrap() as i32,
            );
            setup_map.insert(p, arr[3].as_str().unwrap().to_owned());
        }
        let air_id = tables.air_state();
        for x in 0..sx {
            for y in 0..=1 {
                for z in 0..sz {
                    if !setup_map.contains_key(&(x, y, z)) {
                        game.set_block((ox + x, y0 + y, oz + z), air_id);
                    }
                }
            }
        }
        for (&(x, y, z), blk) in &setup_map {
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
            let dt = target - cur;
            step_ticks(&mut game, dt);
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
            report.push(format!("DIFF {name}:\n  {}", scene_diffs.join("\n  ")));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    eprintln!(
        "Oracle comparison: {total_scenes} scenes, {} matched, {differed_scenes} differed",
        total_scenes - differed_scenes
    );
    for line in &report {
        eprintln!("{line}");
    }
    assert_eq!(differed_scenes, 0, "scenes differed from official 26.3");
}
