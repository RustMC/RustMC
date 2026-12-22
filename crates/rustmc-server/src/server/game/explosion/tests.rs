//! Tests of explosions.
//!
//! Why: the rays are random, so they are compared with how often the official
//! server broke each block.

use super::*;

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
