//! The rules of `harm` against traces measured on the official server.
//!
//! Why: the numbers are exact per tick, so a test can follow them and catch a
//! change that play would hardly show.
//! Done: air, the burning timer, contact with blocks and fluids.
//! TODO: rain and the other dangers listed in `harm`, once they exist.
//! Sources: docs/provenance/harmful-blocks.md.

use std::collections::HashMap;

use super::*;
use crate::storage::players::{FULL_AIR, NOT_BURNING};

const FLICKER: i32 = 1;

/// Runs `ticks` ticks in `at`; the ticks that hurt, and how.
fn run(exposure: &mut Exposure, at: &Surroundings, ticks: u32) -> Vec<(u32, f32, Hazard)> {
    (1..=ticks)
        .flat_map(|tick| {
            let hits = exposure.tick_harm(at, FLICKER).hits;
            hits.into_iter()
                .map(move |(damage, kind)| (tick, damage, kind))
        })
        .collect()
}

#[test]
fn air_runs_out_after_320_ticks_and_comes_back_fourfold() {
    let mut exposure = Exposure::default();
    let under = Surroundings {
        eyes_in_water: true,
        in_water: true,
        ..Surroundings::default()
    };
    let hits = run(&mut exposure, &under, 340);
    assert_eq!(hits, [(320, 2.0, Hazard::Drown), (340, 2.0, Hazard::Drown)]);
    assert_eq!(exposure.air, 0);
    run(&mut exposure, &Surroundings::default(), 2);
    assert_eq!(exposure.air, 8);
    run(&mut exposure, &Surroundings::default(), 100);
    assert_eq!(exposure.air, FULL_AIR);
}

#[test]
fn leaving_lava_burns_on_at_every_twentieth_tick() {
    let mut exposure = Exposure::default();
    let lava = Surroundings {
        in_lava: true,
        ..Surroundings::default()
    };
    assert_eq!(run(&mut exposure, &lava, 11).len(), 11);
    assert_eq!(exposure.fire, 300);
    // Official: one hit of 1 on the 21st, 41st and 61st tick after leaving.
    let after: Vec<u32> = run(&mut exposure, &Surroundings::default(), 70)
        .iter()
        .map(|hit| hit.0)
        .collect();
    assert_eq!(after, [1, 21, 41, 61]);
    run(&mut exposure, &Surroundings::default(), 300);
    assert_eq!(exposure.fire, NOT_BURNING);
}

#[test]
fn fire_takes_twenty_ticks_to_catch() {
    let mut exposure = Exposure::default();
    let fire = Surroundings {
        fire: Some(1.0),
        ..Surroundings::default()
    };
    run(&mut exposure, &fire, 19);
    assert_eq!(exposure.fire, -1);
    run(&mut exposure, &fire, 1);
    assert_eq!(exposure.fire, 160);
    run(&mut exposure, &fire, 1);
    assert_eq!(exposure.fire, 160, "one burns off, the fire adds one");

    let mut brief = Exposure::default();
    run(&mut brief, &fire, 3);
    run(&mut brief, &Surroundings::default(), 1);
    assert_eq!(brief.fire, NOT_BURNING, "too short to catch");
}

#[test]
fn water_puts_a_burning_player_out_once() {
    let mut exposure = Exposure::default();
    exposure.fire = 300;
    let water = Surroundings {
        in_water: true,
        ..Surroundings::default()
    };
    assert!(exposure.tick_harm(&water, FLICKER).extinguished);
    assert_eq!(exposure.fire, NOT_BURNING);
    assert!(!exposure.tick_harm(&water, FLICKER).extinguished);
}

/// What the player at `position` touches among `blocks`.
fn touching(position: [f64; 3], blocks: &[((i32, i32, i32), &str)]) -> Surroundings {
    let cells: HashMap<_, _> = blocks.iter().copied().collect();
    surroundings(
        position,
        Body::Standing.shape(),
        false,
        &BlockTags::for_tests(),
        |x, y, z| cells.get(&(x, y, z)).copied(),
    )
}

const FEET: [f64; 3] = [8.5, 0.0, 8.5];

#[test]
fn a_box_reaching_into_lava_or_fire_is_in_it() {
    let beside = [((9, 0, 8), "minecraft:lava[level=1]")];
    assert!(touching([8.75, 0.0, 8.5], &beside).in_lava);
    assert!(!touching([8.69, 0.0, 8.5], &beside).in_lava);
    let fire = [((8, 0, 8), "minecraft:soul_fire")];
    assert_eq!(touching(FEET, &fire).fire, Some(2.0));
}

#[test]
fn only_eyes_under_the_surface_hold_breath() {
    let at = |level: &str| touching(FEET, &[((8, 1, 8), level)]);
    assert!(at("minecraft:water[level=1]").eyes_in_water);
    let shallow = at("minecraft:water[level=4]");
    assert!(shallow.in_water && !shallow.eyes_in_water);
    assert!(at("minecraft:kelp_plant").eyes_in_water);
    assert!(!at("minecraft:bubble_column[drag=false]").eyes_in_water);
}

