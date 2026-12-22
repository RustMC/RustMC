//! Neighbour-connection rules for fences, walls, glass panes, iron and copper
//! bars, fence gates and stair corners. Double chests are in `chest`.
//!
//! Why: block states for connectable blocks depend on their neighbours and must
//! stay in sync whenever any adjacent block is placed, broken, or toggled,
//! including across chunk borders.
//! Done:
//! - Measured sturdy horizontal side faces for all 1,286 Java 26.3 blocks
//!   (full blocks minus connection exceptions, plus directional sturdy faces
//!   on stairs, doors, trapdoors, shelves, extended pistons, piston heads,
//!   double slabs, and 8-layer snow).
//! - Wooden fences, nether brick fences, glass panes, iron/copper bars,
//!   fence gates (`in_wall`), walls (`none`/`low`/`tall` and `up`),
//!   and stair corner shapes (`straight`, `inner_*`, `outer_*`).
//! - A bounded worklist of neighbours to reshape after any block change.
//!
//! TODO: redstone wire shapes, chorus plant connections, mushroom block faces,
//! and popping off blocks that lose their support.
//!
//! Sources: measured against the official 26.3 server (docs/PROVENANCE.md,
//! block placement); official 26.3 `reports/blocks.json` and
//! `data/minecraft/tags/block/` (`fences`, `wooden_fences`, `fence_gates`,
//! `walls`, `wall_post_override`, `bars`, `stairs`, `doors`, `trapdoors`,
//! `slabs`, `leaves`, `shulker_boxes`, `copper_chests`, `wool_carpets`).

use std::collections::{BTreeMap, HashSet, VecDeque};

use super::chest::is_chest_block;
use super::double::is_full_block;
use super::{BlockPos, Face, lookup_state, parse_state_key};
use crate::chunk_adapter::RegistryTables;
use crate::vanilla::feature::BlockTags;

/// Upper bound on neighbour-connection updates triggered by a single edit.
const MAX_NEIGHBOUR_UPDATES: usize = 256;

/// All four horizontal directions in compass order.
const HORIZONTAL: [Face; 4] = [Face::North, Face::South, Face::West, Face::East];

/// All six face directions for seeding neighbour updates.
const ALL_FACES: [Face; 6] = [
    Face::Down,
    Face::Up,
    Face::North,
    Face::South,
    Face::West,
    Face::East,
];

/// Parses a horizontal direction property value (`north`/`south`/`west`/`east`).
fn parse_horizontal(value: &str) -> Option<Face> {
    Some(match value {
        "north" => Face::North,
        "south" => Face::South,
        "west" => Face::West,
        "east" => Face::East,
        _ => return None,
    })
}

/// Parses any of the six direction property values.
fn parse_face(value: &str) -> Option<Face> {
    Some(match value {
        "down" => Face::Down,
        "up" => Face::Up,
        _ => parse_horizontal(value)?,
    })
}

/// Whether `block` is a glass pane or metal bar (`#minecraft:bars` or `*_glass_pane`).
fn is_pane_or_bar(block: &str, tags: &BlockTags) -> bool {
    tags.contains("minecraft:bars", block) || block.ends_with("glass_pane")
}

/// Whether `block` is explicitly excluded from fence, wall, pane, and bar
/// connections even when it fills its cell.
fn is_connection_exception(block: &str, tags: &BlockTags) -> bool {
    let name = block.strip_prefix("minecraft:").unwrap_or(block);
    tags.contains("minecraft:leaves", block)
        || tags.contains("minecraft:shulker_boxes", block)
        || matches!(
            name,
            "barrier"
                | "melon"
                | "pumpkin"
                | "carved_pumpkin"
                | "jack_o_lantern"
                | "chorus_flower"
                | "chorus_plant"
        )
}

