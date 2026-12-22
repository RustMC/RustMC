//! Two-part block placement and breaking rules: doors (including hinge and
//! double-door placement), beds (foot and head), and two-high plants.
//!
//! Why: two-part blocks occupy two cells that must both fit on placement,
//! remove each other when either half is broken, and drop their loot once in
//! Survival regardless of which half the player mines.
//! Done: doors (lower/upper halves, cursor/neighbour/double-door hinge rule),
//! beds (foot/head across all four horizontal directions), two-high plants
//! (`sunflower`, `lilac`, `rose_bush`, `peony`, `tall_grass`, `large_fern`,
//! `pitcher_plant`, `small_dripleaf`), clearing the other half when overwriting
//! a replaceable two-high plant, partner removal on break, and selecting the
//! loot-bearing half so Survival drops once.
//! TODO: redstone powering of doors and sleeping in beds. Opening doors is in
//! `server::game::use_block`, and what a door or plant stands on in `support`.
//!
//! Sources: measured against the official 26.3 server (docs/PROVENANCE.md,
//! block placement); official 26.3 `reports/blocks.json`, block tags, and
//! block loot tables (`match_block` on `half=lower` for doors/tall flowers,
//! `part=head` for beds, and both halves with `location_check` for tall grass
//! and large fern).

use std::collections::BTreeMap;

use super::single::horizontal_from_yaw;
use super::{
    BlockPos, Face, PlacementRequest, is_replaceable, is_water_source, lookup_state,
    parse_state_key,
};
use crate::chunk_adapter::RegistryTables;
use crate::discovery_java::actions::MAX_BLOCK_Y;
use crate::vanilla::feature::BlockTags;

/// Classification of two-part blocks when placing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TwoPartKind {
    /// Doors (`half=lower/upper`, `hinge=left/right`).
    Door,
    /// Beds (`part=foot/head`, `facing=...`).
    Bed,
    /// Two-high plants (`half=lower/upper`, excluding `pitcher_crop` which starts 1-high).
    TallPlant,
}

/// Detects whether `block` with `props` must be placed as two cells.
pub(super) fn classify(
    block: &str,
    props: &BTreeMap<String, String>,
    tags: &BlockTags,
) -> Option<TwoPartKind> {
    if tags.contains("minecraft:doors", block)
        || (props.contains_key("hinge")
            && matches!(
                props.get("half").map(String::as_str),
                Some("lower" | "upper")
            ))
    {
        return Some(TwoPartKind::Door);
    }
    if tags.contains("minecraft:beds", block)
        || matches!(props.get("part").map(String::as_str), Some("foot" | "head"))
    {
        return Some(TwoPartKind::Bed);
    }
    if block != "minecraft:pitcher_crop"
        && matches!(
            props.get("half").map(String::as_str),
            Some("lower" | "upper")
        )
    {
        return Some(TwoPartKind::TallPlant);
    }
    None
}

/// Plans both cells of a two-part block, returning `None` when the second cell
/// is out of bounds or not replaceable.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_two_part(
    kind: TwoPartKind,
    block: &str,
    mut props: BTreeMap<String, String>,
    target_pos: BlockPos,
    request: &PlacementRequest<'_>,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) -> Option<Vec<(BlockPos, u32)>> {
    match kind {
        TwoPartKind::Door => {
            let above_pos = Face::Up.step(target_pos);
            if above_pos.1 > MAX_BLOCK_Y {
                return None;
            }
            let above_key = tables.state_name(block_at(above_pos)?)?;
            if !is_replaceable(above_key, tags) {
                return None;
            }
            let facing = horizontal_from_yaw(request.yaw);
            let hinge = door_hinge(facing, target_pos, request, tables, tags, block_at);
            props.insert("facing".to_owned(), facing.as_str().to_owned());
            props.insert("hinge".to_owned(), hinge.to_owned());
            props.insert("half".to_owned(), "lower".to_owned());
            let lower_id = lookup_state(tables, block, &props)?;
            props.insert("half".to_owned(), "upper".to_owned());
            let upper_id = lookup_state(tables, block, &props)?;
            Some(vec![(target_pos, lower_id), (above_pos, upper_id)])
        }
        TwoPartKind::Bed => {
            let facing = horizontal_from_yaw(request.yaw);
            let head_pos = facing.step(target_pos);
            let head_key = tables.state_name(block_at(head_pos)?)?;
            if !is_replaceable(head_key, tags) {
                return None;
            }
            props.insert("facing".to_owned(), facing.as_str().to_owned());
            props.insert("part".to_owned(), "foot".to_owned());
            let foot_id = lookup_state(tables, block, &props)?;
            props.insert("part".to_owned(), "head".to_owned());
            let head_id = lookup_state(tables, block, &props)?;
            Some(vec![(target_pos, foot_id), (head_pos, head_id)])
        }
        TwoPartKind::TallPlant => {
            let above_pos = Face::Up.step(target_pos);
            if above_pos.1 > MAX_BLOCK_Y {
                return None;
            }
            let above_key = tables.state_name(block_at(above_pos)?)?;
            if !is_replaceable(above_key, tags) {
                return None;
            }
            props.insert("half".to_owned(), "lower".to_owned());
            let lower_id = lookup_state(tables, block, &props)?;
            props.insert("half".to_owned(), "upper".to_owned());
            if props.contains_key("waterlogged") {
                props.insert(
                    "waterlogged".to_owned(),
                    if is_water_source(above_key) {
                        "true"
                    } else {
                        "false"
                    }
                    .to_owned(),
                );
            }
            let upper_id = lookup_state(tables, block, &props)?;
            Some(vec![(target_pos, lower_id), (above_pos, upper_id)])
        }
    }
}

