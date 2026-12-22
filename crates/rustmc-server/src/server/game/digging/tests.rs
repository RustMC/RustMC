//! Unit tests and official 26.3 oracle checks for server-side digging time,
//! tool mining speed, harvest gating, Efficiency, underwater/airborne
//! penalties, and all-block hardness verification.
//!
//! Why: mining times are something every player has a feeling for.

use super::*;
use crate::item::ItemStack;
use crate::server::items::ItemTable;
use crate::vanilla::feature::BlockTags;

fn load_real_data() -> Option<(ItemTable, BlockTags)> {
    let root = std::env::var("RUSTMC_VANILLA_DATA").ok()?;
    let root_path = std::path::Path::new(&root);
    let items = ItemTable::load(&root_path.join("reports/minecraft/components/item")).ok()?;
    let tags = BlockTags::load(root_path).ok()?;
    Some((items, tags))
}

#[test]
fn hardness_and_requires_tool_cover_core_blocks() {
    assert_eq!(block_hardness("minecraft:torch"), 0.0);
    assert!(!block_requires_tool("minecraft:torch"));

    assert_eq!(block_hardness("minecraft:dirt"), 0.5);
    assert!(!block_requires_tool("minecraft:dirt"));

    assert_eq!(block_hardness("minecraft:oak_log"), 2.0);
    assert!(!block_requires_tool("minecraft:oak_log"));

    assert_eq!(block_hardness("minecraft:stone"), 1.5);
    assert!(block_requires_tool("minecraft:stone"));

    assert_eq!(block_hardness("minecraft:iron_ore"), 3.0);
    assert!(block_requires_tool("minecraft:iron_ore"));

    assert_eq!(block_hardness("minecraft:diamond_ore"), 3.0);
    assert!(block_requires_tool("minecraft:diamond_ore"));

    assert_eq!(block_hardness("minecraft:obsidian"), 50.0);
    assert!(block_requires_tool("minecraft:obsidian"));

    assert_eq!(block_hardness("minecraft:reinforced_deepslate"), 55.0);
    assert!(!block_requires_tool("minecraft:reinforced_deepslate"));

    assert_eq!(block_hardness("minecraft:bedrock"), -1.0);
    assert_eq!(block_hardness("minecraft:barrier"), -1.0);
}

#[test]
fn bare_hand_break_ticks_and_modifiers_match_official_26_3() {
    let items = ItemTable::default();
    let tags = BlockTags::default();

    // Instant block: 0 ticks
    let torch =
        destroy_progress_per_tick("minecraft:torch", None, &items, &tags, true, false, false);
    assert_eq!(expected_break_ticks(torch), Some(0));

    // Dirt (0.5, no tool): 15 ticks on ground, 75 airborne, 75 underwater, 375 both
    let dirt = destroy_progress_per_tick("minecraft:dirt", None, &items, &tags, true, false, false);
    assert_eq!(expected_break_ticks(dirt), Some(15));
    let dirt_air =
        destroy_progress_per_tick("minecraft:dirt", None, &items, &tags, false, false, false);
    assert_eq!(expected_break_ticks(dirt_air), Some(75));
    let dirt_water =
        destroy_progress_per_tick("minecraft:dirt", None, &items, &tags, true, true, false);
    assert_eq!(expected_break_ticks(dirt_water), Some(75));
    let dirt_water_aa =
        destroy_progress_per_tick("minecraft:dirt", None, &items, &tags, true, true, true);
    assert_eq!(expected_break_ticks(dirt_water_aa), Some(15));
    let dirt_both =
        destroy_progress_per_tick("minecraft:dirt", None, &items, &tags, false, true, false);
    assert_eq!(expected_break_ticks(dirt_both), Some(375));

    // Oak log (2.0, no tool): 60 ticks by hand
    let log =
        destroy_progress_per_tick("minecraft:oak_log", None, &items, &tags, true, false, false);
    assert_eq!(expected_break_ticks(log), Some(60));
    // Measured 26.3 early-finish acceptance: 42/60 = 0.70 accepted, 39/60 = 0.65 refused
    assert!(log * 42.0 >= EARLY_FINISH_THRESHOLD);
    assert!(log * 39.0 < EARLY_FINISH_THRESHOLD);

    // Stone (1.5, requires tool): 150 ticks by hand, cannot harvest
    let stone =
        destroy_progress_per_tick("minecraft:stone", None, &items, &tags, true, false, false);
    assert_eq!(expected_break_ticks(stone), Some(150));
    assert!(!can_harvest_block("minecraft:stone", None, &items, &tags));

    // Unbreakable bedrock: None
    let bedrock =
        destroy_progress_per_tick("minecraft:bedrock", None, &items, &tags, true, false, false);
    assert_eq!(expected_break_ticks(bedrock), None);
}

