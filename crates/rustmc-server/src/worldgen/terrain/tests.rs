//! Whole chunks against the reference generator, on the operator's data.
//!
//! Why: the fast engine must make the same land as the plain one.

use std::path::PathBuf;
use std::time::Instant;

use super::*;
use crate::vanilla::feature::BlockTags;
use crate::vanilla::generator::VanillaGenerator;

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("RUSTMC_VANILLA_DATA").expect("set RUSTMC_VANILLA_DATA"))
}

fn terrain(seed: i64) -> Terrain {
    let root = root();
    let tags = BlockTags::load(&root).expect("tags");
    let blocks = BlockTable::load(&root.join("reports/blocks.json"), tags).expect("blocks");
    Terrain::load(&root, Arc::new(blocks), seed).expect("terrain")
}

#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA"]
fn density_and_fluids_match_the_reference() {
    let seed = 2026;
    let terrain = terrain(seed);
    let mut worker = TerrainWorker::new(&terrain);
    let reference = VanillaGenerator::new(&root(), seed, "minecraft:overworld").expect("reference");
    let (mut total, mut wrong) = (0u32, 0u32);
    for (cx, cz) in [(0, 0), (9, -4), (-31, 17), (120, 88)] {
        let chunk = worker.generate(cx, cz);
        let mut shown = 0;
        for lz in (0..16).step_by(3) {
            for lx in (0..16).step_by(3) {
                let (x, z) = (cx * 16 + lx as i32, cz * 16 + lz as i32);
                for y in (MIN_Y..200).step_by(1) {
                    let state = chunk.get(lx, y, lz);
                    let blocks = &terrain.blocks;
                    let ours = if blocks.is_air(state) {
                        Substance::Air
                    } else if state == terrain.fluids.lava {
                        Substance::Fluid(Fluid::Lava)
                    } else if state == terrain.fluids.water {
                        Substance::Fluid(Fluid::Water)
                    } else {
                        Substance::Solid
                    };
                    let theirs = reference.substance(x, y, z);
                    total += 1;
                    if ours != theirs {
                        wrong += 1;
                        if shown < 6 {
                            shown += 1;
                            println!(
                                "{x} {y} {z}: {} but {theirs:?}, density {} carved {}",
                                blocks.key(state),
                                reference.raw_density(x, y, z),
                                reference.carved(x, y, z)
                            );
                        }
                    }
                }
            }
        }
    }
    println!("{wrong} of {total} blocks differ");
    assert!(wrong * 10_000 < total, "{wrong} of {total}");
}

use crate::vanilla::aquifer::Substance;

#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA; run in release mode"]
fn terrain_speed() {
    let terrain = terrain(2026);
    let mut worker = TerrainWorker::new(&terrain);
    for z in -2..2 {
        for x in -2..2 {
            worker.generate(x, z);
        }
    }
    let (start, side) = (Instant::now(), 40);
    for z in 100..100 + side {
        for x in 100..100 + side {
            worker.generate(x, z);
        }
    }
    let each = start.elapsed().as_secs_f64() * 1_000.0 / f64::from(side * side);
    println!("{each:.3} ms per chunk on one thread");
}

/// Compares undecorated terrain with a world made by the official server
/// and prints the most frequent differences. `RUSTMC_REFERENCE_WORLDS` holds
/// `world-<seed>` directories, `RUSTMC_CHUNK_REGISTRY` the id table.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA, RUSTMC_CHUNK_REGISTRY and RUSTMC_REFERENCE_WORLDS"]
fn official_worlds_have_the_same_ground() {
    use std::collections::HashMap;

    use crate::chunk_adapter::RegistryTables;
    use crate::storage::world_files::WorldFiles;

    let table =
        std::fs::read_to_string(std::env::var_os("RUSTMC_CHUNK_REGISTRY").expect("registry"))
            .expect("table");
    let tables = RegistryTables::from_provisioned(&table).expect("tables");
    let worlds = PathBuf::from(std::env::var_os("RUSTMC_REFERENCE_WORLDS").expect("worlds"));
    for seed in [2026, 7, 12345] {
        let terrain = terrain(seed);
        let blocks = &terrain.blocks;
        let mut worker = TerrainWorker::new(&terrain);
        let files = WorldFiles::new(&worlds.join(format!("world-{seed}")));
        let (mut same, mut total, mut biomes_same, mut biomes) = (0u64, 0u64, 0u64, 0u64);
        let mut differences: HashMap<(String, String), u32> = HashMap::new();
        for (cx, cz) in (-9..9)
            .step_by(3)
            .flat_map(|z| (-9..9).step_by(3).map(move |x| (x, z)))
        {
            let Some(official) = files.load_column(cx, cz, &tables).expect("column") else {
                continue;
            };
            let chunk = worker.generate(cx, cz);
            for (ours, theirs) in chunk.biomes.iter().zip(official.biomes()) {
                biomes += 1;
                let name = tables
                    .biome(&terrain.biomes.names[usize::from(*ours)])
                    .expect("biome");
                biomes_same += u64::from(name == *theirs);
            }
            for y in MIN_Y..MAX_Y {
                for at in 0..COLUMNS {
                    let (lx, lz) = (at & 15, at >> 4);
                    let ours = chunk.get(lx, y, lz);
                    let theirs = official.get(lx, y, lz).expect("block") as State;
                    if blocks.is_air(ours) && blocks.is_air(theirs) {
                        continue;
                    }
                    total += 1;
                    if ours == theirs {
                        same += 1;
                    } else {
                        let key = (blocks.name(ours).to_owned(), blocks.name(theirs).to_owned());
                        *differences.entry(key).or_default() += 1;
                    }
                }
            }
        }
        println!(
            "seed {seed}: blocks {:.3}% of {total}, biomes {:.3}% of {biomes}",
            same as f64 * 100.0 / total as f64,
            biomes_same as f64 * 100.0 / biomes as f64
        );
        let mut differences: Vec<_> = differences.into_iter().collect();
        differences.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        for ((ours, theirs), count) in differences.iter().take(45) {
            println!("  {count:6} {} -> {}", &ours[10..], &theirs[10..]);
        }
    }
}