/// Whether `state_key` presents a sturdy horizontal face on `side` (facing out
/// towards a neighbouring fence, wall, pane, or bar).
pub(super) fn has_sturdy_side_face(state_key: &str, side: Face, tags: &BlockTags) -> bool {
    if !side.is_horizontal() {
        return false;
    }
    let (block, props) = parse_state_key(state_key);
    if is_connection_exception(block, tags) {
        return false;
    }
    let name = block.strip_prefix("minecraft:").unwrap_or(block);

    // Directional sturdy faces measured against official 26.3.
    if tags.contains("minecraft:stairs", block) {
        let Some(facing) = props.get("facing").copied().and_then(parse_horizontal) else {
            return false;
        };
        return match props.get("shape").copied().unwrap_or("straight") {
            "straight" => side == facing,
            "inner_left" => side == facing || side == facing.counter_clockwise(),
            "inner_right" => side == facing || side == facing.clockwise(),
            _ => false,
        };
    }
    if tags.contains("minecraft:doors", block) {
        let Some(facing) = props.get("facing").copied().and_then(parse_horizontal) else {
            return false;
        };
        let open = props.get("open").copied() == Some("true");
        if !open {
            return side == facing.opposite();
        }
        return if props.get("hinge").copied() == Some("right") {
            side == facing.clockwise()
        } else {
            side == facing.counter_clockwise()
        };
    }
    if tags.contains("minecraft:trapdoors", block) {
        if props.get("open").copied() != Some("true") {
            return false;
        }
        return props
            .get("facing")
            .copied()
            .and_then(parse_horizontal)
            .is_some_and(|facing| side == facing.opposite());
    }
    if name.ends_with("_shelf") {
        return props
            .get("facing")
            .copied()
            .and_then(parse_horizontal)
            .is_some_and(|facing| side == facing.opposite());
    }
    if matches!(name, "piston" | "sticky_piston") && props.get("extended").copied() == Some("true")
    {
        return props
            .get("facing")
            .copied()
            .and_then(parse_face)
            .is_some_and(|facing| facing.is_horizontal() && side == facing.opposite());
    }
    if name == "piston_head" {
        return props
            .get("facing")
            .copied()
            .and_then(parse_face)
            .is_some_and(|facing| facing.is_horizontal() && side == facing);
    }

    // Blocks whose four side faces are full 16x16 even when their collision/top is not.
    if matches!(name, "composter" | "mud" | "soul_sand")
        || (name == "snow" && props.get("layers").copied() == Some("8"))
    {
        return true;
    }

    is_full_block(state_key, tags)
}

/// Whether `nbr_key` is a fence gate aligned perpendicular to `dir`.
fn is_perpendicular_fence_gate(nbr_key: &str, dir: Face, tags: &BlockTags) -> bool {
    let (block, props) = parse_state_key(nbr_key);
    tags.contains("minecraft:fence_gates", block)
        && props
            .get("facing")
            .copied()
            .and_then(parse_horizontal)
            .is_some_and(|facing| facing.axis() != dir.axis())
}

/// Whether a fence of type `self_block` connects in horizontal direction `dir`
/// to `nbr_key`.
fn fence_connects_to(self_block: &str, nbr_key: &str, dir: Face, tags: &BlockTags) -> bool {
    let (nbr_block, _) = parse_state_key(nbr_key);
    let same_fence_family = (tags.contains("minecraft:wooden_fences", self_block)
        && tags.contains("minecraft:wooden_fences", nbr_block))
        || (self_block == "minecraft:nether_brick_fence"
            && nbr_block == "minecraft:nether_brick_fence");
    same_fence_family
        || is_perpendicular_fence_gate(nbr_key, dir, tags)
        || has_sturdy_side_face(nbr_key, dir.opposite(), tags)
}

/// Whether a glass pane or bar connects in horizontal direction `dir` to `nbr_key`.
fn pane_connects_to(nbr_key: &str, dir: Face, tags: &BlockTags) -> bool {
    let (nbr_block, _) = parse_state_key(nbr_key);
    is_pane_or_bar(nbr_block, tags)
        || tags.contains("minecraft:walls", nbr_block)
        || has_sturdy_side_face(nbr_key, dir.opposite(), tags)
}

