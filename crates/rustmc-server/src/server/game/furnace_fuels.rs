//! Furnace, smoker, and blast furnace fuel burn times in game ticks.
//!
//! Why: every fuel item has an exact burn duration in a regular furnace (and
//! half that, truncated toward zero, in smokers and blast furnaces); keeping
//! the measured table in its own pure module makes it easy to test against the
//! official 26.3 server.
//! Done: every fuel family and unique item measured on official Java 26.3,
//! including 26.3 additions (`wooden_spear`, `poplar_*`, `*_shelf`,
//! `*_wool_slab`, `leaf_litter`, `short_dry_grass`, `tall_dry_grass`,
//! `dried_kelp_block` = 4001) and non-flammable nether wood exclusions.
//! Not done: custom datapack fuel tables (vanilla 26.3 rules are built in).
//!
//! Sources: live fuel burn-time measurements (`lit_total_time`) on the
//! official Java 26.3 server (`docs/PROVENANCE.md`, furnaces).

use crate::recipes::FurnaceKind;

/// Flammable wood prefixes (excludes nether woods `crimson` and `warped`, which
/// do not burn as furnace fuel).
const FLAMMABLE_WOODS: &[&str] = &[
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
    "poplar", "bamboo",
];

fn is_flammable_wood(prefix: &str) -> bool {
    FLAMMABLE_WOODS.contains(&prefix)
}

fn is_wool_color(prefix: &str) -> bool {
    matches!(
        prefix,
        "white"
            | "orange"
            | "magenta"
            | "light_blue"
            | "yellow"
            | "lime"
            | "pink"
            | "gray"
            | "light_gray"
            | "cyan"
            | "purple"
            | "blue"
            | "brown"
            | "green"
            | "red"
            | "black"
    )
}

/// Base burn duration in ticks for `item` in a regular furnace, or `0` if not a
/// fuel.
#[must_use]
pub fn furnace_fuel_ticks(item: &str) -> u16 {
    let Some(name) = item.strip_prefix("minecraft:") else {
        return 0;
    };
    match name {
        "lava_bucket" => return 20_000,
        "coal_block" => return 16_000,
        "dried_kelp_block" => return 4_001,
        "blaze_rod" => return 2_400,
        "coal" | "charcoal" => return 1_600,
        "bamboo_raft" | "bamboo_chest_raft" => return 1_200,
        "bamboo_block"
        | "stripped_bamboo_block"
        | "bamboo_mosaic"
        | "bamboo_mosaic_stairs"
        | "crafting_table"
        | "bookshelf"
        | "chiseled_bookshelf"
        | "lectern"
        | "barrel"
        | "chest"
        | "trapped_chest"
        | "loom"
        | "composter"
        | "cartography_table"
        | "fletching_table"
        | "smithing_table"
        | "jukebox"
        | "note_block"
        | "daylight_detector"
        | "ladder"
        | "mangrove_roots"
        | "bow"
        | "crossbow"
        | "fishing_rod" => return 300,
        "wooden_pickaxe" | "wooden_axe" | "wooden_shovel" | "wooden_hoe" | "wooden_sword"
        | "wooden_spear" => return 200,
        "bamboo_mosaic_slab" => return 150,
        "bowl" | "stick" | "azalea" | "flowering_azalea" | "dead_bush" | "leaf_litter"
        | "short_dry_grass" | "tall_dry_grass" => return 100,
        "bamboo" | "scaffolding" => return 50,
        _ => {}
    }

    if let Some(p) = name
        .strip_suffix("_chest_boat")
        .or_else(|| name.strip_suffix("_boat"))
        && is_flammable_wood(p)
    {
        return 1_200;
    }
    if let Some(p) = name.strip_suffix("_hanging_sign")
        && is_flammable_wood(p)
    {
        return 800;
    }
    if let Some(p) = name.strip_suffix("_banner")
        && is_wool_color(p)
    {
        return 300;
    }
    if let Some(p) = name
        .strip_prefix("stripped_")
        .unwrap_or(name)
        .strip_suffix("_log")
        .or_else(|| {
            name.strip_prefix("stripped_")
                .unwrap_or(name)
                .strip_suffix("_wood")
        })
        && is_flammable_wood(p)
    {
        return 300;
    }
    for suffix in [
        "_planks",
        "_stairs",
        "_fence",
        "_fence_gate",
        "_trapdoor",
        "_pressure_plate",
        "_shelf",
    ] {
        if let Some(p) = name.strip_suffix(suffix)
            && is_flammable_wood(p)
        {
            return 300;
        }
    }
    if let Some(p) = name
        .strip_suffix("_door")
        .or_else(|| name.strip_suffix("_sign"))
        && is_flammable_wood(p)
    {
        return 200;
    }
    if let Some(p) = name.strip_suffix("_slab") {
        if let Some(color) = p.strip_suffix("_wool")
            && is_wool_color(color)
        {
            return 50;
        }
        if is_flammable_wood(p) {
            return 150;
        }
    }
    if let Some(p) = name.strip_suffix("_button")
        && is_flammable_wood(p)
    {
        return 100;
    }
    if let Some(p) = name.strip_suffix("_sapling")
        && is_flammable_wood(p)
    {
        return 100;
    }
    if let Some(p) = name.strip_suffix("_wool")
        && is_wool_color(p)
    {
        return 100;
    }
    if let Some(p) = name.strip_suffix("_carpet")
        && is_wool_color(p)
    {
        return 67;
    }
    0
}

