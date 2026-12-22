//! Block collision and AABB movement physics for passive animals (`minecraft:cow`).
//!
//! Why: checking only the center point against `StateKind::Solid` caused cows
//! to step onto non-collidable vegetation (`short_grass`, flowers, ferns) and
//! clip their 0.9-wide body into adjacent grass blocks. Separate X/Z AABB
//! sweeps, passable-block filtering, and vanilla jump-over-ledge physics keep
//! movement smooth and grounded.
//! Done: non-collidable block classifier (`is_passable_block`), full-footprint
//! AABB clearance and ground-support queries, axis-separated X/Z sliding,
//! vanilla `0.42` upward jump over 1-block ledges, gravity, and water buoyancy.
//! TODO: fractional collision heights for slabs, stairs, and snow layers
//! `2..=7` (currently treated as full solid blocks).
//!
//! Sources: minecraft.wiki `Cow` (hitbox `0.9 x 1.4` adult, `0.45 x 0.7` baby),
//! `Entity` (gravity `0.08`, jump velocity `0.42`).

use super::{Animal, AnimalKind};
use crate::chunk_adapter::StateKind;

/// Downward gravity acceleration in blocks per tick squared.
const GRAVITY: f64 = 0.08;
/// Maximum downward speed for chickens (slow-fall wing flapping).
const CHICKEN_MAX_FALL: f64 = -0.08;
/// Upward buoyancy step when feet are in water.
const WATER_BUOYANCY: f64 = 0.05;
/// Vanilla jump impulse when climbing a 1-block ledge.
const JUMP_VELOCITY: f64 = 0.42;
/// Small vertical inset to avoid grazing the floor/ceiling block boundary.
const BOX_EPS: f64 = 0.01;

/// Whether a block state has NO solid collision box so an animal walks freely
/// through it (air, fluids, grass, ferns, flowers, leaf litter, snow layer 1,
/// torches, rails, signs, open gates/doors, crops, vines, etc.).
pub fn is_passable_block(state_name: &str) -> bool {
    let (base, props) = state_name
        .split_once('[')
        .map(|(b, r)| (b, r.strip_suffix(']').unwrap_or(r)))
        .unwrap_or((state_name, ""));
    let short = base.strip_prefix("minecraft:").unwrap_or(base);

    if short == "snow" {
        return has_prop(props, "layers", "1");
    }
    if short.ends_with("_fence_gate") || short.ends_with("_door") || short.ends_with("_trapdoor") {
        return has_prop(props, "open", "true");
    }

    const PASSABLE_EXACT: &[&str] = &[
        "air",
        "cave_air",
        "void_air",
        "water",
        "lava",
        "bubble_column",
        "light",
        "structure_void",
        "fire",
        "soul_fire",
        "nether_portal",
        "end_portal",
        "end_gateway",
        "short_grass",
        "tall_grass",
        "short_dry_grass",
        "tall_dry_grass",
        "fern",
        "large_fern",
        "bush",
        "dead_bush",
        "firefly_bush",
        "sweet_berry_bush",
        "leaf_litter",
        "wildflowers",
        "pink_petals",
        "dandelion",
        "poppy",
        "blue_orchid",
        "allium",
        "azure_bluet",
        "oxeye_daisy",
        "cornflower",
        "lily_of_the_valley",
        "wither_rose",
        "torchflower",
        "torchflower_crop",
        "pitcher_crop",
        "pitcher_plant",
        "sunflower",
        "lilac",
        "rose_bush",
        "peony",
        "eyeblossom",
        "open_eyeblossom",
        "closed_eyeblossom",
        "cactus_flower",
        "red_mushroom",
        "brown_mushroom",
        "crimson_fungus",
        "warped_fungus",
        "crimson_roots",
        "warped_roots",
        "nether_sprouts",
        "hanging_roots",
        "spore_blossom",
        "glow_lichen",
        "sculk_vein",
        "vine",
        "weeping_vines",
        "weeping_vines_plant",
        "twisting_vines",
        "twisting_vines_plant",
        "cave_vines",
        "cave_vines_plant",
        "sugar_cane",
        "wheat",
        "carrots",
        "potatoes",
        "beetroots",
        "nether_wart",
        "melon_stem",
        "pumpkin_stem",
        "attached_melon_stem",
        "attached_pumpkin_stem",
        "kelp",
        "kelp_plant",
        "seagrass",
        "tall_seagrass",
        "cobweb",
        "lever",
        "redstone_wire",
        "tripwire",
        "tripwire_hook",
        "torch",
        "wall_torch",
        "soul_torch",
        "soul_wall_torch",
        "redstone_torch",
        "redstone_wall_torch",
        "rail",
        "powered_rail",
        "detector_rail",
        "activator_rail",
        "powder_snow",
    ];
    if PASSABLE_EXACT.contains(&short) {
        return true;
    }
    const PASSABLE_SUFFIXES: &[&str] = &[
        "_sapling",
        "_tulip",
        "_button",
        "_pressure_plate",
        "_sign",
        "_banner",
        "_rail",
        "_torch",
        "_coral",
        "_coral_fan",
        "_coral_wall_fan",
    ];
    PASSABLE_SUFFIXES
        .iter()
        .any(|suffix| short.ends_with(suffix))
}

