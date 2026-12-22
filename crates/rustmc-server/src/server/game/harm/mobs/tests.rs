//! Mobs in danger against what was recorded on the official server.
//!
//! Why: a hit a tick too early or an unarmored zombie would change every farm,
//! and a mob that walks into lava by itself would empty the pastures.
//! Done: the ticks and sizes of hits, falls, sunlight's fire, keeping clear of
//! danger, and what is saved.
//! Sources: docs/provenance/harmful-blocks.md.

use std::collections::{BTreeMap, HashMap};

use super::*;

type Cell = ((i32, i32, i32), &'static str);

const COW: Shape = Shape {
    half_width: 0.45,
    height: 1.4,
    eye_height: 1.3,
};
const LAVA: &str = "minecraft:lava[level=0]";
const STONE: &str = "minecraft:stone";

fn tags() -> BlockTags {
    BlockTags::from_pairs(&[("minecraft:campfires", &["minecraft:campfire"])])
}

/// The ticks at which a mob in `scene` is hurt, and by how much; `scene` gives
/// what it touches at each tick.
fn hits(ticks: u32, scene: impl Fn(u32) -> Surroundings) -> Vec<(u32, f32)> {
    let mut exposure = Exposure::of_mob(&BTreeMap::new(), 0.0);
    let mut protection = Protection::default();
    let mut hits = Vec::new();
    for tick in 1..=ticks {
        protection.tick();
        for (amount, hazard) in exposure.tick_harm(&scene(tick), 0).hits {
            if let Some((counts, _)) = protection.take(amount, &Source::World(hazard)) {
                hits.push((tick, counts));
            }
        }
    }
    hits
}

fn until(last: u32, at: Surroundings) -> impl Fn(u32) -> Surroundings {
    move |tick| {
        if tick <= last {
            at
        } else {
            Surroundings::default()
        }
    }
}

#[test]
fn hits_fall_on_the_recorded_ticks() {
    let lava = Surroundings {
        in_lava: true,
        ..Surroundings::default()
    };
    let recorded = [(1, 4.0), (11, 4.0), (21, 4.0), (51, 1.0), (71, 1.0)];
    assert_eq!(hits(80, until(30, lava)), recorded);
    assert_eq!(hits(400, until(30, lava)).len(), 17);

    let fire = Surroundings {
        fire: Some(1.0),
        ..Surroundings::default()
    };
    let burnt: Vec<u32> = hits(260, until(60, fire)).iter().map(|hit| hit.0).collect();
    assert_eq!(burnt[..8], [1, 11, 21, 31, 41, 51, 81, 101]);
    assert_eq!(burnt.len(), 13);

    let wall = Surroundings {
        in_wall: true,
        ..Surroundings::default()
    };
    assert_eq!(hits(30, until(30, wall)), [(1, 1.0), (11, 1.0), (21, 1.0)]);
    let water = Surroundings {
        in_water: true,
        eyes_in_water: true,
        ..Surroundings::default()
    };
    let drowning = [(320, 2.0), (340, 2.0), (360, 2.0)];
    assert_eq!(hits(360, until(360, water)), drowning);
}

#[test]
fn the_sun_hurts_a_tick_after_it_lights_a_mob_and_again_when_it_lights_it_anew() {
    // Recorded: lit at the end of ticks 22 and 72; hits at 23, 43, 63, 73.
    let mut exposure = Exposure::of_mob(&BTreeMap::new(), 0.0);
    let mut protection = Protection::default();
    let mut hurt = Vec::new();
    for tick in 1..=80 {
        protection.tick();
        for (amount, hazard) in exposure.tick_harm(&Surroundings::default(), 0).hits {
            if protection.take(amount, &Source::World(hazard)).is_some() {
                hurt.push(tick);
            }
        }
        if tick == 22 || tick == 72 {
            exposure.set_alight();
        }
    }
    assert_eq!(hurt, [23, 43, 63, 73]);
    assert_eq!(exposure.fire, 152);
}

#[test]
fn only_a_blow_throws_a_mob() {
    let mut protection = Protection::default();
    let lava = Source::World(Hazard::Lava);
    let blow = Source::Creature {
        id: 1,
        from: [0.0; 3],
    };
    assert_eq!(protection.take(4.0, &lava), Some((4.0, true)));
    assert!(!protection.is_knocked());
    // Within its protection only the part above the last hit counts, and does
    // not throw it.
    assert!(!protection.lets_through(4.0) && protection.lets_through(6.0));
    assert_eq!(protection.take(3.0, &blow), None);
    assert_eq!(protection.take(6.0, &blow), Some((2.0, false)));
    assert!(!protection.is_knocked());
    (0..10).for_each(|_| protection.tick());
    assert_eq!(protection.take(6.0, &blow), Some((6.0, true)));
    let flying = (0..10)
        .take_while(|_| {
            protection.tick();
            protection.is_knocked()
        })
        .count();
    assert_eq!(flying, 5);
}

/// The damage of a mob that falls from `height` onto a floor at 0 through
/// `blocks`, with a mob's speed.
fn fall(height: f64, blocks: &[Cell]) -> f32 {
    let cells: HashMap<_, _> = blocks.iter().copied().collect();
    let mut exposure = Exposure::of_mob(&BTreeMap::new(), height);
    let (mut y, mut speed) = (height, 0.0);
    loop {
        speed = (speed + 0.08) * 0.98;
        let next = (y - speed).max(0.0);
        let hit = mob_fall(
            &mut exposure,
            ([0.5, y, 0.5], [0.5, next, 0.5]),
            next == 0.0,
            COW,
            &tags(),
            |x, y, z| cells.get(&(x, y, z)).copied(),
        );
        if next == 0.0 {
            return hit.map_or(0.0, |(damage, _)| damage);
        }
        y = next;
    }
}

#[test]
fn falls_hurt_as_recorded() {
    let recorded = [(3.2, 0.0), (4.0, 1.0), (5.0, 2.0), (8.0, 5.0), (11.6, 8.0)];
    for (height, damage) in recorded {
        assert_eq!(fall(height, &[]), damage, "{height}");
    }
    assert_eq!(fall(24.0, &[]), 21.0);
    let hay = ((0, -1, 0), "minecraft:hay_block[axis=y]");
    assert_eq!(fall(12.0, &[hay]), 1.0);
    // One block of water is enough, however fast the fall.
    let water = |y| ((0, y, 0), "minecraft:water[level=0]");
    for height in [5.0, 9.0, 12.0, 12.3, 13.5, 17.0, 40.0] {
        assert_eq!(fall(height, &[water(0)]), 0.0, "{height}");
    }
}

/// Whether a cow on stone at the origin keeps from walking east.
fn stops(changed: &[Cell], deepest: i32) -> bool {
    let mut cells = HashMap::new();
    for x in -2..=2 {
        for z in -2..=2 {
            for y in -9..=2 {
                cells.insert((x, y, z), if y < 0 { STONE } else { "minecraft:air" });
            }
        }
    }
    cells.extend(changed.iter().copied());
    let state_at = |x, y, z| cells.get(&(x, y, z)).copied();
    let from = [0.6, 0.0, 0.5];
    leads_to_harm(from, [0.1, 0.0], COW, deepest, &tags(), state_at)
}

#[test]
fn a_mob_keeps_clear_of_danger_but_not_of_the_way_out() {
    assert!(!stops(&[], EASY_DROP));
    for danger in [
        LAVA,
        "minecraft:fire[age=0]",
        "minecraft:powder_snow",
        "minecraft:campfire[lit=true]",
    ] {
        assert!(stops(&[((1, 0, 0), danger)], EASY_DROP), "{danger}");
        // Already in it on that side: it may go on.
        let around = [((0, 0, 0), danger), ((1, 0, 0), "minecraft:air")];
        assert!(!stops(&around, EASY_DROP), "{danger}");
    }
    assert!(!stops(
        &[((1, 0, 0), "minecraft:campfire[lit=false]")],
        EASY_DROP
    ));
    // Lava or magma in the floor ahead, and water there.
    assert!(stops(&[((1, -1, 0), LAVA)], EASY_DROP));
    assert!(stops(&[((1, -1, 0), "minecraft:magma_block")], EASY_DROP));
    let water = [((1, -1, 0), "minecraft:water[level=0]")];
    assert!(!stops(&water, EASY_DROP));
}

#[test]
fn a_mob_steps_down_three_blocks_and_a_hunter_more() {
    let hole =
        |depth: i32| -> Vec<Cell> { (1..=depth).map(|y| ((1, -y, 0), "minecraft:air")).collect() };
    assert!(!stops(&hole(3), EASY_DROP));
    assert!(stops(&hole(4), EASY_DROP));
    assert!(!stops(&hole(8), drop_dared(20.0, 20.0)));
    assert_eq!(drop_dared(20.0, 20.0), 16);
    assert_eq!(drop_dared(5.0, 20.0), EASY_DROP);
}

#[test]
fn the_clocks_of_a_mob_are_saved_like_the_official_ones() {
    use crate::storage::nbt::Tag;
    let mut tags = BTreeMap::from([("TicksFrozen".to_owned(), Tag::Int(9))]);
    let mut exposure = Exposure::of_mob(&BTreeMap::new(), 70.0);
    exposure.write(&mut tags, 70.0);
    assert_eq!(tags.get("Fire"), Some(&Tag::Short(0)));
    assert_eq!(tags.get("Air"), Some(&Tag::Short(300)));
    assert_eq!(tags.get("TicksFrozen"), None);

    (exposure.air, exposure.fire, exposure.frozen) = (-3, 120, 44);
    exposure.moved(74.0, 70.0, false, true);
    exposure.write(&mut tags, 70.0);
    assert_eq!(tags.get("fall_distance"), Some(&Tag::Double(4.0)));
    assert_eq!(Exposure::of_mob(&tags, 70.0), exposure);

    let absurd = BTreeMap::from([
        ("Air".to_owned(), Tag::Short(-30_000)),
        ("Fire".to_owned(), Tag::Short(-20)),
        ("TicksFrozen".to_owned(), Tag::Int(i32::MAX)),
        ("fall_distance".to_owned(), Tag::Double(f64::NAN)),
    ]);
    let read = Exposure::of_mob(&absurd, 70.0);
    assert_eq!((read.air, read.fire, read.frozen), (-20, 0, 140));
    assert_eq!(read.fall_distance(0.0), 0.0);
}

#[test]
fn others_are_told_of_fire_and_frost_until_they_are_gone() {
    let calm = Exposure::of_mob(&BTreeMap::new(), 0.0);
    let entries = |now: &Exposure, shown: &Exposure| {
        let mut body = Vec::new();
        now.put_entries(shown, &mut body);
        body
    };
    let mut burning = calm;
    burning.set_alight();
    assert!(burning.looks_different(&calm));
    assert_eq!(entries(&burning, &calm), [0, 0, 1]);
    assert_eq!(entries(&calm, &burning), [0, 0, 0]);
    let mut frozen = calm;
    frozen.frozen = 140;
    assert_eq!(entries(&frozen, &calm), [7, 1, 0x8c, 1]);
    assert_eq!(entries(&calm, &frozen), [7, 1, 0]);
    assert!(entries(&calm, &calm).is_empty());
    assert!(!calm.looks_different(&calm));
}

#[test]
fn a_corner_is_not_cut_through_a_fire() {
    // The box half a block ahead has passed the fire's corner, the next step
    // has not.
    let fire = HashMap::from([((1, 0, -1), "minecraft:fire[age=0]")]);
    let state_at = |x, y, z| match fire.get(&(x, y, z)) {
        Some(state) => Some(*state),
        None => Some(if y < 0 { STONE } else { "minecraft:air" }),
    };
    let slender = Shape {
        half_width: 0.3,
        ..COW
    };
    let slanted = |position| {
        let way = [0.08, 0.08];
        leads_to_harm(position, way, slender, EASY_DROP, &tags(), state_at)
    };
    assert!(slanted([0.65, 0.0, 0.2]));
    assert!(!slanted([0.65, 0.0, 0.31]));
}
