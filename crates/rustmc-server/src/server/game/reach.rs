//! Server-side reach distance and line-of-sight checks for block actions.
//!
//! Why: a client must not break, place against, or toggle blocks that are out
//! of reach or hidden behind solid walls (#174), while legitimate clicks around
//! corners or through partial blocks (slabs, fences, panes, grass, fluids)
//! remain unobstructed.
//! Done: AABB reach distance from the standing (`1.62`) or sneaking (`1.27`)
//! eye position (matching Official 26.3's `4.5 + 1.0` Survival / `5.0 + 1.0`
//! Creative boundaries); 3D voxel DDA line-of-sight with simultaneous-edge
//! corner sealing; back-face rejection on full-cube targets; full-cube block
//! classifier across vanilla block names and state properties.
//! Not done: per-shape sub-voxel raycasting through half-blocks (slabs and
//! stairs are treated as transparent to reach rays so legitimate clicks through
//! their open halves are never falsely rejected).
//!
//! Sources: distance boundaries and sneaking eye height measured directly on
//! the official Java 26.3 server (docs/PROVENANCE.md); minecraft.wiki
//! `Attribute` (`block_interaction_range`) and `Player` (eye height); Amanatides
//! & Woo (1987) 3D voxel traversal algorithm.

use crate::server::join::GameMode;

/// Eye height of a standing player in blocks.
pub const EYE_HEIGHT: f64 = 1.62;
/// Eye height of a sneaking player in blocks (verified on Official 26.3).
pub const SNEAK_EYE_HEIGHT: f64 = 1.27;
/// Default `block_interaction_range` attribute in Survival/Adventure.
pub const SURVIVAL_REACH: f64 = 4.5;
/// Creative mode `block_interaction_range`.
pub const CREATIVE_REACH: f64 = 5.0;
/// Vanilla server reach allowance on top of `block_interaction_range`
/// (verified on Official 26.3: `5.5` Survival, `6.0` Creative to block AABB).
pub const REACH_ALLOWANCE: f64 = 1.0;

/// Maximum DDA voxel steps along a single reach ray (well above max reach ~6).
const MAX_RAY_STEPS: usize = 64;
/// Tie tolerance for detecting simultaneous axis crossings at voxel edges.
const EDGE_TIE_EPS: f64 = 1e-9;
/// Inset from a block's outer face so candidate points lie strictly inside the
/// target voxel.
const FACE_INSET: f64 = 0.01;
/// Inset from face edges when sampling the 4 visible corners of a face.
const CORNER_INSET: f64 = 0.05;
/// Tolerance allowing slight player motion when checking back-face visibility.
const BACK_FACE_EPS: f64 = 0.05;

/// Eye coordinates from feet position and sneaking flag.
pub fn eye_position(feet: [f64; 3], sneaking: bool) -> [f64; 3] {
    let height = if sneaking {
        SNEAK_EYE_HEIGHT
    } else {
        EYE_HEIGHT
    };
    [feet[0], feet[1] + height, feet[2]]
}

/// Whether `target`'s unit bounding box is within reach from the player's eyes.
pub fn within_reach(
    feet: [f64; 3],
    sneaking: bool,
    game_mode: GameMode,
    (x, y, z): (i32, i32, i32),
) -> bool {
    let reach = match game_mode {
        GameMode::Creative => CREATIVE_REACH,
        _ => SURVIVAL_REACH,
    } + REACH_ALLOWANCE;
    let eye = eye_position(feet, sneaking);
    let closest = [
        eye[0].clamp(f64::from(x), f64::from(x) + 1.0),
        eye[1].clamp(f64::from(y), f64::from(y) + 1.0),
        eye[2].clamp(f64::from(z), f64::from(z) + 1.0),
    ];
    let dist_sq: f64 = eye
        .iter()
        .zip(closest)
        .map(|(a, b)| (a - b) * (a - b))
        .sum();
    dist_sq <= reach * reach
}