fn has_prop(props: &str, key: &str, value: &str) -> bool {
    props
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .any(|(k, v)| k == key && v == value)
}

/// Steps one tick of animal AABB movement, wall sliding, 1-block ledge jumping,
/// gravity (with chicken slow-fall), and water buoyancy.
pub(super) fn step_animal<F, G>(
    animal: &mut Animal,
    desired_vel: [f64; 2],
    is_solid: F,
    block_kind: G,
) where
    F: Fn(i32, i32, i32) -> bool,
    G: Fn(i32, i32, i32) -> StateKind,
{
    let prev_pos = animal.position;
    let prev_yaw = animal.yaw;
    let (hw, h) = animal.bounds();
    let max_fall = if animal.kind == AnimalKind::Chicken {
        CHICKEN_MAX_FALL
    } else {
        -1.0
    };

    // Blend knockback decay with AI steering.
    let vx = if animal.protection.is_knocked() {
        animal.velocity[0] * 0.85
    } else {
        desired_vel[0]
    };
    let vz = if animal.protection.is_knocked() {
        animal.velocity[2] * 0.85
    } else {
        desired_vel[1]
    };
    animal.velocity[0] = vx;
    animal.velocity[2] = vz;

    // Axis-separated horizontal collision with full AABB so the body slides
    // cleanly along grass blocks without clipping inside edges.
    let mut blocked_horiz = false;
    let mut need_jump = false;

    let try_x = animal.position[0] + vx;
    if box_clear(
        try_x,
        animal.position[1],
        animal.position[2],
        hw,
        h,
        &is_solid,
    ) {
        animal.position[0] = try_x;
    } else {
        blocked_horiz = true;
        if animal.on_ground
            && box_clear(
                try_x,
                animal.position[1] + 1.0,
                animal.position[2],
                hw,
                h,
                &is_solid,
            )
        {
            need_jump = true;
        }
    }

    let try_z = animal.position[2] + vz;
    if box_clear(
        animal.position[0],
        animal.position[1],
        try_z,
        hw,
        h,
        &is_solid,
    ) {
        animal.position[2] = try_z;
    } else {
        blocked_horiz = true;
        if animal.on_ground
            && box_clear(
                animal.position[0],
                animal.position[1] + 1.0,
                try_z,
                hw,
                h,
                &is_solid,
            )
        {
            need_jump = true;
        }
    }

    if need_jump && animal.on_ground {
        animal.velocity[1] = JUMP_VELOCITY;
        animal.on_ground = false;
    } else if blocked_horiz && !need_jump {
        animal.wander_target = None;
        if animal.panic_ticks > 0 {
            animal.panic_dir = [-animal.panic_dir[0], -animal.panic_dir[1]];
        }
    }

    // Water buoyancy or vertical gravity + footprint ground/ceiling collision.
    let fx = animal.position[0].floor() as i32;
    let fy = animal.position[1].floor() as i32;
    let fz = animal.position[2].floor() as i32;
    if block_kind(fx, fy, fz) == StateKind::Fluid {
        animal.velocity[1] = (animal.velocity[1] + WATER_BUOYANCY).min(0.15);
        let ny = animal.position[1] + animal.velocity[1];
        if box_clear(animal.position[0], ny, animal.position[2], hw, h, &is_solid) {
            animal.position[1] = ny;
        }
        animal.on_ground = false;
    } else {
        // Apply vertical velocity BEFORE gravity + 0.98 air drag (exact vanilla
        // jump parabola: vy0 = 0.42 reaches ~1.25 blocks, clearing 1-block ledges).
        let ny = animal.position[1] + animal.velocity[1];
        if animal.velocity[1] <= 0.0 {
            let below_y = (ny - BOX_EPS).floor() as i32;
            if footprint_has_solid(
                animal.position[0],
                below_y,
                animal.position[2],
                hw,
                &is_solid,
            ) {
                animal.position[1] = f64::from(below_y + 1);
                animal.velocity[1] = 0.0;
                animal.on_ground = true;
            } else {
                animal.position[1] = ny;
                animal.velocity[1] = ((animal.velocity[1] - GRAVITY) * 0.98).max(max_fall);
                animal.on_ground = false;
            }
        } else if box_clear(animal.position[0], ny, animal.position[2], hw, h, &is_solid) {
            animal.position[1] = ny;
            animal.velocity[1] = ((animal.velocity[1] - GRAVITY) * 0.98).max(max_fall);
            animal.on_ground = false;
        } else {
            // Bumped head on ceiling.
            animal.velocity[1] = 0.0;
            animal.on_ground = false;
        }
    }

    let moved_sq = (animal.position[0] - prev_pos[0]).powi(2)
        + (animal.position[1] - prev_pos[1]).powi(2)
        + (animal.position[2] - prev_pos[2]).powi(2);
    if moved_sq > 1e-6 || (animal.yaw - prev_yaw).abs() > 0.5 {
        animal.moved = true;
    }
}

