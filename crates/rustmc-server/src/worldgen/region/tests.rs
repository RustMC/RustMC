//! Unit tests for the decoration region and merging.
//!
//! Why: a tree on the border of two chunks must come out whole.

use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::json;

use super::*;
use crate::vanilla::feature::BlockTags;
use crate::worldgen::chunk::without_sky;

const STONE: State = 1;
const LOG: State = 2;
const LEAVES: State = 3;

fn blocks() -> BlockTable {
    let report = json!({
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:oak_log": {"states": [{"id": 2, "default": true}]},
        "minecraft:oak_leaves": {"states": [{"id": 3, "default": true}]}
    });
    // Tests run at the same time, so each gets files of its own.
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let name = format!("rustmc-region-tags-{}-{call}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let tags = dir.join("data/minecraft/tags/block");
    std::fs::create_dir_all(&tags).expect("tags");
    std::fs::write(
        tags.join("logs.json"),
        r#"{"values":["minecraft:oak_log"]}"#,
    )
    .expect("logs");
    std::fs::write(
        tags.join("leaves.json"),
        r#"{"values":["minecraft:oak_leaves"]}"#,
    )
    .expect("leaves");
    let loaded = BlockTags::load(&dir).expect("load");
    std::fs::remove_dir_all(&dir).expect("clean up");
    BlockTable::from_report(&report, loaded).expect("table")
}

/// Stone up to y 63, air above.
fn ground(x: i32, z: i32) -> TerrainChunk {
    let mut chunk = TerrainChunk::filled(x, z, AIR);
    chunk.blocks[..(64 - MIN_Y) as usize * COLUMNS].fill(STONE);
    chunk.surface = [64; COLUMNS];
    chunk.ocean_floor = [64; COLUMNS];
    chunk
}

fn square() -> Vec<TerrainChunk> {
    (-1..=1)
        .flat_map(|z| (-1..=1).map(move |x| ground(x, z)))
        .collect()
}

fn refs(chunks: &[TerrainChunk]) -> [&TerrainChunk; 9] {
    std::array::from_fn(|i| &chunks[i])
}

#[test]
fn writes_cross_borders_and_heightmaps_follow() {
    let (table, chunks) = (blocks(), square());
    let mut region = Region::new(&table, refs(&chunks));
    assert_eq!(region.height(HeightmapKind::WorldSurface, -3, 5), 64);
    assert!(region.set(-3, 70, 5, LEAVES), "the western neighbour");
    assert_eq!(region.get(-3, 70, 5), LEAVES);
    assert_eq!(region.height(HeightmapKind::WorldSurface, -3, 5), 71);
    assert_eq!(
        region.height(HeightmapKind::MotionBlockingNoLeaves, -3, 5),
        64
    );
    assert_eq!(region.height(HeightmapKind::WorldSurfaceWg, -3, 5), 64);
    assert!(region.set(-3, 70, 5, AIR));
    assert_eq!(region.height(HeightmapKind::WorldSurface, -3, 5), 64);
    assert!(!region.set(-17, 70, 5, LEAVES) && !region.set(0, 320, 0, LEAVES));
    assert_eq!(region.finish().writes[3].len(), 2);
}

#[test]
fn merging_applies_every_neighbour_and_logs_win() {
    let (table, chunks) = (blocks(), square());
    let mut own = Region::new(&table, refs(&chunks));
    own.set(0, 70, 0, LEAVES);
    own.set(1, 70, 0, LOG);
    let own = own.finish();
    // The western chunk's decoration, seen as its own centre, writes to its
    // eastern neighbour: slot 5.
    let west = Decoration {
        writes: std::array::from_fn(|slot| {
            if slot == 5 {
                vec![
                    (cell(0, 134, 0) as u32, LOG),
                    (cell(1, 134, 0) as u32, LEAVES),
                    (cell(2, 134, 0) as u32, LEAVES),
                ]
            } else {
                Vec::new()
            }
        }),
    };
    let none = Decoration::default();
    let mut around = [&none; 9];
    around[3] = &west;
    around[4] = &own;
    // What an earlier chunk left in the buffer does not matter.
    let mut merged = vec![LOG; 5];
    merge(&table, &chunks[4], around, &mut merged);
    assert_eq!(merged[cell(0, 134, 0)], LOG, "a log replaces leaves");
    assert_eq!(merged[cell(1, 134, 0)], LOG, "leaves never replace a log");
    assert_eq!(merged[cell(2, 134, 0)], LEAVES, "free space is filled");
    assert_eq!(merged[cell(2, 100, 0)], STONE);
}

#[test]
fn chunks_kept_without_their_sky_are_decorated_the_same() {
    let (table, full) = (blocks(), square());
    let short: Vec<TerrainChunk> = full
        .iter()
        .cloned()
        .map(|mut chunk| {
            chunk.blocks = without_sky(&chunk.blocks);
            chunk
        })
        .collect();
    assert_eq!(short[4].blocks.len(), 8 * SECTION_CELLS);
    let [full, short] = [&full, &short].map(|chunks| {
        let mut region = Region::new(&table, refs(chunks));
        // In the last section kept, just above it, and at the top of the world.
        for y in [63, 64, 200, 319] {
            assert!(region.set(3, y, 3, LOG));
        }
        assert_eq!(region.get(4, 319, 3), AIR);
        assert_eq!(region.height(HeightmapKind::WorldSurface, 3, 3), 320);
        assert_eq!(region.height(HeightmapKind::MotionBlocking, 4, 3), 64);
        let own = region.finish();
        let none = Decoration::default();
        let mut around = [&none; 9];
        around[4] = &own;
        // The same decoration as a neighbour's, for the other way in.
        let west = Decoration {
            writes: std::array::from_fn(|slot| {
                let at = cell(9, HEIGHT - 1, 9) as u32;
                if slot == 5 {
                    vec![(at, LEAVES)]
                } else {
                    Vec::new()
                }
            }),
        };
        around[3] = &west;
        let mut merged = Vec::new();
        merge(&table, &chunks[4], around, &mut merged);
        merged
    });
    assert!(full == short);
    assert_eq!(full.len(), COLUMNS * HEIGHT);
    assert_eq!(full[cell(9, HEIGHT - 1, 9)], LEAVES);
}

#[test]
fn only_empty_sections_at_the_top_are_dropped() {
    assert!(without_sky(&[AIR; 3 * SECTION_CELLS]).is_empty());
    let mut cells = vec![AIR; 3 * SECTION_CELLS];
    cells[SECTION_CELLS] = STONE;
    assert_eq!(without_sky(&cells), cells[..2 * SECTION_CELLS]);
    cells[3 * SECTION_CELLS - 1] = STONE;
    assert_eq!(without_sky(&cells), cells);
}