/// Whether a block state fills the full `1x1x1` cube and therefore blocks
/// line-of-sight rays behind it.
///
/// Air, fluids, plants, torches, signs, slabs (except `type=double`), stairs,
/// fences, walls, panes, doors, trapdoors, gates, chests, snow layers `1..=7`,
/// and other partial shapes return `false` so legitimate clicks through or past
/// them are never rejected.
pub fn occludes_reach(state_name: &str) -> bool {
    let (base, props) = state_name
        .split_once('[')
        .map(|(b, r)| (b, r.strip_suffix(']').unwrap_or(r)))
        .unwrap_or((state_name, ""));
    let short = base.strip_prefix("minecraft:").unwrap_or(base);

    if short.ends_with("_slab") {
        return has_prop(props, "type", "double");
    }
    if short == "snow" {
        return has_prop(props, "layers", "8");
    }
    if is_non_full_block(short) {
        return false;
    }
    true
}

fn has_prop(props: &str, key: &str, value: &str) -> bool {
    props
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .any(|(k, v)| k == key && v == value)
}

fn is_non_full_block(short: &str) -> bool {
    const NON_FULL_EXACT: &[&str] = &[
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
        "lever",
        "redstone_wire",
        "repeater",
        "comparator",
        "tripwire",
        "tripwire_hook",
        "cobweb",
        "ladder",
        "scaffolding",
        "bamboo",
        "bamboo_sapling",
        "sugar_cane",
        "cactus",
        "cactus_flower",
        "wheat",
        "carrots",
        "potatoes",
        "beetroots",
        "nether_wart",
        "cocoa",
        "sweet_berry_bush",
        "torchflower",
        "torchflower_crop",
        "pitcher_crop",
        "pitcher_plant",
        "melon_stem",
        "pumpkin_stem",
        "attached_melon_stem",
        "attached_pumpkin_stem",
        "chorus_plant",
        "chorus_flower",
        "farmland",
        "dirt_path",
        "soul_sand",
        "mud",
        "honey_block",
        "enchanting_table",
        "brewing_stand",
        "bell",
        "grindstone",
        "lectern",
        "stonecutter",
        "end_portal_frame",
        "dragon_egg",
        "conduit",
        "turtle_egg",
        "sniffer_egg",
        "sea_pickle",
        "frogspawn",
        "lily_pad",
        "big_dripleaf",
        "big_dripleaf_stem",
        "small_dripleaf",
        "hanging_roots",
        "spore_blossom",
        "glow_lichen",
        "sculk_vein",
        "sculk_sensor",
        "calibrated_sculk_sensor",
        "sculk_shrieker",
        "decorated_pot",
        "flower_pot",
        "piston_head",
        "moving_piston",
        "lightning_rod",
        "pointed_dripstone",
        "daylight_detector",
        "hopper",
        "composter",
        "chest",
        "trapped_chest",
        "ender_chest",
        "heavy_core",
        "pink_petals",
        "wildflowers",
        "leaf_litter",
        "firefly_bush",
        "bush",
        "dead_bush",
        "fern",
        "large_fern",
        "short_grass",
        "tall_grass",
        "short_dry_grass",
        "tall_dry_grass",
        "sunflower",
        "lilac",
        "rose_bush",
        "peony",
        "wither_rose",
        "cornflower",
        "lily_of_the_valley",
        "eyeblossom",
        "open_eyeblossom",
        "closed_eyeblossom",
        "blue_orchid",
        "azure_bluet",
        "oxeye_daisy",
        "dandelion",
        "poppy",
        "allium",
        "red_mushroom",
        "brown_mushroom",
        "crimson_fungus",
        "warped_fungus",
        "crimson_roots",
        "warped_roots",
        "nether_sprouts",
        "vine",
        "weeping_vines",
        "weeping_vines_plant",
        "twisting_vines",
        "twisting_vines_plant",
        "cave_vines",
        "cave_vines_plant",
        "powder_snow",
        "rail",
        "powered_rail",
        "detector_rail",
        "activator_rail",
        "iron_bars",
        "chain",
        "end_rod",
        "cake",
        "lantern",
        "soul_lantern",
        "torch",
        "wall_torch",
        "soul_torch",
        "soul_wall_torch",
        "redstone_torch",
        "redstone_wall_torch",
        "campfire",
        "soul_campfire",
        "kelp",
        "kelp_plant",
        "seagrass",
        "tall_seagrass",
    ];
    if NON_FULL_EXACT.contains(&short) || short.starts_with("potted_") {
        return true;
    }
    const NON_FULL_SUFFIXES: &[&str] = &[
        "_stairs",
        "_fence",
        "_fence_gate",
        "_wall",
        "_door",
        "_trapdoor",
        "_button",
        "_pressure_plate",
        "_sign",
        "_banner",
        "_carpet",
        "_pane",
        "_bars",
        "_bed",
        "_chest",
        "_shulker_box",
        "_torch",
        "_copper_lantern",
        "_candle",
        "_cake",
        "_head",
        "_skull",
        "_rail",
        "_sapling",
        "_tulip",
        "_coral",
        "_coral_fan",
        "_coral_wall_fan",
        "_amethyst_bud",
        "_cluster",
        "_anvil",
        "_cauldron",
        "_campfire",
        "_shelf",
        "_azalea",
        "_propagule",
        "_rod",
        "_chain",
    ];
    NON_FULL_SUFFIXES
        .iter()
        .any(|suffix| short.ends_with(suffix))
}