/// Effective burn duration in ticks for `item` in `kind` (`burn / speed_divisor`,
/// matching official 26.3 integer division).
#[must_use]
pub fn fuel_ticks_for(kind: FurnaceKind, item: &str) -> u16 {
    furnace_fuel_ticks(item) / kind.speed_divisor()
}

/// Whether `item` is accepted as fuel in `kind`.
#[must_use]
pub fn is_fuel(kind: FurnaceKind, item: &str) -> bool {
    fuel_ticks_for(kind, item) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burn_times_match_official_26_3_measurements() {
        assert_eq!(furnace_fuel_ticks("minecraft:lava_bucket"), 20_000);
        assert_eq!(furnace_fuel_ticks("minecraft:coal_block"), 16_000);
        assert_eq!(furnace_fuel_ticks("minecraft:dried_kelp_block"), 4_001);
        assert_eq!(furnace_fuel_ticks("minecraft:blaze_rod"), 2_400);
        assert_eq!(furnace_fuel_ticks("minecraft:coal"), 1_600);
        assert_eq!(furnace_fuel_ticks("minecraft:charcoal"), 1_600);
        assert_eq!(furnace_fuel_ticks("minecraft:oak_boat"), 1_200);
        assert_eq!(furnace_fuel_ticks("minecraft:poplar_boat"), 1_200);
        assert_eq!(furnace_fuel_ticks("minecraft:bamboo_chest_raft"), 1_200);
        assert_eq!(furnace_fuel_ticks("minecraft:oak_hanging_sign"), 800);
        assert_eq!(furnace_fuel_ticks("minecraft:oak_log"), 300);
        assert_eq!(furnace_fuel_ticks("minecraft:poplar_planks"), 300);
        assert_eq!(furnace_fuel_ticks("minecraft:oak_shelf"), 300);
        assert_eq!(furnace_fuel_ticks("minecraft:white_banner"), 300);
        assert_eq!(furnace_fuel_ticks("minecraft:oak_door"), 200);
        assert_eq!(furnace_fuel_ticks("minecraft:wooden_spear"), 200);
        assert_eq!(furnace_fuel_ticks("minecraft:oak_slab"), 150);
        assert_eq!(furnace_fuel_ticks("minecraft:poplar_slab"), 150);
        assert_eq!(furnace_fuel_ticks("minecraft:bamboo_mosaic_slab"), 150);
        assert_eq!(furnace_fuel_ticks("minecraft:stick"), 100);
        assert_eq!(furnace_fuel_ticks("minecraft:white_wool"), 100);
        assert_eq!(furnace_fuel_ticks("minecraft:leaf_litter"), 100);
        assert_eq!(furnace_fuel_ticks("minecraft:white_carpet"), 67);
        assert_eq!(furnace_fuel_ticks("minecraft:bamboo"), 50);
        assert_eq!(furnace_fuel_ticks("minecraft:white_wool_slab"), 50);

        // Non-flammable nether woods and non-fuels never burn.
        for non_fuel in [
            "minecraft:crimson_stem",
            "minecraft:warped_planks",
            "minecraft:crimson_shelf",
            "minecraft:crimson_door",
            "minecraft:moss_carpet",
            "minecraft:copper_chest",
            "minecraft:stone",
            "minecraft:bucket",
        ] {
            assert_eq!(furnace_fuel_ticks(non_fuel), 0, "{non_fuel}");
        }

        // Smoker and blast furnace halve burn times with integer truncation.
        assert_eq!(fuel_ticks_for(FurnaceKind::Blasting, "minecraft:coal"), 800);
        assert_eq!(
            fuel_ticks_for(FurnaceKind::Blasting, "minecraft:dried_kelp_block"),
            2_000
        );
        assert_eq!(
            fuel_ticks_for(FurnaceKind::Smoking, "minecraft:white_carpet"),
            33
        );
        assert_eq!(
            fuel_ticks_for(FurnaceKind::Blasting, "minecraft:oak_slab"),
            75
        );
        assert_eq!(
            fuel_ticks_for(FurnaceKind::Blasting, "minecraft:bamboo"),
            25
        );
    }
}
