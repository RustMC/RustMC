//! Tests of explosions.
//!
//! Why: the rays are random, so they are compared with how often the official
//! server broke each block. What bodies take is not random and must be the same.

use super::blast::{Body, Hit};
use super::*;
use crate::vanilla::feature::BlockTags;

/// Explosions of a creeper recorded on the official server.
const RECORDED: f64 = 64.0;
const RUNS: u32 = 150;
const CREEPER_POWER: f32 = 3.0;

/// How often blocks of a floor of `block` break under a creeper on its middle.
fn times_broken(block: &str) -> HashMap<BlockPos, u32> {
    let mut random = RandomSource::from_world_seed(7);
    let floor = |(_, y, _): BlockPos| match y {
        ..0 => Obstacle::Block(blast_resistance(block)),
        _ => Obstacle::Air,
    };
    let mut times = HashMap::new();
    for _ in 0..RUNS {
        let all = reached([0.5, 0.0, 0.5], CREEPER_POWER, &mut random, floor);
        for pos in all.into_iter().filter(|(_, y, _)| *y < 0) {
            *times.entry(pos).or_default() += 1;
        }
    }
    times
}

/// Compares a quarter of each layer, from the middle outwards, with how many of
/// the recorded explosions broke the block.
fn assert_like_recorded(block: &str, layers: &[[[u32; 4]; 4]]) {
    let times = times_broken(block);
    for (depth, layer) in layers.iter().enumerate() {
        for (z, row) in layer.iter().enumerate() {
            for (x, broken) in row.iter().enumerate() {
                let pos = (x as i32, -1 - depth as i32, z as i32);
                let ours = f64::from(times.get(&pos).copied().unwrap_or(0)) / f64::from(RUNS);
                let theirs = f64::from(*broken) / RECORDED;
                // Four standard deviations of the recording, and a little.
                let spread = (ours * (1.0 - ours) / RECORDED).sqrt();
                assert!(
                    (ours - theirs).abs() <= 4.0 * spread + 0.02,
                    "{block} {pos:?}: {ours} here, {theirs} recorded"
                );
            }
        }
    }
}

#[test]
fn a_creeper_breaks_the_blocks_it_breaks_on_the_official_server() {
    const NONE: [u32; 4] = [0; 4];
    assert_like_recorded(
        "minecraft:dirt",
        &[
            [[64, 64, 64, 0], [64, 64, 64, 0], [64, 64, 45, 0], NONE],
            [[64, 64, 63, 0], [64, 64, 64, 0], [64, 63, 4, 0], NONE],
            [[64, 46, 0, 0], [49, 21, 0, 0], NONE, NONE],
        ],
    );
    assert_like_recorded(
        "minecraft:oak_planks",
        &[[[64, 64, 0, 0], [64, 63, 0, 0], NONE, NONE], [NONE; 4]],
    );
    let stone = [[64, 0, 0, 0], NONE, NONE, NONE];
    assert_like_recorded("minecraft:stone", &[stone, [NONE; 4]]);
    assert_like_recorded("minecraft:obsidian", &[[NONE; 4]]);
}

#[test]
fn unloaded_chunks_stop_an_explosion() {
    let mut random = RandomSource::from_world_seed(7);
    let edge = |(x, ..): BlockPos| if x < 0 { Obstacle::Edge } else { Obstacle::Air };
    let all = reached([0.5, 0.0, 0.5], CREEPER_POWER, &mut random, edge);
    assert!(!all.is_empty() && all.iter().all(|(x, ..)| *x >= 0));
}

#[test]
fn resistance_is_the_hardness_unless_measured_otherwise() {
    for (state, resistance) in [
        ("minecraft:dirt", 0.5),
        ("minecraft:oak_planks", 3.0),
        ("minecraft:stone_brick_stairs[facing=east,half=top]", 6.0),
        ("minecraft:chest[waterlogged=false]", 2.5),
        ("minecraft:chest[waterlogged=true]", 100.0),
        ("minecraft:lava[level=3]", 100.0),
        ("minecraft:bedrock", 554.0),
    ] {
        assert_eq!(blast_resistance(state), resistance, "{state}");
    }
    let words = |line: &str| line.split(' ').count() - 1;
    let lines = RESISTANCES.lines().filter(|line| !line.starts_with('#'));
    assert_eq!(listed_resistances().len(), lines.map(words).sum::<usize>());
}

#[test]
fn drops_are_gathered_into_stacks_of_sixteen() {
    let mut drops = Drops::default();
    for x in 0..20 {
        drops.add("minecraft:dirt".to_owned(), 1, 64, (x, 0, 0));
    }
    drops.add("minecraft:saddle".to_owned(), 1, 1, (0, 1, 0));
    drops.add("minecraft:saddle".to_owned(), 1, 1, (0, 2, 0));
    let stacks: Vec<_> = drops
        .0
        .iter()
        .map(|(_, count, pos)| (*count, *pos))
        .collect();
    let expected = [
        (16, (0, 0, 0)),
        (4, (16, 0, 0)),
        (1, (0, 1, 0)),
        (1, (0, 2, 0)),
    ];
    assert_eq!(stacks, expected);
}