/// Target block and click geometry for a reach + line-of-sight check.
#[derive(Debug, Clone, Copy)]
pub struct ReachTarget {
    pub pos: (i32, i32, i32),
    pub face: Option<u32>,
    pub cursor: Option<[f32; 3]>,
    /// When `true` (`Use Item On`), rays must reach the clicked `face` from
    /// outside (preventing back-face placement through a solid wall).
    pub strict_face: bool,
}

/// Combined reach distance and line-of-sight check for breaking, placing, or
/// using a block.
pub fn can_reach_block<F>(
    feet: [f64; 3],
    sneaking: bool,
    game_mode: GameMode,
    target: ReachTarget,
    mut is_blocker: F,
) -> bool
where
    F: FnMut(i32, i32, i32) -> bool,
{
    if !within_reach(feet, sneaking, game_mode, target.pos) {
        return false;
    }
    let eye = eye_position(feet, sneaking);
    if target.strict_face
        && let Some(f) = target.face
        && is_blocker(target.pos.0, target.pos.1, target.pos.2)
        && !face_is_front_facing(eye, target.pos, f)
    {
        return false;
    }
    has_line_of_sight(
        eye,
        target.pos,
        target.face,
        target.cursor,
        target.strict_face,
        &mut is_blocker,
    )
}

/// Whether `eye` is on the outside (front) half-space of `face` on `target`.
fn face_is_front_facing(eye: [f64; 3], (x, y, z): (i32, i32, i32), face: u32) -> bool {
    let (bx, by, bz) = (f64::from(x), f64::from(y), f64::from(z));
    match face {
        0 => eye[1] <= by + BACK_FACE_EPS,       // Down (y = by)
        1 => eye[1] >= by + 1.0 - BACK_FACE_EPS, // Up (y = by + 1)
        2 => eye[2] <= bz + BACK_FACE_EPS,       // North (z = bz)
        3 => eye[2] >= bz + 1.0 - BACK_FACE_EPS, // South (z = bz + 1)
        4 => eye[0] <= bx + BACK_FACE_EPS,       // West (x = bx)
        5 => eye[0] >= bx + 1.0 - BACK_FACE_EPS, // East (x = bx + 1)
        _ => true,
    }
}