#[test]
fn real_data_tool_tiers_and_efficiency_match_official_26_3() {
    let Some((items, tags)) = load_real_data() else {
        return;
    };
    let make = |name: &str, eff: Option<u8>| {
        let mut s = ItemStack::try_new(name, 1, 1).expect("stack");
        if let Some(lvl) = eff {
            s.components_mut()
                .set_enchantment("minecraft:efficiency", lvl)
                .expect("eff");
        }
        s
    };

    let wood_pick = make("minecraft:wooden_pickaxe", None);
    let stone_pick = make("minecraft:stone_pickaxe", None);
    let iron_pick = make("minecraft:iron_pickaxe", None);
    let dia_pick = make("minecraft:diamond_pickaxe", None);
    let dia_eff5 = make("minecraft:diamond_pickaxe", Some(5));

    // Stone (1.5): wood=23t, stone=12t, iron=8t, diamond=6t, diamond Eff V=2t
    let ticks = |blk: &str, tool: &ItemStack| {
        expected_break_ticks(destroy_progress_per_tick(
            blk,
            Some(tool),
            &items,
            &tags,
            true,
            false,
            false,
        ))
    };
    assert_eq!(ticks("minecraft:stone", &wood_pick), Some(23));
    assert_eq!(ticks("minecraft:stone", &stone_pick), Some(12));
    assert_eq!(ticks("minecraft:stone", &iron_pick), Some(8));
    assert_eq!(ticks("minecraft:stone", &dia_pick), Some(6));
    assert_eq!(ticks("minecraft:stone", &dia_eff5), Some(2));

    // Diamond ore (3.0, needs iron): wood=150t (speed 2, div 100, no drop!),
    // stone=75t (speed 4, div 100, no drop!), iron=15t (speed 6, div 30, drops!)
    assert!(!can_harvest_block(
        "minecraft:diamond_ore",
        Some(&wood_pick),
        &items,
        &tags
    ));
    assert!(!can_harvest_block(
        "minecraft:diamond_ore",
        Some(&stone_pick),
        &items,
        &tags
    ));
    assert!(can_harvest_block(
        "minecraft:diamond_ore",
        Some(&iron_pick),
        &items,
        &tags
    ));
    assert_eq!(ticks("minecraft:diamond_ore", &wood_pick), Some(150));
    assert_eq!(ticks("minecraft:diamond_ore", &stone_pick), Some(75));
    assert_eq!(ticks("minecraft:diamond_ore", &iron_pick), Some(15));

    // Obsidian (50.0, needs diamond): iron=834t (no drop), diamond=188t (drops)
    assert!(!can_harvest_block(
        "minecraft:obsidian",
        Some(&iron_pick),
        &items,
        &tags
    ));
    assert!(can_harvest_block(
        "minecraft:obsidian",
        Some(&dia_pick),
        &items,
        &tags
    ));
    assert_eq!(ticks("minecraft:obsidian", &dia_pick), Some(188));
}

#[test]
#[ignore = "needs RUSTMC_BLOCKS_MEASURED, hardness measured on the official server"]
fn all_measured_blocks_match_official_26_3() {
    let path = std::env::var("RUSTMC_BLOCKS_MEASURED").expect("RUSTMC_BLOCKS_MEASURED");
    let data: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("measured json"))
            .expect("parse json");

    let mut diffs = Vec::new();
    for (block, entry) in &data {
        let exp_h = entry["hardness"].as_f64().expect("hardness") as f32;
        let exp_req = entry["requires_tool"].as_bool().expect("requires_tool");
        let got_h = block_hardness(block);
        let got_req = block_requires_tool(block);
        let h_ok = (exp_h - got_h).abs() <= 0.001;
        // For unbreakable or instant blocks, requires_tool does not affect digging
        let req_ok = exp_h <= 0.0 || exp_req == got_req;
        if !h_ok || !req_ok {
            diffs.push(format!(
                "{block}: official=(h={exp_h}, req={exp_req}) rustmc=(h={got_h}, req={got_req})"
            ));
        }
    }
    eprintln!(
        "Checked {} measured blocks: {} matched, {} differed",
        data.len(),
        data.len() - diffs.len(),
        diffs.len()
    );
    for d in diffs.iter().take(40) {
        eprintln!("  DIFF {d}");
    }
    assert!(diffs.is_empty(), "{} block mismatches", diffs.len());
}

