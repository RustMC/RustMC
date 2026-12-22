//! What the faces of a block can hold.
//!
//! Why: torches, rails, signs and the like need something to stand on or hang
//! from, and part blocks such as stairs, slabs and fences hold some of them on
//! some faces only.
//! Done: the four kinds of hold the official server tells apart, checked
//! against it with every block and each shape of it: a whole face, its middle,
//! its rim, and merely being solid.
//! Sources: measurements on the official Java 26.3 server
//! (docs/provenance/block-support.md).

use std::collections::BTreeMap;

use super::double::is_full_block;
use super::{Face, parse_state_key};
use crate::vanilla::feature::BlockTags;

/// How much of a face an attached block needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    /// The whole face: buttons, levers, ladders and wall torches.
    Whole,
    /// Its middle: torches, lanterns and hanging things.
    Middle,
    /// Its outer edge: rails, repeaters and dust.
    Rim,
}

type Props<'a> = BTreeMap<&'a str, &'a str>;

/// A facing that points along the ground.
fn flat(value: Option<&&str>) -> Option<Face> {
    Some(match *value? {
        "north" => Face::North,
        "south" => Face::South,
        "west" => Face::West,
        "east" => Face::East,
        _ => return None,
    })
}

/// Whether the face `face` of the block `state_key` offers `grip`.
pub fn holds(state_key: &str, face: Face, grip: Grip, tags: &BlockTags) -> bool {
    let (block, props) = parse_state_key(state_key);
    let name = block.strip_prefix("minecraft:").unwrap_or(block);
    if is_air(state_key) {
        return false;
    }
    if whole(state_key, block, name, &props, face, tags) {
        return true;
    }
    match grip {
        Grip::Whole => false,
        Grip::Middle if face == Face::Up => middle_of_top(block, name, &props, tags),
        Grip::Middle if face == Face::Down => middle_of_bottom(block, name, &props, tags),
        Grip::Middle => false,
        Grip::Rim => {
            face == Face::Up
                && (matches!(name, "composter" | "hopper")
                    || tags.contains("minecraft:cauldrons", block))
        }
    }
}

/// Whether a layer of snow can lie on `state_key`.
pub fn holds_snow(state_key: &str, tags: &BlockTags) -> bool {
    let (block, _) = parse_state_key(state_key);
    !tags.contains("minecraft:cannot_support_snow_layer", block)
        && (tags.contains("minecraft:support_override_snow_layer", block)
            || tags.contains("minecraft:leaves", block)
            || holds(state_key, Face::Up, Grip::Whole, tags))
}

/// Whether `state_key` is solid enough for a sign or banner: anything but
/// air, fluids, plants and the small things that are fixed to other blocks.
pub fn is_solid(state_key: &str, tags: &BlockTags) -> bool {
    let (block, _) = parse_state_key(state_key);
    let name = block.strip_prefix("minecraft:").unwrap_or(block);
    const THIN: [&str; 14] = [
        "minecraft:buttons",
        "minecraft:candles",
        "minecraft:wool_carpets",
        "minecraft:flower_pots",
        "minecraft:rails",
        "minecraft:flowers",
        "minecraft:saplings",
        "minecraft:crops",
        "minecraft:fire",
        "minecraft:portals",
        "minecraft:replaceable",
        "minecraft:coral_plants",
        "minecraft:corals",
        "minecraft:wall_corals",
    ];
    // Dead coral fans count, unlike living ones.
    if tags.contains("minecraft:leaves", block)
        || name.starts_with("dead_") && name.ends_with("_fan")
    {
        return true;
    }
    let thin = is_air(state_key)
        || THIN.iter().any(|tag| tags.contains(tag, block))
        || name.ends_with("torch")
        || name.ends_with("_stem") && name.starts_with("attached_")
        || name.contains("coral") && name.ends_with("_fan")
        || name.ends_with("vines_plant")
        || name.ends_with("_head") && name != "piston_head"
        || name.ends_with("_skull")
        || name.ends_with("copper_golem_statue")
        || name.ends_with("_fungus")
        || name.ends_with("_mushroom")
        || name.ends_with("_roots") && name != "mangrove_roots" && name != "muddy_mangrove_roots"
        || matches!(
            name,
            "activator_rail"
                | "azalea"
                | "bamboo"
                | "cactus"
                | "chorus_plant"
                | "flowering_azalea"
                | "big_dripleaf_stem"
                | "big_dripleaf"
                | "cactus_flower"
                | "cave_vines"
                | "cocoa"
                | "comparator"
                | "repeater"
                | "redstone_wire"
                | "end_gateway"
                | "end_portal"
                | "end_rod"
                | "frogspawn"
                | "frosted_ice"
                | "heavy_core"
                | "kelp"
                | "kelp_plant"
                | "firefly_bush"
                | "small_dripleaf"
                | "sugar_cane"
                | "ladder"
                | "lever"
                | "light"
                | "lily_pad"
                | "melon_stem"
                | "moss_carpet"
                | "nether_wart"
                | "pale_hanging_moss"
                | "pale_moss_carpet"
                | "pitcher_crop"
                | "powder_snow"
                | "pumpkin_stem"
                | "scaffolding"
                | "sea_pickle"
                | "shelf_mushroom"
                | "snow"
                | "spore_blossom"
                | "structure_void"
                | "sweet_berry_bush"
                | "tripwire"
                | "tripwire_hook"
                | "twisting_vines"
                | "weeping_vines"
                | "wildflowers"
                | "pink_petals"
                | "leaf_litter"
                | "resin_clump"
                | "torchflower_crop"
        );
    !thin
}