/// Tests whether at least one candidate ray from `eye` to `target` reaches
/// `target` without passing through any full-cube blocker.
pub fn has_line_of_sight<F>(
    eye: [f64; 3],
    target: (i32, i32, i32),
    face: Option<u32>,
    cursor: Option<[f32; 3]>,
    strict_face: bool,
    is_blocker: &mut F,
) -> bool
where
    F: FnMut(i32, i32, i32) -> bool,
{
    let (bx, by, bz) = (
        f64::from(target.0),
        f64::from(target.1),
        f64::from(target.2),
    );
    // 1. Exact clicked cursor point (nudged inside target).
    if let Some([cx, cy, cz]) = cursor
        && cx.is_finite()
        && cy.is_finite()
        && cz.is_finite()
    {
        let p = [
            bx + f64::from(cx).clamp(FACE_INSET, 1.0 - FACE_INSET),
            by + f64::from(cy).clamp(FACE_INSET, 1.0 - FACE_INSET),
            bz + f64::from(cz).clamp(FACE_INSET, 1.0 - FACE_INSET),
        ];
        if ray_clear(eye, p, target, is_blocker) {
            return true;
        }
    }

    // 2. Center and 4 inset corners of the clicked face.
    if let Some(f) = face {
        for p in face_points((bx, by, bz), f) {
            if ray_clear(eye, p, target, is_blocker) {
                return true;
            }
        }
        if strict_face {
            return false;
        }
    }

    // 3. Block center, all 6 face centers, and 8 inset corners (allows peeking
    // around pillars/corners for breaking).
    if ray_clear(eye, [bx + 0.5, by + 0.5, bz + 0.5], target, is_blocker) {
        return true;
    }
    for f in 0..6 {
        for p in face_points((bx, by, bz), f) {
            if ray_clear(eye, p, target, is_blocker) {
                return true;
            }
        }
    }
    false
}

/// Center and 4 inset corners of `face` nudged slightly inside the block cell.
fn face_points((bx, by, bz): (f64, f64, f64), face: u32) -> [[f64; 3]; 5] {
    let lo = CORNER_INSET;
    let hi = 1.0 - CORNER_INSET;
    let uv = [(0.5, 0.5), (lo, lo), (lo, hi), (hi, lo), (hi, hi)];
    let mut out = [[0.0; 3]; 5];
    for (slot, (u, v)) in out.iter_mut().zip(uv) {
        *slot = match face {
            0 => [bx + u, by + FACE_INSET, bz + v],
            1 => [bx + u, by + 1.0 - FACE_INSET, bz + v],
            2 => [bx + u, by + v, bz + FACE_INSET],
            3 => [bx + u, by + v, bz + 1.0 - FACE_INSET],
            4 => [bx + FACE_INSET, by + u, bz + v],
            _ => [bx + 1.0 - FACE_INSET, by + u, bz + v],
        };
    }
    out
}

