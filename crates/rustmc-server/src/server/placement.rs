//! Pure block-placement and two-part breaking rules: turning a player's click,
//! view direction and held item into the block states to place, matching
//! official Java 26.3.
//!
//! Why: every placed block used to receive its default state (upright logs,
//! north-facing stairs, un-replaceable grass, half-doors). Keeping placement
//! rules pure lets them be tested directly and compared cell-by-cell against
//! the official server.
//! Done:
//! - Part 1: single-block direction and shape (`axis`, 4/5/6-way `facing`,
//!   `orientation`, stair/trapdoor `half`, slabs and double-slab merges,
//!   button/lever/grindstone `face`, bell `attachment`, lantern `hanging`,
//!   16-way `rotation`, `waterlogged`, wall and alternate-name items, and
//!   replacing `#minecraft:replaceable` blocks with snow only at layer 1).
//! - Part 2: two-part blocks — doors (lower/upper halves, hinge side and
//!   double-door rule), beds (foot/head), two-high plants (tall flowers, tall
//!   grass, large fern, pitcher plant, small dripleaf), refusing placement
//!   when the second part has no room, removing the partner half when breaking
//!   either half, and dropping once in Survival.
//! - Double chests: joining on placing and splitting on breaking (`chest`).
//!
//! - Connections: fences, walls, panes, bars, fence gates and stair corners
//!   take the shape their neighbours give them (`connect`).
//!
//! TODO: snow layer, candle, pickle and petal stacking; hanging-sign `attached` under
//! narrow supports; and redstone wire shapes. What holds attached blocks, and
//! which kinds still miss it, is in `support`.
//!
//! Sources: measured against the official 26.3 server (docs/PROVENANCE.md,
//! block placement); official 26.3 `reports/blocks.json`, block tags and loot
//! tables (loaded at runtime, never committed); minecraft.wiki
//! `Java Edition protocol/Packets` (Use Item On face order).

mod chest;
mod connect;
pub(super) mod double;
mod single;
pub mod support;
pub mod surfaces;

use std::collections::BTreeMap;

use crate::chunk_adapter::RegistryTables;
use crate::vanilla::feature::BlockTags;

pub use chest::{Chests, is_chest_block};
pub use connect::neighbour_updates;
pub use double::{break_partner, clear_state_for, is_full_block, loot_source};
pub use single::{horizontal_from_yaw, nearest_looking_direction, rotation16};

/// A world block coordinate `(x, y, z)`.
pub type BlockPos = (i32, i32, i32);

/// Protocol face indices sent in `Use Item On`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Down = 0,
    Up = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl Face {
    /// Decodes a protocol face number (0 down, 1 up, 2 north, 3 south, 4 west, 5 east).
    pub fn from_protocol(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::Down,
            1 => Self::Up,
            2 => Self::North,
            3 => Self::South,
            4 => Self::West,
            5 => Self::East,
            _ => return None,
        })
    }

    /// The unit offset to the neighbouring block across this face.
    pub const fn offset(self) -> BlockPos {
        match self {
            Self::Down => (0, -1, 0),
            Self::Up => (0, 1, 0),
            Self::North => (0, 0, -1),
            Self::South => (0, 0, 1),
            Self::West => (-1, 0, 0),
            Self::East => (1, 0, 0),
        }
    }

    /// Shifts `pos` by one block in this face's direction.
    pub const fn step(self, (x, y, z): BlockPos) -> BlockPos {
        let (dx, dy, dz) = self.offset();
        (x + dx, y + dy, z + dz)
    }

    /// The opposite face.
    pub const fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }

    /// Whether this face is one of the four horizontal compass directions.
    pub const fn is_horizontal(self) -> bool {
        matches!(self, Self::North | Self::South | Self::West | Self::East)
    }

    /// The axis name (`"x"`, `"y"`, or `"z"`) aligned with this face.
    pub const fn axis(self) -> &'static str {
        match self {
            Self::Down | Self::Up => "y",
            Self::North | Self::South => "z",
            Self::West | Self::East => "x",
        }
    }

    /// The Minecraft block-state property value for this face.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Up => "up",
            Self::North => "north",
            Self::South => "south",
            Self::West => "west",
            Self::East => "east",
        }
    }

    /// The horizontal face a `facing` property names.
    fn from_name(name: &str) -> Option<Self> {
        [Self::North, Self::South, Self::West, Self::East]
            .into_iter()
            .find(|face| face.as_str() == name)
    }

    /// Rotates a horizontal face 90 degrees clockwise around Y (as viewed from above).
    pub const fn clockwise(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
            other => other,
        }
    }

    /// Rotates a horizontal face 90 degrees counter-clockwise around Y.
    pub const fn counter_clockwise(self) -> Self {
        match self {
            Self::North => Self::West,
            Self::West => Self::South,
            Self::South => Self::East,
            Self::East => Self::North,
            other => other,
        }
    }
}

