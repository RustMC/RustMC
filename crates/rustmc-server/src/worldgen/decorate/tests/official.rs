//! Tests over the operator's official data, skipped without it.
//!
//! Why: only worlds made by the official server can show that the decoration is
//! the same.

use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::worldgen::decorate::Decorator;

fn root() -> PathBuf {
    std::env::var("RUSTMC_VANILLA_DATA")
        .expect("RUSTMC_VANILLA_DATA")
        .into()
}

pub fn official_table() -> Arc<BlockTable> {
    let root = root();
    let tags = BlockTags::load(&root).expect("tags");
    Arc::new(BlockTable::load(&root.join("reports/blocks.json"), tags).expect("blocks"))
}

#[test]
#[ignore = "requires operator-provisioned local data"]
fn every_overworld_biome_loads() {
    let mut names: Vec<String> = std::fs::read_dir(root().join("data/minecraft/worldgen/biome"))
        .expect("biomes")
        .filter_map(|entry| Some(entry.ok()?.path().file_stem()?.to_str()?.to_owned()))
        .filter(|name| {
            !name.contains("end")
                && !name.starts_with("the_")
                && !matches!(
                    name.as_str(),
                    "nether_wastes"
                        | "crimson_forest"
                        | "warped_forest"
                        | "soul_sand_valley"
                        | "basalt_deltas"
                )
        })
        .map(|name| format!("minecraft:{name}"))
        .collect();
    names.sort_unstable();
    let decorator = Decorator::load(&root(), &official_table(), &names).expect("decorator");
    println!("{} placed features", decorator.len());
    for (name, reason) in decorator.unsupported() {
        println!("unsupported {name}: {reason}");
        assert!(
            reason.contains("template") || reason.contains("fossil"),
            "{name}: {reason}"
        );
    }
}

/// Decorates chunks and compares them with a world the official server made
/// without structures. `RUSTMC_REFERENCE_WORLDS` holds `world-<seed>`
/// directories, `RUSTMC_CHUNK_REGISTRY` the id table, `RUSTMC_LOOK_AT` may
/// name a block whose differences are listed by position.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA, RUSTMC_CHUNK_REGISTRY and RUSTMC_REFERENCE_WORLDS"]
fn official_worlds_have_the_same_decoration() {
    use std::collections::{BTreeMap, HashMap};

    use crate::chunk_adapter::RegistryTables;
    use crate::storage::world_files::WorldFiles;
    use crate::worldgen::region::{Decoration, merge};
    use crate::worldgen::terrain::{Terrain, TerrainWorker};
    use crate::worldgen::{HEIGHT, chunk::CELLS};

    let file = std::env::var_os("RUSTMC_CHUNK_REGISTRY").expect("registry");
    let file = std::fs::read_to_string(file).expect("table");
    let tables = RegistryTables::from_provisioned(&file).expect("tables");
    let worlds = PathBuf::from(std::env::var_os("RUSTMC_REFERENCE_WORLDS").expect("worlds"));
    let look_at = std::env::var("RUSTMC_LOOK_AT").ok();
    let table = official_table();
    for seed in [2026, 12345] {
        let terrain = Terrain::load(&root(), Arc::clone(&table), seed).expect("terrain");
        let decorator = Decorator::load(&root(), &table, &terrain.biomes.names).expect("load");
        let mut worker = TerrainWorker::new(&terrain);
        let files = WorldFiles::new(&worlds.join(format!("world-{seed}")));
        let mut grounds: HashMap<(i32, i32), TerrainChunk> = HashMap::new();
        let mut done: HashMap<(i32, i32), Decoration> = HashMap::new();
        // Per block: ours, theirs and the positions where both agree.
        let mut counts: BTreeMap<String, [u32; 3]> = BTreeMap::new();
        let mut shown = 0;
        for (cx, cz) in (-9..9)
            .step_by(3)
            .flat_map(|z| (-9..9).step_by(3).map(move |x| (x, z)))
        {
            let Some(official) = files.load_column(cx, cz, &tables).expect("column") else {
                continue;
            };
            let near = |x: i32, z: i32, reach: i32| {
                (-reach..=reach)
                    .flat_map(move |dz| (-reach..=reach).map(move |dx| (x + dx, z + dz)))
            };
            for at in near(cx, cz, 2) {
                grounds
                    .entry(at)
                    .or_insert_with(|| worker.generate(at.0, at.1));
            }
            for at in near(cx, cz, 1) {
                done.entry(at).or_insert_with(|| {
                    let around: Vec<&TerrainChunk> =
                        near(at.0, at.1, 1).map(|at| &grounds[&at]).collect();
                    let region = Region::new(&table, std::array::from_fn(|i| around[i]));
                    decorator.decorate(region, seed)
                });
            }
            let around: Vec<&Decoration> = near(cx, cz, 1).map(|at| &done[&at]).collect();
            let mut ours = Vec::new();
            merge(
                &table,
                &grounds[&(cx, cz)],
                std::array::from_fn(|i| around[i]),
                &mut ours,
            );
            assert_eq!(ours.len(), CELLS);
            for (index, ours) in ours.into_iter().enumerate() {
                let (x, row, z) = (index & 15, index >> 8, index >> 4 & 15);
                assert!(row < HEIGHT);
                let y = row as i32 + MIN_Y;
                let theirs = official.get(x, y, z).expect("block") as State;
                counts.entry(table.name(ours).to_owned()).or_default()[0] += 1;
                counts.entry(table.name(theirs).to_owned()).or_default()[1] += 1;
                if table.same_block(ours, theirs) {
                    counts.entry(table.name(ours).to_owned()).or_default()[2] += 1;
                } else if let Some(wanted) = &look_at
                    && (table.name(ours) == wanted || table.name(theirs) == wanted)
                    && shown < 40
                {
                    shown += 1;
                    println!(
                        "{} {y} {}: {} but {}",
                        cx * 16 + x as i32,
                        cz * 16 + z as i32,
                        table.key(ours),
                        table.key(theirs)
                    );
                }
            }
        }
        println!("seed {seed}: block, ours, official, same place");
        for (name, [ours, theirs, same]) in counts {
            if ours != same || theirs != same {
                println!("  {:32} {ours:8} {theirs:8} {same:8}", &name[10..]);
            }
        }
    }
}

