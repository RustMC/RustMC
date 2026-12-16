//! The flood against a plain queue-based reference, and speed measurements.

use std::path::Path;
use std::time::Instant;

use super::fixture::*;
use super::*;
use crate::vanilla::feature::BlockTags;
use crate::worldgen::chunk::{CELLS, HEIGHT, MAX_Y, cell};

const SIDE: usize = 48;
const ROWS: usize = HEIGHT + 32;

/// Levels of the whole 48x416x48 window, one block at a time.
struct Reference {
    sky: Vec<u8>,
    block: Vec<u8>,
}

fn at(x: usize, row: usize, z: usize) -> usize {
    (row * SIDE + z) * SIDE + x
}

impl Reference {
    fn new(blocks: &BlockTable, around: &[Vec<State>]) -> Self {
        let state = |x: usize, row: usize, z: usize| match row {
            16..400 => around[z / 16 * 3 + x / 16][cell(x % 16, row - 16, z % 16)],
            _ => AIR,
        };
        let mut sky = vec![0; SIDE * SIDE * ROWS];
        let mut block = sky.clone();
        let mut states = vec![AIR; sky.len()];
        for x in 0..SIDE {
            for z in 0..SIDE {
                let mut direct = true;
                for row in (0..ROWS).rev() {
                    let here = state(x, row, z);
                    direct &= blocks.opacity(here) == 0;
                    sky[at(x, row, z)] = if direct { 15 } else { 0 };
                    block[at(x, row, z)] = blocks.emission(here);
                    states[at(x, row, z)] = here;
                }
            }
        }
        for levels in [&mut sky, &mut block] {
            let mut queue: std::collections::VecDeque<usize> =
                (0..levels.len()).filter(|i| levels[*i] > 1).collect();
            while let Some(index) = queue.pop_front() {
                let (x, z) = (index % SIDE, index / SIDE % SIDE);
                let row = index / SIDE / SIDE;
                let mut visit = |inside: bool, next: usize| {
                    if !inside || blocks.is_opaque(states[next]) {
                        return;
                    }
                    let cost = blocks.opacity(states[next]).max(1);
                    let level = levels[index].saturating_sub(cost);
                    if level > levels[next] {
                        levels[next] = level;
                        queue.push_back(next);
                    }
                };
                visit(x > 0, index.wrapping_sub(1));
                visit(x < SIDE - 1, index + 1);
                visit(z > 0, index.wrapping_sub(SIDE));
                visit(z < SIDE - 1, index + SIDE);
                visit(row > 0, index.wrapping_sub(SIDE * SIDE));
                visit(row < ROWS - 1, index + SIDE * SIDE);
            }
        }
        Self { sky, block }
    }
}

fn check(blocks: &BlockTable, around: &[Vec<State>], scratch: &mut LightScratch, what: &str) {
    let light = light(
        blocks,
        std::array::from_fn(|slot| around[slot].as_slice()),
        scratch,
    );
    let reference = Reference::new(blocks, around);
    for row in 0..ROWS {
        let y = row as i32 + MIN_Y - 16;
        for z in 0..16 {
            for x in 0..16 {
                let index = at(x + 16, row, z + 16);
                assert_eq!(
                    (light.sky_at(x, y, z), light.block_at(x, y, z)),
                    (reference.sky[index], reference.block[index]),
                    "{what}: sky and block light at {x},{y},{z}"
                );
            }
        }
    }
    for layer in light.sky.iter().chain(&light.block) {
        if let Layer::Nibbles(bytes) = layer {
            assert!(bytes.iter().any(|b| *b != 0), "dark layers are Empty");
            assert!(bytes.iter().any(|b| *b != 255), "bright layers are Full");
        }
    }
}

fn filled(state: State) -> Vec<Vec<State>> {
    vec![vec![state; CELLS]; REGION_CHUNKS]
}

#[test]
fn random_volumes_match_the_reference() {
    let blocks = table(0);
    let scratch = &mut LightScratch::new();
    let mut random = Random(7);
    // Share of solid blocks in percent, and one emitter per this many blocks.
    for (solid, emitters) in [(5, 4000), (30, 300), (45, 2000), (60, 50), (80, 10)] {
        let mut around = filled(AIR);
        let height = 40 + random.below(345) as usize;
        for cells in &mut around {
            for state in &mut cells[..height * 256] {
                *state = if random.below(emitters) == 0 {
                    [LAVA, TORCH, GLOWSTONE, LICHEN, MAGMA][random.below(5) as usize]
                } else if random.below(100) < solid {
                    STONE
                } else {
                    [AIR, AIR, AIR, GLASS, WATER, ICE, CAVE_AIR][random.below(7) as usize]
                };
            }
        }
        check(&blocks, &around, scratch, &format!("{solid}% solid"));
    }
}

#[test]
fn caves_and_hills_match_the_reference() {
    let blocks = table(12);
    let scratch = &mut LightScratch::new();
    for (cx, cz) in [(0, 0), (-7, 3), (12, -9)] {
        let around: Vec<_> = (0..9)
            .map(|slot| terrain(cx + slot % 3 - 1, cz + slot / 3 - 1))
            .collect();
        check(&blocks, &around, scratch, &format!("terrain {cx},{cz}"));
    }
}

