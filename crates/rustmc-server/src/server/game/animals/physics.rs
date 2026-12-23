//! Which blocks nothing is stopped by (`is_passable_block`).
//!
//! Why: whoever walks, falls or looks for a place to stand has to go through
//! grass and flowers and not through stone.
//! Done: a list of the open blocks by name. How mobs move among the others is in
//! `stride`.
//!
//! Sources: play on the official Java 26.3 server.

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
}
