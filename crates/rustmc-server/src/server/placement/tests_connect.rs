//! Unit tests for neighbour-connection rules: fences, walls, glass panes,
//! iron/copper bars, fence gates (`in_wall`) and stair corners.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::chunk_adapter::{SUPPORTED_PROTOCOL, SUPPORTED_VERSION};

fn tables_connect() -> RegistryTables {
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
    add("minecraft:melon", None);
    add("minecraft:soul_sand", None);
    add("minecraft:composter[level=0]", Some("minecraft:composter"));
    add("minecraft:torch", None);
    add("minecraft:white_carpet", None);
    add(
        "minecraft:oak_leaves[distance=7,persistent=false,waterlogged=false]",
        Some("minecraft:oak_leaves"),
    );
    add(
        "minecraft:oak_leaves[distance=7,persistent=true,waterlogged=false]",
        None,
    );

    for fence in [
        "minecraft:oak_fence",
        "minecraft:spruce_fence",
        "minecraft:nether_brick_fence",
        "minecraft:glass_pane",
        "minecraft:iron_bars",
        "minecraft:copper_bars",
    ] {
        let mut first = true;
        for e in ["false", "true"] {
            for n in ["false", "true"] {
                for s in ["false", "true"] {
                    for w in ["false", "true"] {
                        add(
                            &format!(
                                "{fence}[east={e},north={n},south={s},waterlogged=false,west={w}]"
                            ),
                            first.then_some(fence),
                        );
                        first = false;
                    }
                }
            }
        }
    }

    let mut first_wall = true;
    for e in ["none", "low", "tall"] {
        for n in ["none", "low", "tall"] {
            for s in ["none", "low", "tall"] {
                for up in ["false", "true"] {
                    for w in ["none", "low", "tall"] {
                        add(
                            &format!(
                                "minecraft:cobblestone_wall[east={e},north={n},south={s},up={up},waterlogged=false,west={w}]"
                            ),
                            first_wall.then_some("minecraft:cobblestone_wall"),
                        );
                        first_wall = false;
                    }
                }
            }
        }
    }

    let mut first_gate = true;
    for facing in ["north", "south", "west", "east"] {
        for in_wall in ["false", "true"] {
            for open in ["false", "true"] {
                add(
                    &format!(
                        "minecraft:oak_fence_gate[facing={facing},in_wall={in_wall},open={open},powered=false]"
                    ),
                    first_gate.then_some("minecraft:oak_fence_gate"),
                );
                first_gate = false;
            }
        }
    }

    let mut first_stair = true;
    for facing in ["north", "south", "west", "east"] {
        for half in ["bottom", "top"] {
            for shape in [
                "straight",
                "inner_left",
                "inner_right",
                "outer_left",
                "outer_right",
            ] {
                add(
                    &format!(
                        "minecraft:oak_stairs[facing={facing},half={half},shape={shape},waterlogged=false]"
                    ),
                    first_stair.then_some("minecraft:oak_stairs"),
                );
                first_stair = false;
            }
        }
    }

    for chest in [
        "minecraft:chest",
        "minecraft:trapped_chest",
        "minecraft:copper_chest",
        "minecraft:exposed_copper_chest",
    ] {
        let mut first = true;
        for facing in ["north", "south", "west", "east"] {
            for ty in ["single", "left", "right"] {
                add(
                    &format!("{chest}[facing={facing},type={ty},waterlogged=false]"),
                    first.then_some(chest),
                );
                first = false;
            }
        }
    }

    let mut first_slab = true;
    for ty in ["bottom", "top", "double"] {
        add(
            &format!("minecraft:oak_slab[type={ty},waterlogged=false]"),
            first_slab.then_some("minecraft:oak_slab"),
        );
        first_slab = false;
    }

    RegistryTables::new(
        SUPPORTED_VERSION,
        SUPPORTED_PROTOCOL,
        next_id + 1,
        1,
        entries,
        [("minecraft:plains".to_owned(), 0)],
    )
    .expect("connect tables")
}