/// Whether a wall connects in horizontal direction `dir` to `nbr_key`.
fn wall_connects_to(nbr_key: &str, dir: Face, tags: &BlockTags) -> bool {
    let (nbr_block, _) = parse_state_key(nbr_key);
    tags.contains("minecraft:walls", nbr_block)
        || is_pane_or_bar(nbr_block, tags)
        || is_perpendicular_fence_gate(nbr_key, dir, tags)
        || has_sturdy_side_face(nbr_key, dir.opposite(), tags)
}

/// Bottom-footprint summary of the block directly above a wall, used to decide
/// `low` vs `tall` arms and whether `up` must be `true`.
#[derive(Debug, Clone, Copy, Default)]
struct WallAboveCoverage {
    /// Forces the centre post (`up=true`), e.g. `#minecraft:wall_post_override`
    /// or an upper wall with `up=true`.
    force_post: bool,
    /// Block above occupies the centre post footprint at `y=0`.
    touches_center: bool,
    /// Block above covers the wall's arm strip in `[North, South, West, East]`.
    arms: [bool; 4],
}

/// Classifies the block directly above a wall based on our measured 26.3 table.
fn wall_above_coverage(above_key: Option<&str>, tags: &BlockTags) -> WallAboveCoverage {
    let Some(key) = above_key else {
        return WallAboveCoverage::default();
    };
    let (block, props) = parse_state_key(key);
    let name = block.strip_prefix("minecraft:").unwrap_or(block);

    if matches!(name, "air" | "cave_air" | "void_air" | "water" | "lava")
        || tags.contains("minecraft:replaceable", block)
    {
        return WallAboveCoverage::default();
    }

    let full = WallAboveCoverage {
        force_post: false,
        touches_center: true,
        arms: [true; 4],
    };
    let centre = WallAboveCoverage {
        force_post: false,
        touches_center: true,
        arms: [false; 4],
    };
    let facing = props.get("facing").copied();
    let sideways = facing.and_then(parse_horizontal).is_some();

    // Blocks that reach the wall below only when they face one way.
    match name {
        "piston_head" => {
            return match facing {
                Some("down") => full,
                Some("up") => centre,
                _ => WallAboveCoverage::default(),
            };
        }
        "bell" if props.get("attachment").copied() != Some("floor") => {
            return WallAboveCoverage::default();
        }
        "grindstone" if props.get("face").copied() != Some("ceiling") => {
            return WallAboveCoverage::default();
        }
        "hopper" | "end_rod" if sideways => return WallAboveCoverage::default(),
        _ if name.ends_with("lightning_rod") && sideways => {
            return WallAboveCoverage::default();
        }
        "cake" if matches!(props.get("bites").copied(), Some("4" | "5" | "6")) => {
            return WallAboveCoverage::default();
        }
        "pale_moss_carpet" if props.get("bottom").copied() != Some("true") => {
            return WallAboveCoverage::default();
        }
        "straw_bed" | "sculk_shrieker" => return full,
        "honey_block" | "sea_pickle" | "dried_ghast" => return centre,
        _ if name.ends_with("copper_golem_statue") || name.ends_with("candle_cake") => {
            return centre;
        }
        _ => {}
    }

    if tags.contains("minecraft:wall_post_override", block) {
        return WallAboveCoverage {
            force_post: true,
            touches_center: true,
            arms: [false; 4],
        };
    }

    // Upper wall: covers each arm where upper != none, and forces post if upper up=true.
    if tags.contains("minecraft:walls", block) {
        let arms = [
            props.get("north").copied().is_some_and(|v| v != "none"),
            props.get("south").copied().is_some_and(|v| v != "none"),
            props.get("west").copied().is_some_and(|v| v != "none"),
            props.get("east").copied().is_some_and(|v| v != "none"),
        ];
        let upper_up = props.get("up").copied() == Some("true");
        return WallAboveCoverage {
            force_post: upper_up,
            touches_center: upper_up || arms.iter().any(|&a| a),
            arms,
        };
    }

    // Upper fence, pane, or bar: covers connected arms and always touches centre.
    if tags.contains("minecraft:fences", block) || is_pane_or_bar(block, tags) {
        let arms = [
            props.get("north").copied() == Some("true"),
            props.get("south").copied() == Some("true"),
            props.get("west").copied() == Some("true"),
            props.get("east").copied() == Some("true"),
        ];
        return WallAboveCoverage {
            force_post: false,
            touches_center: true,
            arms,
        };
    }

    // Fence gate: closed covers the two perpendicular arms; open leaves the cell clear.
    if tags.contains("minecraft:fence_gates", block) {
        if props.get("open").copied() == Some("true") {
            return WallAboveCoverage::default();
        }
        let arms = match props.get("facing").copied().and_then(parse_horizontal) {
            Some(Face::North | Face::South) => [false, false, true, true],
            Some(Face::West | Face::East) => [true, true, false, false],
            _ => [false; 4],
        };
        return WallAboveCoverage {
            force_post: false,
            touches_center: true,
            arms,
        };
    }

    // Blocks that never touch the wall top at y=0 (or have empty collision at y=0).
    if tags.contains("minecraft:doors", block)
        || tags.contains("minecraft:buttons", block)
        || name == "lever"
        || name.ends_with("_wall_torch")
        || name == "wall_torch"
        || tags.contains("minecraft:wall_signs", block)
        || tags.contains("minecraft:wall_hanging_signs", block)
        || name.ends_with("_wall_banner")
        || name.ends_with("_wall_skull")
        || name.ends_with("_wall_head")
        || matches!(name, "ladder" | "vine" | "tripwire_hook" | "sculk_vein")
    {
        return WallAboveCoverage::default();
    }

    // Slabs: bottom/double cover all 4 arms; top leaves bottom open.
    if tags.contains("minecraft:slabs", block) {
        let covers = matches!(props.get("type").copied(), Some("bottom" | "double"));
        return WallAboveCoverage {
            force_post: false,
            touches_center: covers,
            arms: [covers; 4],
        };
    }

    // Stairs: bottom covers all 4 arms; top leaves bottom open.
    if tags.contains("minecraft:stairs", block) {
        let covers = props.get("half").copied() == Some("bottom");
        return WallAboveCoverage {
            force_post: false,
            touches_center: covers,
            arms: [covers; 4],
        };
    }

    // Trapdoors: bottom closed covers all 4 arms; top or open leaves bottom open.
    if tags.contains("minecraft:trapdoors", block) {
        let covers = props.get("open").copied() != Some("true")
            && props.get("half").copied() == Some("bottom");
        return WallAboveCoverage {
            force_post: false,
            touches_center: covers,
            arms: [covers; 4],
        };
    }

    // Carpets cover the whole bottom face.
    if tags.contains("minecraft:wool_carpets", block)
        || matches!(name, "moss_carpet" | "pale_moss_carpet")
    {
        return WallAboveCoverage {
            force_post: false,
            touches_center: true,
            arms: [true; 4],
        };
    }

    // Full bottom face blocks (full cubes, leaves, glass, double slabs, etc.).
    if is_full_block(key, tags)
        || matches!(
            name,
            "composter"
                | "mud"
                | "soul_sand"
                | "farmland"
                | "dirt_path"
                | "daylight_detector"
                | "enchanting_table"
                | "end_portal_frame"
                | "stonecutter"
                | "lectern"
                | "campfire"
                | "soul_campfire"
                | "sculk_sensor"
                | "calibrated_sculk_sensor"
        )
    {
        return WallAboveCoverage {
            force_post: false,
            touches_center: true,
            arms: [true; 4],
        };
    }

    // A half of a double chest also covers the arm towards its partner.
    let partner = match props.get("type").copied() {
        _ if !is_chest_block(block, tags) => None,
        Some("left") => facing.and_then(parse_horizontal).map(Face::clockwise),
        Some("right") => facing
            .and_then(parse_horizontal)
            .map(Face::counter_clockwise),
        _ => None,
    };
    if let Some(partner) = partner {
        return WallAboveCoverage {
            arms: [Face::North, Face::South, Face::West, Face::East].map(|arm| arm == partner),
            ..centre
        };
    }

    // Narrow / inset blocks resting on the wall (lanterns, chains, rods, chests,
    // hoppers, pots, candles, skulls, anvils, bells, grindstones, etc.): touch
    // the centre post without reaching the outer edges of the wall arms.
    if name.ends_with("lantern") && props.get("hanging").copied() == Some("true") {
        return WallAboveCoverage::default();
    }
    if name.ends_with("chain") && props.get("axis").copied() != Some("y") {
        return WallAboveCoverage::default();
    }
    if name.ends_with("lantern")
        || name.ends_with("chain")
        || name == "end_rod"
        || name.ends_with("lightning_rod")
        || name == "flower_pot"
        || name.starts_with("potted_")
        || tags.contains("minecraft:candles", block)
        || is_chest_block(block, tags)
        || matches!(
            name,
            "ender_chest"
                | "hopper"
                | "brewing_stand"
                | "bell"
                | "grindstone"
                | "dragon_egg"
                | "heavy_core"
                | "decorated_pot"
                | "cactus"
                | "bamboo"
                | "cake"
                | "sniffer_egg"
                | "turtle_egg"
        )
        || tags.contains("minecraft:anvil", block)
        || name.ends_with("_skull")
        || name.ends_with("_head")
    {
        return WallAboveCoverage {
            force_post: false,
            touches_center: true,
            arms: [false; 4],
        };
    }

    WallAboveCoverage::default()
}

