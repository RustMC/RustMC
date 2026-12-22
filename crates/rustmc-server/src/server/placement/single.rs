//! Single-block orientation, shape, slab, wall-variant and support rules for
//! block placement.
//!
//! Why: separates single-block property derivation from two-part blocks and
//! neighbour-connection updates so each rule set stays small and easy to audit.
//! Done: horizontal and 3D player look directions (with 65,536-step quantized
//! trig matching Java 26.3 diagonal tie-breaking), 16-way standing rotation,
//! standing/wall variant switching, single-block support checks, and all
//! Part 1 state properties.
//! TODO: snow layer stacking, candle/pickle/petal stacking, hanging-sign
//! `attached` under narrow ceilings, and redstone wire neighbour shapes.
//!
//! Sources: measured against the official 26.3 server (docs/PROVENANCE.md,
//! block placement); official 26.3 `reports/blocks.json` and
//! `data/minecraft/tags/block/`.

use std::collections::BTreeMap;

use super::{
    Face, PlacementRequest, accepts_property_value, is_replaceable, is_slab, is_water_source,
    parse_state_key,
};
use crate::chunk_adapter::RegistryTables;
use crate::vanilla::feature::BlockTags;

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

/// The six directions, from the one the player looks along most to the one
/// behind them: the parts of the view vector by length, then their opposites
/// the other way round. Between equally long ones north and south win, then
/// east and west, as measured at the diagonals.
pub fn looking_directions(yaw: f32, pitch: f32) -> [Face; 6] {
    let (sin_yaw, cos_yaw) = quantized_sin_cos((-yaw).to_radians());
    let (sin_pitch, cos_pitch) = quantized_sin_cos(pitch.to_radians());
    let mut parts = [
        (cos_yaw * cos_pitch, Face::South, Face::North),
        (sin_yaw * cos_pitch, Face::East, Face::West),
        (-sin_pitch, Face::Up, Face::Down),
    ];
    parts.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    let ahead = parts.map(
        |(length, forwards, backwards)| {
            if length > 0.0 { forwards } else { backwards }
        },
    );
    let [first, second, third] = ahead;
    [
        first,
        second,
        third,
        third.opposite(),
        second.opposite(),
        first.opposite(),
    ]
}

/// The axis direction closest to where the player looks.
pub fn nearest_looking_direction(yaw: f32, pitch: f32) -> Face {
    looking_directions(yaw, pitch)[0]
}

/// Whether `block` is fixed to one of the blocks around it and takes another
/// one when the clicked one does not hold it.
pub(super) fn looks_for_support(block: &str, tags: &BlockTags) -> bool {
    block.ends_with("torch")
        || block.ends_with("lantern")
        || block.ends_with("_sign") && !block.ends_with("_hanging_sign")
        || block.ends_with("_banner")
        || matches!(
            block,
            "minecraft:lever" | "minecraft:ladder" | "minecraft:tripwire_hook" | "minecraft:cocoa"
        )
        || tags.contains("minecraft:buttons", block)
}