fn tags_connect() -> BlockTags {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "rustmc-placement-connect-tags-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let tag_dir = dir.join("data/minecraft/tags/block");
    std::fs::create_dir_all(&tag_dir).expect("tag dir");
    for (name, body) in [
        (
            "causes_suffocation",
            r#"{"values":["minecraft:stone","minecraft:melon","minecraft:soul_sand","minecraft:composter"]}"#,
        ),
        ("replaceable", r#"{"values":["minecraft:air"]}"#),
        (
            "fences",
            r#"{"values":["minecraft:oak_fence","minecraft:spruce_fence","minecraft:nether_brick_fence"]}"#,
        ),
        (
            "wooden_fences",
            r#"{"values":["minecraft:oak_fence","minecraft:spruce_fence"]}"#,
        ),
        ("fence_gates", r#"{"values":["minecraft:oak_fence_gate"]}"#),
        ("walls", r#"{"values":["minecraft:cobblestone_wall"]}"#),
        ("wall_post_override", r#"{"values":["minecraft:torch"]}"#),
        (
            "bars",
            r#"{"values":["minecraft:iron_bars","minecraft:copper_bars"]}"#,
        ),
        ("stairs", r#"{"values":["minecraft:oak_stairs"]}"#),
        ("slabs", r#"{"values":["minecraft:oak_slab"]}"#),
        ("leaves", r#"{"values":["minecraft:oak_leaves"]}"#),
        ("wool_carpets", r#"{"values":["minecraft:white_carpet"]}"#),
        (
            "copper_chests",
            r#"{"values":["minecraft:copper_chest","minecraft:exposed_copper_chest"]}"#,
        ),
    ] {
        std::fs::write(tag_dir.join(format!("{name}.json")), body).expect("write tag");
    }
    let tags = BlockTags::load(&dir).expect("load tags");
    let _ = std::fs::remove_dir_all(&dir);
    tags
}

fn apply_place(
    w: &mut HashMap<BlockPos, u32>,
    req: PlacementRequest<'_>,
    tables: &RegistryTables,
    tags: &BlockTags,
) {
    let air = tables.air_state();
    let edits = plan(&req, tables, tags, |p| {
        Some(w.get(&p).copied().unwrap_or(air))
    })
    .expect("placement should succeed");
    let mut changed = Vec::new();
    for (pos, state) in edits {
        w.insert(pos, state);
        changed.push(pos);
    }
    let updates = neighbour_updates(&changed, tables, tags, |p| {
        Some(w.get(&p).copied().unwrap_or(air))
    });
    for (pos, state) in updates {
        w.insert(pos, state);
    }
}

fn apply_break(
    w: &mut HashMap<BlockPos, u32>,
    pos: BlockPos,
    tables: &RegistryTables,
    tags: &BlockTags,
) {
    let air = tables.air_state();
    w.insert(pos, air);
    let updates = neighbour_updates(&[pos], tables, tags, |p| {
        Some(w.get(&p).copied().unwrap_or(air))
    });
    for (p, state) in updates {
        w.insert(p, state);
    }
}

fn name_at<'a>(w: &HashMap<BlockPos, u32>, pos: BlockPos, tables: &'a RegistryTables) -> &'a str {
    let id = w.get(&pos).copied().unwrap_or_else(|| tables.air_state());
    tables.state_name(id).expect("state name")
}

#[test]
fn fences_panes_and_bars_connect_by_family_and_sturdy_faces() {
    let tables = tables_connect();
    let tags = tags_connect();
    let mut w = HashMap::new();
    for x in -2..=2 {
        for z in -2..=2 {
            w.insert((x, 63, z), tables.state("minecraft:stone").unwrap().id);
        }
    }

    let place_top = |item, pos: BlockPos, yaw| PlacementRequest {
        item,
        clicked_pos: (pos.0, pos.1 - 1, pos.2),
        face: Face::Up,
        cursor: [0.5, 1.0, 0.5],
        yaw,
        pitch: 0.0,
        sneaking: false,
    };

    // Wooden fence connects to another wooden fence, perpendicular gate, and
    // composter/soul_sand, but not nether brick fence, leaves, melon, or panes.
    apply_place(
        &mut w,
        place_top("minecraft:oak_fence", (0, 64, 0), 0.0),
        &tables,
        &tags,
    );
    apply_place(
        &mut w,
        place_top("minecraft:spruce_fence", (1, 64, 0), 0.0),
        &tables,
        &tags,
    );
    apply_place(
        &mut w,
        place_top("minecraft:nether_brick_fence", (-1, 64, 0), 0.0),
        &tables,
        &tags,
    );
    apply_place(
        &mut w,
        place_top("minecraft:oak_fence_gate", (0, 64, -1), 90.0),
        &tables,
        &tags,
    );
    apply_place(
        &mut w,
        place_top("minecraft:melon", (0, 64, 1), 0.0),
        &tables,
        &tags,
    );
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:oak_fence[east=true,north=true,south=false,waterlogged=false,west=false]"
    );

    // Replace melon with soul_sand -> connects; break spruce_fence -> disconnects.
    apply_break(&mut w, (0, 64, 1), &tables, &tags);
    apply_place(
        &mut w,
        place_top("minecraft:soul_sand", (0, 64, 1), 0.0),
        &tables,
        &tags,
    );
    apply_break(&mut w, (1, 64, 0), &tables, &tags);
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:oak_fence[east=false,north=true,south=true,waterlogged=false,west=false]"
    );

    // Glass panes, iron bars, and copper bars connect to each other and walls, not fences.
    apply_place(
        &mut w,
        place_top("minecraft:glass_pane", (1, 64, 0), 0.0),
        &tables,
        &tags,
    );
    apply_place(
        &mut w,
        place_top("minecraft:copper_bars", (2, 64, 0), 0.0),
        &tables,
        &tags,
    );
    apply_place(
        &mut w,
        place_top("minecraft:cobblestone_wall", (1, 64, -1), 0.0),
        &tables,
        &tags,
    );
    assert_eq!(
        name_at(&w, (1, 64, 0), &tables),
        "minecraft:glass_pane[east=true,north=true,south=false,waterlogged=false,west=false]"
    );
    // Fence gate next to cobblestone_wall gets `in_wall=true`.
    assert_eq!(
        name_at(&w, (0, 64, -1), &tables),
        "minecraft:oak_fence_gate[facing=west,in_wall=false,open=false,powered=false]"
    );
}

#[test]
fn walls_compute_up_low_tall_and_propagate_down_stacks() {
    let tables = tables_connect();
    let tags = tags_connect();
    let mut w = HashMap::new();
    for x in -1..=1 {
        w.insert((x, 63, 0), tables.state("minecraft:stone").unwrap().id);
    }
    w.insert((-1, 64, 0), tables.state("minecraft:stone").unwrap().id);
    w.insert((1, 64, 0), tables.state("minecraft:stone").unwrap().id);

    let place = |item, clicked, face| PlacementRequest {
        item,
        clicked_pos: clicked,
        face,
        cursor: [0.5, 0.5, 0.5],
        yaw: 0.0,
        pitch: 0.0,
        sneaking: false,
    };

    // Straight E-W wall with air above -> low + up=false.
    apply_place(
        &mut w,
        place("minecraft:cobblestone_wall", (0, 63, 0), Face::Up),
        &tables,
        &tags,
    );
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:cobblestone_wall[east=low,north=none,south=none,up=false,waterlogged=false,west=low]"
    );

    // Torch above (in #wall_post_override) -> low + up=true.
    apply_place(
        &mut w,
        place("minecraft:torch", (0, 64, 0), Face::Up),
        &tables,
        &tags,
    );
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:cobblestone_wall[east=low,north=none,south=none,up=true,waterlogged=false,west=low]"
    );
    apply_break(&mut w, (0, 65, 0), &tables, &tags);
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:cobblestone_wall[east=low,north=none,south=none,up=false,waterlogged=false,west=low]"
    );

    // Stacked E-W wall above -> lower becomes tall + up=false; breaking one upper stone
    // makes upper up=true and propagates down to lower (west=tall, east=low, up=true).
    w.insert((-1, 65, 0), tables.state("minecraft:stone").unwrap().id);
    w.insert((1, 65, 0), tables.state("minecraft:stone").unwrap().id);
    apply_place(
        &mut w,
        place("minecraft:cobblestone_wall", (0, 64, 0), Face::Up),
        &tables,
        &tags,
    );
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:cobblestone_wall[east=tall,north=none,south=none,up=false,waterlogged=false,west=tall]"
    );
    apply_break(&mut w, (1, 65, 0), &tables, &tags);
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:cobblestone_wall[east=low,north=none,south=none,up=true,waterlogged=false,west=tall]"
    );
}