/// Computes the `shape` property (`straight`, `outer_left`, `outer_right`,
/// `inner_left`, `inner_right`) for a stair at `pos` with `facing` and `half`.
fn compute_stair_shape(
    pos: BlockPos,
    facing: Face,
    half: &str,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) -> &'static str {
    let stair_at = |at: BlockPos| -> Option<(Face, &str)> {
        let key = block_at(at).and_then(|id| tables.state_name(id))?;
        let (block, props) = parse_state_key(key);
        if !tags.contains("minecraft:stairs", block) {
            return None;
        }
        let nbr_facing = props.get("facing").copied().and_then(parse_horizontal)?;
        let nbr_half = props.get("half").copied()?;
        Some((nbr_facing, nbr_half))
    };

    let same_orientation =
        |at: BlockPos| -> bool { stair_at(at).is_some_and(|(nf, nh)| nf == facing && nh == half) };

    // 1. Front neighbour has priority: forms an outer corner if perpendicular
    //    with the same half and not guarded on the opposite side.
    if let Some((front_facing, front_half)) = stair_at(facing.step(pos))
        && front_half == half
        && front_facing.axis() != facing.axis()
        && !same_orientation(front_facing.opposite().step(pos))
    {
        return if front_facing == facing.counter_clockwise() {
            "outer_left"
        } else {
            "outer_right"
        };
    }

    // 2. Back neighbour: forms an inner corner if perpendicular with the same
    //    half and not guarded on that side.
    if let Some((back_facing, back_half)) = stair_at(facing.opposite().step(pos))
        && back_half == half
        && back_facing.axis() != facing.axis()
        && !same_orientation(back_facing.step(pos))
    {
        return if back_facing == facing.counter_clockwise() {
            "inner_left"
        } else {
            "inner_right"
        };
    }

    "straight"
}