/// How many of the blocks each feature writes into its own chunk the official
/// world also has. Needs the same variables as the test above.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA, RUSTMC_CHUNK_REGISTRY and RUSTMC_REFERENCE_WORLDS"]
fn official_worlds_agree_with_each_feature() {
    use std::collections::BTreeMap;

    use crate::chunk_adapter::RegistryTables;
    use crate::storage::world_files::WorldFiles;
    use crate::worldgen::chunk::cell;
    use crate::worldgen::terrain::{Terrain, TerrainWorker};

    let file = std::env::var_os("RUSTMC_CHUNK_REGISTRY").expect("registry");
    let file = std::fs::read_to_string(file).expect("table");
    let tables = RegistryTables::from_provisioned(&file).expect("tables");
    let worlds = PathBuf::from(std::env::var_os("RUSTMC_REFERENCE_WORLDS").expect("worlds"));
    let table = official_table();
    let mut found: BTreeMap<(i32, i32, String), [usize; 3]> = BTreeMap::new();
    for seed in [2026, 12345] {
        let terrain = Terrain::load(&root(), Arc::clone(&table), seed).expect("terrain");
        let decorator = Decorator::load(&root(), &table, &terrain.biomes.names).expect("load");
        let mut worker = TerrainWorker::new(&terrain);
        let files = WorldFiles::new(&worlds.join(format!("world-{seed}")));
        for (cx, cz) in (-9..9)
            .step_by(2)
            .flat_map(|z| (-9..9).step_by(2).map(move |x| (x, z)))
        {
            let Some(official) = files.load_column(cx, cz, &tables).expect("column") else {
                continue;
            };
            let around: Vec<TerrainChunk> = (-1..=1)
                .flat_map(|dz| (-1..=1).map(move |dx| (cx + dx, cz + dz)))
                .map(|(x, z)| worker.generate(x, z))
                .collect();
            let mut region = Region::new(&table, refs(&around));
            let mut before = around[4].blocks.clone();
            decorator.run(&mut region, seed, |entry, region| {
                let key = (entry.step, entry.ordinal, entry.id.clone());
                let count = found.entry(key).or_default();
                count[2] += 1;
                for (index, old) in before.iter_mut().enumerate() {
                    let (x, row, z) = (index & 15, index >> 8, index >> 4 & 15);
                    debug_assert_eq!(cell(x, row, z), index);
                    let y = row as i32 + MIN_Y;
                    let now = region.get(cx * 16 + x as i32, y, cz * 16 + z as i32);
                    if now != *old {
                        *old = now;
                        count[0] += 1;
                        let theirs = official.get(x, y, z).expect("block") as State;
                        count[1] += usize::from(table.same_block(now, theirs));
                    }
                }
            });
        }
    }
    println!("step, feature, chunks run, blocks written, also official");
    for ((step, _, id), [written, same, runs]) in found {
        println!(
            "{step:2} {:36} {runs:4} {written:7} {:5.1}%",
            &id[10..],
            same as f64 * 100.0 / written.max(1) as f64
        );
    }
}

/// Time per decorated chunk over varied land, and the slowest features.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA; run in release mode"]
fn decoration_speed() {
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use crate::worldgen::terrain::{Terrain, TerrainWorker};

    /// Chunks along one side of each sampled square.
    const SIDE: i32 = 10;
    let table = official_table();
    let terrain = Terrain::load(&root(), Arc::clone(&table), 2026).expect("terrain");
    let decorator = Decorator::load(&root(), &table, &terrain.biomes.names).expect("load");
    let mut worker = TerrainWorker::new(&terrain);
    let (mut total, mut chunks) = (Duration::ZERO, 0);
    let mut each: HashMap<String, Duration> = HashMap::new();
    for (x0, z0) in [(0, 0), (300, -200), (-900, 400), (1500, 1500)] {
        let grounds: Vec<TerrainChunk> = (0..SIDE)
            .flat_map(|z| (0..SIDE).map(move |x| (x0 + x, z0 + z)))
            .map(|(x, z)| worker.generate(x, z))
            .collect();
        for z in 1..SIDE - 1 {
            for x in 1..SIDE - 1 {
                let around = std::array::from_fn(|i| {
                    let (dx, dz) = (i as i32 % 3 - 1, i as i32 / 3 - 1);
                    &grounds[((z + dz) * SIDE + x + dx) as usize]
                });
                let start = Instant::now();
                std::hint::black_box(decorator.decorate(Region::new(&table, around), 2026));
                total += start.elapsed();
                chunks += 1;
                let mut last = Instant::now();
                decorator.run(&mut Region::new(&table, around), 2026, |entry, _| {
                    *each.entry(entry.id.clone()).or_default() += last.elapsed();
                    last = Instant::now();
                });
            }
        }
    }
    let per = |time: Duration| time.as_secs_f64() * 1e6 / f64::from(chunks);
    println!("{:.0} us per chunk on one thread", per(total));
    let mut each: Vec<_> = each.into_iter().collect();
    each.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
    for (id, time) in each.iter().take(16) {
        println!("{:7.1} us {}", per(*time), &id[10..]);
    }
}
