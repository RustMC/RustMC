//! Which blocks have a block entity, and of which type.
//!
//! Why: a client draws a chest, a sign or a banner from its block entity, so a
//! chunk packet has to list them. No official report says which blocks have
//! one.
//! Done: every block of 26.3.
//!
//! Sources: one of each of the 1,286 blocks placed on the official 26.3
//! server; the chunk packet listed these 190 (docs/provenance/chunk-engine.md).

/// Blocks whose block entity type has the same name.
const SAME_NAME: [&str; 40] = [
    "barrel",
    "beacon",
    "beehive",
    "bell",
    "blast_furnace",
    "brewing_stand",
    "calibrated_sculk_sensor",
    "campfire",
    "chest",
    "chiseled_bookshelf",
    "command_block",
    "comparator",
    "conduit",
    "crafter",
    "creaking_heart",
    "daylight_detector",
    "decorated_pot",
    "dispenser",
    "dropper",
    "enchanting_table",
    "end_gateway",
    "end_portal",
    "ender_chest",
    "furnace",
    "hopper",
    "jigsaw",
    "jukebox",
    "lectern",
    "potent_sulfur",
    "sculk_catalyst",
    "sculk_sensor",
    "sculk_shrieker",
    "shulker_box",
    "smoker",
    "structure_block",
    "test_block",
    "test_instance_block",
    "trapped_chest",
    "trial_spawner",
    "vault",
];

/// Block families by the end of their name; the first that fits counts.
const FAMILIES: [(&str, &str); 10] = [
    ("_hanging_sign", "hanging_sign"),
    ("_sign", "sign"),
    ("_banner", "banner"),
    ("_shulker_box", "shulker_box"),
    ("_shelf", "shelf"),
    ("_command_block", "command_block"),
    ("copper_chest", "chest"),
    ("copper_golem_statue", "copper_golem_statue"),
    ("_skull", "skull"),
    ("_head", "skull"),
];

/// The block entity type of the block `name`, without `minecraft:` in front;
/// none for most blocks.
pub(crate) fn block_entity_type(name: &str) -> Option<&'static str> {
    let name = name.strip_prefix("minecraft:")?;
    if let Some(same) = SAME_NAME.into_iter().find(|same| *same == name) {
        return Some(same);
    }
    match name {
        "bee_nest" => Some("beehive"),
        "soul_campfire" => Some("campfire"),
        "spawner" => Some("mob_spawner"),
        "suspicious_gravel" | "suspicious_sand" => Some("brushable_block"),
        "piston_head" => None,
        _ => FAMILIES
            .into_iter()
            .find_map(|(end, kind)| name.ends_with(end).then_some(kind)),
    }
}