/// The tags the recorded blocks are in.
fn shape_tags() -> BlockTags {
    BlockTags::from_pairs(&[
        ("minecraft:slabs", &["minecraft:smooth_stone_slab"]),
        ("minecraft:stairs", &["minecraft:stone_stairs"]),
        ("minecraft:fences", &["minecraft:nether_brick_fence"]),
        ("minecraft:fence_gates", &["minecraft:oak_fence_gate"]),
        ("minecraft:walls", &["minecraft:cobblestone_wall"]),
        ("minecraft:bars", &["minecraft:iron_bars"]),
        ("minecraft:doors", &["minecraft:oak_door"]),
        ("minecraft:trapdoors", &["minecraft:oak_trapdoor"]),
        ("minecraft:wool_carpets", &["minecraft:white_carpet"]),
        ("minecraft:lanterns", &["minecraft:lantern"]),
        (
            "minecraft:blocks_motion",
            &[
                "minecraft:obsidian",
                "minecraft:smooth_stone_slab",
                "minecraft:oak_leaves",
                "minecraft:glass",
            ],
        ),
    ])
}

/// What `body` takes from a creeper at the middle of the cell at the origin,
/// with `blocks` around it.
fn hit_behind(body: &Body, blocks: &[(BlockPos, &str)]) -> Option<Hit> {
    let tags = shape_tags();
    let blast = Blast {
        center: MIDDLE,
        power: CREEPER_POWER,
        source: 0,
        source_name: "Creeper",
    };
    let shapes: HashMap<BlockPos, _> = blocks
        .iter()
        .map(|(pos, block)| (*pos, shapes::cuboids(&format!("minecraft:{block}"), &tags)))
        .collect();
    blast.hit(body, |point| {
        blast::line_blocked(point, MIDDLE, |pos, start, end| {
            let boxes = shapes.get(&pos);
            boxes.is_some_and(|boxes| boxes.iter().any(|cuboid| cuboid.meets(start, end)))
        })
    })
}

const MIDDLE: [f64; 3] = [0.5, 0.0, 0.5];

/// A body that stands `x`, `y` and `z` from the explosion.
fn body([x, y, z]: [f64; 3], width: f64, height: f64, eye_height: f64) -> Body {
    Body {
        feet: [MIDDLE[0] + x, MIDDLE[1] + y, MIDDLE[2] + z],
        width,
        height,
        eye_height,
    }
}

fn cow(at: [f64; 3]) -> Body {
    body(at, 0.9, 1.4, 1.3)
}

#[test]
fn blocks_shield_bodies_as_on_the_official_server() {
    let skeleton = |at| body(at, 0.6, 1.99, 1.74);
    let bodies = [
        (cow([2.0, 0.0, 0.2]), 36.0),
        (skeleton([1.9, 0.5, -0.45]), 45.0),
        (skeleton([3.1, 0.0, 0.1]), 45.0),
    ];
    let open: Vec<Hit> = bodies
        .iter()
        .map(|(body, _)| hit_behind(body, &[]).expect("in reach"))
        .collect();
    let size = |push: [f64; 3]| push.iter().map(|part| part * part).sum::<f64>().sqrt();
    let mut cases = 0;
    let recorded = include_str!("shielded.txt").lines();
    for line in recorded.filter(|line| !line.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        let [counts @ .., block] = words.as_slice() else {
            panic!("no block in {line}");
        };
        let blocks = [((1, 0, 0), *block), ((1, 1, 0), *block)];
        for (((body, points), open), count) in bodies.iter().zip(&open).zip(counts) {
            let hit = hit_behind(body, &blocks).expect("in reach");
            let lines = size(hit.push) / size(open.push) * points;
            let recorded: f64 = count.parse().expect("a count");
            assert!(
                (lines - recorded).abs() < 1e-6,
                "{block}: {lines} lines here, {recorded} recorded"
            );
            cases += 1;
        }
    }
    assert_eq!(cases, 198);
}

#[test]
fn damage_and_push_are_those_of_the_official_server() {
    let player = |at| body(at, 0.6, 1.8, 1.62);
    let recorded = [
        (cow([1.0, 0.0, 0.0]), 33.0833, None),
        (cow([5.8, 0.0, 0.0]), 1.7233, None),
        (cow([-2.83, 0.93, 2.66]), 10.3703, None),
        (player([2.0, 0.0, 0.0]), 24.3333, Some([0.518, 0.4196, 0.0])),
        (
            player([1.5, 1.0, 1.0]),
            23.833,
            Some([0.3096, 0.5408, 0.2064]),
        ),
    ];
    for (body, damage, push) in recorded {
        let hit = hit_behind(&body, &[]).expect("in reach");
        assert!((hit.damage - damage).abs() < 2e-3, "{hit:?}, not {damage}");
        for (ours, theirs) in hit.push.iter().zip(push.unwrap_or(hit.push)) {
            assert!((ours - theirs).abs() < 1e-4, "{hit:?}, not {push:?}");
        }
    }
    assert_eq!(hit_behind(&cow([6.2, 0.0, 0.0]), &[]), None);
    // Behind a wall a point of damage is left, and no push.
    let wall = [-1, 0, 1].map(|z| ((1, 0, z), "obsidian"));
    let shielded = hit_behind(&cow([2.5, 0.0, 1.25]), &wall);
    assert_eq!(
        shielded,
        Some(Hit {
            damage: 1.0,
            push: [0.0; 3]
        })
    );
}
