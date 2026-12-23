//! Mobs on their legs among blocks of every shape.
//!
//! Why: a cow that floats over a slab or a zombie that jumps a fence is seen at
//! once, and a fast fall must not pass through a floor.
//! Done: walls, steps, jumps, fences, slabs, thin floors, chickens, spiders and
//! water.
//! Sources: the heights of the blocks (docs/provenance/explosions.md) and the
//! step height (docs/provenance/movement-checks.md).

use std::collections::HashMap;

use super::*;
use crate::server::game::explosion::shapes::{Cuboid, cuboids};
use crate::vanilla::feature::BlockTags;

const COW: Legs = Legs {
    half_width: 0.45,
    height: 1.4,
    slowest_fall: None,
    climbs: false,
};

/// Named blocks over a floor of whole blocks below height 0.
struct Scene(HashMap<[i32; 3], Vec<Cuboid>>);

impl Scene {
    fn of(blocks: &[([i32; 3], &str)]) -> Self {
        let tags = BlockTags::for_tests();
        let shape = |state: &str| {
            let boxes = cuboids(&format!("minecraft:{state}"), &tags);
            assert!(!boxes.is_empty(), "{state}");
            boxes
        };
        Self(
            blocks
                .iter()
                .map(|(at, state)| (*at, shape(state)))
                .collect(),
        )
    }
}

impl Blocks for Scene {
    fn each_box(&mut self, cell: [i32; 3], take: &mut dyn FnMut(&Cuboid)) {
        if cell[1] < 0 {
            take(&Cuboid::WHOLE);
        }
        self.0.get(&cell).into_iter().flatten().for_each(take);
    }
}

fn at(position: [f64; 3]) -> Stance {
    Stance {
        position,
        velocity: [0.0; 3],
        on_ground: false,
    }
}

/// Lets a mob go along `way` for some ticks; the heights it was at.
fn walk(
    stance: &mut Stance,
    legs: Legs,
    way: [f64; 2],
    ticks: u32,
    blocks: &[([i32; 3], &str)],
) -> Vec<f64> {
    let mut scene = Scene::of(blocks);
    (0..ticks)
        .map(|_| {
            stride(stance, legs, way, (false, false), &mut scene);
            stance.position[1]
        })
        .collect()
}

#[test]
fn a_wall_two_blocks_high_stops_a_mob() {
    let wall = [([2, 0, 0], "stone"), ([2, 1, 0], "stone")];
    let mut cow = at([0.5, 0.0, 0.5]);
    let heights = walk(&mut cow, COW, [0.1, 0.0], 40, &wall);
    assert!((cow.position[0] - 1.55).abs() < 1e-6, "{cow:?}");
    assert!(heights.iter().all(|height| *height == 0.0), "no jump");
    assert!(cow.on_ground);
    let mut scene = Scene::of(&wall);
    assert!(stride(
        &mut cow,
        COW,
        [0.1, 0.0],
        (false, false),
        &mut scene
    ));
    // Along the wall it goes on.
    assert!(!stride(
        &mut cow,
        COW,
        [0.0, 0.1],
        (false, false),
        &mut scene
    ));
}

#[test]
fn a_mob_jumps_on_a_block_and_not_over_a_fence() {
    let block = [([2, 0, 0], "stone"), ([3, 0, 0], "stone")];
    let mut cow = at([0.5, 0.0, 0.5]);
    let heights = walk(&mut cow, COW, [0.1, 0.0], 30, &block);
    assert_eq!((cow.position[1], cow.on_ground), (1.0, true), "{cow:?}");
    let highest = heights.iter().copied().fold(0.0, f64::max);
    assert!(highest > 1.0 && highest < 1.26, "{highest}");

    let fence = [(
        [2, 0, 0],
        "oak_fence[east=false,north=true,south=true,west=false]",
    )];
    let mut cow = at([0.5, 0.0, 0.5]);
    let heights = walk(&mut cow, COW, [0.1, 0.0], 60, &fence);
    assert!(cow.position[0] < 2.0, "{cow:?}");
    assert!(heights.iter().all(|height| *height == 0.0), "no jump");
}

#[test]
fn low_blocks_are_stepped_on_without_a_jump() {
    for (state, top) in [
        ("oak_slab[type=bottom,waterlogged=false]", 0.5),
        (
            "campfire[facing=north,lit=true,signal_fire=false,waterlogged=false]",
            0.4375,
        ),
    ] {
        let mut cow = at([0.5, 0.0, 0.5]);
        let low = [([2, 0, 0], state)];
        let heights = walk(&mut cow, COW, [0.1, 0.0], 15, &low);
        assert!((cow.position[1] - top).abs() < 1e-9, "{state}: {cow:?}");
        assert!(heights.iter().all(|height| *height <= top + 1e-9));
        assert!(cow.on_ground);
        // And down again on the other side.
        walk(&mut cow, COW, [0.1, 0.0], 25, &low);
        assert_eq!(cow.position[1], 0.0);
    }
}

#[test]
fn a_mob_reaches_into_the_cell_of_a_cactus() {
    let mut cow = at([0.5, 0.0, 0.5]);
    let cactus = [([2, 0, 0], "cactus[age=0]"), ([2, 1, 0], "cactus[age=0]")];
    walk(&mut cow, COW, [0.1, 0.0], 30, &cactus);
    assert!(cow.position[0] + COW.half_width > 2.05, "{cow:?}");
}

#[test]
fn a_fast_fall_ends_on_a_thin_floor() {
    let floor = [([0, 60, 0], "oak_slab[type=top,waterlogged=false]")];
    for height in 80..130 {
        let mut cow = at([0.5, f64::from(height), 0.5]);
        walk(&mut cow, COW, [0.0; 2], 100, &floor);
        assert_eq!((cow.position[1], cow.on_ground), (61.0, true), "{height}");
    }
}

#[test]
fn falls_get_faster_but_not_those_of_chickens() {
    let mut cow = at([0.5, 200.0, 0.5]);
    walk(&mut cow, COW, [0.0; 2], 40, &[]);
    assert!(cow.velocity[1] < -2.0, "{cow:?}");
    let chicken = Legs {
        slowest_fall: Some(-0.08),
        ..COW
    };
    let mut slow = at([0.5, 200.0, 0.5]);
    walk(&mut slow, chicken, [0.0; 2], 40, &[]);
    assert_eq!(slow.velocity[1], -0.08);
}

#[test]
fn spiders_go_up_a_wall_and_mobs_rise_in_water() {
    let wall: Vec<_> = (0..5).map(|y| ([2, y, 0], "stone")).collect();
    let spider = Legs {
        climbs: true,
        ..COW
    };
    let mut up = at([0.5, 0.0, 0.5]);
    walk(&mut up, spider, [0.1, 0.0], 60, &wall);
    assert!(up.position[1] >= 5.0 || up.position[0] > 2.0, "{up:?}");

    let mut wet = at([0.5, 0.0, 0.5]);
    for _ in 0..10 {
        stride(&mut wet, COW, [0.0; 2], (false, true), &mut Scene::of(&[]));
    }
    assert!(wet.position[1] > 0.9 && !wet.on_ground, "{wet:?}");
}

#[test]
fn who_is_in_a_block_gets_out_of_it() {
    let sand = [([0, 0, 0], "stone"), ([0, 1, 0], "stone")];
    let mut cow = at([0.5, 0.0, 0.5]);
    walk(&mut cow, COW, [0.1, 0.0], 20, &sand);
    assert!(cow.position[0] > 2.0, "{cow:?}");
}