/// Everything a pure placement decision needs from the player's click.
#[derive(Debug, Clone, Copy)]
pub struct PlacementRequest<'a> {
    /// Namespaced item identifier held in the active hand.
    pub item: &'a str,
    /// Coordinates of the clicked block.
    pub clicked_pos: BlockPos,
    /// Clicked face of `clicked_pos`.
    pub face: Face,
    /// Cursor position inside the clicked block, each component in `0.0..=1.0`.
    pub cursor: [f32; 3],
    /// Player yaw in degrees (0 = south, 90 = west, 180/-180 = north, -90 = east).
    pub yaw: f32,
    /// Player pitch in degrees (-90 = straight up, 0 = level, +90 = straight down).
    pub pitch: f32,
    /// Whether the player is currently sneaking.
    pub sneaking: bool,
}

/// Splits `minecraft:name[k=v,...]` into the block name and a sorted map of properties.
pub fn parse_state_key(key: &str) -> (&str, BTreeMap<&str, &str>) {
    let Some((name, rest)) = key.split_once('[') else {
        return (key, BTreeMap::new());
    };
    let props = rest
        .strip_suffix(']')
        .unwrap_or(rest)
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .collect();
    (name, props)
}

/// Formats a block name and property map into a canonical state key and looks up its protocol ID.
pub fn lookup_state(
    tables: &RegistryTables,
    block: &str,
    props: &BTreeMap<String, String>,
) -> Option<u32> {
    if props.is_empty() {
        return tables.state(block).ok().map(|entry| entry.id);
    }
    let mut key = String::with_capacity(block.len() + props.len() * 16 + 2);
    key.push_str(block);
    key.push('[');
    for (index, (name, value)) in props.iter().enumerate() {
        if index > 0 {
            key.push(',');
        }
        key.push_str(name);
        key.push('=');
        key.push_str(value);
    }
    key.push(']');
    tables.state(&key).ok().map(|entry| entry.id)
}

/// Returns the default state properties for `block`, or `None` if `block` is not in `tables`.
pub(super) fn default_properties(
    tables: &RegistryTables,
    block: &str,
) -> Option<BTreeMap<String, String>> {
    let default_id = tables.state(block).ok()?.id;
    let key = tables.state_name(default_id)?;
    let (_, borrowed) = parse_state_key(key);
    Some(
        borrowed
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
    )
}

/// Checks whether setting `prop = value` on `block` yields a valid state in `tables`.
pub(super) fn accepts_property_value(
    tables: &RegistryTables,
    block: &str,
    base: &BTreeMap<String, String>,
    prop: &str,
    value: &str,
) -> bool {
    if !base.contains_key(prop) {
        return false;
    }
    let mut trial = base.clone();
    trial.insert(prop.to_owned(), value.to_owned());
    lookup_state(tables, block, &trial).is_some()
}

/// Whether `state_key` can be overwritten by placing a block into its cell.
///
/// Uses the official `#minecraft:replaceable` tag, with the measured vanilla
/// rule that snow is only replaceable when `layers=1`.
pub fn is_replaceable(state_key: &str, tags: &BlockTags) -> bool {
    let (block, props) = parse_state_key(state_key);
    if block == "minecraft:snow" {
        return props.get("layers").copied() == Some("1");
    }
    if matches!(
        block,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) {
        return true;
    }
    tags.contains("minecraft:replaceable", block)
}

