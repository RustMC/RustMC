//! Measured block hardness and `requires_correct_tool_for_drops` rules for
//! every block in Minecraft Java 26.3.
//!
//! Why: the official 26.3 data generator reports omit block hardness and
//! `requires_correct_tool_for_drops`, yet server-authoritative digging time
//! and harvest checks depend on both.
//! Done: all 1,280 non-air/non-fluid 26.3 blocks covered via family rules
//! plus exact per-block buckets, verified 1,280/1,280 against live
//! measurements on the official 26.3 server.
//! Not done: nothing known for 26.3 blocks.
//!
//! Sources: measured directly on the official Java 26.3 server
//! (docs/PROVENANCE.md).

/// Returns `(hardness, requires_correct_tool_for_drops)` for a base block id
/// (with or without the `minecraft:` prefix). Negative hardness means
/// unbreakable in Survival; `0.0` means instant break.
pub fn block_props(block: &str) -> (f32, bool) {
    let b = block.strip_prefix("minecraft:").unwrap_or(block);
    if let Some(exact) = exact_block_props(b) {
        return exact;
    }
    if let Some(fam) = family_block_props(b) {
        return fam;
    }
    // Air, fluids, or unknown blocks: instant / no tool required.
    (0.0, false)
}

/// Hardness of `block` (`-1.0` = unbreakable, `0.0` = instant).
pub fn block_hardness(block: &str) -> f32 {
    block_props(block).0
}

/// Whether `block` requires a matching `correct_for_drops` tool to harvest
/// drops and use the `30.0` (instead of `100.0`) digging divisor.
pub fn block_requires_tool(block: &str) -> bool {
    block_props(block).1
}

fn family_block_props(b: &str) -> Option<(f32, bool)> {
    if b.starts_with("potted_")
        || b.ends_with("_tulip")
        || b.ends_with("_coral")
        || b.ends_with("_coral_fan")
        || b.ends_with("_coral_wall_fan")
        || (b.ends_with("_sapling") && b != "bamboo_sapling")
    {
        return Some((0.0, false));
    }
    if (b.ends_with("_carpet") && !matches!(b, "moss_carpet" | "pale_moss_carpet"))
        || b.ends_with("_candle")
    {
        return Some((0.1, false));
    }
    if b.ends_with("_bed") || b.ends_with("_leaves") {
        return Some((0.2, false));
    }
    if b.ends_with("_stained_glass") || b.ends_with("_stained_glass_pane") {
        return Some((0.3, false));
    }
    if b.ends_with("_concrete_powder") || b.ends_with("_candle_cake") || b.ends_with("_button") {
        return Some((0.5, false));
    }
    if b.ends_with("_wool") || b.ends_with("_wool_slab") || b.ends_with("_wool_stairs") {
        return Some((0.8, false));
    }
    if b.ends_with("_banner")
        || b.ends_with("_wall_banner")
        || b.ends_with("_wall_hanging_sign")
        || b.ends_with("_hanging_sign")
        || b.ends_with("_wall_sign")
        || b.ends_with("_sign")
        || b.ends_with("_head")
        || b.ends_with("_wall_head")
        || b.ends_with("_skull")
        || b.ends_with("_wall_skull")
    {
        return Some((1.0, false));
    }
    if b.ends_with("_glazed_terracotta") {
        return Some((1.4, true));
    }
    if b.ends_with("_terracotta") {
        return Some((1.25, true));
    }
    if b.ends_with("_coral_block") {
        return Some((1.5, true));
    }
    if b.ends_with("_concrete") || b.ends_with("_concrete_slab") || b.ends_with("_concrete_stairs")
    {
        return Some((1.8, true));
    }
    if b.ends_with("_shulker_box")
        || b.ends_with("_planks")
        || b.ends_with("_fence_gate")
        || b.ends_with("_log")
        || b.ends_with("_wood")
        || b.ends_with("_hyphae")
        || matches!(
            b,
            "crimson_stem" | "stripped_crimson_stem" | "warped_stem" | "stripped_warped_stem"
        )
    {
        return Some((2.0, false));
    }
    if b.ends_with("_door") && b != "iron_door" {
        return Some((3.0, false));
    }
    if b.ends_with("_trapdoor") && !b.ends_with("copper_trapdoor") && b != "iron_trapdoor" {
        return Some((3.0, false));
    }
    if b.ends_with("_copper_lantern") || b == "copper_lantern" {
        return Some((3.5, true));
    }
    if b.ends_with("_copper_bars")
        || b == "copper_bars"
        || b.ends_with("_copper_chain")
        || b == "copper_chain"
    {
        return Some((5.0, true));
    }
    if b.starts_with("deepslate_") && b.ends_with("_ore") {
        return Some((4.5, true));
    }
    if b.ends_with("_ore")
        || b.ends_with("copper_trapdoor")
        || b.ends_with("_copper_chest")
        || b == "copper_chest"
        || b.ends_with("_copper_golem_statue")
        || b == "copper_golem_statue"
        || ((b.ends_with("_copper")
            || b.ends_with("_copper_slab")
            || b.ends_with("_copper_stairs")
            || b.ends_with("_copper_grate")
            || b.ends_with("_copper_bulb")
            || b.ends_with("copper_block")
            || matches!(b, "copper_grate" | "copper_bulb"))
            && !b.contains("raw_")
            && !b.contains("ore")
            && !b.contains("torch"))
    {
        return Some((3.0, true));
    }
    None
}