/// Whether the entire AABB `[x - hw, x + hw] × [y, y + h] × [z - hw, z + hw]`
/// is free of solid blocks.
pub(in crate::server::game) fn box_clear<F>(
    x: f64,
    y: f64,
    z: f64,
    hw: f64,
    h: f64,
    is_solid: &F,
) -> bool
where
    F: Fn(i32, i32, i32) -> bool,
{
    let min_x = (x - hw + BOX_EPS).floor() as i32;
    let max_x = (x + hw - BOX_EPS).floor() as i32;
    let min_y = (y + BOX_EPS).floor() as i32;
    let max_y = (y + h - BOX_EPS).floor() as i32;
    let min_z = (z - hw + BOX_EPS).floor() as i32;
    let max_z = (z + hw - BOX_EPS).floor() as i32;
    for by in min_y..=max_y {
        for bz in min_z..=max_z {
            for bx in min_x..=max_x {
                if is_solid(bx, by, bz) {
                    return false;
                }
            }
        }
    }
    true
}

/// Whether any block under the cow's horizontal footprint at level `y` is solid.
fn footprint_has_solid<F>(x: f64, y: i32, z: f64, hw: f64, is_solid: &F) -> bool
where
    F: Fn(i32, i32, i32) -> bool,
{
    let min_x = (x - hw + BOX_EPS).floor() as i32;
    let max_x = (x + hw - BOX_EPS).floor() as i32;
    let min_z = (z - hw + BOX_EPS).floor() as i32;
    let max_z = (z + hw - BOX_EPS).floor() as i32;
    for bz in min_z..=max_z {
        for bx in min_x..=max_x {
            if is_solid(bx, y, bz) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passable_classifier_lets_cows_walk_through_grass_and_blocks_solid_terrain() {
        for passable in [
            "minecraft:air",
            "minecraft:short_grass",
            "minecraft:tall_grass[half=lower]",
            "minecraft:fern",
            "minecraft:poppy",
            "minecraft:dandelion",
            "minecraft:leaf_litter[facing=north,segment_amount=2]",
            "minecraft:wildflowers[facing=south,segment_amount=1]",
            "minecraft:snow[layers=1]",
            "minecraft:oak_fence_gate[facing=north,in_wall=false,open=true,powered=false]",
            "minecraft:torch",
        ] {
            assert!(is_passable_block(passable), "{passable} should be passable");
        }
        for solid in [
            "minecraft:grass_block[snowy=false]",
            "minecraft:dirt",
            "minecraft:stone",
            "minecraft:oak_log[axis=y]",
            "minecraft:snow[layers=2]",
            "minecraft:oak_fence_gate[facing=north,in_wall=false,open=false,powered=false]",
        ] {
            assert!(!is_passable_block(solid), "{solid} should be solid");
        }
    }

    #[test]
    fn cow_walks_through_short_grass_and_never_clips_into_solid_wall() {
        let mut cow = Animal::new_for_test(AnimalKind::Cow, 1, [0.5, 64.0, 0.5], 0, 0, false);
        // Solid floor at y=63; solid wall at x=2 (y=64..=65); short_grass at (1,64,0) is NOT solid.
        let is_solid = |x: i32, y: i32, _z: i32| y <= 63 || (x == 2 && (64..=65).contains(&y));
        for _ in 0..30 {
            step_animal(&mut cow, [0.10, 0.0], is_solid, |_, _, _| StateKind::Air);
        }
        assert_eq!(
            cow.position[1], 64.0,
            "cow must stay grounded, not jump on grass"
        );
        assert!(
            cow.position[0] + 0.45 <= 2.0 + 0.02,
            "cow hitbox must not clip inside wall at x=2; x={}",
            cow.position[0]
        );
        assert!(
            cow.position[0] > 1.4,
            "cow should walk through grass up to wall"
        );
    }

    #[test]
    fn cow_jumps_smoothly_onto_one_block_grass_ledge() {
        let mut cow = Animal::new_for_test(AnimalKind::Cow, 2, [0.5, 64.0, 0.5], 0, 0, false);
        let is_solid = |x: i32, y: i32, _z: i32| y <= 63 || (x >= 2 && y == 64);
        for _ in 0..40 {
            step_animal(&mut cow, [0.10, 0.0], is_solid, |_, _, _| StateKind::Air);
        }
        assert!(
            cow.position[0] > 2.2 && (cow.position[1] - 65.0).abs() < 1e-6 && cow.on_ground,
            "cow should jump up and stand on 1-block ledge; pos={:?} ground={}",
            cow.position,
            cow.on_ground
        );
    }

    #[test]
    fn chicken_flaps_and_falls_slowly() {
        let mut chicken =
            Animal::new_for_test(AnimalKind::Chicken, 3, [0.5, 80.0, 0.5], 0, 0, false);
        chicken.on_ground = false;
        let is_solid = |_x: i32, y: i32, _z: i32| y <= 63;
        for _ in 0..20 {
            step_animal(&mut chicken, [0.0, 0.0], is_solid, |_, _, _| StateKind::Air);
        }
        assert!(
            chicken.velocity[1] >= CHICKEN_MAX_FALL - 1e-6,
            "chicken fall speed must be capped at {CHICKEN_MAX_FALL}; got {}",
            chicken.velocity[1]
        );
    }
}