/// Whether `state_key` contains a full water source that waterlogs a newly
/// placed waterloggable block.
pub(super) fn is_water_source(state_key: &str) -> bool {
    let (block, props) = parse_state_key(state_key);
    match block {
        "minecraft:water" => props.get("level").copied() == Some("0"),
        "minecraft:seagrass"
        | "minecraft:tall_seagrass"
        | "minecraft:kelp"
        | "minecraft:kelp_plant"
        | "minecraft:bubble_column" => true,
        _ => false,
    }
}

/// Whether `block` is a slab (has `type` accepting `top`, `bottom`, `double`).
pub(super) fn is_slab(
    block: &str,
    props: &BTreeMap<String, String>,
    tables: &RegistryTables,
    tags: &BlockTags,
) -> bool {
    tags.contains("minecraft:slabs", block)
        || (props.contains_key("type")
            && accepts_property_value(tables, block, props, "type", "double"))
}

/// Maps an item identifier to the standing/default block it places, before
/// switching to any wall variant. Returns `None` for non-placeable items.
fn item_to_base_block(
    item: &str,
    below_block: Option<&str>,
    tables: &RegistryTables,
) -> Option<String> {
    let mapped = match item {
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air" | "minecraft:wheat" => {
            return None;
        }
        "minecraft:redstone" => "minecraft:redstone_wire",
        "minecraft:string" => "minecraft:tripwire",
        "minecraft:wheat_seeds" => "minecraft:wheat",
        "minecraft:beetroot_seeds" => "minecraft:beetroots",
        "minecraft:melon_seeds" => "minecraft:melon_stem",
        "minecraft:pumpkin_seeds" => "minecraft:pumpkin_stem",
        "minecraft:torchflower_seeds" => "minecraft:torchflower_crop",
        "minecraft:pitcher_pod" => "minecraft:pitcher_crop",
        "minecraft:carrot" => "minecraft:carrots",
        "minecraft:potato" => "minecraft:potatoes",
        "minecraft:sweet_berries" => "minecraft:sweet_berry_bush",
        "minecraft:glow_berries" => "minecraft:cave_vines",
        "minecraft:cocoa_beans" => "minecraft:cocoa",
        "minecraft:bamboo" => {
            if matches!(
                below_block,
                Some("minecraft:bamboo" | "minecraft:bamboo_sapling")
            ) {
                "minecraft:bamboo"
            } else {
                "minecraft:bamboo_sapling"
            }
        }
        other => other,
    };
    tables.state(mapped).ok()?;
    Some(mapped.to_owned())
}

/// Resolves which cell the placement targets when a refusal must be undone on
/// the actor's client.
pub fn fallback_target(
    request: &PlacementRequest<'_>,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: impl Fn(BlockPos) -> Option<u32>,
) -> BlockPos {
    if let Some(state) = block_at(request.clicked_pos)
        && let Some(key) = tables.state_name(state)
        && is_replaceable(key, tags)
    {
        return request.clicked_pos;
    }
    request.face.step(request.clicked_pos)
}

