//! Unit tests for Part 2 two-part blocks: doors, beds, tall plants, partner
//! removal on break, and single-drop loot selection.
//!
//! Why: half a door left behind, or two doors dropped, are easy mistakes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::chunk_adapter::{SUPPORTED_PROTOCOL, SUPPORTED_VERSION};

fn tables_two_part() -> RegistryTables {
    let mut entries = Vec::new();
    let mut next_id = 0u32;
    let mut add = |key: &str, default_for: Option<&str>| {
        let id = next_id;
        next_id += 1;
        entries.push((key.to_owned(), id));
        if let Some(base) = default_for {
            entries.push((base.to_owned(), id));
        }
    };
    add("minecraft:air", None);
    add("minecraft:stone", None);
    add(
        "minecraft:grass_block[snowy=false]",
        Some("minecraft:grass_block"),
    );
    add("minecraft:short_grass", None);
    for door in ["minecraft:oak_door", "minecraft:spruce_door"] {
        let mut first = true;
        for facing in ["north", "south", "west", "east"] {
            for half in ["lower", "upper"] {
                for hinge in ["left", "right"] {
                    add(
                        &format!(
                            "{door}[facing={facing},half={half},hinge={hinge},open=false,powered=false]"
                        ),
                        first.then_some(door),
                    );
                    first = false;
                }
            }
        }
    }
    let mut first_bed = true;
    for facing in ["north", "south", "west", "east"] {
        for part in ["foot", "head"] {
            add(
                &format!("minecraft:red_bed[facing={facing},occupied=false,part={part}]"),
                first_bed.then_some("minecraft:red_bed"),
            );
            first_bed = false;
        }
    }
    for plant in ["minecraft:sunflower", "minecraft:tall_grass"] {
        add(&format!("{plant}[half=lower]"), Some(plant));
        add(&format!("{plant}[half=upper]"), None);
    }

    RegistryTables::new(
        SUPPORTED_VERSION,
        SUPPORTED_PROTOCOL,
        next_id + 1,
        1,
        entries,
        [("minecraft:plains".to_owned(), 0)],
    )
    .expect("two-part tables")
}

