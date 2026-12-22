//! Unit tests for the block table.
//!
//! Why: all of generation works with the numbers this table gives.

use super::*;

fn table() -> BlockTable {
    let report = serde_json::json!({
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:oak_log": {
            "properties": {"axis": ["x", "y", "z"]},
            "states": [
                {"id": 2, "properties": {"axis": "x"}},
                {"id": 3, "default": true, "properties": {"axis": "y"}},
                {"id": 4, "properties": {"axis": "z"}}
            ]
        },
        "minecraft:test_fence": {
            "properties": {"north": ["true", "false"], "waterlogged": ["true", "false"]},
            "states": [
                {"id": 5, "properties": {"north": "true", "waterlogged": "true"}},
                {"id": 6, "properties": {"north": "true", "waterlogged": "false"}},
                {"id": 7, "properties": {"north": "false", "waterlogged": "true"}},
                {"id": 8, "default": true, "properties": {"north": "false", "waterlogged": "false"}}
            ]
        }
    });
    BlockTable::from_report(&report, BlockTags::default()).expect("table")
}

#[test]
fn properties_are_read_changed_and_rendered() {
    let table = table();
    assert_eq!(table.default_state("minecraft:oak_log"), Some(3));
    assert_eq!(table.property(4, "axis"), Some("z"));
    assert_eq!(table.with(3, "axis", "x"), 2);
    assert_eq!(
        table.with(3, "axis", "w"),
        3,
        "unknown values change nothing"
    );
    assert_eq!(table.with(8, "waterlogged", "true"), 7);
    assert_eq!(table.with(7, "north", "true"), 5);
    assert_eq!(
        table.key(6),
        "minecraft:test_fence[north=true,waterlogged=false]"
    );
    for state in 0..table.len() as State {
        assert_eq!(table.parse(&Value::String(table.key(state))), Ok(state));
    }
}

#[test]
fn objects_and_bare_names_parse_with_defaults() {
    let table = table();
    let object = serde_json::json!({"id": "minecraft:oak_log", "properties": {"axis": "z"}});
    assert_eq!(table.parse(&object), Ok(4));
    assert_eq!(table.parse(&Value::String("stone".to_owned())), Ok(1));
    assert!(
        table
            .parse(&Value::String("minecraft:nope".to_owned()))
            .is_err()
    );
}

#[test]
fn light_and_motion_classes_follow_the_block() {
    let table = table();
    assert!(table.is_air(0) && !table.is_opaque(0));
    assert!(table.is_opaque(1));
    assert_eq!((table.opacity(0), table.opacity(1)), (0, 15));
    assert!(table.has_water(5) && !table.has_water(6), "waterlogged");
    assert!(!table.is_opaque(6), "fences let light through");
}

#[test]
fn block_entities_go_by_the_block_and_not_by_a_similar_name() {
    for (block, kind) in [
        ("chest", Some("chest")),
        ("waxed_oxidized_copper_chest", Some("chest")),
        ("trapped_chest", Some("trapped_chest")),
        ("oak_wall_sign", Some("sign")),
        ("oak_wall_hanging_sign", Some("hanging_sign")),
        ("white_wall_banner", Some("banner")),
        ("player_wall_head", Some("skull")),
        ("wither_skeleton_wall_skull", Some("skull")),
        ("spawner", Some("mob_spawner")),
        ("oak_shelf", Some("shelf")),
        ("bookshelf", None),
        ("piston_head", None),
        ("piston", None),
        ("red_bed", None),
        ("stone", None),
    ] {
        let name = format!("minecraft:{block}");
        assert_eq!(super::entities::block_entity_type(&name), kind, "{block}");
    }
}