/// 3D Amanatides–Woo DDA from `start` to `end` (which lies inside `target`).
/// Returns `true` iff the ray enters `target` before encountering any blocker.
/// Simultaneous axis crossings (voxel edges/corners) are blocked when both
/// adjacent orthogonal cells are blockers, preventing diagonal corner peeks
/// through sealed rooms.
fn ray_clear<F>(start: [f64; 3], end: [f64; 3], target: (i32, i32, i32), is_blocker: &mut F) -> bool
where
    F: FnMut(i32, i32, i32) -> bool,
{
    let mut cx = start[0].floor() as i32;
    let mut cy = start[1].floor() as i32;
    let mut cz = start[2].floor() as i32;
    if (cx, cy, cz) == target {
        return true;
    }

    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let dz = end[2] - start[2];

    let (step_x, mut t_max_x, t_delta_x) = dda_axis(start[0], dx, cx);
    let (step_y, mut t_max_y, t_delta_y) = dda_axis(start[1], dy, cy);
    let (step_z, mut t_max_z, t_delta_z) = dda_axis(start[2], dz, cz);

    for _ in 0..MAX_RAY_STEPS {
        let t_next = t_max_x.min(t_max_y).min(t_max_z);
        if t_next > 1.0 + EDGE_TIE_EPS {
            return true;
        }
        let hit_x = (t_max_x - t_next).abs() <= EDGE_TIE_EPS;
        let hit_y = (t_max_y - t_next).abs() <= EDGE_TIE_EPS;
        let hit_z = (t_max_z - t_next).abs() <= EDGE_TIE_EPS;

        // Prevent squeezing diagonally through sealed edges between two solid blocks.
        if hit_x && hit_z && is_blocker(cx + step_x, cy, cz) && is_blocker(cx, cy, cz + step_z) {
            return false;
        }
        if hit_x && hit_y && is_blocker(cx + step_x, cy, cz) && is_blocker(cx, cy + step_y, cz) {
            return false;
        }
        if hit_y && hit_z && is_blocker(cx, cy + step_y, cz) && is_blocker(cx, cy, cz + step_z) {
            return false;
        }

        if hit_x {
            cx += step_x;
            t_max_x += t_delta_x;
        }
        if hit_y {
            cy += step_y;
            t_max_y += t_delta_y;
        }
        if hit_z {
            cz += step_z;
            t_max_z += t_delta_z;
        }

        if (cx, cy, cz) == target {
            return true;
        }
        if is_blocker(cx, cy, cz) {
            return false;
        }
    }
    false
}

