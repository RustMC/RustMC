//! How high a falling block comes to rest on each block.
//!
//! Why: a falling block that lands on top of a cell becomes a block above it,
//! and one that lands inside a cell breaks into an item, so the exact height
//! decides both the tick and the result.
//! Done: every one of the 35,723 block states of 26.3, measured on the
//! official server. Blocks not listed follow the official
//! `#minecraft:blocks_motion` tag: a full block if they are in it, else open.
//! TODO: bubble columns, which carry a falling block instead of letting it
//! sink.
//!
//! Sources: `testdata/official_26_3_resting_heights.json`, measured as
//! docs/PROVENANCE.md describes ("Where falling blocks come to rest").

use std::collections::HashMap;

use super::{property, split_state};
use crate::vanilla::feature::BlockTags;

/// Sixteenths of a block in a full block.
const FULL: f64 = 16.0;

/// Heights in sixteenths and the blocks that have them. A block is a name or
/// a `#tag`, with the properties it needs; the first match counts. Names and
/// tags are in the `minecraft` namespace.
const HEIGHTS: [(f64, &[&str]); 23] = [
    (
        24.0,
        &["#fences", "#fence_gates[open=false]", "#walls[up=true]"],
    ),
    (20.0, &["piston_head[facing=down,short=false]"]),
    (
        0.0,
        &[
            // Between two pushes of a piston, and shapes with nothing to stand on.
            "moving_piston",
            "#fence_gates[open=true]",
            "#walls[east=none,north=none,south=none,west=none]",
            // Signs that hang from a wall have a bar to stand on.
            "#standing_signs",
            "#wall_signs",
            "#ceiling_hanging_signs",
            "#banners",
            "#pressure_plates",
            "sculk_vein",
            "snow[layers=1]",
            "pitcher_crop[half=upper]",
            "big_dripleaf[tilt=none]",
            "big_dripleaf[tilt=full]",
            "pale_moss_carpet[bottom=false]",
            "dead_tube_coral",
            "dead_brain_coral",
            "dead_bubble_coral",
            "dead_fire_coral",
            "dead_horn_coral",
            "dead_tube_coral_fan",
            "dead_brain_coral_fan",
            "dead_bubble_coral_fan",
            "dead_fire_coral_fan",
            "dead_horn_coral_fan",
            "dead_tube_coral_wall_fan",
            "dead_brain_coral_wall_fan",
            "dead_bubble_coral_wall_fan",
            "dead_fire_coral_wall_fan",
            "dead_horn_coral_wall_fan",
        ],
    ),
    (24.0, &["#walls"]),
    (1.0, &["#wool_carpets", "moss_carpet", "pale_moss_carpet"]),
    (1.5, &["lily_pad"]),
    (2.0, &["repeater", "comparator", "snow[layers=2]"]),
    (
        3.0,
        &[
            "#trapdoors[half=bottom,open=false]",
            "pitcher_crop[age=0]",
            "small_amethyst_bud[facing=up]",
        ],
    ),
    (
        4.0,
        &[
            "straw_bed[part=foot]",
            "snow[layers=3]",
            "medium_amethyst_bud[facing=up]",
        ],
    ),
    (
        5.0,
        &[
            "straw_bed[part=head]",
            "pitcher_crop",
            "large_amethyst_bud[facing=up]",
        ],
    ),
    (
        7.0,
        &[
            "#campfires",
            "turtle_egg",
            "sea_pickle[pickles=4]",
            "amethyst_cluster[facing=up]",
        ],
    ),
    (
        6.0,
        &[
            "#flower_pots",
            "#candles",
            "daylight_detector",
            "sea_pickle",
            "snow[layers=4]",
        ],
    ),
    (9.0, &["#beds", "stonecutter", "#lanterns[hanging=false]"]),
    (9.5, &["#chains[axis=x]", "#chains[axis=z]"]),
    (
        10.0,
        &[
            "#lanterns",
            "dried_ghast",
            "snow[layers=6]",
            "#lightning_rods[facing=north]",
            "#lightning_rods[facing=east]",
            "#lightning_rods[facing=south]",
            "#lightning_rods[facing=west]",
            "end_rod[facing=north]",
            "end_rod[facing=east]",
            "end_rod[facing=south]",
            "end_rod[facing=west]",
        ],
    ),
    (
        11.0,
        &[
            "conduit",
            "shelf_mushroom",
            "#speleothems[thickness=tip,vertical_direction=up]",
        ],
    ),
    (
        12.0,
        &[
            "enchanting_table",
            "cocoa",
            "piston[extended=true,facing=up]",
            "sticky_piston[extended=true,facing=up]",
            "snow[layers=7]",
            "skeleton_wall_skull",
            "wither_skeleton_wall_skull",
            "zombie_wall_head",
            "player_wall_head",
            "creeper_wall_head",
            "dragon_wall_head",
            "piglin_wall_head",
            "small_amethyst_bud[facing=north]",
            "small_amethyst_bud[facing=east]",
            "small_amethyst_bud[facing=south]",
            "small_amethyst_bud[facing=west]",
        ],
    ),
    (
        8.0,
        &[
            "#slabs[type=bottom]",
            "#skulls",
            "cake",
            "heavy_core",
            "sculk_sensor",
            "calibrated_sculk_sensor",
            "sculk_shrieker",
            "snow[layers=5]",
        ],
    ),
    // Buds and clusters on a ceiling reach the top of their cell.
    (
        FULL,
        &[
            "small_amethyst_bud",
            "medium_amethyst_bud[facing=down]",
            "large_amethyst_bud[facing=down]",
            "amethyst_cluster[facing=down]",
            "end_rod",
            "#chains",
            "#lightning_rods",
            "chorus_plant[up=true]",
            "chorus_flower",
            "ladder",
            "scaffolding",
            "azalea",
            "flowering_azalea",
            // Other entities sink into it; falling blocks do not.
            "powder_snow",
        ],
    ),
    (
        13.0,
        &[
            "medium_amethyst_bud",
            "large_amethyst_bud",
            "amethyst_cluster",
            "chorus_plant",
            "end_portal_frame[eye=false]",
            "big_dripleaf[tilt=partial]",
        ],
    ),
    (
        14.0,
        &[
            "#copper_chests",
            "#copper_golem_statues",
            "#candle_cakes",
            "chest",
            "trapped_chest",
            "ender_chest",
            "soul_sand",
            "mud",
            "brewing_stand",
            "lectern",
            "grindstone[face=wall]",
            "snow[layers=8]",
        ],
    ),
    (
        15.0,
        &[
            "farmland",
            "dirt_path",
            "cactus",
            "honey_block",
            "bell[attachment=single_wall]",
            "bell[attachment=double_wall]",
            "big_dripleaf[tilt=unstable]",
        ],
    ),
    // What falling blocks themselves and every other full block have.
    (FULL, &["#blocks_motion"]),
];

