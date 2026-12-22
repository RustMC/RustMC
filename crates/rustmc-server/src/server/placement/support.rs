//! What a block needs in order to stay where it is.
//!
//! Why: breaking the block under a torch, a flower or a rail must take them
//! with it, as on the official server, and nothing may be placed where it
//! could not stay.
//! Done: torches, ladders, buttons, levers, lanterns, pressure plates,
//! rails, redstone parts, carpets, snow, signs, banners, doors, two-block
//! plants, and the plants whose ground the official block tags name.
//! TODO: vines and other growths on several faces, hanging plants, dripstone,
//! chorus, scaffolding, mushrooms, sugar cane, cactus, bamboo, bells and water
//! plants stay in place for now.
//! Sources: the official 26.3 block tags; measurements on the official server
//! (docs/provenance/block-support.md).

use std::collections::BTreeMap;

use super::surfaces::{Grip, holds, holds_snow, is_air, is_solid};
use super::{BlockPos, Face, parse_state_key};
use crate::chunk_adapter::RegistryTables;
use crate::vanilla::feature::BlockTags;

/// Whether the official block tags are there. Without them nothing can be
/// judged, so nothing falls.
pub(super) fn can_judge(tags: &BlockTags) -> bool {
    tags.contains("minecraft:causes_suffocation", "minecraft:stone")
}

/// Whether the block `state_key` at `pos` has what it needs around it.
/// Blocks that need nothing always do.
pub fn stays(
    state_key: &str,
    pos: BlockPos,
    tables: &RegistryTables,
    tags: &BlockTags,
    block_at: &impl Fn(BlockPos) -> Option<u32>,
) -> bool {
    // Most neighbours of a change are air, and this runs for every change.
    if is_air(state_key) {
        return true;
    }
    let (block, props) = parse_state_key(state_key);
    let name = block.strip_prefix("minecraft:").unwrap_or(block);
    if matches!(name, "water" | "lava") || !can_judge(tags) {
        return true;
    }
    let is = |key: &str, value: &str| props.get(key) == Some(&value);
    // Where a neighbouring chunk is not loaded nothing is known, so nothing
    // is taken away.
    let at = |face: Face| {
        let id = block_at(face.step(pos))?;
        tables.state_name(id)
    };
    let on =
        |face: Face, grip: Grip| at(face).is_none_or(|key| holds(key, face.opposite(), grip, tags));
    let below = || at(Face::Down);
    let ground = |tag: &str| below().is_none_or(|key| tags.contains(tag, parse_state_key(key).0));
    let solid = |face: Face| at(face).is_none_or(|key| is_solid(key, tags));
    let behind = || facing(&props).map(Face::opposite);

    if name.ends_with("wall_torch") || name == "ladder" || name == "tripwire_hook" {
        return behind().is_none_or(|face| on(face, Grip::Whole));
    }
    if name.ends_with("torch") {
        return on(Face::Down, Grip::Middle);
    }
    if name == "lever" || tags.contains("minecraft:buttons", block) {
        let face = match props.get("face").copied() {
            Some("floor") => Some(Face::Down),
            Some("ceiling") => Some(Face::Up),
            _ => behind(),
        };
        return face.is_none_or(|face| on(face, Grip::Whole));
    }
    if name.ends_with("lantern") && props.contains_key("hanging") {
        let face = if is("hanging", "true") {
            Face::Up
        } else {
            Face::Down
        };
        return on(face, Grip::Middle);
    }
    if tags.contains("minecraft:pressure_plates", block) {
        return on(Face::Down, Grip::Rim) || on(Face::Down, Grip::Middle);
    }
    if tags.contains("minecraft:rails", block) || matches!(name, "repeater" | "comparator") {
        return on(Face::Down, Grip::Rim);
    }
    if name == "redstone_wire" {
        return below().is_none_or(|key| {
            holds(key, Face::Up, Grip::Whole, tags) || parse_state_key(key).0 == "minecraft:hopper"
        });
    }
    if tags.contains("minecraft:wool_carpets", block)
        || name == "moss_carpet"
        || name == "pale_moss_carpet" && is("bottom", "true")
    {
        return below().is_none_or(|key| !is_air(key));
    }
    if name == "snow" {
        return below().is_none_or(|key| holds_snow(key, tags));
    }
    if tags.contains("minecraft:standing_signs", block)
        || tags.contains("minecraft:banners", block) && !name.ends_with("wall_banner")
    {
        return solid(Face::Down);
    }
    if tags.contains("minecraft:wall_signs", block) || name.ends_with("wall_banner") {
        return behind().is_none_or(solid);
    }
    if tags.contains("minecraft:doors", block) {
        return if is("half", "upper") {
            below().is_none_or(|key| parse_state_key(key).0 == block)
        } else {
            on(Face::Down, Grip::Whole)
        };
    }
    if name == "cocoa" {
        return facing(&props).is_none_or(|face| {
            at(face)
                .is_none_or(|key| tags.contains("minecraft:supports_cocoa", parse_state_key(key).0))
        });
    }
    if is("half", "upper") {
        return below().is_none_or(|key| parse_state_key(key).0 == block);
    }
    match plant_ground(block, name, tags) {
        Some(tag) => ground(tag),
        None => true,
    }
}

/// The tag naming the ground a plant may stand on.
fn plant_ground(block: &str, name: &str, tags: &BlockTags) -> Option<&'static str> {
    Some(match name {
        "wheat" | "carrots" | "potatoes" | "beetroots" | "torchflower_crop" | "pitcher_crop" => {
            "minecraft:supports_crops"
        }
        "melon_stem" => "minecraft:supports_melon_stem",
        "pumpkin_stem" => "minecraft:supports_pumpkin_stem",
        "nether_wart" => "minecraft:supports_nether_wart",
        "azalea" | "flowering_azalea" => "minecraft:supports_azalea",
        "wither_rose" => "minecraft:supports_wither_rose",
        "dead_bush" | "short_dry_grass" | "tall_dry_grass" => "minecraft:supports_dry_vegetation",
        "crimson_roots" => "minecraft:supports_crimson_roots",
        "warped_roots" => "minecraft:supports_warped_roots",
        "crimson_fungus" => "minecraft:supports_crimson_fungus",
        "warped_fungus" => "minecraft:supports_warped_fungus",
        "nether_sprouts" => "minecraft:supports_nether_sprouts",
        "short_grass" | "fern" | "tall_grass" | "large_fern" | "bush" | "firefly_bush"
        | "sweet_berry_bush" | "pink_petals" | "wildflowers" | "pitcher_plant" => {
            "minecraft:supports_vegetation"
        }
        _ if tags.contains("minecraft:saplings", block) && name != "mangrove_propagule" => {
            "minecraft:supports_vegetation"
        }
        _ if tags.contains("minecraft:flowers", block)
            && !matches!(name, "chorus_flower" | "spore_blossom" | "cactus_flower")
            && !tags.contains("minecraft:leaves", block)
            && !name.ends_with("azalea")
            && name != "mangrove_propagule" =>
        {
            "minecraft:supports_vegetation"
        }
        _ => return None,
    })
}

/// The `facing` of a block that has one.
fn facing(props: &BTreeMap<&str, &str>) -> Option<Face> {
    Some(match *props.get("facing")? {
        "north" => Face::North,
        "south" => Face::South,
        "west" => Face::West,
        "east" => Face::East,
        _ => return None,
    })
}
