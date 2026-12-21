//! Unit tests for pure block-placement rules, pinned against values measured
//! on the official Java 26.3 server.
//!
//! Why: builders notice a stair that faces the wrong way at once.

use std::collections::HashMap;

use super::*;
use crate::chunk_adapter::{SUPPORTED_PROTOCOL, SUPPORTED_VERSION};

/// Builds a compact `RegistryTables` covering all Part 1 block families so
/// tests run without operator-local Mojang files.
struct TableBuilder {
    entries: Vec<(String, u32)>,
    next_id: u32,
}

impl TableBuilder {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 0,
        }
    }

    fn add(&mut self, name: &str, default_props: Option<&str>) {
        let id = self.next_id;
        self.next_id += 1;
        if let Some(props) = default_props {
            self.entries.push((format!("{name}[{props}]"), id));
            self.entries.push((name.to_owned(), id));
        } else {
            self.entries.push((name.to_owned(), id));
        }
    }

    fn add_state(&mut self, key: &str) {
        let id = self.next_id;
        self.next_id += 1;
        self.entries.push((key.to_owned(), id));
    }
}

fn test_tables() -> RegistryTables {
    let mut b = TableBuilder::new();

    b.add("minecraft:air", None);
    b.add("minecraft:stone", None);
    b.add("minecraft:grass_block", Some("snowy=false"));
    b.add("minecraft:farmland", Some("moisture=0"));
    b.add("minecraft:short_grass", None);
    b.add("minecraft:fern", None);
    b.add("minecraft:vine", Some("south=true"));
    b.add("minecraft:water", Some("level=0"));
    b.add_state("minecraft:water[level=1]");
    b.add("minecraft:lava", Some("level=0"));
    b.add("minecraft:snow", Some("layers=1"));
    b.add_state("minecraft:snow[layers=2]");

    // Axis blocks
    for axis in ["x", "y", "z"] {
        if axis == "y" {
            b.add("minecraft:oak_log", Some("axis=y"));
            b.add("minecraft:jungle_log", Some("axis=y"));
        } else {
            b.add_state(&format!("minecraft:oak_log[axis={axis}]"));
            b.add_state(&format!("minecraft:jungle_log[axis={axis}]"));
        }
    }

    // Stairs (facing x half x waterlogged)
    let mut stairs_first = true;
    for facing in ["north", "south", "west", "east"] {
        for half in ["bottom", "top"] {
            for wl in ["false", "true"] {
                let p = format!("facing={facing},half={half},shape=straight,waterlogged={wl}");
                if stairs_first {
                    b.add("minecraft:oak_stairs", Some(&p));
                    stairs_first = false;
                } else {
                    b.add_state(&format!("minecraft:oak_stairs[{p}]"));
                }
            }
        }
    }

    // Trapdoor (facing x half x waterlogged)
    let mut trap_first = true;
    for facing in ["north", "south", "west", "east"] {
        for half in ["bottom", "top"] {
            for wl in ["false", "true"] {
                let p = format!(
                    "facing={facing},half={half},open=false,powered=false,waterlogged={wl}"
                );
                if trap_first {
                    b.add("minecraft:oak_trapdoor", Some(&p));
                    trap_first = false;
                } else {
                    b.add_state(&format!("minecraft:oak_trapdoor[{p}]"));
                }
            }
        }
    }

    // Slabs
    for slab in ["minecraft:oak_slab", "minecraft:spruce_slab"] {
        let mut first = true;
        for ty in ["bottom", "top", "double"] {
            for wl in ["false", "true"] {
                let p = format!("type={ty},waterlogged={wl}");
                if first {
                    b.add(slab, Some(&p));
                    first = false;
                } else {
                    b.add_state(&format!("{slab}[{p}]"));
                }
            }
        }
    }

    // Horizontal facing blocks (furnace, chest, anvil, fence_gate, lectern, ladder, cocoa)
    for (block, extra) in [
        ("minecraft:furnace", ",lit=false"),
        ("minecraft:chest", ",type=single,waterlogged=false"),
        ("minecraft:anvil", ""),
        (
            "minecraft:oak_fence_gate",
            ",in_wall=false,open=false,powered=false",
        ),
        ("minecraft:lectern", ",has_book=false,powered=false"),
        ("minecraft:ladder", ",waterlogged=false"),
        ("minecraft:cocoa", ",age=0"),
    ] {
        for (i, facing) in ["north", "south", "west", "east"].into_iter().enumerate() {
            let p = format!("facing={facing}{extra}");
            if i == 0 {
                b.add(block, Some(&p));
            } else {
                b.add_state(&format!("{block}[{p}]"));
            }
        }
    }

    // 6-way facing blocks (piston, observer, dispenser, shulker_box, end_rod)
    for (block, extra) in [
        ("minecraft:piston", ",extended=false"),
        ("minecraft:observer", ",powered=false"),
        ("minecraft:dispenser", ",triggered=false"),
        ("minecraft:shulker_box", ""),
        ("minecraft:end_rod", ""),
    ] {
        for (i, facing) in ["north", "south", "west", "east", "up", "down"]
            .into_iter()
            .enumerate()
        {
            let p = format!("facing={facing}{extra}");
            if i == 0 {
                b.add(block, Some(&p));
            } else {
                b.add_state(&format!("{block}[{p}]"));
            }
        }
    }

    // 5-way hopper
    for (i, facing) in ["down", "north", "south", "west", "east"]
        .into_iter()
        .enumerate()
    {
        let p = format!("enabled=true,facing={facing}");
        if i == 0 {
            b.add("minecraft:hopper", Some(&p));
        } else {
            b.add_state(&format!("minecraft:hopper[{p}]"));
        }
    }

    // Face-attached blocks (oak_button, lever, grindstone)
    for (block, extra) in [
        ("minecraft:oak_button", ",powered=false"),
        ("minecraft:lever", ",powered=false"),
        ("minecraft:grindstone", ""),
    ] {
        let mut first = true;
        for face in ["floor", "wall", "ceiling"] {
            for facing in ["north", "south", "west", "east"] {
                let p = format!("face={face},facing={facing}{extra}");
                if first {
                    b.add(block, Some(&p));
                    first = false;
                } else {
                    b.add_state(&format!("{block}[{p}]"));
                }
            }
        }
    }

    // Rotation blocks + wall variants (oak_sign, white_banner, skeleton_skull, torch)
    for rot in 0..16 {
        for wl in ["false", "true"] {
            let p = format!("rotation={rot},waterlogged={wl}");
            if rot == 0 && wl == "false" {
                b.add("minecraft:oak_sign", Some(&p));
            } else {
                b.add_state(&format!("minecraft:oak_sign[{p}]"));
            }
        }
        let pb = format!("rotation={rot}");
        let ps = format!("powered=false,rotation={rot}");
        if rot == 0 {
            b.add("minecraft:white_banner", Some(&pb));
            b.add("minecraft:skeleton_skull", Some(&ps));
        } else {
            b.add_state(&format!("minecraft:white_banner[{pb}]"));
            b.add_state(&format!("minecraft:skeleton_skull[{ps}]"));
        }
    }
    b.add("minecraft:torch", None);
    for (block, extra) in [
        ("minecraft:wall_torch", ""),
        ("minecraft:oak_wall_sign", ",waterlogged=false"),
        ("minecraft:white_wall_banner", ""),
        ("minecraft:skeleton_wall_skull", ",powered=false"),
    ] {
        for (i, facing) in ["north", "south", "west", "east"].into_iter().enumerate() {
            let p = format!("facing={facing}{extra}");
            if i == 0 {
                b.add(block, Some(&p));
            } else {
                b.add_state(&format!("{block}[{p}]"));
            }
        }
    }

    // Other-name items
    b.add(
        "minecraft:redstone_wire",
        Some("east=none,north=none,power=0,south=none,west=none"),
    );
    b.add_state("minecraft:redstone_wire[east=side,north=side,power=0,south=side,west=side]");
    b.add(
        "minecraft:tripwire",
        Some("attached=false,disarmed=false,east=false,north=false,powered=false,south=false,west=false"),
    );
    b.add("minecraft:wheat", Some("age=0"));
    b.add("minecraft:carrots", Some("age=0"));

    RegistryTables::new(
        SUPPORTED_VERSION,
        SUPPORTED_PROTOCOL,
        b.next_id + 1,
        1,
        b.entries,
        [("minecraft:plains".to_owned(), 0)],
    )
    .expect("test tables")
}