/// The faces an attached block tries to hold on to, each named as if the
/// player had clicked it: the clicked one, then in the order they look. When
/// the clicked block itself is replaced, only the view counts. A block with a
/// form for walls, such as a torch, tries all four walls once it comes to
/// one, so the floor waits even for a player who looks down.
pub(super) fn faces_to_try(
    request: &PlacementRequest<'_>,
    replacing_clicked: bool,
    has_wall_form: bool,
) -> Vec<Face> {
    let clicked = (!replacing_clicked).then_some(request.face);
    let looking = looking_directions(request.yaw, request.pitch).map(Face::opposite);
    let mut faces = Vec::with_capacity(6);
    for face in clicked.into_iter().chain(looking) {
        if !faces.contains(&face) {
            faces.push(face);
        }
    }
    if has_wall_form && let Some(first) = faces.iter().position(|face| face.is_horizontal()) {
        // The sort is stable, so the walls keep their order.
        faces[first..].sort_by_key(|face| !face.is_horizontal());
    }
    faces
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

/// Derives the wall-mounted counterpart block name for standing/wall items
/// (torches, signs, hanging signs, banners, heads, skulls, coral fans).
pub(super) fn wall_variant_name(block: &str) -> Option<String> {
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

/// Switches a standing item to its wall variant when placed on a side face,
/// or refuses faces the block does not support (e.g. torches on ceilings).
pub(super) fn resolve_wall_variant(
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
pub(super) fn is_support(state_key: Option<&str>, tags: &BlockTags) -> bool {
    state_key.is_some_and(|key| !is_replaceable(key, tags))
}

/// Whether `name` is dirt-like soil suitable for small dripleaf under water.
pub(super) fn is_soil(name: &str, tags: &BlockTags) -> bool {
    name == "minecraft:farmland"
        || tags.contains("minecraft:dirt", name)
        || matches!(name, "minecraft:grass_block" | "minecraft:dirt")
}

/// What a few blocks need when they are placed and `support::stays` does not
/// judge: a side to hang on, and the ground of dripleaf, cave vines, bamboo
/// and leaf litter.
pub(super) fn has_required_support(
    block: &str,
    is_wall_variant: bool,
    face: Face,
    below_key: Option<&str>,
    above_key: Option<&str>,
    target_key: &str,
    tags: &BlockTags,
) -> bool {
    let below_block = below_key.map(|k| parse_state_key(k).0);
    if is_wall_variant {
        return face.is_horizontal();
    }
    match block {
        "minecraft:ladder" | "minecraft:tripwire_hook" | "minecraft:cocoa" => face.is_horizontal(),
        "minecraft:small_dripleaf" => below_block.is_some_and(|name| {
            tags.contains("minecraft:small_dripleaf_placeable", name)
                || matches!(name, "minecraft:clay" | "minecraft:moss_block")
                || (is_water_source(target_key) && is_soil(name, tags))
        }),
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
        "minecraft:leaf_litter" => is_support(below_key, tags),
        "minecraft:big_dripleaf" => below_block.is_some_and(|name| {
            tags.contains("minecraft:big_dripleaf_placeable", name)
                || matches!(
                    name,
                    "minecraft:clay" | "minecraft:moss_block" | "minecraft:grass_block"
                )
        }),
        _ => true,
    }
}

/// Computes all single-block state properties (`waterlogged`, `axis`, `type`,
/// `half`, `face`, `attachment`, `facing`, `orientation`, `rotation`,
/// `hanging`, isolated `redstone_wire`).
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_single_block_properties(
    block: &str,
    is_wall_variant: bool,
    props: &mut BTreeMap<String, String>,
    request: &PlacementRequest<'_>,
    target_key: &str,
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

    // Leaves a player places never decay.
    if props.contains_key("persistent") && tags.contains("minecraft:leaves", block) {
        props.insert("persistent".to_owned(), "true".to_owned());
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
            _ => return None,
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

    if accepts_down && !accepts_up {
        return Some(if request.face.is_horizontal() {
            request.face.opposite()
        } else {
            Face::Down
        });
    }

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

    let faces_away = tags.contains("minecraft:stairs", block)
        || tags.contains("minecraft:fence_gates", block)
        || tags.contains("minecraft:doors", block)
        || tags.contains("minecraft:beds", block)
        || tags.contains("minecraft:campfires", block)
        || matches!(
            block,
            "minecraft:decorated_pot" | "minecraft:calibrated_sculk_sensor"
        );
    if faces_away {
        return Some(horizontal);
    }

    Some(horizontal.opposite())
}

/// Wall hanging signs hang perpendicular to the clicked wall face.
fn wall_hanging_sign_facing(clicked_face: Face, yaw: f32) -> Option<Face> {
    if !clicked_face.is_horizontal() {
        return None;
    }
    let look_x = -(f64::from(yaw).to_radians()).sin();
    let look_z = (f64::from(yaw).to_radians()).cos();
    match clicked_face {
        Face::North | Face::South => {
            if look_x <= 0.0 && !(look_x == 0.0 && look_z < 0.0) {
                Some(Face::East)
            } else {
                Some(Face::West)
            }
        }
        Face::West | Face::East => {
            if look_z > 0.0 || (look_z == 0.0 && look_x > 0.0) {
                Some(Face::North)
            } else {
                Some(Face::South)
            }
        }
        _ => None,
    }
}