fn exact_block_props(b: &str) -> Option<(f32, bool)> {
    let props = match b {
        "barrier"
        | "bedrock"
        | "chain_command_block"
        | "command_block"
        | "end_gateway"
        | "end_portal"
        | "end_portal_frame"
        | "jigsaw"
        | "light"
        | "moving_piston"
        | "nether_portal"
        | "repeating_command_block"
        | "structure_block"
        | "test_block"
        | "test_instance_block" => (-1.0, false),
        "allium"
        | "attached_melon_stem"
        | "attached_pumpkin_stem"
        | "azalea"
        | "azure_bluet"
        | "beetroots"
        | "blue_orchid"
        | "brown_mushroom"
        | "bush"
        | "cactus_flower"
        | "carrots"
        | "cave_vines"
        | "cave_vines_plant"
        | "closed_eyeblossom"
        | "comparator"
        | "copper_torch"
        | "copper_wall_torch"
        | "cornflower"
        | "crimson_fungus"
        | "crimson_roots"
        | "dandelion"
        | "dead_bush"
        | "decorated_pot"
        | "dragon_egg"
        | "dried_ghast"
        | "end_rod"
        | "fern"
        | "fire"
        | "firefly_bush"
        | "flower_pot"
        | "flowering_azalea"
        | "frogspawn"
        | "golden_dandelion"
        | "hanging_roots"
        | "honey_block"
        | "kelp"
        | "kelp_plant"
        | "large_fern"
        | "leaf_litter"
        | "lilac"
        | "lily_of_the_valley"
        | "lily_pad"
        | "mangrove_propagule"
        | "melon_stem"
        | "nether_sprouts"
        | "nether_wart"
        | "open_eyeblossom"
        | "oxeye_daisy"
        | "pale_hanging_moss"
        | "peony"
        | "pink_petals"
        | "pitcher_crop"
        | "pitcher_plant"
        | "poppy"
        | "potatoes"
        | "pumpkin_stem"
        | "red_mushroom"
        | "red_shrub"
        | "redstone_torch"
        | "redstone_wall_torch"
        | "redstone_wire"
        | "repeater"
        | "resin_block"
        | "resin_clump"
        | "rose_bush"
        | "scaffolding"
        | "sea_pickle"
        | "seagrass"
        | "shelf_mushroom"
        | "short_dry_grass"
        | "short_grass"
        | "slime_block"
        | "small_dripleaf"
        | "soul_fire"
        | "soul_torch"
        | "soul_wall_torch"
        | "spore_blossom"
        | "structure_void"
        | "sugar_cane"
        | "sunflower"
        | "sweet_berry_bush"
        | "tall_dry_grass"
        | "tall_grass"
        | "tall_seagrass"
        | "tnt"
        | "torch"
        | "torchflower"
        | "torchflower_crop"
        | "tripwire"
        | "tripwire_hook"
        | "twisting_vines"
        | "twisting_vines_plant"
        | "wall_torch"
        | "warped_fungus"
        | "warped_roots"
        | "weeping_vines"
        | "weeping_vines_plant"
        | "wheat"
        | "wildflowers"
        | "wither_rose" => (0.0, false),
        "big_dripleaf" | "big_dripleaf_stem" | "candle" | "moss_block" | "moss_carpet"
        | "pale_moss_block" | "pale_moss_carpet" => (0.1, false),
        "snow" => (0.1, true),
        "brown_mushroom_block"
        | "cocoa"
        | "daylight_detector"
        | "glow_lichen"
        | "mushroom_stem"
        | "red_mushroom_block"
        | "sculk"
        | "sculk_vein"
        | "vine" => (0.2, false),
        "snow_block" => (0.2, true),
        "powder_snow" | "suspicious_gravel" | "suspicious_sand" => (0.25, false),
        "bee_nest"
        | "glass"
        | "glass_pane"
        | "glowstone"
        | "ochre_froglight"
        | "pearlescent_froglight"
        | "redstone_lamp"
        | "sea_lantern"
        | "tinted_glass"
        | "verdant_froglight" => (0.3, false),
        "cactus" | "chorus_flower" | "chorus_plant" | "ladder" => (0.4, false),
        "crimson_nylium" | "netherrack" | "warped_nylium" => (0.4, true),
        "acacia_pressure_plate"
        | "bamboo_pressure_plate"
        | "birch_pressure_plate"
        | "brewing_stand"
        | "cake"
        | "candle_cake"
        | "cherry_pressure_plate"
        | "coarse_dirt"
        | "crimson_pressure_plate"
        | "dark_oak_pressure_plate"
        | "dirt"
        | "dried_kelp_block"
        | "frosted_ice"
        | "hay_block"
        | "heavy_weighted_pressure_plate"
        | "ice"
        | "jungle_pressure_plate"
        | "lever"
        | "light_weighted_pressure_plate"
        | "mangrove_pressure_plate"
        | "mud"
        | "oak_pressure_plate"
        | "packed_ice"
        | "pale_oak_pressure_plate"
        | "podzol"
        | "polished_blackstone_pressure_plate"
        | "poplar_pressure_plate"
        | "red_sand"
        | "rooted_dirt"
        | "sand"
        | "sniffer_egg"
        | "soul_sand"
        | "soul_soil"
        | "spruce_pressure_plate"
        | "stone_pressure_plate"
        | "target"
        | "turtle_egg"
        | "warped_pressure_plate" => (0.5, false),
        "magma_block" => (0.5, true),
        "beehive" | "clay" | "composter" | "farmland" | "grass_block" | "gravel"
        | "honeycomb_block" | "mycelium" | "sponge" | "wet_sponge" => (0.6, false),
        "dirt_path" => (0.65, false),
        "activator_rail"
        | "detector_rail"
        | "mangrove_roots"
        | "muddy_mangrove_roots"
        | "powered_rail"
        | "rail" => (0.7, false),
        "infested_chiseled_stone_bricks"
        | "infested_cracked_stone_bricks"
        | "infested_mossy_stone_bricks"
        | "infested_stone"
        | "infested_stone_bricks" => (0.75, false),
        "calcite" => (0.75, true),
        "note_block" => (0.8, false),
        "chiseled_quartz_block"
        | "chiseled_red_sandstone"
        | "chiseled_sandstone"
        | "cut_red_sandstone"
        | "cut_sandstone"
        | "quartz_block"
        | "quartz_bricks"
        | "quartz_pillar"
        | "quartz_stairs"
        | "red_sandstone"
        | "red_sandstone_stairs"
        | "red_sandstone_wall"
        | "sandstone"
        | "sandstone_stairs"
        | "sandstone_wall" => (0.8, true),
        "bamboo"
        | "bamboo_sapling"
        | "carved_pumpkin"
        | "infested_cobblestone"
        | "jack_o_lantern"
        | "melon"
        | "nether_wart_block"
        | "packed_mud"
        | "pumpkin"
        | "shroomlight"
        | "warped_wart_block" => (1.0, false),
        "basalt" | "polished_basalt" | "smooth_basalt" | "terracotta" => (1.25, true),
        "amethyst_cluster"
        | "bookshelf"
        | "calibrated_sculk_sensor"
        | "chiseled_bookshelf"
        | "crafter"
        | "infested_deepslate"
        | "large_amethyst_bud"
        | "medium_amethyst_bud"
        | "piston"
        | "piston_head"
        | "pointed_dripstone"
        | "sculk_sensor"
        | "small_amethyst_bud"
        | "sticky_piston"
        | "sulfur_spike" => (1.5, false),
        "amethyst_block"
        | "andesite"
        | "andesite_slab"
        | "andesite_stairs"
        | "andesite_wall"
        | "blackstone"
        | "blackstone_stairs"
        | "blackstone_wall"
        | "budding_amethyst"
        | "chiseled_cinnabar"
        | "chiseled_polished_blackstone"
        | "chiseled_resin_bricks"
        | "chiseled_stone_bricks"
        | "chiseled_sulfur"
        | "chiseled_tuff"
        | "chiseled_tuff_bricks"
        | "cinnabar"
        | "cinnabar_brick_slab"
        | "cinnabar_brick_stairs"
        | "cinnabar_brick_wall"
        | "cinnabar_bricks"
        | "cinnabar_slab"
        | "cinnabar_stairs"
        | "cinnabar_wall"
        | "cracked_polished_blackstone_bricks"
        | "cracked_stone_bricks"
        | "dark_prismarine"
        | "dark_prismarine_slab"
        | "dark_prismarine_stairs"
        | "diorite"
        | "diorite_slab"
        | "diorite_stairs"
        | "diorite_wall"
        | "dripstone_block"
        | "gilded_blackstone"
        | "granite"
        | "granite_slab"
        | "granite_stairs"
        | "granite_wall"
        | "mossy_stone_brick_slab"
        | "mossy_stone_brick_stairs"
        | "mossy_stone_brick_wall"
        | "mossy_stone_bricks"
        | "mud_brick_slab"
        | "mud_brick_stairs"
        | "mud_brick_wall"
        | "mud_bricks"
        | "polished_andesite"
        | "polished_andesite_slab"
        | "polished_andesite_stairs"
        | "polished_blackstone_brick_stairs"
        | "polished_blackstone_brick_wall"
        | "polished_blackstone_bricks"
        | "polished_cinnabar"
        | "polished_cinnabar_slab"
        | "polished_cinnabar_stairs"
        | "polished_cinnabar_wall"
        | "polished_diorite"
        | "polished_diorite_slab"
        | "polished_diorite_stairs"
        | "polished_granite"
        | "polished_granite_slab"
        | "polished_granite_stairs"
        | "polished_sulfur"
        | "polished_sulfur_slab"
        | "polished_sulfur_stairs"
        | "polished_sulfur_wall"
        | "polished_tuff"
        | "polished_tuff_slab"
        | "polished_tuff_stairs"
        | "polished_tuff_wall"
        | "potent_sulfur"
        | "prismarine"
        | "prismarine_brick_slab"
        | "prismarine_brick_stairs"
        | "prismarine_bricks"
        | "prismarine_slab"
        | "prismarine_stairs"
        | "prismarine_wall"
        | "purpur_block"
        | "purpur_pillar"
        | "purpur_stairs"
        | "resin_brick_slab"
        | "resin_brick_stairs"
        | "resin_brick_wall"
        | "resin_bricks"
        | "stone"
        | "stone_brick_stairs"
        | "stone_brick_wall"
        | "stone_bricks"
        | "stone_stairs"
        | "sulfur"
        | "sulfur_brick_slab"
        | "sulfur_brick_stairs"
        | "sulfur_brick_wall"
        | "sulfur_bricks"
        | "sulfur_slab"
        | "sulfur_stairs"
        | "sulfur_wall"
        | "tuff"
        | "tuff_brick_slab"
        | "tuff_brick_stairs"
        | "tuff_brick_wall"
        | "tuff_bricks"
        | "tuff_slab"
        | "tuff_stairs"
        | "tuff_wall" => (1.5, true),
        "acacia_fence"
        | "acacia_shelf"
        | "acacia_slab"
        | "acacia_stairs"
        | "bamboo_block"
        | "bamboo_fence"
        | "bamboo_mosaic"
        | "bamboo_mosaic_slab"
        | "bamboo_mosaic_stairs"
        | "bamboo_shelf"
        | "bamboo_slab"
        | "bamboo_stairs"
        | "birch_fence"
        | "birch_shelf"
        | "birch_slab"
        | "birch_stairs"
        | "campfire"
        | "cherry_fence"
        | "cherry_shelf"
        | "cherry_slab"
        | "cherry_stairs"
        | "crimson_fence"
        | "crimson_shelf"
        | "crimson_slab"
        | "crimson_stairs"
        | "dark_oak_fence"
        | "dark_oak_shelf"
        | "dark_oak_slab"
        | "dark_oak_stairs"
        | "jukebox"
        | "jungle_fence"
        | "jungle_shelf"
        | "jungle_slab"
        | "jungle_stairs"
        | "mangrove_fence"
        | "mangrove_shelf"
        | "mangrove_slab"
        | "mangrove_stairs"
        | "oak_fence"
        | "oak_shelf"
        | "oak_slab"
        | "oak_stairs"
        | "pale_oak_fence"
        | "pale_oak_shelf"
        | "pale_oak_slab"
        | "pale_oak_stairs"
        | "poplar_fence"
        | "poplar_shelf"
        | "poplar_slab"
        | "poplar_stairs"
        | "shulker_box"
        | "soul_campfire"
        | "spruce_fence"
        | "spruce_shelf"
        | "spruce_slab"
        | "spruce_stairs"
        | "stripped_bamboo_block"
        | "warped_fence"
        | "warped_shelf"
        | "warped_slab"
        | "warped_stairs" => (2.0, false),
        "blackstone_slab"
        | "bone_block"
        | "brick_slab"
        | "brick_stairs"
        | "brick_wall"
        | "bricks"
        | "cauldron"
        | "chiseled_nether_bricks"
        | "cobblestone"
        | "cobblestone_slab"
        | "cobblestone_stairs"
        | "cobblestone_wall"
        | "cracked_nether_bricks"
        | "cut_red_sandstone_slab"
        | "cut_sandstone_slab"
        | "grindstone"
        | "lava_cauldron"
        | "mossy_cobblestone"
        | "mossy_cobblestone_slab"
        | "mossy_cobblestone_stairs"
        | "mossy_cobblestone_wall"
        | "nether_brick_fence"
        | "nether_brick_slab"
        | "nether_brick_stairs"
        | "nether_brick_wall"
        | "nether_bricks"
        | "petrified_oak_slab"
        | "polished_blackstone"
        | "polished_blackstone_brick_slab"
        | "polished_blackstone_slab"
        | "polished_blackstone_stairs"
        | "polished_blackstone_wall"
        | "powder_snow_cauldron"
        | "purpur_slab"
        | "quartz_slab"
        | "red_nether_brick_slab"
        | "red_nether_brick_stairs"
        | "red_nether_brick_wall"
        | "red_nether_bricks"
        | "red_sandstone_slab"
        | "sandstone_slab"
        | "smooth_quartz"
        | "smooth_quartz_slab"
        | "smooth_quartz_stairs"
        | "smooth_red_sandstone"
        | "smooth_red_sandstone_slab"
        | "smooth_red_sandstone_stairs"
        | "smooth_sandstone"
        | "smooth_sandstone_slab"
        | "smooth_sandstone_stairs"
        | "smooth_stone"
        | "smooth_stone_slab"
        | "stone_brick_slab"
        | "stone_slab"
        | "water_cauldron" => (2.0, true),
        "barrel" | "cartography_table" | "chest" | "crafting_table" | "fletching_table"
        | "lectern" | "loom" | "smithing_table" | "trapped_chest" => (2.5, false),
        "blue_ice" => (2.8, false),
        "beacon"
        | "conduit"
        | "copper_golem_statue"
        | "exposed_copper_golem_statue"
        | "oxidized_copper_golem_statue"
        | "sculk_catalyst"
        | "sculk_shrieker"
        | "waxed_copper_golem_statue"
        | "waxed_exposed_copper_golem_statue"
        | "waxed_oxidized_copper_golem_statue"
        | "waxed_weathered_copper_golem_statue"
        | "weathered_copper_golem_statue" => (3.0, false),
        "deepslate"
        | "end_stone"
        | "end_stone_brick_slab"
        | "end_stone_brick_stairs"
        | "end_stone_brick_wall"
        | "end_stone_bricks"
        | "exposed_lightning_rod"
        | "gold_block"
        | "hopper"
        | "lapis_block"
        | "lightning_rod"
        | "observer"
        | "oxidized_lightning_rod"
        | "waxed_exposed_lightning_rod"
        | "waxed_lightning_rod"
        | "waxed_oxidized_lightning_rod"
        | "waxed_weathered_lightning_rod"
        | "weathered_lightning_rod" => (3.0, true),
        "copper_lantern"
        | "exposed_copper_lantern"
        | "lantern"
        | "oxidized_copper_lantern"
        | "soul_lantern"
        | "waxed_copper_lantern"
        | "waxed_exposed_copper_lantern"
        | "waxed_oxidized_copper_lantern"
        | "waxed_weathered_copper_lantern"
        | "weathered_copper_lantern" => (3.5, false),
        "blast_furnace"
        | "chiseled_deepslate"
        | "cobbled_deepslate"
        | "cobbled_deepslate_slab"
        | "cobbled_deepslate_stairs"
        | "cobbled_deepslate_wall"
        | "cracked_deepslate_bricks"
        | "cracked_deepslate_tiles"
        | "deepslate_brick_slab"
        | "deepslate_brick_stairs"
        | "deepslate_brick_wall"
        | "deepslate_bricks"
        | "deepslate_tile_slab"
        | "deepslate_tile_stairs"
        | "deepslate_tile_wall"
        | "deepslate_tiles"
        | "dispenser"
        | "dropper"
        | "furnace"
        | "lodestone"
        | "polished_deepslate"
        | "polished_deepslate_slab"
        | "polished_deepslate_stairs"
        | "polished_deepslate_wall"
        | "smoker"
        | "stonecutter" => (3.5, true),
        "cobweb" => (4.0, true),
        "bell" | "iron_door" => (5.0, false),
        "anvil" | "chipped_anvil" | "coal_block" | "damaged_anvil" | "diamond_block"
        | "emerald_block" | "enchanting_table" | "iron_bars" | "iron_block" | "iron_chain"
        | "iron_trapdoor" | "raw_copper_block" | "raw_gold_block" | "raw_iron_block"
        | "redstone_block" | "spawner" => (5.0, true),
        "creaking_heart" | "heavy_core" => (10.0, false),
        "ender_chest" => (22.5, false),
        "ancient_debris" => (30.0, true),
        "trial_spawner" | "vault" => (50.0, false),
        "crying_obsidian" | "netherite_block" | "obsidian" | "respawn_anchor" => (50.0, true),
        "reinforced_deepslate" => (55.0, false),
        _ => return None,
    };
    Some(props)
}