/// Highest surface a cell can have above its floor, in blocks.
pub(super) const HIGHEST_TOP: f64 = 1.5;

/// The heights looked up so far, by block-state id. They cannot change while
/// the server runs, and a search through [`HEIGHTS`] takes microseconds.
#[derive(Debug, Default)]
pub(in crate::server::game) struct RestingHeights(HashMap<u32, Option<f64>>);

impl RestingHeights {
    /// The [`resting_height`] of block state `id`, whose key is `key`.
    pub(super) fn of(&mut self, id: u32, key: &str, tags: &BlockTags) -> Option<f64> {
        *self
            .0
            .entry(id)
            .or_insert_with(|| resting_height(key, tags))
    }
}

/// The height above the floor of its cell at which a falling block comes to
/// rest on the block state `key`; `None` when it falls through.
pub(in crate::server::game) fn resting_height(key: &str, tags: &BlockTags) -> Option<f64> {
    let (base, properties) = split_state(key);
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    let is = |block: &str| match block.strip_prefix('#') {
        Some(tag) => tags.contains(&format!("minecraft:{tag}"), base),
        None => block == name,
    };
    let matches = |pattern: &&str| {
        let (block, wanted) = split_state(pattern);
        // Properties first: they rule out most patterns without a lookup.
        (wanted.is_empty()
            || wanted.split(',').all(|pair| {
                pair.split_once('=')
                    .is_some_and(|(key, value)| property(properties, key) == Some(value))
            }))
            && is(block)
    };
    HEIGHTS
        .iter()
        .find(|(_, blocks)| blocks.iter().any(&matches))
        .map(|(height, _)| height / FULL)
        .filter(|height| *height > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_matching_pattern_decides() {
        let tags = BlockTags::for_tests();
        let height = |key: &str| resting_height(key, &tags);
        assert_eq!(height("minecraft:stone"), Some(1.0));
        assert_eq!(height("minecraft:air"), None);
        assert_eq!(height("minecraft:torch"), None);
        assert_eq!(
            height("minecraft:oak_slab[type=bottom,waterlogged=false]"),
            Some(0.5)
        );
        assert_eq!(
            height("minecraft:oak_slab[type=top,waterlogged=false]"),
            Some(1.0)
        );
        assert_eq!(height("minecraft:snow[layers=1]"), None);
        assert_eq!(height("minecraft:snow[layers=2]"), Some(0.125));
        assert_eq!(height("minecraft:snow[layers=8]"), Some(0.875));
        assert_eq!(height("minecraft:lily_pad"), Some(0.09375));
        assert_eq!(height("minecraft:powder_snow"), Some(1.0));
        let highest = HEIGHTS
            .iter()
            .map(|(height, _)| *height)
            .fold(0.0, f64::max);
        assert_eq!(highest / FULL, HIGHEST_TOP);
    }

    /// Needs the official data in `RUSTMC_VANILLA_DATA`, for its tags and its
    /// list of block states.
    #[test]
    #[ignore = "needs the official data"]
    fn every_state_rests_as_on_the_official_server() {
        let root = std::env::var("RUSTMC_VANILLA_DATA").expect("RUSTMC_VANILLA_DATA");
        let root = std::path::Path::new(&root);
        let tags = BlockTags::load(root).expect("tags");
        let report: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join("reports/blocks.json")).expect("block report"),
        )
        .expect("block report JSON");
        let groups: serde_json::Value =
            serde_json::from_str(include_str!("testdata/official_26_3_resting_heights.json"))
                .expect("measured heights");
        let mut measured = std::collections::HashMap::new();
        for group in groups.as_array().expect("groups") {
            for block in group["blocks"].as_array().expect("blocks") {
                measured.insert(block.as_str().expect("name"), &group["heights"]);
            }
        }
        let (mut states, mut wrong) = (0, Vec::new());
        for (name, block) in report.as_object().expect("blocks") {
            let heights = measured[name.strip_prefix("minecraft:").expect("vanilla")]
                .as_array()
                .expect("heights");
            for state in block["states"].as_array().expect("states") {
                let properties: Vec<String> = state["properties"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(key, value)| format!("{key}={}", value.as_str().expect("value")))
                    .collect();
                let expected = heights
                    .iter()
                    .find(|entry| {
                        entry[0].as_str().is_some_and(|wanted| {
                            wanted.is_empty()
                                || wanted
                                    .split(',')
                                    .all(|pair| properties.iter().any(|p| p == pair))
                        })
                    })
                    .and_then(|entry| entry[1].as_f64())
                    .expect("a measured height");
                let key = format!("{name}[{}]", properties.join(","));
                let height = resting_height(&key, &tags).unwrap_or(0.0);
                states += 1;
                if height != expected {
                    wrong.push(format!("{key}: {height}, officially {expected}"));
                }
            }
        }
        println!("{states} states, {} differ", wrong.len());
        assert!(
            wrong.is_empty(),
            "{}",
            wrong[..wrong.len().min(40)].join("\n")
        );
    }
}