fn tags_two_part() -> BlockTags {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "rustmc-placement-p2-tags-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let tag_dir = dir.join("data/minecraft/tags/block");
    std::fs::create_dir_all(&tag_dir).expect("tag dir");
    for (name, body) in [
        ("causes_suffocation", r#"{"values":["minecraft:stone"]}"#),
        (
            "replaceable",
            r#"{"values":["minecraft:air","minecraft:short_grass","minecraft:tall_grass"]}"#,
        ),
        (
            "doors",
            r#"{"values":["minecraft:oak_door","minecraft:spruce_door"]}"#,
        ),
        ("beds", r#"{"values":["minecraft:red_bed"]}"#),
        ("dirt", r#"{"values":["minecraft:grass_block"]}"#),
    ] {
        std::fs::write(tag_dir.join(format!("{name}.json")), body).expect("write tag");
    }
    let tags = BlockTags::load(&dir).expect("load tags");
    let _ = std::fs::remove_dir_all(&dir);
    tags
}

fn world(tables: &RegistryTables, blocks: &[(BlockPos, &str)]) -> HashMap<BlockPos, u32> {
    blocks
        .iter()
        .map(|&(pos, key)| (pos, tables.state(key).expect(key).id))
        .collect()
}

fn run_plan<'a>(
    req: PlacementRequest<'_>,
    tables: &'a RegistryTables,
    tags: &BlockTags,
    w: &HashMap<BlockPos, u32>,
) -> Option<Vec<(BlockPos, &'a str)>> {
    let air = tables.air_state();
    let edits = plan(&req, tables, tags, |p| {
        Some(w.get(&p).copied().unwrap_or(air))
    })?;
    Some(
        edits
            .into_iter()
            .map(|(p, id)| (p, tables.state_name(id).expect("state name")))
            .collect(),
    )
}

#[test]
fn door_places_both_halves_computes_hinge_and_obeys_double_door_rule() {
    let tables = tables_two_part();
    let tags = tags_two_part();
    let base = world(&tables, &[((0, 0, 0), "minecraft:stone")]);

    // Cursor side decides hinge when neighbours tie (all 4 directions).
    for (yaw, cx, cz, expected_facing, expected_hinge) in [
        (0.0, 0.25, 0.5, "south", "right"),
        (0.0, 0.75, 0.5, "south", "left"),
        (90.0, 0.5, 0.25, "west", "right"),
        (90.0, 0.5, 0.75, "west", "left"),
        (180.0, 0.75, 0.5, "north", "right"),
        (180.0, 0.25, 0.5, "north", "left"),
        (-90.0, 0.5, 0.75, "east", "right"),
        (-90.0, 0.5, 0.25, "east", "left"),
    ] {
        let req = PlacementRequest {
            item: "minecraft:oak_door",
            clicked_pos: (0, 0, 0),
            face: Face::Up,
            cursor: [cx, 1.0, cz],
            yaw,
            pitch: 0.0,
            sneaking: false,
        };
        let lo = format!(
            "minecraft:oak_door[facing={expected_facing},half=lower,hinge={expected_hinge},open=false,powered=false]"
        );
        let hi = format!(
            "minecraft:oak_door[facing={expected_facing},half=upper,hinge={expected_hinge},open=false,powered=false]"
        );
        assert_eq!(
            run_plan(req, &tables, &tags, &base),
            Some(vec![((0, 1, 0), lo.as_str()), ((0, 2, 0), hi.as_str())])
        );
    }

    // Solid block on left (+x for south) pulls hinge to left despite cursor=0.25.
    let with_left_wall = world(
        &tables,
        &[
            ((0, 0, 0), "minecraft:stone"),
            ((1, 1, 0), "minecraft:stone"),
        ],
    );
    let req_south = PlacementRequest {
        item: "minecraft:oak_door",
        clicked_pos: (0, 0, 0),
        face: Face::Up,
        cursor: [0.25, 1.0, 0.5],
        yaw: 0.0,
        pitch: 0.0,
        sneaking: false,
    };
    assert_eq!(
        run_plan(req_south, &tables, &tags, &with_left_wall).unwrap()[0].1,
        "minecraft:oak_door[facing=south,half=lower,hinge=left,open=false,powered=false]"
    );

    // A click on the side of a block beside the door counts from the door's
    // own cell, so the hinge goes to that block.
    for (beside, face, z, hinge) in [
        (-1, Face::South, 1.0, "right"),
        (1, Face::North, 0.0, "left"),
    ] {
        let grass = "minecraft:grass_block[snowy=false]";
        let around = world(
            &tables,
            &[((0, 0, 0), "minecraft:stone"), ((0, 1, beside), grass)],
        );
        let click = PlacementRequest {
            item: "minecraft:oak_door",
            clicked_pos: (0, 1, beside),
            face,
            cursor: [0.5, 0.5, z],
            yaw: 90.0,
            pitch: 0.0,
            sneaking: false,
        };
        let door = format!(
            "minecraft:oak_door[facing=west,half=lower,hinge={hinge},open=false,powered=false]"
        );
        let edits = run_plan(click, &tables, &tags, &around);
        assert_eq!(edits.expect("a door")[0], ((0, 1, 0), door.as_str()));
    }

    // Adjacent lower door on left (+x for south) forces hinge=right (double door).
    let with_left_door = world(
        &tables,
        &[
            ((0, 0, 0), "minecraft:stone"),
            (
                (1, 1, 0),
                "minecraft:spruce_door[facing=north,half=lower,hinge=left,open=false,powered=false]",
            ),
        ],
    );
    assert_eq!(
        run_plan(
            PlacementRequest {
                cursor: [0.75, 1.0, 0.5],
                ..req_south
            },
            &tables,
            &tags,
            &with_left_door
        )
        .unwrap()[0]
            .1,
        "minecraft:oak_door[facing=south,half=lower,hinge=right,open=false,powered=false]"
    );

    // Blocked upper half refuses placement completely.
    let blocked = world(
        &tables,
        &[
            ((0, 0, 0), "minecraft:stone"),
            ((0, 2, 0), "minecraft:stone"),
        ],
    );
    assert_eq!(run_plan(req_south, &tables, &tags, &blocked), None);
}

#[test]
fn beds_and_tall_plants_require_room_and_break_both_halves_with_single_loot_source() {
    let tables = tables_two_part();
    let tags = tags_two_part();
    let base = world(&tables, &[((0, 0, 0), "minecraft:grass_block")]);

    // Bed places foot at target and head in facing direction.
    let req_bed = PlacementRequest {
        item: "minecraft:red_bed",
        clicked_pos: (0, 0, 0),
        face: Face::Up,
        cursor: [0.5, 1.0, 0.5],
        yaw: 90.0, // west -> head at (-1, 1, 0)
        pitch: 0.0,
        sneaking: false,
    };
    assert_eq!(
        run_plan(req_bed, &tables, &tags, &base),
        Some(vec![
            (
                (0, 1, 0),
                "minecraft:red_bed[facing=west,occupied=false,part=foot]"
            ),
            (
                (-1, 1, 0),
                "minecraft:red_bed[facing=west,occupied=false,part=head]"
            ),
        ])
    );

    // Blocked head refuses bed placement.
    let bed_blocked = world(
        &tables,
        &[
            ((0, 0, 0), "minecraft:grass_block"),
            ((-1, 1, 0), "minecraft:stone"),
        ],
    );
    assert_eq!(run_plan(req_bed, &tables, &tags, &bed_blocked), None);

    // Sunflower places lower and upper on grass; refused when upper is blocked.
    let req_flower = PlacementRequest {
        item: "minecraft:sunflower",
        ..req_bed
    };
    assert_eq!(
        run_plan(req_flower, &tables, &tags, &base),
        Some(vec![
            ((0, 1, 0), "minecraft:sunflower[half=lower]"),
            ((0, 2, 0), "minecraft:sunflower[half=upper]"),
        ])
    );
    let flower_blocked = world(
        &tables,
        &[
            ((0, 0, 0), "minecraft:grass_block"),
            ((0, 2, 0), "minecraft:stone"),
        ],
    );
    assert_eq!(run_plan(req_flower, &tables, &tags, &flower_blocked), None);

    // Breaking either half of a bed finds the partner and selects the head for loot.
    let placed_bed = world(
        &tables,
        &[
            (
                (0, 1, 0),
                "minecraft:red_bed[facing=west,occupied=false,part=foot]",
            ),
            (
                (-1, 1, 0),
                "minecraft:red_bed[facing=west,occupied=false,part=head]",
            ),
        ],
    );
    let foot_id = placed_bed[&(0, 1, 0)];
    let head_id = placed_bed[&(-1, 1, 0)];
    let partner_of_foot =
        break_partner((0, 1, 0), foot_id, &tables, |p| placed_bed.get(&p).copied());
    assert_eq!(partner_of_foot, Some(((-1, 1, 0), head_id)));
    assert_eq!(
        loot_source((0, 1, 0), foot_id, partner_of_foot, &tables),
        ((-1, 1, 0), head_id)
    );
    let partner_of_head = break_partner((-1, 1, 0), head_id, &tables, |p| {
        placed_bed.get(&p).copied()
    });
    assert_eq!(partner_of_head, Some(((0, 1, 0), foot_id)));
    assert_eq!(
        loot_source((-1, 1, 0), head_id, partner_of_head, &tables),
        ((-1, 1, 0), head_id)
    );

    // Replacing lower half of tall_grass also clears its upper half to air.
    let with_tall_grass = world(
        &tables,
        &[
            ((0, 0, 0), "minecraft:grass_block"),
            ((0, 1, 0), "minecraft:tall_grass[half=lower]"),
            ((0, 2, 0), "minecraft:tall_grass[half=upper]"),
        ],
    );
    let req_stone = PlacementRequest {
        item: "minecraft:stone",
        clicked_pos: (0, 1, 0),
        face: Face::Up,
        cursor: [0.5, 0.5, 0.5],
        yaw: 0.0,
        pitch: 0.0,
        sneaking: false,
    };
    assert_eq!(
        run_plan(req_stone, &tables, &tags, &with_tall_grass),
        Some(vec![
            ((0, 1, 0), "minecraft:stone"),
            ((0, 2, 0), "minecraft:air"),
        ])
    );
}