/// Pure placement planner: returns the ordered list of `(position, state_id)`
/// edits to apply, or `None` if the block cannot be placed.
pub fn plan(
    request: &PlacementRequest<'_>,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: impl Fn(BlockPos) -> Option<u32>,
) -> Option<Vec<(BlockPos, u32)>> {
    let clicked_state = block_at(request.clicked_pos)?;
    let clicked_key = tables.state_name(clicked_state)?;
    let (clicked_block, clicked_props) = parse_state_key(clicked_key);

    // Check same-slab double-slab merge when clicking directly on an existing half-slab.
    if let Some(base_block) = item_to_base_block(request.item, None, tables)
        && let Some(base_props) = default_properties(tables, &base_block)
        && is_slab(&base_block, &base_props, tables, tags)
        && clicked_block == base_block
        && let Some(existing_type) = clicked_props.get("type").copied()
    {
        let upper = request.cursor[1] > 0.5;
        let merges_clicked = match existing_type {
            "bottom" => request.face == Face::Up || (request.face.is_horizontal() && upper),
            "top" => request.face == Face::Down || (request.face.is_horizontal() && !upper),
            _ => false,
        };
        if merges_clicked {
            let mut double_props = base_props;
            double_props.insert("type".to_owned(), "double".to_owned());
            if double_props.contains_key("waterlogged") {
                double_props.insert("waterlogged".to_owned(), "false".to_owned());
            }
            let id = lookup_state(tables, &base_block, &double_props)?;
            return Some(vec![(request.clicked_pos, id)]);
        }
    }

    let replacing_clicked = is_replaceable(clicked_key, tags);
    let target_pos = if replacing_clicked {
        request.clicked_pos
    } else {
        request.face.step(request.clicked_pos)
    };
    let target_state = block_at(target_pos)?;
    let target_key = tables.state_name(target_state)?;
    let (target_block, target_props) = parse_state_key(target_key);

    let below_key = block_at(Face::Down.step(target_pos)).and_then(|id| tables.state_name(id));
    let below_block = below_key.map(|k| parse_state_key(k).0);
    let above_key = block_at(Face::Up.step(target_pos)).and_then(|id| tables.state_name(id));

    let base_block = item_to_base_block(request.item, below_block, tables)?;
    let base_props = default_properties(tables, &base_block)?;

    // Check same-slab merge when clicking a neighbour block into an existing half-slab.
    if !replacing_clicked
        && is_slab(&base_block, &base_props, tables, tags)
        && target_block == base_block
        && matches!(target_props.get("type").copied(), Some("bottom" | "top"))
    {
        let mut double_props = base_props;
        double_props.insert("type".to_owned(), "double".to_owned());
        if double_props.contains_key("waterlogged") {
            double_props.insert("waterlogged".to_owned(), "false".to_owned());
        }
        let id = lookup_state(tables, &base_block, &double_props)?;
        return Some(vec![(target_pos, id)]);
    }

    if !is_replaceable(target_key, tags) {
        return None;
    }

    // A torch, button or ladder that does not hold on the clicked block looks
    // for another one around its cell.
    let on_face = |face: Face| {
        let request = &PlacementRequest { face, ..*request };
        let (placed_block, is_wall_variant) =
            single::resolve_wall_variant(&base_block, request.face, tables)?;
        let mut props = default_properties(tables, &placed_block)?;

        if !single::has_required_support(
            &placed_block,
            is_wall_variant,
            request.face,
            below_key,
            above_key,
            target_key,
            tags,
        ) {
            return None;
        }

        single::apply_single_block_properties(
            &placed_block,
            is_wall_variant,
            &mut props,
            request,
            target_key,
            tables,
            tags,
        )?;

        let chests = Chests {
            tables,
            tags,
            block_at: &block_at,
        };
        let placed_block = chests.join_placed(placed_block, &mut props, request, target_pos);
        let edits = if let Some(kind) = double::classify(&placed_block, &props, tags) {
            double::plan_two_part(
                kind,
                &placed_block,
                props,
                target_pos,
                request,
                tables,
                tags,
                &block_at,
            )?
        } else {
            let state_id = lookup_state(tables, &placed_block, &props)?;
            let shaped = connect::recompute_placed(target_pos, state_id, tables, tags, &block_at);
            vec![(target_pos, shaped)]
        };

        // Nothing is placed where it could not stay, seen with its other half.
        let planned = |at| {
            let edit = edits.iter().find(|edit| edit.0 == at);
            edit.map(|edit| edit.1).or_else(|| block_at(at))
        };
        let falls = |&(at, state): &(BlockPos, u32)| {
            let key = tables.state_name(state);
            key.is_some_and(|key| !support::stays(key, at, tables, tags, &planned))
        };
        if edits.iter().any(falls) {
            return None;
        }
        Some(edits)
    };
    let looks_around = support::can_judge(tags) && single::looks_for_support(&base_block, tags);
    let mut edits = if looks_around {
        let on_a_wall = single::resolve_wall_variant(&base_block, Face::North, tables);
        let has_wall_form = on_a_wall.is_some_and(|(_, is_wall_variant)| is_wall_variant);
        single::faces_to_try(request, replacing_clicked, has_wall_form)
            .into_iter()
            .find_map(on_face)?
    } else {
        on_face(request.face)?
    };

    double::append_replaced_partners(&mut edits, tables, &block_at);
    Some(edits)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_connect;
#[cfg(test)]
mod tests_double;
#[cfg(test)]
mod tests_support;
