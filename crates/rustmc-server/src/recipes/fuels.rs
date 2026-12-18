//! Furnace, smoker, and blast furnace fuel burn times in game ticks.
//!
//! Why: every fuel item has an exact burn duration in a regular furnace (and
//! half that, truncated toward zero, in smokers and blast furnaces); keeping
//! the measured table in its own pure module makes it easy to test against the
//! official 26.3 server.
//! Done: groups of fuel from the official item tags, so new woods, wools and
//! boats need no change here, the fuels no tag groups, and the wood that does
//! not burn.
//! Not done: fuels added by data packs without a tag.
//!
//! Sources: live fuel burn-time measurements (`lit_total_time`) on the
//! official Java 26.3 server (`docs/PROVENANCE.md`, furnaces).

use std::collections::HashMap;

use super::FurnaceKind;

/// Groups of fuel by official item tag, with their time in a regular furnace.
/// Wood that does not burn (`non_flammable_wood`) is left out of all of them.
const TAG_FUELS: [(&str, u16); 22] = [
    ("coals", 1_600),
    ("boats", 1_200),
    ("chest_boats", 1_200),
    ("hanging_signs", 800),
    ("logs_that_burn", 300),
    ("planks", 300),
    ("bamboo_blocks", 300),
    ("wooden_stairs", 300),
    ("wooden_trapdoors", 300),
    ("wooden_pressure_plates", 300),
    ("wooden_fences", 300),
    ("fence_gates", 300),
    ("wooden_shelves", 300),
    ("banners", 300),
    ("signs", 200),
    ("wooden_doors", 200),
    ("wooden_slabs", 150),
    ("wool", 100),
    ("saplings", 100),
    ("wooden_buttons", 100),
    ("wool_carpets", 67),
    ("wool_slabs", 50),
];

/// Fuels that no tag groups, with their measured times.
const SINGLE_FUELS: [(&str, u16); 35] = [
    ("lava_bucket", 20_000),
    ("coal_block", 16_000),
    ("dried_kelp_block", 4_001),
    ("blaze_rod", 2_400),
    ("bamboo_mosaic", 300),
    ("bamboo_mosaic_stairs", 300),
    ("crafting_table", 300),
    ("bookshelf", 300),
    ("chiseled_bookshelf", 300),
    ("lectern", 300),
    ("barrel", 300),
    ("chest", 300),
    ("trapped_chest", 300),
    ("loom", 300),
    ("composter", 300),
    ("cartography_table", 300),
    ("fletching_table", 300),
    ("smithing_table", 300),
    ("jukebox", 300),
    ("note_block", 300),
    ("daylight_detector", 300),
    ("ladder", 300),
    ("mangrove_roots", 300),
    ("bow", 300),
    ("crossbow", 300),
    ("fishing_rod", 300),
    ("bamboo_mosaic_slab", 150),
    ("bowl", 100),
    ("stick", 100),
    ("dead_bush", 100),
    ("leaf_litter", 100),
    ("short_dry_grass", 100),
    ("tall_dry_grass", 100),
    ("bamboo", 50),
    ("scaffolding", 50),
];
/// Wooden tools and weapons, which no tag groups.
const WOODEN_TOOLS: [&str; 6] = [
    "wooden_pickaxe",
    "wooden_axe",
    "wooden_shovel",
    "wooden_hoe",
    "wooden_sword",
    "wooden_spear",
];
const WOODEN_TOOL_TICKS: u16 = 200;
const NON_FLAMMABLE_WOOD: &str = "non_flammable_wood";

/// How long each fuel burns in a regular furnace.
#[derive(Debug, Default, Clone)]
pub struct FuelTable {
    ticks: HashMap<String, u16>,
}

impl FuelTable {
    /// Builds the table from item tags; `members` gives the items of a tag,
    /// without the `minecraft:` namespace in its name.
    pub fn from_tags(mut members: impl FnMut(&str) -> Vec<String>) -> Self {
        let excluded = members(NON_FLAMMABLE_WOOD);
        let mut ticks = HashMap::new();
        for (tag, time) in TAG_FUELS {
            for item in members(tag) {
                if !excluded.contains(&item) {
                    ticks.entry(item).or_insert(time);
                }
            }
        }
        let singles = SINGLE_FUELS
            .iter()
            .copied()
            .chain(WOODEN_TOOLS.iter().map(|name| (*name, WOODEN_TOOL_TICKS)));
        for (name, time) in singles {
            ticks.entry(format!("minecraft:{name}")).or_insert(time);
        }
        Self { ticks }
    }

    /// Time in a regular furnace, or `0` for what does not burn.
    #[must_use]
    pub fn furnace_ticks(&self, item: &str) -> u16 {
        self.ticks.get(item).copied().unwrap_or(0)
    }

    /// Time in `kind`, which smokers and blast furnaces halve, rounding down.
    #[must_use]
    pub fn ticks_for(&self, kind: FurnaceKind, item: &str) -> u16 {
        self.furnace_ticks(item) / kind.speed_divisor()
    }

    /// Whether `item` burns in `kind`.
    #[must_use]
    pub fn is_fuel(&self, kind: FurnaceKind, item: &str) -> bool {
        self.ticks_for(kind, item) > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few tags as the official data has them.
    fn table() -> FuelTable {
        FuelTable::from_tags(|tag| {
            let items: &[&str] = match tag {
                "planks" => &["oak_planks", "crimson_planks"],
                "wool_carpets" => &["white_carpet"],
                "saplings" => &["oak_sapling", "mangrove_propagule"],
                "non_flammable_wood" => &["crimson_planks"],
                _ => &[],
            };
            items
                .iter()
                .map(|name| format!("minecraft:{name}"))
                .collect()
        })
    }

    #[test]
    fn tags_and_single_fuels_give_the_measured_times() {
        let fuels = table();
        for (item, ticks) in [
            ("oak_planks", 300),
            ("white_carpet", 67),
            ("mangrove_propagule", 100),
            ("lava_bucket", 20_000),
            ("dried_kelp_block", 4_001),
            ("wooden_spear", 200),
            ("crimson_planks", 0),
            ("stone", 0),
        ] {
            assert_eq!(
                fuels.furnace_ticks(&format!("minecraft:{item}")),
                ticks,
                "{item}"
            );
        }
    }

    #[test]
    fn smokers_and_blast_furnaces_halve_rounding_down() {
        let fuels = table();
        assert_eq!(
            fuels.ticks_for(FurnaceKind::Smoking, "minecraft:white_carpet"),
            33
        );
        assert_eq!(
            fuels.ticks_for(FurnaceKind::Blasting, "minecraft:dried_kelp_block"),
            2_000
        );
        assert!(!fuels.is_fuel(FurnaceKind::Blasting, "minecraft:crimson_planks"));
    }
}
