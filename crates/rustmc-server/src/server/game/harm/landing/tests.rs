//! Falls against what was recorded on the official server.
//!
//! Why: a fall that hurts too much or not at all decides whether a player
//! lives, and the block under the feet is easy to get wrong at an edge.
//! Done: the damage on every kind of ground, and what ends a fall.
//! Sources: docs/provenance/harmful-blocks.md.

use std::collections::HashMap;

use super::*;

type Cell = ((i32, i32, i32), &'static str);

const HAY: &str = "minecraft:hay_block[axis=y]";
const STONE: &str = "minecraft:stone";
const TIP: &str =
    "minecraft:pointed_dripstone[thickness=tip,vertical_direction=up,waterlogged=false]";

fn tags() -> BlockTags {
    BlockTags::from_pairs(&[
        ("minecraft:beds", &["minecraft:red_bed"]),
        (
            "minecraft:fall_damage_resetting",
            &["minecraft:ladder", "minecraft:cobweb"],
        ),
    ])
}

/// The damage of a fall from `height` onto `blocks` at `feet`.
fn landing(feet: [f64; 3], height: f64, blocks: &[Cell]) -> f32 {
    let cells: HashMap<_, _> = blocks.iter().copied().collect();
    ground(feet, STANDING.half_width, &tags(), |x, y, z| {
        cells.get(&(x, y, z)).copied()
    })
    .damage(height - feet[1])
    .map_or(0.0, |(damage, _)| damage)
}

#[test]
fn damage_is_rounded_down_and_depends_on_the_ground() {
    let on = |state, top: f64, height| landing([0.5, top, 0.5], height, &[((0, 0, 0), state)]);
    // Heights and damage as recorded, with the floor at 0.
    for (state, top, height, damage) in [
        (STONE, 1.0, 17.0, 13.0),
        (STONE, 1.0, 4.0, 0.0),
        (STONE, 1.0, 4.5, 0.0),
        (STONE, 1.0, 5.0, 1.0),
        (STONE, 1.0, 5.25, 1.0),
        (STONE, 1.0, 7.99, 3.0),
        (STONE, 1.0, 8.5, 4.0),
        ("minecraft:soul_sand", 0.875, 16.0, 12.0),
        (HAY, 1.0, 16.0, 2.0),
        (HAY, 1.0, 10.0, 1.0),
        (HAY, 1.0, 5.0, 0.0),
        ("minecraft:honey_block", 0.9375, 16.0, 2.0),
        ("minecraft:slime_block", 1.0, 16.0, 0.0),
        (
            "minecraft:red_bed[facing=north,part=foot]",
            0.5625,
            4.5625,
            0.0,
        ),
        (
            "minecraft:red_bed[facing=north,part=foot]",
            0.5625,
            16.0,
            4.0,
        ),
        (TIP, 0.6875, 16.0, 29.0),
        (TIP, 0.6875, 5.6875, 9.0),
        (TIP, 0.6875, 2.6875, 3.0),
        (TIP, 0.6875, 1.6875, 1.0),
    ] {
        assert_eq!(on(state, top, height), damage, "{state} from {height}");
    }
    assert_eq!(
        Ground::DripstoneTip.damage(5.0),
        Some((9.0, Hazard::Stalagmite))
    );
    let base = TIP.replace("tip", "base");
    assert_eq!(Ground::of(&base, &tags()), Ground::Hard);
}

#[test]
fn the_nearest_block_that_holds_the_player_counts() {
    let both = [((0, 0, 0), HAY), ((1, 0, 0), STONE)];
    assert_eq!(landing([0.9, 1.0, 0.5], 16.0, &both), 2.0);
    assert_eq!(landing([1.1, 1.0, 0.5], 16.0, &both), 12.0);
    assert_eq!(landing([1.2, 1.0, 0.5], 16.0, &both[..1]), 2.0, "the edge");
    let carpet = [((0, 0, 0), HAY), ((0, 1, 0), "minecraft:white_carpet")];
    assert_eq!(landing([0.5, 1.0625, 0.5], 16.0, &carpet), 2.0);
}

/// Where a fall from `from` to `to` counts anew among `blocks`.
fn anew(from: [f64; 3], to: [f64; 3], blocks: &[Cell]) -> Option<f64> {
    let cells: HashMap<_, _> = blocks.iter().copied().collect();
    new_start(from, to, STANDING, &tags(), |x, y, z| {
        cells.get(&(x, y, z)).copied()
    })
}

#[test]
fn water_webs_and_bushes_hold_whatever_touches_them() {
    let beside = |state| {
        let blocks = [((1, 0, 0), state)];
        let fall = |x: f64| anew([x, 1.5, 0.5], [x, 0.0, 0.5], &blocks);
        (fall(0.75), fall(0.65))
    };
    for state in [
        "minecraft:cobweb",
        "minecraft:sweet_berry_bush[age=1]",
        "minecraft:seagrass",
        "minecraft:water[level=6]",
    ] {
        assert_eq!(beside(state), (Some(0.0), None), "{state}");
    }
    for state in ["minecraft:powder_snow", "minecraft:ladder[facing=south]"] {
        assert_eq!(beside(state), (None, None), "{state}");
    }
}

#[test]
fn a_fast_fall_does_not_skip_what_is_on_the_way() {
    for state in [
        "minecraft:powder_snow",
        "minecraft:ladder[facing=south]",
        "minecraft:cobweb",
        "minecraft:water[level=0]",
    ] {
        let blocks = [((0, 5, 0), state)];
        let fall = |from: f64| anew([0.5, from, 0.5], [0.5, 1.0, 0.5], &blocks);
        assert_eq!(fall(9.0), Some(9.0), "{state}");
        assert_eq!(fall(3.1), None, "{state}");
    }
    // On the way sideways as well: the cell passed at that height.
    let ladder = [((2, 5, 0), "minecraft:ladder[facing=south]")];
    assert!(anew([0.5, 9.0, 0.5], [4.5, 1.0, 0.5], &ladder).is_some());
    assert!(anew([0.5, 9.0, 0.5], [0.5, 1.0, 0.5], &ladder).is_none());
}

/// The damage of a fall from 16 blocks up, as a client falls, through `blocks`.
fn fall_through(blocks: &[Cell]) -> f32 {
    let mut exposure = Exposure::default();
    let (mut y, mut speed) = (16.0_f64, 0.0);
    loop {
        speed = (speed + 0.08) * 0.98;
        let next = (y - speed).max(0.0);
        let start = anew([0.5, y, 0.5], [0.5, next, 0.5], blocks);
        if start.is_some() {
            exposure.reset_fall();
        }
        if let Some(distance) = exposure.moved(start.unwrap_or(y), next, next == 0.0, true) {
            let damage = Ground::Hard.damage(distance);
            return damage.map_or(0.0, |(damage, _)| damage);
        }
        y = next;
    }
}

#[test]
fn passing_a_web_or_a_ladder_shortens_the_fall() {
    // The damage recorded for the same falls on the official server.
    assert_eq!(fall_through(&[]), 13.0);
    assert_eq!(fall_through(&[((0, 8, 0), "minecraft:cobweb")]), 2.0);
    assert_eq!(
        fall_through(&[((0, 8, 0), "minecraft:ladder[facing=south]")]),
        5.0
    );
}

#[test]
fn lava_halves_the_fall_every_tick() {
    let mut exposure = Exposure::default();
    exposure.moved(16.0, 15.0, false, true);
    exposure.slow_fall(0.0);
    assert_eq!(exposure.fall_distance(0.0), 8.0);
    exposure.slow_fall(0.0);
    assert_eq!(exposure.fall_distance(0.0), 4.0);
}