/// The side a new door hangs on, by the first of these that decides:
///
/// 1. A single door beside it makes a pair, so it hangs on the far side.
/// 2. It hangs on the side with more full blocks, counted at both halves.
/// 3. It hangs on the side of the block that was clicked.
///
/// A door on the left or more blocks on the right win over the opposite.
fn door_hinge(
    facing: Face,
    pos: BlockPos,
    request: &PlacementRequest<'_>,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) -> &'static str {
    let key_at = |at: BlockPos| block_at(at).and_then(|id| tables.state_name(id));
    let has_door = |side: Face| {
        key_at(side.step(pos)).is_some_and(|key| {
            let (name, props) = parse_state_key(key);
            tags.contains("minecraft:doors", name) && props.get("half") == Some(&"lower")
        })
    };
    let full_blocks = |side: Face| {
        let beside = side.step(pos);
        [beside, Face::Up.step(beside)]
            .into_iter()
            .filter_map(key_at)
            .filter(|key| is_full_block(key, tags))
            .count()
    };
    let (left, right) = (facing.counter_clockwise(), facing.clockwise());
    let (door_left, door_right) = (has_door(left), has_door(right));
    let (blocks_left, blocks_right) = (full_blocks(left), full_blocks(right));
    if (door_left && !door_right) || blocks_right > blocks_left {
        return "right";
    }
    if (door_right && !door_left) || blocks_left > blocks_right {
        return "left";
    }
    // How far right of the middle of the door's cell the click was, seen by
    // the player. The cursor counts from the clicked block, which is another
    // one unless that was replaced.
    let (x, _, z) = right.offset();
    let (clicked, cursor) = (request.clicked_pos, request.cursor);
    let along_x = (clicked.0 - pos.0) as f32 + cursor[0] - 0.5;
    let along_z = (clicked.2 - pos.2) as f32 + cursor[2] - 0.5;
    let aside = along_x * x as f32 + along_z * z as f32;
    if aside > 0.0 { "right" } else { "left" }
}

/// Blocks of `causes_suffocation` that are lower or narrower than their cell
/// and that neither [`PARTIAL_PROPERTIES`] nor [`PARTIAL_TAGS`] tells.
const PARTIAL_BLOCKS: [&str; 21] = [
    "bamboo",
    "brewing_stand",
    "cactus",
    "cake",
    "composter",
    "daylight_detector",
    "dirt_path",
    "dragon_egg",
    "enchanting_table",
    "end_portal_frame",
    "farmland",
    "honey_block",
    "hopper",
    "lectern",
    "moving_piston",
    "mud",
    "piston_head",
    "sniffer_egg",
    "soul_sand",
    "stonecutter",
    "turtle_egg",
];
/// Properties of slabs, stairs, fences, doors and other partial blocks.
const PARTIAL_PROPERTIES: [&str; 7] = [
    "waterlogged",
    "hinge",
    "part",
    "face",
    "attachment",
    "rotation",
    "in_wall",
];
const PARTIAL_TAGS: [&str; 5] = [
    "minecraft:pressure_plates",
    "minecraft:banners",
    "minecraft:candle_cakes",
    "minecraft:cauldrons",
    "minecraft:anvil",
];

/// Whether a block fills its whole cell. Measured for all 1,286 blocks with
/// the hinge of a door beside them (docs/PROVENANCE.md, block placement).
pub fn is_full_block(state_key: &str, tags: &BlockTags) -> bool {
    let (block, props) = parse_state_key(state_key);
    let name = block.strip_prefix("minecraft:").unwrap_or(block);
    let is = |key: &str, value: &str| props.get(key) == Some(&value);
    if tags.contains("minecraft:leaves", block)
        || matches!(name, "barrier" | "chorus_flower" | "mangrove_roots")
        || name.ends_with("copper_grate")
        || is("type", "double")
    {
        return true;
    }
    tags.contains("minecraft:causes_suffocation", block)
        && !PARTIAL_PROPERTIES.iter().any(|key| props.contains_key(key))
        && !PARTIAL_TAGS.iter().any(|tag| tags.contains(tag, block))
        && !PARTIAL_BLOCKS.contains(&name)
        && !is("extended", "true")
}

/// If placing blocks into `edits` overwrites one half of an existing replaceable
/// two-part block (e.g. `tall_grass` or `large_fern`), appends an edit clearing
/// its partner half unless already covered by `edits`.
pub(super) fn append_replaced_partners(
    edits: &mut Vec<(BlockPos, u32)>,
    tables: &RegistryTables,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) {
    let placed_positions: Vec<BlockPos> = edits.iter().map(|&(pos, _)| pos).collect();
    let mut extra = Vec::new();
    for pos in placed_positions {
        let Some(existing_id) = block_at(pos) else {
            continue;
        };
        if let Some((partner_pos, _)) = break_partner(pos, existing_id, tables, block_at)
            && !edits.iter().any(|&(p, _)| p == partner_pos)
            && !extra.iter().any(|&(p, _)| p == partner_pos)
        {
            extra.push((partner_pos, clear_state_for(partner_pos, tables, block_at)));
        }
    }
    edits.extend(extra);
}

/// Returns the state ID to set when clearing a partner half (`minecraft:water[level=0]`
/// if it was waterlogged or `tall_seagrass`, otherwise `minecraft:air`).
pub fn clear_state_for(
    pos: BlockPos,
    tables: &RegistryTables,
    block_at: impl Fn(BlockPos) -> Option<u32>,
) -> u32 {
    if let Some(id) = block_at(pos)
        && let Some(key) = tables.state_name(id)
    {
        let (name, props) = parse_state_key(key);
        if (name == "minecraft:tall_seagrass" || props.get("waterlogged").copied() == Some("true"))
            && let Ok(water) = tables.state("minecraft:water[level=0]")
        {
            return water.id;
        }
    }
    tables.air_state()
}

/// Given a broken block at `pos` with state `state_id`, returns its connected
/// partner cell and state ID if it belongs to a two-part block (door, bed,
/// or two-high plant).
pub fn break_partner(
    pos: BlockPos,
    state_id: u32,
    tables: &RegistryTables,
    block_at: impl Fn(BlockPos) -> Option<u32>,
) -> Option<(BlockPos, u32)> {
    let key = tables.state_name(state_id)?;
    let (block, props) = parse_state_key(key);

    if let Some(half) = props.get("half").copied()
        && matches!(half, "lower" | "upper")
    {
        let (partner_pos, expected_half) = if half == "lower" {
            (Face::Up.step(pos), "upper")
        } else {
            (Face::Down.step(pos), "lower")
        };
        let partner_id = block_at(partner_pos)?;
        let partner_key = tables.state_name(partner_id)?;
        let (partner_block, partner_props) = parse_state_key(partner_key);
        if partner_block == block && partner_props.get("half").copied() == Some(expected_half) {
            return Some((partner_pos, partner_id));
        }
    }

    if let Some(part) = props.get("part").copied()
        && matches!(part, "foot" | "head")
    {
        let facing = match props.get("facing").copied()? {
            "north" => Face::North,
            "south" => Face::South,
            "west" => Face::West,
            "east" => Face::East,
            _ => return None,
        };
        let (partner_pos, expected_part) = if part == "foot" {
            (facing.step(pos), "head")
        } else {
            (facing.opposite().step(pos), "foot")
        };
        let partner_id = block_at(partner_pos)?;
        let partner_key = tables.state_name(partner_id)?;
        let (partner_block, partner_props) = parse_state_key(partner_key);
        if partner_block == block && partner_props.get("part").copied() == Some(expected_part) {
            return Some((partner_pos, partner_id));
        }
    }

    None
}

/// Chooses which `(position, state_id)` to pass to the official block loot
/// tables when a Survival player breaks a two-part block, so the item drops
/// once regardless of which half was mined.
pub fn loot_source(
    broken_pos: BlockPos,
    broken_state: u32,
    partner: Option<(BlockPos, u32)>,
    tables: &RegistryTables,
) -> (BlockPos, u32) {
    let Some((partner_pos, partner_state)) = partner else {
        return (broken_pos, broken_state);
    };
    let Some(key) = tables.state_name(broken_state) else {
        return (broken_pos, broken_state);
    };
    let (block, props) = parse_state_key(key);

    // Tall grass and large fern check both halves with a neighbour location_check,
    // so rolling against `broken_pos` while `partner_pos` is still intact matches
    // the official loot table for either half.
    if matches!(block, "minecraft:tall_grass" | "minecraft:large_fern") {
        return (broken_pos, broken_state);
    }

    // Doors and tall flowers drop only from `half=lower`.
    if props.get("half").copied() == Some("upper") {
        return (partner_pos, partner_state);
    }
    // Beds drop only from `part=head`.
    if props.get("part").copied() == Some("foot") {
        return (partner_pos, partner_state);
    }
    (broken_pos, broken_state)
}