#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA and RUSTMC_HAND_DROPS_OFFICIAL, drops measured on the official server"]
fn compare_all_blocks_by_hand_drops() {
    let drops_path =
        std::env::var("RUSTMC_HAND_DROPS_OFFICIAL").expect("RUSTMC_HAND_DROPS_OFFICIAL");
    let root = std::env::var("RUSTMC_VANILLA_DATA").expect("RUSTMC_VANILLA_DATA");
    let root_path = std::path::Path::new(&root);
    let items =
        ItemTable::load(&root_path.join("reports/minecraft/components/item")).expect("items");
    let tags = BlockTags::load(root_path).expect("tags");
    let loot = crate::loot::LootTables::load(&root_path.join("data")).expect("loot");
    let blocks_json: serde_json::Map<String, serde_json::Value> = serde_json::from_str(
        &std::fs::read_to_string(root_path.join("reports/blocks.json")).expect("blocks.json"),
    )
    .expect("parse blocks");
    let official: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(&drops_path).expect("hand drops json"))
            .expect("parse drops");

    let mut random = crate::vanilla::random::RandomSource::from_world_seed(42);
    let mut matched = 0usize;
    let mut random_chance_ok = 0usize;
    let mut diffs = Vec::new();

    for (block, exp_val) in &official {
        let exp: Vec<String> = exp_val
            .as_array()
            .expect("array")
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();

        let harvest = can_harvest_block(block, None, &items, &tags);
        // Extract default state properties from reports/blocks.json so block-state
        // conditions in loot tables (e.g. half=lower, layers=1, type=bottom) match!
        let mut props = std::collections::BTreeMap::new();
        if let Some(states) = blocks_json
            .get(block)
            .and_then(|b| b.get("states"))
            .and_then(|s| s.as_array())
        {
            let def = states
                .iter()
                .find(|s| s.get("default").and_then(|d| d.as_bool()) == Some(true))
                .or_else(|| states.first());
            if let Some(p_obj) = def
                .and_then(|s| s.get("properties"))
                .and_then(|p| p.as_object())
            {
                for (k, v) in p_obj {
                    if let Some(vs) = v.as_str() {
                        props.insert(k.clone(), vs.to_owned());
                    }
                }
            }
        }

        // Roll RustMC's loot table multiple times (256 rolls) to capture any random-chance drops
        // (e.g. gravel -> gravel/flint, leaves -> 2% sticks / 5% saplings, grass -> wheat_seeds).
        let mut possible_items = std::collections::BTreeSet::new();
        let mut sometimes_empty = false;
        if harvest && let Some(table) = loot.block(block) {
            for _ in 0..256 {
                let mut ctx = crate::loot::Context {
                    block,
                    state: &props,
                    tool: None,
                    by_entity: true,
                    explosion: None,
                    random: &mut random,
                    neighbour: &|_| None,
                };
                let rolled = table.roll(&mut ctx);
                if rolled.is_empty() {
                    sometimes_empty = true;
                }
                for (item, _) in rolled {
                    possible_items.insert(item);
                }
            }
        } else {
            sometimes_empty = true;
        }

        if exp.is_empty() {
            if sometimes_empty {
                matched += 1;
            } else {
                diffs.push(format!(
                    "{block}: official=[] rustmc_always={possible_items:?} (harvest={harvest})"
                ));
            }
        } else if exp.iter().all(|item| possible_items.contains(item)) {
            if possible_items.len() == exp.len() && !sometimes_empty {
                matched += 1;
            } else {
                random_chance_ok += 1;
            }
        } else {
            diffs.push(format!(
                "{block}: official={exp:?} rustmc_possible={possible_items:?} (harvest={harvest})"
            ));
        }
    }
    eprintln!(
        "By-hand drop comparison: {} blocks, {} deterministic match, {} random-pool match, {} differed",
        official.len(),
        matched,
        random_chance_ok,
        diffs.len()
    );
    for d in diffs.iter().take(30) {
        eprintln!("  DIFF {d}");
    }
    assert!(diffs.is_empty(), "{} by-hand drop mismatches", diffs.len());
}