#[test]
fn full_blocks_at_the_eyes_suffocate_but_not_glass_leaves_or_slabs() {
    let at = |state: &str| touching(FEET, &[((8, 1, 8), state)]).in_wall;
    assert!(at("minecraft:stone"));
    assert!(at("minecraft:soul_sand"));
    for open in [
        "minecraft:glass",
        "minecraft:oak_leaves",
        "minecraft:oak_slab[type=bottom,waterlogged=false]",
        "minecraft:lectern[facing=north,has_book=false]",
    ] {
        assert!(!at(open), "{open}");
    }
    let wall = [((9, 1, 8), "minecraft:stone")];
    assert!(touching([8.80, 0.0, 8.5], &wall).in_wall);
    assert!(!touching([8.74, 0.0, 8.5], &wall).in_wall);
}

#[test]
fn magma_burns_the_one_who_stands_on_it() {
    let magma = ((8, -1, 8), "minecraft:magma_block");
    assert!(touching([9.2, 0.0, 8.5], &[magma]).magma, "on its edge");
    let both = [magma, ((9, -1, 8), "minecraft:stone")];
    assert!(touching([8.9, 0.0, 8.5], &both).magma);
    assert!(!touching([9.1, 0.0, 8.5], &both).magma, "stone is nearer");
    let cells: HashMap<_, _> = [magma].into_iter().collect();
    let tags = BlockTags::for_tests();
    let sneaking = surroundings(FEET, Body::Crouching.shape(), true, &tags, |x, y, z| {
        cells.get(&(x, y, z)).copied()
    });
    assert!(!sneaking.magma);
}

#[test]
fn an_unlit_campfire_is_harmless() {
    let at = |state: &str| touching(FEET, &[((8, 0, 8), state)]).campfire;
    assert_eq!(at("minecraft:campfire[lit=true]"), Some(1.0));
    assert_eq!(at("minecraft:soul_campfire[lit=true]"), Some(2.0));
    assert_eq!(at("minecraft:soul_campfire[lit=false]"), None);
}

#[test]
fn a_protected_player_takes_only_what_exceeds_the_last_hit() {
    assert_eq!(counted(4.0, 0, 0.0), Some(4.0));
    // Official: a campfire's 1, then lava three ticks later takes 3 more.
    assert_eq!(counted(4.0, 7, 1.0), Some(3.0));
    assert_eq!(counted(4.0, 7, 4.0), None);
    assert_eq!(counted(1.0, 7, 4.0), None);
}

#[test]
fn a_player_without_room_crouches_or_crawls_below_the_block() {
    let body = |sneaking, state: &str| {
        let tags = BlockTags::for_tests();
        body_that_fits(FEET, sneaking, &tags, |_, y, _| {
            Some(if y == 1 { state } else { "minecraft:air" })
        })
    };
    assert_eq!(body(false, "minecraft:air"), Some(Body::Standing));
    assert_eq!(body(true, "minecraft:air"), Some(Body::Crouching));
    assert_eq!(body(false, "minecraft:stone"), Some(Body::Crawling));
    let top = "minecraft:oak_slab[type=top,waterlogged=false]";
    assert_eq!(body(false, top), Some(Body::Crouching));
    let buried = body_that_fits(FEET, false, &BlockTags::for_tests(), |_, _, _| {
        Some("minecraft:stone")
    });
    assert_eq!(buried, None);
    // Crawling under a block, the eyes are clear of it.
    let cells: HashMap<_, _> = [((8, 1, 8), "minecraft:stone")].into_iter().collect();
    let tags = BlockTags::for_tests();
    let at = surroundings(FEET, Body::Crawling.shape(), false, &tags, |x, y, z| {
        cells.get(&(x, y, z)).copied()
    });
    assert!(!at.in_wall);
}

#[test]
fn powder_snow_counts_when_the_box_reaches_it() {
    let snow = [((8, 0, 8), "minecraft:powder_snow")];
    assert_eq!(touching(FEET, &snow).powder_snow, Some((8, 8)));
    // Official: froze at 1.2999 from the block's side at 1, not at 1.31.
    assert!(touching([9.2999, 0.0, 8.5], &snow).powder_snow.is_some());
    assert!(touching([9.31, 0.0, 8.5], &snow).powder_snow.is_none());
    let head = [((8, 1, 8), "minecraft:powder_snow")];
    assert!(touching(FEET, &head).powder_snow.is_some());
    let two = [
        ((8, 0, 8), "minecraft:powder_snow"),
        ((9, 0, 8), "minecraft:powder_snow"),
    ];
    assert_eq!(touching([9.1, 0.0, 8.5], &two).powder_snow, Some((9, 8)));
}

#[test]
fn a_block_right_below_the_feet_is_needed_to_be_slow() {
    assert!(touching(FEET, &[((8, -1, 8), "minecraft:stone")]).over_block);
    assert!(!touching(FEET, &[((8, -1, 8), "minecraft:air")]).over_block);
    let above = [8.5, 0.3, 8.5];
    assert!(!touching(above, &[((8, -1, 8), "minecraft:stone")]).over_block);
    assert!(touching(above, &[((8, 0, 8), "minecraft:powder_snow")]).over_block);
}
