//! Pure block-placement rules: turning a player's click, view direction and
//! held item into the block states to place, matching official Java 26.3.
//!
//! Why: every placed block used to receive its default state (upright logs,
//! north-facing stairs, un-replaceable grass). Keeping placement rules pure
//! lets them be tested directly and compared cell-by-cell against the official
//! server.
//! Done: Part 1 single-block placement — `axis`, 4/5/6-way `facing`,
//! `orientation`, stair and trapdoor `half`, slabs (bottom, top, and merging
//! into double slabs from either the slab or a neighbour), `face` of buttons,
//! levers and grindstones, bell `attachment`, lantern `hanging`, 16-way
//! `rotation` of signs, banners and heads, `waterlogged` in water sources,
//! items that place a block of another name (wall torches/signs/banners/heads/
//! coral fans, redstone wire, tripwire, crops, cocoa, glow berries, bamboo),
//! and replacing blocks in `#minecraft:replaceable` (with snow only at layer 1).
//! Not done: two-part blocks (doors, beds, tall plants — Part 2); neighbour
//! connections (fences, walls, panes, bars, stair corners, double chests —
//! Part 3); snow layer stacking, candle/pickle/turtle-egg/petal stacking,
//! dripstone/amethyst/coral support validation, hanging-sign `attached` under
//! narrow supports, redstone wire neighbour shapes, and popping unsupported
//! blocks off when neighbours break.
//!
//! Sources: measured against the official 26.3 server (docs/PROVENANCE.md,
//! block placement); official 26.3 `reports/blocks.json` and
//! `data/minecraft/tags/block/` (loaded at runtime, never committed);
//! minecraft.wiki `Java Edition protocol/Packets` (Use Item On face order).

use std::collections::BTreeMap;

