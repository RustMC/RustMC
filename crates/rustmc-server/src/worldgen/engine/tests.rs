//! The whole engine on the operator's data.
//!
//! Why: workers, cancelling and speed show only in the engine as a whole.

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use super::*;

fn start(workers: usize, deliver: impl Fn(Made) + Send + Sync + 'static) -> Engine {
    let data =
        PathBuf::from(std::env::var_os("RUSTMC_VANILLA_DATA").expect("set RUSTMC_VANILLA_DATA"));
    let settings = Settings {
        data: &data,
        seed: 2026,
        workers,
        biome_id: &|_| Some(1),
        biome_count: 67,
        block_entity_id: &|_| Some(1),
    };
    Engine::start(&settings, |_, _| Lookup::New, deliver).expect("engine")
}

/// Chunks per second for a square view, from the request to the last packet.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA; run in release mode"]
fn engine_speed() {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    for (workers, radius) in [(1, 6), (cores, 12), (cores, 24)] {
        let (sender, made) = channel();
        let engine = start(workers, move |chunk| {
            let _ = sender.send(chunk.packet.len());
        });
        let mut view: Vec<(i32, i32)> = (-radius..=radius)
            .flat_map(|z| (-radius..=radius).map(move |x| (x, z)))
            .collect();
        view.sort_by_key(|(x, z)| x * x + z * z);
        let begin = Instant::now();
        engine.ask(&view);
        let mut bytes = 0;
        for _ in 0..view.len() {
            bytes += made.recv_timeout(Duration::from_secs(60)).expect("chunk");
        }
        let seconds = begin.elapsed().as_secs_f64();
        println!(
            "{workers} workers, {} chunks: {seconds:.2} s, {:.0} chunks/s, {} bytes each",
            view.len(),
            view.len() as f64 / seconds,
            bytes / view.len()
        );
    }
}

/// The longest the search for a spawn point can take: no grass anywhere.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA; run in release mode"]
fn a_spawn_search_without_grass_is_short() {
    let engine = start(1, |_| {});
    let looked_at = (-SPAWN_SEARCH + 1..SPAWN_SEARCH)
        .flat_map(|z| (-SPAWN_SEARCH + 1..SPAWN_SEARCH).map(move |x| (x, z)))
        .filter(|(x, z)| {
            x.abs().max(z.abs()) <= SPAWN_NEAR || (x % SPAWN_STEP == 0 && z % SPAWN_STEP == 0)
        });
    let mut worker = TerrainWorker::new(&engine.shared.terrain);
    let begin = Instant::now();
    let mut chunks = 0;
    for (x, z) in looked_at {
        worker.generate(x, z);
        chunks += 1;
    }
    println!("{chunks} chunks in {:.2} s", begin.elapsed().as_secs_f64());
    println!("spawn {:?} in seed 2026", engine.spawn_chunk());
    assert!(chunks < 200);
}

