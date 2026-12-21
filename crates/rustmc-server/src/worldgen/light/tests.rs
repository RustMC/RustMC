//! The flood against a plain queue-based reference, against light measured on
//! the official server, and speed measurements.
//!
//! Why: the fast flood has to give the light of a plain one that is easy to
//! check.
//!
//! The reference uses the same block shapes as the flood, so it only proves the
//! fast flood right. That the shapes are vanilla's is what the comparison with
//! `testdata/official_26_3_partial_light.json` shows.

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
                let mut above_shape = occlusion::FaceOcclusion::NONE;
                for row in (0..ROWS).rev() {
                    let here = state(x, row, z);
                    let here_shape = blocks.occlusion(here);
                    if above_shape.blocks_step(here_shape, occlusion::Dir::Down) {
                        direct = false;
                    }
                    direct &= blocks.opacity(here) == 0;
                    sky[at(x, row, z)] = if direct { 15 } else { 0 };
                    block[at(x, row, z)] = blocks.emission(here);
                    states[at(x, row, z)] = here;
                    above_shape = here_shape;
                }
            }
        }
        for levels in [&mut sky, &mut block] {
            let mut queue: std::collections::VecDeque<usize> =
                (0..levels.len()).filter(|i| levels[*i] > 1).collect();
            while let Some(index) = queue.pop_front() {
                let (x, z) = (index % SIDE, index / SIDE % SIDE);
                let row = index / SIDE / SIDE;
                let from_shape = blocks.occlusion(states[index]);
                let mut visit = |inside: bool, next: usize, dir: occlusion::Dir| {
                    if !inside || blocks.opacity(states[next]) == MAX_LEVEL {
                        return;
                    }
                    if from_shape.blocks_step(blocks.occlusion(states[next]), dir) {
                        return;
                    }
                    let cost = blocks.opacity(states[next]).max(1);
                    let level = levels[index].saturating_sub(cost);
                    if level > levels[next] {
                        levels[next] = level;
                        queue.push_back(next);
                    }
                };
                visit(x > 0, index.wrapping_sub(1), occlusion::Dir::West);
                visit(x < SIDE - 1, index + 1, occlusion::Dir::East);
                visit(z > 0, index.wrapping_sub(SIDE), occlusion::Dir::North);
                visit(z < SIDE - 1, index + SIDE, occlusion::Dir::South);
                visit(
                    row > 0,
                    index.wrapping_sub(SIDE * SIDE),
                    occlusion::Dir::Down,
                );
                visit(row < ROWS - 1, index + SIDE * SIDE, occlusion::Dir::Up);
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

#[test]
fn slabs_stairs_farmland_and_snow_match_reference_in_random_volumes() {
    let blocks = partial_table();
    let shaped = (0..18).filter(|&s| blocks.occlusion(s).is_shaped()).count();
    assert!(
        shaped >= 10,
        "slabs, stairs, farmland and snow must be shaped"
    );
    let scratch = &mut LightScratch::new();
    let mut rng = Random(0x2026_0317);
    let palette: Vec<State> = (0..=*PARTIAL.end()).collect();
    for round in 0..8 {
        let mut around = filled(AIR);
        for chunk in &mut around {
            for row in 60..72 {
                for z in 0..16 {
                    for x in 0..16 {
                        let pick = rng.below(130) as usize;
                        chunk[cell(x, row, z)] = if pick < palette.len() {
                            palette[pick]
                        } else {
                            AIR
                        };
                    }
                }
            }
        }
        check(&blocks, &around, scratch, &format!("partial round {round}"));
    }
}

/// First and last state id of the partial blocks in [`partial_table`].
const PARTIAL: std::ops::RangeInclusive<State> = 3..=105;

/// Air (0), stone (1), glowstone (2), then every state of a slab, a stair,
/// farmland, dirt path and snow, laid out as in the official block report
/// (block-level property lists, states as their full product), with the
/// official slab and stair tags.
fn partial_table() -> BlockTable {
    let mut report = serde_json::Map::new();
    let mut next = 0u32;
    let mut block = |name: &str, properties: &[(&str, &[&str])]| {
        let mut states = vec![serde_json::Map::new()];
        for (key, values) in properties {
            states = states
                .into_iter()
                .flat_map(|state| {
                    values.iter().map(move |value| {
                        let mut state = state.clone();
                        state.insert((*key).to_owned(), serde_json::json!(value));
                        state
                    })
                })
                .collect();
        }
        let states: Vec<serde_json::Value> = states
            .into_iter()
            .enumerate()
            .map(|(i, props)| {
                next += 1;
                let mut state = serde_json::json!({"id": next - 1, "default": i == 0});
                if !props.is_empty() {
                    state["properties"] = serde_json::Value::Object(props);
                }
                state
            })
            .collect();
        let mut entry = serde_json::json!({"states": states});
        if !properties.is_empty() {
            entry["properties"] = properties
                .iter()
                .map(|(key, values)| ((*key).to_owned(), serde_json::json!(values)))
                .collect::<serde_json::Map<_, _>>()
                .into();
        }
        report.insert(name.to_owned(), entry);
    };
    block("minecraft:air", &[]);
    block("minecraft:stone", &[]);
    block("minecraft:glowstone", &[]);
    block(
        "minecraft:stone_slab",
        &[
            ("type", &["top", "bottom", "double"]),
            ("waterlogged", &["true", "false"]),
        ],
    );
    block(
        "minecraft:oak_stairs",
        &[
            ("facing", &["north", "south", "west", "east"]),
            ("half", &["top", "bottom"]),
            (
                "shape",
                &[
                    "straight",
                    "inner_left",
                    "inner_right",
                    "outer_left",
                    "outer_right",
                ],
            ),
            ("waterlogged", &["true", "false"]),
        ],
    );
    block(
        "minecraft:farmland",
        &[("moisture", &["0", "1", "2", "3", "4", "5", "6", "7"])],
    );
    block("minecraft:dirt_path", &[]);
    block(
        "minecraft:snow",
        &[("layers", &["1", "2", "3", "4", "5", "6", "7", "8"])],
    );
    let tags = BlockTags::from_pairs(&[
        ("minecraft:slabs", &["minecraft:stone_slab"]),
        ("minecraft:stairs", &["minecraft:oak_stairs"]),
    ]);
    let table = BlockTable::from_report(&serde_json::Value::Object(report), tags).expect("table");
    assert_eq!(table.len(), usize::from(*PARTIAL.end()) + 1);
    table
}

/// Every cell of `rows` in all nine chunks, cycling through the shaped states.
fn shaped_rows(rows: std::ops::Range<usize>) -> Vec<Vec<State>> {
    let mut around = filled(AIR);
    for chunk in &mut around {
        for row in rows.clone() {
            for z in 0..16 {
                for x in 0..16 {
                    let span = usize::from(PARTIAL.end() - PARTIAL.start()) + 1;
                    chunk[cell(x, row, z)] =
                        PARTIAL.start() + ((x + 3 * z + 5 * row) % span) as State;
                }
            }
        }
    }
    around
}

#[test]
fn whole_rows_of_partial_blocks_match_the_reference() {
    let blocks = partial_table();
    let scratch = &mut LightScratch::new();
    // A glowstone layer below makes block light cross the shaped rows too.
    let mut around = shaped_rows(60..66);
    for chunk in &mut around {
        for z in 0..16 {
            for x in 0..16 {
                chunk[cell(x, 58, z)] = 2;
            }
        }
    }
    check(&blocks, &around, scratch, "whole shaped rows");
}

#[test]
#[ignore = "a measurement; run with --release --nocapture"]
fn shaped_rows_cost_grows_linearly() {
    let blocks = partial_table();
    let scratch = &mut LightScratch::new();
    let mut per_row = Vec::new();
    for rows in [1usize, 2, 4, 8, 16] {
        let around = shaped_rows(60..60 + rows);
        let slices: [&[State]; REGION_CHUNKS] = std::array::from_fn(|i| around[i].as_slice());
        let mut best = f64::MAX;
        for _ in 0..20 {
            let start = Instant::now();
            std::hint::black_box(light(&blocks, slices, scratch));
            best = best.min(start.elapsed().as_secs_f64());
        }
        per_row.push((rows, best * 1e3));
    }
    for (rows, ms) in &per_row {
        println!("{rows:>2} full 48x48 shaped rows: {ms:.3} ms");
    }
}

/// Light measured on the official 26.3 server for 71 cases of slabs, stairs,
/// farmland, dirt paths and snow (see docs/PROVENANCE.md for how).
const OFFICIAL_PARTIAL_LIGHT: &str = include_str!("testdata/official_26_3_partial_light.json");

#[test]
fn matches_official_26_3_slab_stair_light_chambers() {
    compare_with_official(&partial_table());
}

#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA, the directory holding data/ and reports/"]
fn matches_official_26_3_slab_stair_light_chambers_with_the_official_report() {
    compare_with_official(&vanilla_table());
}

/// Builds each measured case and compares every probe with the official values.
fn compare_with_official(blocks: &BlockTable) {
    let doc: serde_json::Value = serde_json::from_str(OFFICIAL_PARTIAL_LIGHT).expect("json");
    let scratch = &mut LightScratch::new();

    let state_of = |key: &str| -> State {
        blocks
            .parse(&serde_json::Value::String(key.to_owned()))
            .unwrap_or_else(|e| panic!("parse {key}: {e}"))
    };

    let stone = state_of("minecraft:stone");
    let glow = state_of("minecraft:glowstone");

    let build_base = || -> Vec<Vec<State>> {
        let mut around = filled(AIR);
        let c = &mut around[4];
        let mut fill = |x1: usize, y1: i32, z1: usize, x2: usize, y2: i32, z2: usize, s: State| {
            for y in y1..=y2 {
                let row = (y - MIN_Y) as usize;
                for z in z1..=z2 {
                    for x in x1..=x2 {
                        c[cell(x, row, z)] = s;
                    }
                }
            }
        };
        // 0: sky down
        fill(0, 100, 0, 2, 102, 2, stone);
        fill(1, 101, 1, 1, 101, 1, AIR);
        // 1: blk down
        fill(4, 100, 0, 6, 102, 2, stone);
        fill(5, 101, 1, 5, 101, 1, AIR);
        fill(5, 103, 1, 5, 103, 1, glow);
        // 2: blk up
        fill(8, 101, 0, 10, 103, 2, stone);
        fill(9, 102, 1, 9, 102, 1, AIR);
        fill(9, 100, 1, 9, 100, 1, glow);
        // 3: blk West -> East
        fill(1, 100, 4, 4, 102, 6, stone);
        fill(2, 101, 5, 3, 101, 5, AIR);
        fill(0, 101, 5, 0, 101, 5, glow);
        // 4: blk East -> West
        fill(6, 100, 4, 9, 102, 6, stone);
        fill(7, 101, 5, 8, 101, 5, AIR);
        fill(10, 101, 5, 10, 101, 5, glow);
        // 5: blk North -> South
        fill(0, 100, 9, 2, 102, 12, stone);
        fill(1, 101, 10, 1, 101, 11, AIR);
        fill(1, 101, 8, 1, 101, 8, glow);
        // 6: blk South -> North
        fill(4, 100, 9, 6, 102, 12, stone);
        fill(5, 101, 10, 5, 101, 11, AIR);
        fill(5, 101, 13, 5, 101, 13, glow);
        around
    };

    let single_slots: [(usize, i32, usize); 7] = [
        (1, 102, 1),
        (5, 102, 1),
        (9, 101, 1),
        (1, 101, 5),
        (9, 101, 5),
        (1, 101, 9),
        (5, 101, 12),
    ];
    let single_probes: [(usize, i32, usize); 14] = [
        (1, 102, 1),
        (1, 101, 1),
        (5, 102, 1),
        (5, 101, 1),
        (9, 101, 1),
        (9, 102, 1),
        (1, 101, 5),
        (2, 101, 5),
        (9, 101, 5),
        (8, 101, 5),
        (1, 101, 9),
        (1, 101, 10),
        (5, 101, 12),
        (5, 101, 11),
    ];

    let mut checked = 0usize;
    let mut diffs = Vec::new();
    for entry in doc["single"].as_array().expect("single") {
        let blk_name = entry["block"].as_str().expect("block");
        let st = state_of(blk_name);
        let mut around = build_base();
        for &(x, y, z) in &single_slots {
            around[4][cell(x, (y - MIN_Y) as usize, z)] = st;
        }
        let lit = light(
            blocks,
            std::array::from_fn(|i| around[i].as_slice()),
            scratch,
        );
        let expected = entry["probes"].as_array().expect("probes");
        for (idx, &(x, y, z)) in single_probes.iter().enumerate() {
            let exp_sky = expected[idx][0].as_u64().expect("sky") as u8;
            let exp_blk = expected[idx][1].as_u64().expect("blk") as u8;
            let got = (lit.sky_at(x, y, z), lit.block_at(x, y, z));
            checked += 1;
            if got != (exp_sky, exp_blk) {
                diffs.push(format!(
                    "single {blk_name} probe[{idx}] ({x},{y},{z}): official=({exp_sky},{exp_blk}) rustmc={got:?}"
                ));
            }
        }
    }

    for entry in doc["pairs"].as_array().expect("pairs") {
        let kind = entry["kind"].as_str().expect("kind");
        let b1 = entry["b1"].as_str().expect("b1");
        let b2 = entry["b2"].as_str().expect("b2");
        let mut around = filled(AIR);
        let c = &mut around[4];
        let mut fill = |x1: usize, y1: i32, z1: usize, x2: usize, y2: i32, z2: usize, s: State| {
            for y in y1..=y2 {
                let row = (y - MIN_Y) as usize;
                for z in z1..=z2 {
                    for x in x1..=x2 {
                        c[cell(x, row, z)] = s;
                    }
                }
            }
        };
        let probes: [(usize, i32, usize); 3] = if kind == "horiz" {
            fill(8, 100, 9, 10, 102, 11, stone);
            fill(9, 101, 10, 9, 101, 10, AIR);
            fill(12, 101, 10, 12, 101, 10, glow);
            fill(11, 101, 10, 11, 101, 10, state_of(b1));
            fill(10, 101, 10, 10, 101, 10, state_of(b2));
            [(11, 101, 10), (10, 101, 10), (9, 101, 10)]
        } else if kind == "vert_sky" {
            fill(0, 100, 0, 2, 102, 2, stone);
            fill(1, 101, 1, 1, 101, 1, AIR);
            fill(1, 102, 1, 1, 102, 1, state_of(b1));
            [(1, 103, 1), (1, 102, 1), (1, 101, 1)]
        } else {
            fill(12, 100, 1, 14, 103, 3, stone);
            fill(13, 101, 2, 13, 101, 2, AIR);
            fill(13, 104, 2, 13, 104, 2, glow);
            fill(13, 103, 2, 13, 103, 2, state_of(b1));
            fill(13, 102, 2, 13, 102, 2, state_of(b2));
            [(13, 103, 2), (13, 102, 2), (13, 101, 2)]
        };
        let lit = light(
            blocks,
            std::array::from_fn(|i| around[i].as_slice()),
            scratch,
        );
        let expected = entry["probes"].as_array().expect("probes");
        for (idx, &(x, y, z)) in probes.iter().enumerate() {
            let exp_sky = expected[idx][0].as_u64().expect("sky") as u8;
            let exp_blk = expected[idx][1].as_u64().expect("blk") as u8;
            let got = (lit.sky_at(x, y, z), lit.block_at(x, y, z));
            checked += 1;
            if got != (exp_sky, exp_blk) {
                diffs.push(format!(
                    "pair({kind}) {b1} + {b2} probe[{idx}] ({x},{y},{z}): official=({exp_sky},{exp_blk}) rustmc={got:?}"
                ));
            }
        }
    }

    let total_cases =
        doc["single"].as_array().map_or(0, Vec::len) + doc["pairs"].as_array().map_or(0, Vec::len);
    eprintln!(
        "Official 26.3 light comparison: {checked} probe cells across {total_cases} cases, {} differed",
        diffs.len()
    );
    for d in diffs.iter().take(25) {
        eprintln!("  DIFF {d}");
    }
    assert!(diffs.is_empty(), "{} light mismatches", diffs.len());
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
        // Full snow absorbs all light (measured) without being a solid
        // opaque block for world generation; nothing else differs.
        let full_snow =
            blocks.name(state) == "minecraft:snow" && blocks.property(state, "layers") == Some("8");
        assert_eq!(opacity == MAX_LEVEL, blocks.is_opaque(state) || full_snow);
        assert!(
            !full_snow || !blocks.is_opaque(state),
            "full snow stays non-opaque for world generation"
        );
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