/// Recomputes the connected state of the block at `pos` (currently `state_id`),
/// returning `Some(new_id)` if its state changes.
fn recompute_block(
    pos: BlockPos,
    state_id: u32,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) -> Option<u32> {
    let key = tables.state_name(state_id)?;
    // Only blocks with properties have a shape to change; most have none.
    if !key.contains('[') {
        return None;
    }
    let (block, borrowed) = parse_state_key(key);
    let key_at = |at: BlockPos| block_at(at).and_then(|id| tables.state_name(id));

    let owned_props = || -> BTreeMap<String, String> {
        borrowed
            .iter()
            .map(|(&k, &v)| (k.to_owned(), v.to_owned()))
            .collect()
    };

    // 1. Fences
    if tags.contains("minecraft:fences", block) {
        let mut props = owned_props();
        for dir in HORIZONTAL {
            let conn =
                key_at(dir.step(pos)).is_some_and(|nbr| fence_connects_to(block, nbr, dir, tags));
            props.insert(
                dir.as_str().to_owned(),
                if conn { "true" } else { "false" }.to_owned(),
            );
        }
        let next = lookup_state(tables, block, &props)?;
        return (next != state_id).then_some(next);
    }

    // 2. Glass panes and iron/copper bars
    if is_pane_or_bar(block, tags) {
        let mut props = owned_props();
        for dir in HORIZONTAL {
            let conn = key_at(dir.step(pos)).is_some_and(|nbr| pane_connects_to(nbr, dir, tags));
            props.insert(
                dir.as_str().to_owned(),
                if conn { "true" } else { "false" }.to_owned(),
            );
        }
        let next = lookup_state(tables, block, &props)?;
        return (next != state_id).then_some(next);
    }

    // 3. Walls
    if tags.contains("minecraft:walls", block) {
        let conns = [
            key_at(Face::North.step(pos))
                .is_some_and(|nbr| wall_connects_to(nbr, Face::North, tags)),
            key_at(Face::South.step(pos))
                .is_some_and(|nbr| wall_connects_to(nbr, Face::South, tags)),
            key_at(Face::West.step(pos)).is_some_and(|nbr| wall_connects_to(nbr, Face::West, tags)),
            key_at(Face::East.step(pos)).is_some_and(|nbr| wall_connects_to(nbr, Face::East, tags)),
        ];
        let above = wall_above_coverage(key_at(Face::Up.step(pos)), tags);
        let side_val = |idx: usize| -> &'static str {
            if !conns[idx] {
                "none"
            } else if above.arms[idx] {
                "tall"
            } else {
                "low"
            }
        };
        let (n, s, w, e) = (side_val(0), side_val(1), side_val(2), side_val(3));
        let is_aligned = (conns[0] && conns[1] && !conns[2] && !conns[3])
            || (conns[2] && conns[3] && !conns[0] && !conns[1])
            || (conns[0] && conns[1] && conns[2] && conns[3]);
        let has_tall_line = (n == "tall" && s == "tall") || (w == "tall" && e == "tall");
        let up = if above.force_post || !is_aligned {
            true
        } else if above.touches_center {
            !has_tall_line
        } else {
            false
        };

        let mut props = owned_props();
        props.insert("north".to_owned(), n.to_owned());
        props.insert("south".to_owned(), s.to_owned());
        props.insert("west".to_owned(), w.to_owned());
        props.insert("east".to_owned(), e.to_owned());
        props.insert(
            "up".to_owned(),
            if up { "true" } else { "false" }.to_owned(),
        );
        let next = lookup_state(tables, block, &props)?;
        return (next != state_id).then_some(next);
    }

    // 4. Fence gates (`in_wall`)
    if tags.contains("minecraft:fence_gates", block) {
        let facing = borrowed.get("facing").copied().and_then(parse_horizontal)?;
        let is_wall = |side: Face| {
            key_at(side.step(pos))
                .is_some_and(|nbr| tags.contains("minecraft:walls", parse_state_key(nbr).0))
        };
        let in_wall = is_wall(facing.clockwise()) || is_wall(facing.counter_clockwise());
        let mut props = owned_props();
        props.insert(
            "in_wall".to_owned(),
            if in_wall { "true" } else { "false" }.to_owned(),
        );
        let next = lookup_state(tables, block, &props)?;
        return (next != state_id).then_some(next);
    }

    // 5. Stairs (`shape`)
    if tags.contains("minecraft:stairs", block) {
        let facing = borrowed.get("facing").copied().and_then(parse_horizontal)?;
        let half = borrowed.get("half").copied()?;
        let shape = compute_stair_shape(pos, facing, half, tables, tags, block_at);
        let mut props = owned_props();
        props.insert("shape".to_owned(), shape.to_owned());
        let next = lookup_state(tables, block, &props)?;
        return (next != state_id).then_some(next);
    }

    None
}