/// Whether `state_key` is one of the airs.
pub fn is_air(state_key: &str) -> bool {
    matches!(
        state_key,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

fn whole(key: &str, block: &str, name: &str, props: &Props, face: Face, tags: &BlockTags) -> bool {
    let is = |name: &str, value: &str| props.get(name) == Some(&value);
    let stairs = tags.contains("minecraft:stairs", block);
    let trapdoor = tags.contains("minecraft:trapdoors", block);
    let slab = tags.contains("minecraft:slabs", block);
    let facing = flat(props.get("facing"));
    if name == "piston_head" {
        return match props.get("facing").copied() {
            Some("up") => face == Face::Up,
            Some("down") => face == Face::Down,
            _ => facing == Some(face),
        };
    }
    // The back of an extended piston stays whole.
    if matches!(name, "piston" | "sticky_piston") && is("extended", "true") {
        return match props.get("facing").copied() {
            Some("up") => face == Face::Down,
            Some("down") => face == Face::Up,
            _ => facing.is_some_and(|facing| face == facing.opposite()),
        };
    }
    // Leaves fill their cell and hold nothing.
    if tags.contains("minecraft:leaves", block) || matches!(name, "chorus_flower" | "frosted_ice") {
        return false;
    }
    if is_full_block(key, tags) || matches!(name, "mud" | "soul_sand") {
        return true;
    }
    if name == "snow" && is("layers", "8") {
        return true;
    }
    match face {
        Face::Up => {
            matches!(name, "azalea" | "flowering_azalea" | "scaffolding")
                || slab && is("type", "top")
                || stairs && is("half", "top")
                || trapdoor && is("half", "top") && is("open", "false")
        }
        Face::Down => {
            slab && is("type", "bottom")
                || stairs && is("half", "bottom")
                || trapdoor && is("half", "bottom") && is("open", "false")
                || name == "snow"
                || name == "pale_moss_carpet" && is("bottom", "true")
                || tags.contains("minecraft:wool_carpets", block)
                || matches!(
                    name,
                    "calibrated_sculk_sensor"
                        | "campfire"
                        | "comparator"
                        | "composter"
                        | "daylight_detector"
                        | "dirt_path"
                        | "enchanting_table"
                        | "end_portal_frame"
                        | "farmland"
                        | "lectern"
                        | "moss_carpet"
                        | "repeater"
                        | "sculk_sensor"
                        | "sculk_shrieker"
                        | "soul_campfire"
                        | "stonecutter"
                        | "straw_bed"
                )
        }
        side => {
            if stairs {
                return facing.is_some_and(|facing| match props.get("shape").copied() {
                    Some("straight") | None => side == facing,
                    Some("inner_left") => side == facing || side == facing.counter_clockwise(),
                    Some("inner_right") => side == facing || side == facing.clockwise(),
                    _ => false,
                });
            }
            if tags.contains("minecraft:doors", block) {
                return facing.is_some_and(|facing| {
                    side == match (is("open", "true"), is("hinge", "right")) {
                        (false, _) => facing.opposite(),
                        (true, true) => facing.clockwise(),
                        (true, false) => facing.counter_clockwise(),
                    }
                });
            }
            if trapdoor {
                return is("open", "true") && facing.is_some_and(|f| side == f.opposite());
            }
            if name == "ladder" || name.ends_with("_shelf") {
                return facing.is_some_and(|f| side == f.opposite());
            }
            name == "composter"
        }
    }
}

fn middle_of_top(block: &str, name: &str, props: &Props, tags: &BlockTags) -> bool {
    let is = |key: &str, value: &str| props.get(key) == Some(&value);
    middle_of_both(block, name, props, tags)
        || tags.contains("minecraft:fence_gates", block) && is("open", "false")
        || name.ends_with("_wall_hanging_sign")
        || match name {
            "bell" => is("attachment", "floor") || is("attachment", "ceiling"),
            "grindstone" => is("face", "floor"),
            "end_portal_frame" => is("eye", "true"),
            "piston" | "sticky_piston" => is("extended", "true"),
            "piston_head" => is("facing", "down"),
            "sulfur_spike" | "pointed_dripstone" => {
                is("vertical_direction", "up") && !is("thickness", "tip")
            }
            _ => is_amethyst(name) && is("facing", "down"),
        }
}

fn is_amethyst(name: &str) -> bool {
    name.ends_with("amethyst_bud") || name == "amethyst_cluster"
}

/// What holds something in the middle of its top and of its bottom alike.
fn middle_of_both(block: &str, name: &str, props: &Props, tags: &BlockTags) -> bool {
    tags.contains("minecraft:fences", block)
        || tags.contains("minecraft:walls", block)
            && (props.get("up") == Some(&"true")
                || ["north", "south", "west", "east"]
                    .iter()
                    .any(|side| props.get(side).is_some_and(|height| *height != "none")))
        || tags.contains("minecraft:anvil", block)
        || tags.contains("minecraft:bars", block)
        || name.ends_with("glass_pane")
        || matches!(name, "decorated_pot" | "dragon_egg" | "sniffer_egg")
        || name.ends_with("chain") && props.get("axis") == Some(&"y")
        || (name == "end_rod" || name.ends_with("lightning_rod"))
            && matches!(props.get("facing").copied(), Some("up" | "down"))
}

fn middle_of_bottom(block: &str, name: &str, props: &Props, tags: &BlockTags) -> bool {
    middle_of_both(block, name, props, tags)
        || tags.contains("minecraft:candles", block)
        || tags.contains("minecraft:candle_cakes", block)
        || tags.contains("minecraft:flower_pots", block)
        || tags.contains("minecraft:all_hanging_signs", block)
        || name.ends_with("chest")
        || name.ends_with("copper_golem_statue")
        || name.ends_with("_skull") && !name.ends_with("_wall_skull")
        || name.ends_with("_head") && !name.ends_with("_wall_head") && name != "piston_head"
        || name.ends_with("lantern") && props.get("hanging") == Some(&"false")
        || matches!(
            name,
            "azalea"
                | "flowering_azalea"
                | "brewing_stand"
                | "dried_ghast"
                | "heavy_core"
                | "honey_block"
                | "lily_pad"
                | "turtle_egg"
        )
        || match name {
            "bell" => props.get("attachment") == Some(&"floor"),
            "grindstone" => props.get("face") == Some(&"ceiling"),
            "hopper" => props.get("facing") == Some(&"down"),
            "cake" => matches!(props.get("bites").copied(), Some("0" | "1" | "2" | "3")),
            "piston" | "sticky_piston" => props.get("extended") == Some(&"true"),
            "piston_head" => props.get("facing") == Some(&"up"),
            "pitcher_crop" => props.get("half") == Some(&"lower"),
            _ => is_amethyst(name) && props.get("facing") == Some(&"up"),
        }
}