#[test]
fn single_sources_at_every_edge_match_the_reference() {
    let blocks = table(0);
    let scratch = &mut LightScratch::new();
    // A dark closed world with one tunnel level per case, so that only the
    // source under test gives light.
    for (x, row, z) in [
        (2, 100, 30),
        (1, 100, 30),
        (45, 0, 17),
        (16, 383, 2),
        (31, 382, 45),
        (24, 0, 24),
    ] {
        let mut around = filled(AIR);
        for cells in &mut around {
            cells[383 * 256..].fill(STONE);
        }
        around[z / 16 * 3 + x / 16][cell(x % 16, row, z % 16)] = GLOWSTONE;
        check(&blocks, &around, scratch, &format!("source {x},{row},{z}"));
    }
}

#[test]
fn skylight_enters_under_a_roof_from_the_neighbours_only() {
    let blocks = table(0);
    let mut around = filled(AIR);
    for cells in &mut around {
        cells[..100 * 256].fill(STONE);
    }
    // Only the centre chunk has a roof, two blocks above the floor.
    around[4][102 * 256..103 * 256].fill(STONE);
    let light = light(
        &blocks,
        std::array::from_fn(|slot| around[slot].as_slice()),
        &mut LightScratch::new(),
    );
    let y = MIN_Y + 100;
    assert_eq!(light.sky_at(0, y, 8), 14);
    assert_eq!(light.sky_at(7, y, 8), 7);
    assert_eq!(light.sky_at(8, y, 8), 7);
    assert_eq!(light.sky_at(8, y + 3, 8), 15);
    assert_eq!(light.sky_at(8, y - 1, 8), 0);
    assert_eq!(light.sky[LIGHT_LAYERS - 1], Layer::Full);
    assert_eq!(light.sky[0], Layer::Empty);
    assert!(light.block.iter().all(|layer| *layer == Layer::Empty));
}

#[test]
fn empty_and_full_worlds_have_no_nibbles() {
    let blocks = table(0);
    let scratch = &mut LightScratch::new();
    check(&blocks, &filled(AIR), scratch, "air");
    check(&blocks, &filled(STONE), scratch, "stone");
    check(&blocks, &filled(GLOWSTONE), scratch, "glowstone");
    check(&blocks, &filled(WATER), scratch, "water");
    check(&blocks, &filled(LAVA), scratch, "lava");
    assert_eq!(light_of(&blocks, AIR, scratch).sky[0], Layer::Full);
    assert_eq!(
        light_of(&blocks, STONE, scratch).sky[LIGHT_LAYERS - 2],
        Layer::Empty
    );
    assert_eq!(light_of(&blocks, AIR, scratch).sky_at(0, MAX_Y, 0), 15);
}

fn light_of(blocks: &BlockTable, state: State, scratch: &mut LightScratch) -> ChunkLight {
    let cells = vec![state; CELLS];
    light(blocks, [cells.as_slice(); REGION_CHUNKS], scratch)
}

/// The official data: `RUSTMC_VANILLA_DATA` holds `data/` and `reports/`.
pub(in crate::worldgen) fn vanilla_table() -> BlockTable {
    let root = std::env::var("RUSTMC_VANILLA_DATA").expect("set RUSTMC_VANILLA_DATA");
    let root = Path::new(&root);
    let tags = BlockTags::load(root).expect("tags");
    BlockTable::load(&root.join("reports/blocks.json"), tags).expect("blocks")
}

#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA, the directory holding data/ and reports/"]
fn vanilla_blocks_have_only_the_opacities_the_flood_knows() {
    let blocks = vanilla_table();
    for state in 0..blocks.len() as State {
        let opacity = blocks.opacity(state);
        assert!(
            [0, 1, MAX_LEVEL].contains(&opacity),
            "{}",
            blocks.key(state)
        );
        assert_eq!(opacity == MAX_LEVEL, blocks.is_opaque(state));
    }
}

#[test]
#[ignore = "a measurement; run with --release --nocapture"]
fn light_speed() {
    let blocks = table(12);
    let scratch = &mut LightScratch::new();
    const SPAN: usize = 12;
    let world: Vec<Vec<State>> = (0..SPAN * SPAN)
        .map(|i| terrain((i % SPAN) as i32, (i / SPAN) as i32))
        .collect();
    let mut best = [f64::MAX; 3];
    for _ in 0..20 {
        let start = Instant::now();
        let shades: Vec<Shade> = world.iter().map(|c| Shade::of(&blocks, c)).collect();
        best[0] = best[0].min(start.elapsed().as_secs_f64() / world.len() as f64);
        let inner = (1..SPAN - 1).flat_map(|z| (1..SPAN - 1).map(move |x| (x, z)));
        let slots = |x: usize, z: usize| -> [usize; 9] {
            std::array::from_fn(|slot| (z + slot / 3 - 1) * SPAN + x + slot % 3 - 1)
        };
        let count = ((SPAN - 2) * (SPAN - 2)) as f64;
        let start = Instant::now();
        for (x, z) in inner.clone() {
            std::hint::black_box(light_shades(slots(x, z).map(|i| &shades[i]), scratch));
        }
        best[1] = best[1].min(start.elapsed().as_secs_f64() / count);
        let start = Instant::now();
        for (x, z) in inner {
            let around = slots(x, z).map(|i| world[i].as_slice());
            std::hint::black_box(light(&blocks, around, scratch));
        }
        best[2] = best[2].min(start.elapsed().as_secs_f64() / count);
    }
    println!(
        "ms per chunk: shade {:.3}, light from shades {:.3}, light from blocks {:.3}",
        best[0] * 1e3,
        best[1] * 1e3,
        best[2] * 1e3
    );
}