use crate::chunk_adapter::RegistryTables;
use crate::vanilla::feature::BlockTags;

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
fn default_properties(tables: &RegistryTables, block: &str) -> Option<BTreeMap<String, String>> {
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
fn accepts_property_value(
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

/// Horizontal compass direction the player is looking towards (away from the player).
///
/// Matches vanilla's `floor(yaw * 4 / 360 + 0.5) & 3`: 0=south, 1=west, 2=north, 3=east.
pub fn horizontal_from_yaw(yaw: f32) -> Face {
    let quadrant = ((f64::from(yaw) * 4.0 / 360.0) + 0.5).floor() as i32 & 3;
    match quadrant {
        0 => Face::South,
        1 => Face::West,
        2 => Face::North,
        _ => Face::East,
    }
}

/// 65536-step sine and cosine matching Minecraft's quantized trig table,
/// which determines exact tie-breaking at 45-degree yaw and pitch diagonals.
fn quantized_sin_cos(radians: f32) -> (f32, f32) {
    const STEPS: f64 = 65_536.0;
    const SCALE: f64 = STEPS / std::f64::consts::TAU;
    const QUARTER: i64 = 16_384;
    let base = (f64::from(radians) * SCALE).floor() as i64;
    let sin_idx = (base & 65_535) as f64;
    let cos_idx = ((base + QUARTER) & 65_535) as f64;
    let sin_val = (sin_idx * std::f64::consts::TAU / STEPS).sin() as f32;
    let cos_val = (cos_idx * std::f64::consts::TAU / STEPS).sin() as f32;
    (sin_val, cos_val)
}

/// Dominant 3D direction the player is looking towards (away from the player),
/// comparing the three components of the player's view vector.
pub fn nearest_looking_direction(yaw: f32, pitch: f32) -> Face {
    let (sin_p, cos_p) = quantized_sin_cos(pitch.to_radians());
    let (sin_y, cos_y) = quantized_sin_cos((-yaw).to_radians());

    let x_dir = if sin_y > 0.0 { Face::East } else { Face::West };
    let y_dir = if sin_p < 0.0 { Face::Up } else { Face::Down };
    let z_dir = if cos_y > 0.0 {
        Face::South
    } else {
        Face::North
    };

    let ax = sin_y.abs();
    let ay = sin_p.abs();
    let az = cos_y.abs();
    let xm = ax * cos_p;
    let zm = az * cos_p;

    if ax > az {
        if ay > xm { y_dir } else { x_dir }
    } else if ay > zm {
        y_dir
    } else {
        z_dir
    }
}

/// 16-direction standing rotation (`0..=15`) from player yaw.
///
/// Signs and banners use `flip_180 = true` (front faces the player); skulls
/// and heads use `flip_180 = false`.
pub fn rotation16(yaw: f32, flip_180: bool) -> u8 {
    let degrees = if flip_180 {
        f64::from(yaw) + 180.0
    } else {
        f64::from(yaw)
    };
    (((degrees * 16.0 / 360.0) + 0.5).floor() as i32 & 15) as u8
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
fn is_water_source(state_key: &str) -> bool {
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
fn is_slab(
    block: &str,
    props: &BTreeMap<String, String>,
    tables: &RegistryTables,
    tags: &BlockTags,
) -> bool {
    tags.contains("minecraft:slabs", block)
        || (props.contains_key("type")
            && accepts_property_value(tables, block, props, "type", "double"))
}

/// Derives the wall-mounted counterpart block name for standing/wall items
/// (torches, signs, hanging signs, banners, heads, skulls, coral fans).
fn wall_variant_name(block: &str) -> Option<String> {
    if block == "minecraft:torch" {
        return Some("minecraft:wall_torch".to_owned());
    }
    for (suffix, replacement) in [
        ("_torch", "_wall_torch"),
        ("_hanging_sign", "_wall_hanging_sign"),
        ("_sign", "_wall_sign"),
        ("_banner", "_wall_banner"),
        ("_skull", "_wall_skull"),
        ("_head", "_wall_head"),
        ("_coral_fan", "_coral_wall_fan"),
    ] {
        if let Some(stem) = block.strip_suffix(suffix) {
            return Some(format!("{stem}{replacement}"));
        }
    }
    None
}

/// Maps an item identifier to the standing/default block it places, before
/// switching to any wall variant. Returns `None` for non-placeable items.
fn item_to_base_block(
    item: &str,
    below_block: Option<&str>,
    tables: &RegistryTables,
) -> Option<String> {
    let mapped = match item {
        // Items that share a name with a block they cannot place directly.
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

    // Decide whether we overwrite the clicked replaceable block or place adjacent.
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

    // Otherwise the target cell must be replaceable.
    if !is_replaceable(target_key, tags) {
        return None;
    }

    // Select standing vs wall variant for dual-block items.
    let (placed_block, is_wall_variant) = resolve_wall_variant(&base_block, request.face, tables)?;
    let mut props = default_properties(tables, &placed_block)?;

    // Check basic attachment / support constraints for blocks that cannot float.
    if !has_required_support(
        &placed_block,
        is_wall_variant,
        request.face,
        target_pos,
        below_key,
        above_key,
        tables,
        tags,
        &block_at,
    ) {
        return None;
    }

    apply_single_block_properties(
        &placed_block,
        is_wall_variant,
        &mut props,
        request,
        target_key,
        below_key,
        above_key,
        tables,
        tags,
    )?;

    let state_id = lookup_state(tables, &placed_block, &props)?;
    Some(vec![(target_pos, state_id)])
}

/// Switches a standing item to its wall variant when placed on a side face,
/// or refuses faces the block does not support (e.g. torches on ceilings).
fn resolve_wall_variant(
    base_block: &str,
    face: Face,
    tables: &RegistryTables,
) -> Option<(String, bool)> {
    let Some(wall) = wall_variant_name(base_block).filter(|w| tables.state(w).is_ok()) else {
        return Some((base_block.to_owned(), false));
    };
    if base_block.ends_with("_hanging_sign") {
        return match face {
            Face::Down => Some((base_block.to_owned(), false)),
            side if side.is_horizontal() => Some((wall, true)),
            Face::Up => None,
            _ => None,
        };
    }
    if base_block.ends_with("_skull") || base_block.ends_with("_head") {
        return if face.is_horizontal() {
            Some((wall, true))
        } else {
            Some((base_block.to_owned(), false))
        };
    }
    match face {
        Face::Up => Some((base_block.to_owned(), false)),
        side if side.is_horizontal() => Some((wall, true)),
        Face::Down => None,
        _ => None,
    }
}

/// Whether `state_key` is a non-replaceable block (used as a support check).
fn is_support(state_key: Option<&str>, tags: &BlockTags) -> bool {
    state_key.is_some_and(|key| !is_replaceable(key, tags))
}

#[allow(clippy::too_many_arguments)]
fn has_required_support(
    block: &str,
    is_wall_variant: bool,
    face: Face,
    target_pos: BlockPos,
    below_key: Option<&str>,
    above_key: Option<&str>,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) -> bool {
    let below_block = below_key.map(|k| parse_state_key(k).0);
    if is_wall_variant {
        return face.is_horizontal();
    }
    match block {
        "minecraft:ladder" | "minecraft:tripwire_hook" => face.is_horizontal(),
        "minecraft:cocoa" => {
            if !face.is_horizontal() {
                return false;
            }
            let behind = block_at(face.opposite().step(target_pos))
                .and_then(|id| tables.state_name(id))
                .map(|k| parse_state_key(k).0);
            behind.is_some_and(|name| {
                tags.contains("minecraft:jungle_logs", name) || name == "minecraft:jungle_log"
            })
        }
        "minecraft:wheat"
        | "minecraft:beetroots"
        | "minecraft:melon_stem"
        | "minecraft:pumpkin_stem"
        | "minecraft:torchflower_crop"
        | "minecraft:pitcher_crop"
        | "minecraft:carrots"
        | "minecraft:potatoes" => below_block == Some("minecraft:farmland"),
        "minecraft:sweet_berry_bush" | "minecraft:pink_petals" | "minecraft:wildflowers" => {
            below_block.is_some_and(|name| {
                name == "minecraft:farmland"
                    || tags.contains("minecraft:dirt", name)
                    || matches!(name, "minecraft:grass_block" | "minecraft:dirt")
            })
        }
        "minecraft:cave_vines" => above_key.is_some_and(|key| {
            let name = parse_state_key(key).0;
            matches!(name, "minecraft:cave_vines" | "minecraft:cave_vines_plant")
                || !is_replaceable(key, tags)
        }),
        "minecraft:bamboo_sapling" | "minecraft:bamboo" => below_block.is_some_and(|name| {
            tags.contains("minecraft:bamboo_plantable_on", name)
                || matches!(
                    name,
                    "minecraft:grass_block"
                        | "minecraft:dirt"
                        | "minecraft:bamboo"
                        | "minecraft:bamboo_sapling"
                )
        }),
        "minecraft:redstone_wire"
        | "minecraft:repeater"
        | "minecraft:comparator"
        | "minecraft:leaf_litter" => is_support(below_key, tags),
        "minecraft:big_dripleaf" | "minecraft:small_dripleaf" => below_block.is_some_and(|name| {
            tags.contains("minecraft:big_dripleaf_placeable", name)
                || matches!(
                    name,
                    "minecraft:clay" | "minecraft:moss_block" | "minecraft:grass_block"
                )
        }),
        _ if tags.contains("minecraft:doors", block) => is_support(below_key, tags),
        _ => true,
    }
}

/// Computes all single-block state properties (`waterlogged`, `axis`, `type`,
/// `half`, `face`, `attachment`, `facing`, `orientation`, `rotation`,
/// `hanging`, isolated `redstone_wire`).
#[allow(clippy::too_many_arguments)]
fn apply_single_block_properties(
    block: &str,
    is_wall_variant: bool,
    props: &mut BTreeMap<String, String>,
    request: &PlacementRequest<'_>,
    target_key: &str,
    below_key: Option<&str>,
    above_key: Option<&str>,
    tables: &RegistryTables,
    tags: &BlockTags,
) -> Option<()> {
    let horizontal = horizontal_from_yaw(request.yaw);
    let upper_half =
        request.face == Face::Down || (request.face != Face::Up && request.cursor[1] > 0.5);

    if props.contains_key("waterlogged") {
        props.insert(
            "waterlogged".to_owned(),
            if is_water_source(target_key) {
                "true"
            } else {
                "false"
            }
            .to_owned(),
        );
    }

    if props.contains_key("axis") && accepts_property_value(tables, block, props, "axis", "y") {
        props.insert("axis".to_owned(), request.face.axis().to_owned());
    }

    if is_slab(block, props, tables, tags) {
        props.insert(
            "type".to_owned(),
            if upper_half { "top" } else { "bottom" }.to_owned(),
        );
    }

    if matches!(
        props.get("half").map(String::as_str),
        Some("bottom" | "top")
    ) {
        props.insert(
            "half".to_owned(),
            if upper_half { "top" } else { "bottom" }.to_owned(),
        );
    }

    // `face` (floor / wall / ceiling) determines both `face` and `facing` for
    // buttons, levers and grindstones.
    if props.contains_key("face") {
        let (attached_face, facing) = match request.face {
            Face::Down => ("ceiling", horizontal),
            Face::Up => ("floor", horizontal),
            side => ("wall", side),
        };
        props.insert("face".to_owned(), attached_face.to_owned());
        if props.contains_key("facing") {
            props.insert("facing".to_owned(), facing.as_str().to_owned());
        }
    } else if props.contains_key("attachment") {
        // Bell: floor, ceiling, or wall (facing into the supporting wall).
        let (attachment, facing) = match request.face {
            Face::Up => ("floor", horizontal),
            Face::Down => ("ceiling", horizontal),
            side => ("single_wall", side.opposite()),
        };
        props.insert("attachment".to_owned(), attachment.to_owned());
        if props.contains_key("facing") {
            props.insert("facing".to_owned(), facing.as_str().to_owned());
        }
    } else if props.contains_key("facing") {
        let facing = choose_facing(block, is_wall_variant, props, request, tables, tags)?;
        props.insert("facing".to_owned(), facing.as_str().to_owned());
    }

    if props.contains_key("orientation") {
        let front = nearest_looking_direction(request.yaw, request.pitch).opposite();
        let top = match front {
            Face::Down => horizontal.opposite(),
            Face::Up => horizontal,
            _ => Face::Up,
        };
        props.insert(
            "orientation".to_owned(),
            format!("{}_{}", front.as_str(), top.as_str()),
        );
    }

    if props.contains_key("rotation") {
        let is_head = block.ends_with("_skull") || block.ends_with("_head");
        let rot = rotation16(request.yaw, !is_head);
        props.insert("rotation".to_owned(), rot.to_string());
    }

    if props.contains_key("hanging") && block.ends_with("lantern") {
        let hanging = match request.face {
            Face::Down => true,
            Face::Up => false,
            _ => {
                if is_support(below_key, tags) {
                    false
                } else if is_support(above_key, tags) {
                    true
                } else {
                    return None;
                }
            }
        };
        props.insert(
            "hanging".to_owned(),
            if hanging { "true" } else { "false" }.to_owned(),
        );
    }

    if block == "minecraft:redstone_wire" {
        for dir in ["north", "south", "east", "west"] {
            if props.contains_key(dir) {
                props.insert(dir.to_owned(), "side".to_owned());
            }
        }
    }

    Some(())
}

/// Chooses the `facing` property for a block that does not use `face` or `attachment`.
fn choose_facing(
    block: &str,
    is_wall_variant: bool,
    props: &BTreeMap<String, String>,
    request: &PlacementRequest<'_>,
    tables: &RegistryTables,
    tags: &BlockTags,
) -> Option<Face> {
    let accepts_up = accepts_property_value(tables, block, props, "facing", "up");
    let accepts_down = accepts_property_value(tables, block, props, "facing", "down");
    let horizontal = horizontal_from_yaw(request.yaw);

    // 6-way facing (all 6 directions).
    if accepts_up && accepts_down {
        if tags.contains("minecraft:shulker_boxes", block)
            || block == "minecraft:end_rod"
            || block.ends_with("lightning_rod")
            || block.ends_with("_amethyst_bud")
            || block == "minecraft:amethyst_cluster"
        {
            return Some(request.face);
        }
        let look = nearest_looking_direction(request.yaw, request.pitch);
        if block == "minecraft:observer" {
            return Some(look);
        }
        return Some(look.opposite());
    }

    // 5-way facing (hopper: down or opposite of clicked side face).
    if accepts_down && !accepts_up {
        return Some(if request.face.is_horizontal() {
            request.face.opposite()
        } else {
            Face::Down
        });
    }

    // 4-way horizontal facing.
    if tags.contains("minecraft:trapdoors", block)
        || (props.contains_key("half")
            && props.contains_key("open")
            && !props.contains_key("hinge"))
    {
        return Some(if request.face.is_horizontal() {
            request.face
        } else {
            horizontal.opposite()
        });
    }

    if tags.contains("minecraft:wall_hanging_signs", block) || block.ends_with("_wall_hanging_sign")
    {
        return wall_hanging_sign_facing(request.face, request.yaw);
    }

    if is_wall_variant || matches!(block, "minecraft:ladder" | "minecraft:tripwire_hook") {
        return request.face.is_horizontal().then_some(request.face);
    }

    if block == "minecraft:cocoa" {
        return request
            .face
            .is_horizontal()
            .then_some(request.face.opposite());
    }

    if tags.contains("minecraft:anvil", block) || block.ends_with("anvil") {
        return Some(horizontal.clockwise());
    }

    // Horizontal blocks that face away from the player (same direction as the player's look).
    let faces_away = tags.contains("minecraft:stairs", block)
        || tags.contains("minecraft:fence_gates", block)
        || tags.contains("minecraft:doors", block)
        || tags.contains("minecraft:beds", block)
        || tags.contains("minecraft:campfires", block)
        || matches!(
            block,
            "minecraft:decorated_pot"
                | "minecraft:calibrated_sculk_sensor"
                | "minecraft:small_dripleaf"
        );
    if faces_away {
        return Some(horizontal);
    }

    // Default for 4-way horizontal blocks (furnaces, chests, lecterns, looms,
    // stonecutters, pumpkins, glazed terracotta, beehives, repeaters, comparators,
    // shelves, chiseled bookshelf, vault, etc.): face towards the player.
    Some(horizontal.opposite())
}

/// Wall hanging signs hang perpendicular to the clicked wall face; the sign
/// chooses whichever perpendicular direction is closer to the player's right/left
/// view, matching the measured official 26.3 behavior.
fn wall_hanging_sign_facing(clicked_face: Face, yaw: f32) -> Option<Face> {
    if !clicked_face.is_horizontal() {
        return None;
    }
    let look_x = -(f64::from(yaw).to_radians()).sin();
    let look_z = (f64::from(yaw).to_radians()).cos();
    match clicked_face {
        Face::North | Face::South => {
            // Wall runs east-west; sign faces east when player looks west-ish (sin >= 0 / yaw in 0..180)
            // Measured: yaw 0,45,90,135 -> east; yaw 180,-135,-90,-45 -> west.
            if look_x <= 0.0 && !(look_x == 0.0 && look_z < 0.0) {
                Some(Face::East)
            } else {
                Some(Face::West)
            }
        }
        Face::West | Face::East => {
            // Measured: yaw 0,45,-90 -> north; yaw 90,135,180,-135,-45 -> south.
            if look_z > 0.0 || (look_z == 0.0 && look_x > 0.0) {
                Some(Face::North)
            } else {
                Some(Face::South)
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