/// Compares finished chunks with worlds made by the official server and
/// prints how often each block appears in both and in the same place.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA, RUSTMC_CHUNK_REGISTRY and RUSTMC_REFERENCE_WORLDS"]
fn official_worlds_have_the_same_blocks() {
    use std::collections::HashMap;

    use crate::chunk_adapter::RegistryTables;
    use crate::storage::world_files::WorldFiles;
    use crate::worldgen::chunk::{COLUMNS, MAX_Y, MIN_Y, cell};

    let table =
        std::fs::read_to_string(std::env::var_os("RUSTMC_CHUNK_REGISTRY").expect("registry"))
            .expect("table");
    let tables = RegistryTables::from_provisioned(&table).expect("tables");
    let worlds = PathBuf::from(std::env::var_os("RUSTMC_REFERENCE_WORLDS").expect("worlds"));
    let data = PathBuf::from(std::env::var_os("RUSTMC_VANILLA_DATA").expect("data"));
    for seed in [2026, 12345] {
        let (sender, made) = channel();
        let settings = Settings {
            data: &data,
            seed,
            workers: 8,
            biome_id: &|_| Some(1),
            biome_count: 67,
            block_entity_id: &|_| Some(1),
        };
        let engine = Engine::start(
            &settings,
            |_, _| Lookup::New,
            move |chunk| {
                let _ = sender.send((chunk.x, chunk.z, chunk.finished));
            },
        )
        .expect("engine");
        let blocks = Arc::clone(engine.blocks());
        let files = WorldFiles::new(&worlds.join(format!("world-{seed}")));
        let view: Vec<(i32, i32)> = (-9..9).flat_map(|z| (-9..9).map(move |x| (x, z))).collect();
        engine.ask(&view);
        // Per block name: in ours, in theirs, in both at the same place.
        let mut counts: HashMap<String, [u64; 3]> = HashMap::new();
        let (mut same, mut total) = (0u64, 0u64);
        for _ in 0..view.len() {
            let (cx, cz, finished) = made.recv_timeout(Duration::from_secs(60)).expect("chunk");
            let Some(official) = files.load_column(cx, cz, &tables).expect("column") else {
                continue;
            };
            for y in MIN_Y..MAX_Y {
                for at in 0..COLUMNS {
                    let (lx, lz) = (at & 15, at >> 4);
                    let ours = finished.cells[cell(lx, (y - MIN_Y) as usize, lz)];
                    let theirs = official.get(lx, y, lz).expect("block") as State;
                    if blocks.is_air(ours) && blocks.is_air(theirs) {
                        continue;
                    }
                    total += 1;
                    same += u64::from(ours == theirs);
                    let (a, b) = (blocks.name(ours), blocks.name(theirs));
                    if a == b {
                        counts.entry(a.to_owned()).or_default()[2] += 1;
                    }
                    counts.entry(a.to_owned()).or_default()[0] += 1;
                    counts.entry(b.to_owned()).or_default()[1] += 1;
                }
            }
        }
        println!(
            "seed {seed}: {:.3}% of {total} blocks",
            same as f64 * 100.0 / total as f64
        );
        let mut counts: Vec<_> = counts.into_iter().collect();
        counts.sort_by_key(|(_, [ours, theirs, both])| std::cmp::Reverse(ours + theirs - 2 * both));
        for (name, [ours, theirs, both]) in counts.iter().take(40) {
            println!(
                "  {:28} ours {ours:8} official {theirs:8} same {both:8}",
                &name[10..]
            );
        }
    }
}

/// Seed and spawn chunk of worlds the official 26.3 server made. The last
/// column of the search has to lie in the same chunk.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA; run in release mode"]
fn new_worlds_spawn_where_the_official_server_puts_them() {
    const OFFICIAL: [(i64, (i32, i32)); 27] = [
        (-5555555555, (-33, -4)),
        (-77, (6, -14)),
        (-1, (31, 24)),
        (1, (10, 10)),
        (2, (-2, 0)),
        (3, (0, 0)),
        (4, (-8, 1)),
        (5, (0, 0)),
        (6, (-4, 32)),
        (7, (13, 33)),
        (8, (0, 0)),
        (9, (0, 0)),
        (10, (0, 0)),
        (42, (-2, 0)),
        (99, (-6, 2)),
        (1000, (-2, -5)),
        (2026, (0, 0)),
        (5155, (-66, 8)),
        (5656, (21, 38)),
        (5787, (-64, 12)),
        (12345, (6, -2)),
        (31337, (0, 0)),
        (777777, (0, 0)),
        (8675309, (1, 5)),
        (20262026, (-7, 13)),
        (123456789, (4, -3)),
        (987654321, (0, 0)),
    ];
    let data =
        PathBuf::from(std::env::var_os("RUSTMC_VANILLA_DATA").expect("set RUSTMC_VANILLA_DATA"));
    for (seed, chunk) in OFFICIAL {
        let settings = Settings {
            data: &data,
            seed,
            workers: 1,
            biome_id: &|_| Some(1),
            biome_count: 67,
            block_entity_id: &|_| Some(1),
        };
        let engine = Engine::start(&settings, |_, _| Lookup::New, |_| {}).expect("engine");
        let begin = Instant::now();
        let (x, z) = engine.search_spawn();
        println!("seed {seed}: {x} {z} in {:.1?}", begin.elapsed());
        assert_eq!((x >> 4, z >> 4), chunk, "seed {seed}");
    }
}

#[test]
fn kept_pieces_follow_the_players_within_a_limit() {
    let kept: Vec<usize> = [0, 1, 2, 8, 15, 16, usize::MAX].map(kept_for).to_vec();
    assert_eq!(kept, [1_024, 1_024, 1_536, 4_608, 8_192, 8_192, 8_192]);
}