/// Computes the initial connected state of a newly placed block (fences, walls,
/// panes, bars, fence gates, stairs) before it is written to the world.
pub(super) fn recompute_placed(
    pos: BlockPos,
    state_id: u32,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) -> u32 {
    recompute_block(pos, state_id, tables, tags, block_at).unwrap_or(state_id)
}

/// Computes all neighbour state updates caused by the blocks at `changed`
/// having already been written to the world store.
///
/// Propagates bounded secondary updates (for example, a wall above updating
/// a wall below, or a stair corner changing a neighbouring fence).
pub fn neighbour_updates(
    changed: &[BlockPos],
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: impl Fn(BlockPos) -> Option<u32>,
) -> Vec<(BlockPos, u32)> {
    let mut overlay: BTreeMap<BlockPos, u32> = BTreeMap::new();
    let mut queue: VecDeque<BlockPos> = VecDeque::new();
    let mut queued: HashSet<BlockPos> = HashSet::new();
    let mut order: Vec<BlockPos> = Vec::new();
    let mut seen_order: HashSet<BlockPos> = HashSet::new();

    for &origin in changed {
        for face in ALL_FACES {
            let nbr = face.step(origin);
            if !changed.contains(&nbr) && queued.insert(nbr) {
                queue.push_back(nbr);
            }
        }
    }

    let mut steps = 0usize;
    while let Some(pos) = queue.pop_front() {
        queued.remove(&pos);
        if steps >= MAX_NEIGHBOUR_UPDATES {
            break;
        }
        steps += 1;

        let read = |p: BlockPos| overlay.get(&p).copied().or_else(|| block_at(p));
        let Some(current) = read(pos) else {
            continue;
        };
        if let Some(next) = recompute_block(pos, current, tables, tags, &read) {
            overlay.insert(pos, next);
            if seen_order.insert(pos) {
                order.push(pos);
            }
            for face in [Face::North, Face::South, Face::West, Face::East, Face::Down] {
                let nbr = face.step(pos);
                if queued.insert(nbr) {
                    queue.push_back(nbr);
                }
            }
        }
    }

    order
        .into_iter()
        .filter_map(|pos| overlay.get(&pos).copied().map(|state| (pos, state)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What stands on a wall decides its arms by the way it faces.
    #[test]
    fn coverage_follows_the_shape_of_the_block_above() {
        let tags = BlockTags::for_tests();
        let on_wall = |key| {
            let above = wall_above_coverage(Some(key), &tags);
            (above.arms, above.touches_center)
        };
        let none = ([false; 4], false);
        let centre = ([false; 4], true);
        let full = ([true; 4], true);
        for (key, expected) in [
            ("minecraft:bell[attachment=floor,facing=north]", centre),
            ("minecraft:bell[attachment=ceiling,facing=north]", none),
            ("minecraft:grindstone[face=ceiling,facing=north]", centre),
            ("minecraft:grindstone[face=floor,facing=north]", none),
            ("minecraft:end_rod[facing=up]", centre),
            ("minecraft:end_rod[facing=east]", none),
            ("minecraft:piston_head[facing=down]", full),
            ("minecraft:piston_head[facing=up]", centre),
            ("minecraft:piston_head[facing=west]", none),
            ("minecraft:cake[bites=3]", centre),
            ("minecraft:cake[bites=4]", none),
            ("minecraft:cauldron", none),
            ("minecraft:straw_bed[facing=north]", full),
            ("minecraft:honey_block", centre),
            (
                "minecraft:chest[facing=north,type=left]",
                ([false, false, false, true], true),
            ),
            (
                "minecraft:chest[facing=north,type=right]",
                ([false, false, true, false], true),
            ),
        ] {
            assert_eq!(on_wall(key), expected, "{key}");
        }
    }
}