#[test]
fn stairs_corners_update_neighbours_and_cascading_fences() {
    let tables = tables_connect();
    let tags = tags_connect();
    let mut w = HashMap::new();
    for x in -1..=1 {
        for z in -1..=1 {
            w.insert((x, 63, z), tables.state("minecraft:stone").unwrap().id);
        }
    }
    let stair = |pos: BlockPos, yaw: f32| PlacementRequest {
        item: "minecraft:oak_stairs",
        clicked_pos: (pos.0, pos.1 - 1, pos.2),
        face: Face::Up,
        cursor: [0.5, 0.25, 0.5],
        yaw,
        pitch: 0.0,
        sneaking: false,
    };

    // Center stair facing north (yaw=180), back stair facing west (yaw=90) -> inner_left.
    apply_place(&mut w, stair((0, 64, 0), 180.0), &tables, &tags);
    apply_place(&mut w, stair((0, 64, 1), 90.0), &tables, &tags);
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:oak_stairs[facing=north,half=bottom,shape=inner_left,waterlogged=false]"
    );
    // Fence on west connects to inner_left's west sturdy face, then disconnects when back stair breaks.
    apply_place(
        &mut w,
        PlacementRequest {
            item: "minecraft:oak_fence",
            clicked_pos: (-1, 63, 0),
            face: Face::Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
        },
        &tables,
        &tags,
    );
    assert_eq!(
        name_at(&w, (-1, 64, 0), &tables),
        "minecraft:oak_fence[east=true,north=false,south=false,waterlogged=false,west=false]"
    );
    apply_break(&mut w, (0, 64, 1), &tables, &tags);
    assert_eq!(
        name_at(&w, (0, 64, 0), &tables),
        "minecraft:oak_stairs[facing=north,half=bottom,shape=straight,waterlogged=false]"
    );
    assert_eq!(
        name_at(&w, (-1, 64, 0), &tables),
        "minecraft:oak_fence[east=false,north=false,south=false,waterlogged=false,west=false]"
    );
}