/// Builds a `BlockTags` containing the tags exercised by Part 1 tests.
fn test_tags() -> BlockTags {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "rustmc-placement-tags-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let tag_dir = dir.join("data/minecraft/tags/block");
    std::fs::create_dir_all(&tag_dir).expect("tag dir");
    for (name, values) in [
        (
            "replaceable",
            r#"{"values":["minecraft:air","minecraft:water","minecraft:lava","minecraft:short_grass","minecraft:fern","minecraft:snow","minecraft:vine"]}"#,
        ),
        ("stairs", r#"{"values":["minecraft:oak_stairs"]}"#),
        (
            "slabs",
            r#"{"values":["minecraft:oak_slab","minecraft:spruce_slab"]}"#,
        ),
        ("trapdoors", r#"{"values":["minecraft:oak_trapdoor"]}"#),
        ("fence_gates", r#"{"values":["minecraft:oak_fence_gate"]}"#),
        ("anvil", r#"{"values":["minecraft:anvil"]}"#),
        ("shulker_boxes", r#"{"values":["minecraft:shulker_box"]}"#),
        ("jungle_logs", r#"{"values":["minecraft:jungle_log"]}"#),
    ] {
        std::fs::write(tag_dir.join(format!("{name}.json")), values).expect("write tag");
    }
    let tags = BlockTags::load(&dir).expect("load tags");
    let _ = std::fs::remove_dir_all(&dir);
    tags
}

fn world_with(tables: &RegistryTables, blocks: &[(BlockPos, &str)]) -> HashMap<BlockPos, u32> {
    blocks
        .iter()
        .map(|&(pos, key)| (pos, tables.state(key).expect(key).id))
        .collect()
}

fn place_name<'a>(
    req: PlacementRequest<'_>,
    tables: &'a RegistryTables,
    tags: &BlockTags,
    world: &HashMap<BlockPos, u32>,
) -> Option<Vec<(BlockPos, &'a str)>> {
    let air = tables.air_state();
    let edits = plan(&req, tables, tags, |pos| {
        Some(world.get(&pos).copied().unwrap_or(air))
    })?;
    Some(
        edits
            .into_iter()
            .map(|(pos, id)| (pos, tables.state_name(id).expect("state name")))
            .collect(),
    )
}

#[test]
fn axis_blocks_follow_the_clicked_face() {
    let tables = test_tables();
    let tags = test_tags();
    let world = world_with(&tables, &[((0, 0, 0), "minecraft:stone")]);
    for (face, expected_pos, expected_axis) in [
        (Face::Down, (0, -1, 0), "y"),
        (Face::Up, (0, 1, 0), "y"),
        (Face::North, (0, 0, -1), "z"),
        (Face::South, (0, 0, 1), "z"),
        (Face::West, (-1, 0, 0), "x"),
        (Face::East, (1, 0, 0), "x"),
    ] {
        let req = PlacementRequest {
            item: "minecraft:oak_log",
            clicked_pos: (0, 0, 0),
            face,
            cursor: [0.5, 0.5, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
        };
        let expected = format!("minecraft:oak_log[axis={expected_axis}]");
        assert_eq!(
            place_name(req, &tables, &tags, &world),
            Some(vec![(expected_pos, expected.as_str())])
        );
    }
}

#[test]
fn yaw_and_3d_facing_groups_match_official_measurements() {
    let tables = test_tables();
    let tags = test_tags();
    let world = world_with(&tables, &[((0, 0, 0), "minecraft:stone")]);

    let place = |item, face, yaw, pitch, cy| {
        place_name(
            PlacementRequest {
                item,
                clicked_pos: (0, 0, 0),
                face,
                cursor: [0.5, cy, 0.5],
                yaw,
                pitch,
                sneaking: false,
            },
            &tables,
            &tags,
            &world,
        )
        .expect("placed")[0]
            .1
    };

    // Yaw boundaries (measured on official 26.3 server)
    assert_eq!(
        place("minecraft:oak_stairs", Face::Up, -45.0, 0.0, 0.25),
        "minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"
    );
    assert_eq!(
        place("minecraft:oak_stairs", Face::Up, 45.0, 0.0, 0.25),
        "minecraft:oak_stairs[facing=west,half=bottom,shape=straight,waterlogged=false]"
    );
    assert_eq!(
        place("minecraft:oak_stairs", Face::Up, 135.0, 0.0, 0.25),
        "minecraft:oak_stairs[facing=north,half=bottom,shape=straight,waterlogged=false]"
    );
    assert_eq!(
        place("minecraft:oak_stairs", Face::Up, -135.0, 0.0, 0.25),
        "minecraft:oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]"
    );

    // Toward player vs away vs clockwise (anvil)
    assert_eq!(
        place("minecraft:furnace", Face::Up, 0.0, 0.0, 0.25),
        "minecraft:furnace[facing=north,lit=false]"
    );
    assert_eq!(
        place("minecraft:chest", Face::Up, 90.0, 0.0, 0.25),
        "minecraft:chest[facing=east,type=single,waterlogged=false]"
    );
    assert_eq!(
        place("minecraft:lectern", Face::Up, 0.0, 0.0, 0.25),
        "minecraft:lectern[facing=north,has_book=false,powered=false]"
    );
    assert_eq!(
        place("minecraft:oak_fence_gate", Face::Up, 0.0, 0.0, 0.25),
        "minecraft:oak_fence_gate[facing=south,in_wall=false,open=false,powered=false]"
    );
    assert_eq!(
        place("minecraft:anvil", Face::Up, 0.0, 0.0, 0.25),
        "minecraft:anvil[facing=west]"
    );
    assert_eq!(
        place("minecraft:anvil", Face::Up, 90.0, 0.0, 0.25),
        "minecraft:anvil[facing=north]"
    );

    // 6-way: piston (toward), observer (away), shulker_box & end_rod (clicked face)
    assert_eq!(
        place("minecraft:piston", Face::Up, 0.0, 0.0, 0.25),
        "minecraft:piston[extended=false,facing=north]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, 0.0, -60.0, 0.25),
        "minecraft:piston[extended=false,facing=down]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, 0.0, 60.0, 0.25),
        "minecraft:piston[extended=false,facing=up]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, 45.0, 44.0, 0.25),
        "minecraft:piston[extended=false,facing=up]"
    );
    // Exact 45-degree diagonal ties measured on the official 26.3 server.
    assert_eq!(
        place("minecraft:piston", Face::Up, 45.0, 0.0, 0.25),
        "minecraft:piston[extended=false,facing=east]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, -45.0, 0.0, 0.25),
        "minecraft:piston[extended=false,facing=north]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, 135.0, 0.0, 0.25),
        "minecraft:piston[extended=false,facing=south]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, -135.0, 0.0, 0.25),
        "minecraft:piston[extended=false,facing=south]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, 0.0, 45.0, 0.25),
        "minecraft:piston[extended=false,facing=north]"
    );
    assert_eq!(
        place("minecraft:piston", Face::Up, 0.0, -45.0, 0.25),
        "minecraft:piston[extended=false,facing=down]"
    );
    assert_eq!(
        place("minecraft:observer", Face::Up, 0.0, -60.0, 0.25),
        "minecraft:observer[facing=up,powered=false]"
    );
    assert_eq!(
        place("minecraft:shulker_box", Face::North, 0.0, 0.0, 0.25),
        "minecraft:shulker_box[facing=north]"
    );
    assert_eq!(
        place("minecraft:end_rod", Face::Down, 0.0, 0.0, 0.25),
        "minecraft:end_rod[facing=down]"
    );

    // 5-way hopper
    assert_eq!(
        place("minecraft:hopper", Face::Up, 0.0, 0.0, 0.25),
        "minecraft:hopper[enabled=true,facing=down]"
    );
    assert_eq!(
        place("minecraft:hopper", Face::North, 0.0, 0.0, 0.25),
        "minecraft:hopper[enabled=true,facing=south]"
    );
}

#[test]
fn stairs_and_trapdoor_half_and_facing_follow_face_and_cursor_height() {
    let tables = test_tables();
    let tags = test_tags();
    let world = world_with(&tables, &[((0, 0, 0), "minecraft:stone")]);

    let req = |item, face, cy| PlacementRequest {
        item,
        clicked_pos: (0, 0, 0),
        face,
        cursor: [0.5, cy, 0.5],
        yaw: 0.0,
        pitch: 0.0,
        sneaking: false,
    };

    // Side face cursor_y == 0.5 is bottom; > 0.5 is top.
    assert_eq!(
        place_name(
            req("minecraft:oak_stairs", Face::North, 0.5),
            &tables,
            &tags,
            &world
        )
        .unwrap()[0]
            .1,
        "minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"
    );
    assert_eq!(
        place_name(
            req("minecraft:oak_stairs", Face::North, 0.75),
            &tables,
            &tags,
            &world
        )
        .unwrap()[0]
            .1,
        "minecraft:oak_stairs[facing=south,half=top,shape=straight,waterlogged=false]"
    );
    assert_eq!(
        place_name(
            req("minecraft:oak_stairs", Face::Down, 0.25),
            &tables,
            &tags,
            &world
        )
        .unwrap()[0]
            .1,
        "minecraft:oak_stairs[facing=south,half=top,shape=straight,waterlogged=false]"
    );

    // Trapdoor on side face faces the clicked face, not the player.
    assert_eq!(
        place_name(
            req("minecraft:oak_trapdoor", Face::East, 0.75),
            &tables,
            &tags,
            &world
        )
        .unwrap()[0]
            .1,
        "minecraft:oak_trapdoor[facing=east,half=top,open=false,powered=false,waterlogged=false]"
    );
    assert_eq!(
        place_name(
            req("minecraft:oak_trapdoor", Face::Up, 0.75),
            &tables,
            &tags,
            &world
        )
        .unwrap()[0]
            .1,
        "minecraft:oak_trapdoor[facing=north,half=bottom,open=false,powered=false,waterlogged=false]"
    );
}

#[test]
fn slabs_place_and_merge_into_double_slabs() {
    let tables = test_tables();
    let tags = test_tags();

    // Clicking top of bottom slab merges into double and clears waterlogged.
    let world = world_with(
        &tables,
        &[(
            (0, 0, 0),
            "minecraft:oak_slab[type=bottom,waterlogged=true]",
        )],
    );
    let req = PlacementRequest {
        item: "minecraft:oak_slab",
        clicked_pos: (0, 0, 0),
        face: Face::Up,
        cursor: [0.5, 0.5, 0.5],
        yaw: 0.0,
        pitch: 0.0,
        sneaking: false,
    };
    assert_eq!(
        place_name(req, &tables, &tags, &world),
        Some(vec![(
            (0, 0, 0),
            "minecraft:oak_slab[type=double,waterlogged=false]"
        )])
    );

    // Clicking side of bottom slab with cursor_y = 0.5 does NOT merge: places adjacent.
    let req_side_mid = PlacementRequest {
        face: Face::North,
        cursor: [0.5, 0.5, 0.5],
        ..req
    };
    assert_eq!(
        place_name(req_side_mid, &tables, &tags, &world),
        Some(vec![(
            (0, 0, -1),
            "minecraft:oak_slab[type=bottom,waterlogged=false]"
        )])
    );

    // Clicking side of top slab with cursor_y = 0.5 DOES merge.
    let world_top = world_with(
        &tables,
        &[((0, 0, 0), "minecraft:oak_slab[type=top,waterlogged=false]")],
    );
    assert_eq!(
        place_name(req_side_mid, &tables, &tags, &world_top),
        Some(vec![(
            (0, 0, 0),
            "minecraft:oak_slab[type=double,waterlogged=false]"
        )])
    );

    // Clicking neighbour stone into an existing bottom slab merges it into double.
    let world_adj = world_with(
        &tables,
        &[
            ((0, 0, 0), "minecraft:stone"),
            (
                (0, 0, -1),
                "minecraft:oak_slab[type=bottom,waterlogged=false]",
            ),
        ],
    );
    assert_eq!(
        place_name(
            PlacementRequest {
                face: Face::North,
                cursor: [0.5, 0.25, 0.5],
                ..req
            },
            &tables,
            &tags,
            &world_adj
        ),
        Some(vec![(
            (0, 0, -1),
            "minecraft:oak_slab[type=double,waterlogged=false]"
        )])
    );
}

#[test]
fn face_attached_rotation_wall_variants_waterlogging_and_replaceable_work() {
    let tables = test_tables();
    let tags = test_tags();
    let world = world_with(
        &tables,
        &[
            ((0, 0, 0), "minecraft:stone"),
            ((0, 1, 0), "minecraft:water[level=0]"),
            ((0, 1, 1), "minecraft:water[level=1]"),
            ((0, 0, 1), "minecraft:stone"),
            ((1, 0, 0), "minecraft:short_grass"),
            ((2, 0, 0), "minecraft:snow[layers=1]"),
            ((3, 0, 0), "minecraft:snow[layers=2]"),
            ((0, 0, 2), "minecraft:farmland[moisture=0]"),
            ((0, 0, 4), "minecraft:jungle_log[axis=y]"),
        ],
    );

    let req = |item, pos, face, yaw| PlacementRequest {
        item,
        clicked_pos: pos,
        face,
        cursor: [0.5, 0.25, 0.5],
        yaw,
        pitch: 0.0,
        sneaking: false,
    };

    // Button / lever / grindstone face & facing
    assert_eq!(
        place_name(
            req("minecraft:oak_button", (0, 0, 0), Face::Down, 90.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, -1, 0),
            "minecraft:oak_button[face=ceiling,facing=west,powered=false]"
        )])
    );
    assert_eq!(
        place_name(
            req("minecraft:grindstone", (0, 0, 0), Face::North, 90.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, 0, -1),
            "minecraft:grindstone[face=wall,facing=north]"
        )])
    );

    // Waterlogging: source waterlogs, flowing does not.
    assert_eq!(
        place_name(
            req("minecraft:oak_stairs", (0, 0, 0), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, 1, 0),
            "minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=true]"
        )])
    );
    assert_eq!(
        place_name(
            req("minecraft:oak_stairs", (0, 0, 1), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, 1, 1),
            "minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"
        )])
    );

    // 16-way rotation: signs/banners vs skulls, plus wall variants.
    assert_eq!(
        place_name(
            req("minecraft:oak_sign", (0, 0, 1), Face::Up, 22.5),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, 1, 1),
            "minecraft:oak_sign[rotation=9,waterlogged=false]"
        )])
    );
    assert_eq!(
        place_name(
            req("minecraft:skeleton_skull", (0, 0, 1), Face::Up, 22.5),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, 1, 1),
            "minecraft:skeleton_skull[powered=false,rotation=1]"
        )])
    );
    assert_eq!(
        place_name(
            req("minecraft:torch", (0, 0, 0), Face::North, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![((0, 0, -1), "minecraft:wall_torch[facing=north]")])
    );
    assert_eq!(
        place_name(
            req("minecraft:torch", (0, 0, 0), Face::Down, 0.0),
            &tables,
            &tags,
            &world
        ),
        None
    );

    // Replaceable: short_grass and snow[layers=1] replace in place; snow[layers=2] places adjacent.
    assert_eq!(
        place_name(
            req("minecraft:stone", (1, 0, 0), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![((1, 0, 0), "minecraft:stone")])
    );
    assert_eq!(
        place_name(
            req("minecraft:stone", (2, 0, 0), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![((2, 0, 0), "minecraft:stone")])
    );
    assert_eq!(
        place_name(
            req("minecraft:stone", (3, 0, 0), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![((3, 1, 0), "minecraft:stone")])
    );

    // Other-name items: redstone, string, wheat_seeds (and wheat refused), cocoa_beans
    assert_eq!(
        place_name(
            req("minecraft:redstone", (0, 0, 1), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, 1, 1),
            "minecraft:redstone_wire[east=side,north=side,power=0,south=side,west=side]"
        )])
    );
    assert_eq!(
        place_name(
            req("minecraft:string", (0, 0, 1), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![(
            (0, 1, 1),
            "minecraft:tripwire[attached=false,disarmed=false,east=false,north=false,powered=false,south=false,west=false]"
        )])
    );
    assert_eq!(
        place_name(
            req("minecraft:wheat_seeds", (0, 0, 2), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![((0, 1, 2), "minecraft:wheat[age=0]")])
    );
    assert_eq!(
        place_name(
            req("minecraft:wheat", (0, 0, 2), Face::Up, 0.0),
            &tables,
            &tags,
            &world
        ),
        None
    );
    assert_eq!(
        place_name(
            req("minecraft:cocoa_beans", (0, 0, 4), Face::North, 0.0),
            &tables,
            &tags,
            &world
        ),
        Some(vec![((0, 0, 3), "minecraft:cocoa[age=0,facing=south]")])
    );
}