fn dda_axis(origin: f64, delta: f64, cell: i32) -> (i32, f64, f64) {
    if delta > 0.0 {
        (1, (f64::from(cell + 1) - origin) / delta, 1.0 / delta)
    } else if delta < 0.0 {
        (-1, (f64::from(cell) - origin) / delta, -1.0 / delta)
    } else {
        (0, f64::INFINITY, f64::INFINITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn aabb_reach_matches_official_26_3_boundaries() {
        // Measured on Official 26.3 with target at (10, 101, 5):
        // Survival OK at x=4.51, blocked at x=4.49; Creative OK at 4.01, blocked at 3.99.
        assert!(within_reach(
            [4.51, 100.0, 5.5],
            false,
            GameMode::Survival,
            (10, 101, 5)
        ));
        assert!(!within_reach(
            [4.49, 100.0, 5.5],
            false,
            GameMode::Survival,
            (10, 101, 5)
        ));
        assert!(within_reach(
            [4.01, 100.0, 5.5],
            false,
            GameMode::Creative,
            (10, 101, 5)
        ));
        assert!(!within_reach(
            [3.99, 100.0, 5.5],
            false,
            GameMode::Creative,
            (10, 101, 5)
        ));

        // Overhead sneaking vs standing measured on Official 26.3:
        // y=107 reachable standing (eye 101.62, dist 5.38), out of reach sneaking (eye 101.27, dist 5.73).
        assert!(within_reach(
            [5.5, 100.0, 5.5],
            false,
            GameMode::Survival,
            (5, 107, 5)
        ));
        assert!(!within_reach(
            [5.5, 100.0, 5.5],
            true,
            GameMode::Survival,
            (5, 107, 5)
        ));
        assert!(within_reach(
            [5.5, 100.0, 5.5],
            true,
            GameMode::Survival,
            (5, 106, 5)
        ));
    }

    #[test]
    fn wall_blocks_break_and_place_while_peeking_around_corner_works() {
        let mut wall = HashSet::new();
        for y in 100..=102 {
            for z in 4..=6 {
                wall.insert((7, y, z));
            }
        }
        let feet = [5.5, 100.0, 5.5];
        // Target directly behind 3x3 wall is blocked for both break and place.
        assert!(!can_reach_block(
            feet,
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (8, 101, 5),
                face: Some(4),
                cursor: Some([0.0, 0.5, 0.5]),
                strict_face: false,
            },
            |x, y, z| wall.contains(&(x, y, z)),
        ));
        assert!(!can_reach_block(
            feet,
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (8, 101, 5),
                face: Some(4),
                cursor: Some([0.0, 0.5, 0.5]),
                strict_face: true,
            },
            |x, y, z| wall.contains(&(x, y, z)),
        ));

        // Clicking the BACK (East, face 5) of the wall block itself is blocked.
        assert!(!can_reach_block(
            feet,
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (7, 101, 5),
                face: Some(5),
                cursor: Some([1.0, 0.5, 0.5]),
                strict_face: true,
            },
            |x, y, z| wall.contains(&(x, y, z)),
        ));
        // Clicking the FRONT (West, face 4) of the wall block is allowed.
        assert!(can_reach_block(
            feet,
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (7, 101, 5),
                face: Some(4),
                cursor: Some([0.0, 0.5, 0.5]),
                strict_face: true,
            },
            |x, y, z| wall.contains(&(x, y, z)),
        ));

        // Single pillar directly in front hides (8,101,5) from (5.5,100,5.5)...
        let pillar: HashSet<(i32, i32, i32)> = [(7, 101, 5)].into_iter().collect();
        assert!(!can_reach_block(
            feet,
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (8, 101, 5),
                face: Some(4),
                cursor: None,
                strict_face: false,
            },
            |x, y, z| pillar.contains(&(x, y, z)),
        ));
        // ...but stepping sideways to z=4.5 lets the player peek around it!
        assert!(can_reach_block(
            [5.5, 100.0, 4.5],
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (8, 101, 5),
                face: Some(2),
                cursor: None,
                strict_face: false,
            },
            |x, y, z| pillar.contains(&(x, y, z)),
        ));
    }

    #[test]
    fn diagonal_sealed_corner_cannot_be_squeezed_through() {
        let corner: HashSet<(i32, i32, i32)> = [(6, 101, 5), (5, 101, 6)].into_iter().collect();
        assert!(!can_reach_block(
            [5.5, 100.0, 5.5],
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (6, 101, 6),
                face: None,
                cursor: None,
                strict_face: false,
            },
            |x, y, z| corner.contains(&(x, y, z)),
        ));
        // Removing one side of the corner opens a legitimate diagonal sightline.
        let half: HashSet<(i32, i32, i32)> = [(6, 101, 5)].into_iter().collect();
        assert!(can_reach_block(
            [5.5, 100.0, 5.5],
            false,
            GameMode::Creative,
            ReachTarget {
                pos: (6, 101, 6),
                face: None,
                cursor: None,
                strict_face: false,
            },
            |x, y, z| half.contains(&(x, y, z)),
        ));
    }

    #[test]
    fn occludes_reach_distinguishes_full_cubes_from_partial_blocks() {
        for full in [
            "minecraft:stone",
            "minecraft:glass",
            "minecraft:oak_leaves[persistent=true]",
            "minecraft:stone_slab[type=double,waterlogged=false]",
            "minecraft:snow[layers=8]",
            "minecraft:sea_lantern",
            "minecraft:obsidian",
            "minecraft:oak_planks",
        ] {
            assert!(occludes_reach(full), "{full} should block reach");
        }
        for partial in [
            "minecraft:air",
            "minecraft:water[level=0]",
            "minecraft:stone_slab[type=bottom,waterlogged=false]",
            "minecraft:stone_slab[type=top,waterlogged=false]",
            "minecraft:oak_stairs[facing=north,half=bottom,shape=straight]",
            "minecraft:oak_fence[east=false,north=false,south=false,waterlogged=false,west=false]",
            "minecraft:oak_door[facing=north,half=lower,hinge=left,open=true,powered=false]",
            "minecraft:glass_pane[east=false,north=false,south=false,waterlogged=false,west=false]",
            "minecraft:snow[layers=4]",
            "minecraft:short_grass",
            "minecraft:torch",
            "minecraft:lever[face=wall,facing=north,powered=false]",
            "minecraft:chest[facing=north,type=single,waterlogged=false]",
            "minecraft:farmland[moisture=0]",
        ] {
            assert!(!occludes_reach(partial), "{partial} should not block reach");
        }
    }
}
