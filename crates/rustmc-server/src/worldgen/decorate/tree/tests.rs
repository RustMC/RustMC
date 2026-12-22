//! Unit tests for trees over a small block registry, and ignored ones that
//! draw and time every tree of an official data pack.
//!
//! Why: a floating leaf or a tree cut in half is easy to see and easy to cause.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::*;
use crate::worldgen::chunk::COLUMNS;
use crate::worldgen::decorate::tests::{report, state, tags};
use crate::worldgen::{BlockTable, State, TerrainChunk};

mod survey;

/// Ground level: the first free y.
const GROUND: i32 = 64;
const AXIS: &[(&str, &[&str])] = &[("axis", &["y", "x", "z"])];
const SIDE: (&str, &[&str]) = ("facing", &["north", "south", "west", "east"]);

fn table() -> BlockTable {
    let distances: &[&str] = &["7", "1", "2", "3", "4", "5", "6"];
    let flag: &[&str] = &["false", "true"];
    let leaves = &[
        ("distance", distances),
        ("persistent", flag),
        ("waterlogged", flag),
    ];
    let vine = &["east", "north", "south", "up", "west"].map(|side| (side, flag));
    let blocks = report(&[
        ("air", &[]),
        ("stone", &[]),
        ("grass_block", &[]),
        ("dirt", &[]),
        ("water", &[]),
        ("log", AXIS),
        ("leaves", leaves),
        ("vine", vine),
        ("bee_nest", &[SIDE]),
        ("cocoa", &[("age", &["0", "1", "2"]), SIDE]),
        ("shelf_mushroom", &[("age", &["0", "1"]), SIDE]),
        ("leaf_litter", &[]),
        ("brown_mushroom", &[]),
        ("roots", &[("waterlogged", flag)]),
        ("mud", &[]),
        ("muddy_roots", &[]),
        ("carpet", &[]),
    ]);
    let tags = tags(&[
        ("air", &["air"]),
        ("logs", &["log"]),
        ("leaves", &["leaves"]),
        ("replaceable_by_trees", &["leaves", "vine", "water"]),
        (
            "blocks_motion",
            &["stone", "grass_block", "dirt", "log", "leaves", "mud"],
        ),
    ]);
    BlockTable::from_report(&blocks, tags).expect("table")
}

/// A flat world of grass on stone with the top block at y 63.
fn flat(table: &BlockTable) -> Vec<TerrainChunk> {
    flat_of(state(table, "stone"), state(table, "grass_block"))
}

fn flat_of(stone: State, grass: State) -> Vec<TerrainChunk> {
    (-1..=1)
        .flat_map(|z| (-1..=1).map(move |x| (x, z)))
        .map(|(x, z)| {
            let mut chunk = TerrainChunk::filled(x, z, 0);
            let top = (GROUND - 1 - MIN_Y) as usize * COLUMNS;
            chunk.blocks[..top].fill(stone);
            chunk.blocks[top..top + COLUMNS].fill(grass);
            chunk.surface = [GROUND as i16; COLUMNS];
            chunk.ocean_floor = [GROUND as i16; COLUMNS];
            chunk
        })
        .collect()
}

fn refs(chunks: &[TerrainChunk]) -> [&TerrainChunk; 9] {
    std::array::from_fn(|index| &chunks[index])
}

/// Every block at or above the ground that is not air.
fn grown(region: &Region<'_>) -> Vec<(Pos, State)> {
    let mut found = Vec::new();
    for y in GROUND..GROUND + 60 {
        for z in -16..32 {
            for x in -16..32 {
                let state = region.get(x, y, z);
                if !region.blocks.is_air(state) {
                    found.push(((x, y, z), state));
                }
            }
        }
    }
    found
}

fn uniform(min: i32, max: i32) -> Value {
    json!({"type": "minecraft:uniform", "min_inclusive": min, "max_inclusive": max})
}

fn recipe(trunk: Value, foliage: Value, size: Value) -> Value {
    json!({
        "type": "minecraft:tree",
        "trunk_provider": {"id": "minecraft:log"},
        "below_trunk_provider": {"id": "minecraft:dirt"},
        "foliage_provider": {"id": "minecraft:leaves"},
        "trunk_placer": trunk,
        "foliage_placer": foliage,
        "minimum_size": size,
        "decorators": [],
        "ignore_vines": true
    })
}

fn trunk(kind: &str, (base, a, b): (i32, i32, i32)) -> Value {
    json!({"type": format!("minecraft:{kind}_trunk_placer"),
           "base_height": base, "height_rand_a": a, "height_rand_b": b})
}

fn foliage(kind: &str, radius: Value, rest: Value) -> Value {
    let mut value = json!({"type": format!("minecraft:{kind}_foliage_placer"),
                           "radius": radius, "offset": 0});
    for (key, entry) in rest.as_object().expect("object") {
        value[key] = entry.clone();
    }
    value
}

fn two_layers() -> Value {
    json!({"type": "minecraft:two_layers_feature_size"})
}

fn oak() -> Value {
    let blob = foliage("blob", json!(2), json!({"height": 3}));
    recipe(trunk("straight", (4, 2, 0)), blob, two_layers())
}

fn with_decorator(mut tree: Value, decorator: Value) -> Value {
    tree["decorators"] = json!([decorator]);
    tree
}

/// Every placer once, with a name and the trunk heights it may give.
fn species() -> Vec<(&'static str, Value, (i32, i32))> {
    let mut cherry = trunk("cherry", (7, 1, 0));
    cherry["branch_count"] = uniform(1, 3);
    cherry["branch_horizontal_length"] = uniform(2, 4);
    cherry["branch_start_offset_from_top"] = json!({"min_inclusive": -4, "max_inclusive": -3});
    cherry["branch_end_offset_from_top"] = uniform(-1, 0);
    let mut bending = trunk("bending", (4, 2, 0));
    bending["bend_length"] = uniform(1, 2);
    bending["min_height_for_leaves"] = json!(3);
    let mut upwards = trunk("upwards_branching", (2, 1, 4));
    upwards["extra_branch_steps"] = uniform(1, 4);
    upwards["extra_branch_length"] = uniform(0, 1);
    upwards["place_branch_per_log_probability"] = json!(0.5);
    let mut poplar = trunk("poplar", (7, 4, 0));
    poplar["branch_amount"] = uniform(1, 4);
    poplar["trunk_height_above_branches"] = json!(4);
    let wide =
        json!({"type": "minecraft:two_layers_feature_size", "lower_size": 1, "upper_size": 2});
    let clipped = json!({"type": "minecraft:two_layers_feature_size", "limit": 0,
                         "upper_size": 0, "min_clipped_height": 4});
    let spread = json!({"foliage_height": 2, "leaf_placement_attempts": 70});
    let cherry_leaves = json!({"height": 5, "corner_hole_chance": 0.25,
        "hanging_leaves_chance": 0.16666667, "hanging_leaves_extension_chance": 0.33333334,
        "wide_bottom_layer_hole_chance": 0.25});
    let three = json!({"type": "minecraft:three_layers_feature_size", "upper_size": 2});
    let mut fancy = foliage("fancy", json!(2), json!({"height": 4}));
    fancy["offset"] = json!(4);
    let mut spruce = foliage(
        "spruce",
        uniform(2, 3),
        json!({"trunk_height": uniform(1, 2)}),
    );
    spruce["offset"] = uniform(0, 2);
    let mut pine = foliage("pine", json!(1), json!({"height": uniform(3, 4)}));
    pine["offset"] = json!(1);
    let mut bush = foliage("bush", json!(2), json!({"height": 2}));
    bush["offset"] = json!(1);
    let giant = || trunk("giant", (13, 2, 14));
    let crown = |min, max| json!({"crown_height": uniform(min, max)});
    let tree = recipe;
    vec![
        ("oak", oak(), (4, 6)),
        (
            "bush",
            tree(trunk("straight", (1, 0, 0)), bush, two_layers()),
            (1, 1),
        ),
        (
            "spruce",
            tree(trunk("straight", (5, 2, 1)), spruce, two_layers()),
            (5, 8),
        ),
        (
            "pine",
            tree(trunk("straight", (6, 4, 0)), pine, two_layers()),
            (6, 10),
        ),
        (
            "fancy oak",
            tree(trunk("fancy", (3, 11, 0)), fancy, clipped),
            (4, 16),
        ),
        (
            "acacia",
            tree(
                trunk("forking", (5, 2, 2)),
                foliage("acacia", json!(2), json!({})),
                two_layers(),
            ),
            (5, 9),
        ),
        (
            "mega spruce",
            tree(
                giant(),
                foliage("mega_pine", json!(0), crown(13, 17)),
                wide.clone(),
            ),
            (13, 29),
        ),
        (
            "mega pine",
            tree(
                giant(),
                foliage("mega_pine", json!(0), crown(3, 7)),
                wide.clone(),
            ),
            (13, 29),
        ),
        (
            "mega jungle",
            tree(
                trunk("mega_jungle", (10, 2, 19)),
                foliage("jungle", json!(2), json!({"height": 2})),
                wide,
            ),
            (10, 31),
        ),
        (
            "dark oak",
            tree(
                trunk("dark_oak", (6, 2, 1)),
                foliage("dark_oak", json!(0), json!({})),
                three,
            ),
            (6, 9),
        ),
        (
            "cherry",
            tree(
                cherry,
                foliage("cherry", json!(4), cherry_leaves),
                two_layers(),
            ),
            (4, 8),
        ),
        (
            "azalea",
            tree(
                bending,
                foliage("random_spread", json!(3), spread.clone()),
                two_layers(),
            ),
            (4, 8),
        ),
        (
            "mangrove",
            tree(
                upwards,
                foliage("random_spread", json!(3), spread),
                two_layers(),
            ),
            (2, 14),
        ),
        (
            "poplar",
            tree(
                poplar,
                foliage(
                    "poplar",
                    json!(5),
                    json!({"height": uniform(5, 6), "side_hole_chance": 0.15}),
                ),
                two_layers(),
            ),
            (7, 11),
        ),
    ]
}

/// Grows a recipe at 8, 64, 8 of a flat world and lists its blocks.
fn grow(table: &BlockTable, recipe: &Value, seed: i64) -> (bool, Vec<(Pos, State)>) {
    let loader = Loader::new(table, "/nonexistent");
    let tree = Tree::parse(recipe, &loader).expect("recipe");
    let chunks = flat(table);
    let mut region = Region::new(table, refs(&chunks));
    let placed = tree.place(&mut region, &mut DecorationRandom::new(seed), 8, GROUND, 8);
    (placed, grown(&region))
}

#[test]
fn every_species_is_whole_supported_and_in_its_height_range() {
    let table = table();
    for (name, recipe, (low, high)) in species() {
        let (mut least, mut most) = (i32::MAX, 0);
        for seed in 0..60 {
            let (placed, blocks) = grow(&table, &recipe, seed);
            assert!(placed, "{name} {seed}");
            let logs: HashSet<Pos> = blocks
                .iter()
                .filter(|(_, state)| table.is_log(*state))
                .map(|(at, _)| *at)
                .collect();
            let leaves: Vec<(Pos, State)> = blocks
                .iter()
                .copied()
                .filter(|(_, state)| table.is_leaves(*state))
                .collect();
            assert!(logs.contains(&(8, GROUND, 8)), "{name} {seed}: no foot");
            let top = logs.iter().map(|at| at.1).max().expect("logs") - GROUND + 1;
            (least, most) = (least.min(top), most.max(top));
            assert_connected(name, seed, &logs);
            assert!(leaves.len() > 5, "{name} {seed}: bare");
            let mut unsupported = 0;
            for (_, state) in &leaves {
                assert_eq!(table.property(*state, "persistent"), Some("false"));
                unsupported += usize::from(table.property(*state, "distance") == Some("7"));
            }
            // Scattered and drooping foliage may leave a few leaves to decay,
            // as the official one does.
            let loose = matches!(
                name,
                "azalea" | "mangrove" | "cherry" | "mega jungle" | "mega spruce"
            );
            let allowed = if loose { leaves.len() / 8 } else { 0 };
            assert!(
                unsupported <= allowed,
                "{name} {seed}: {unsupported} of {}",
                leaves.len()
            );
        }
        assert!(least >= low && most <= high, "{name}: {least}..={most}");
        assert!(most > least || low == high, "{name}: always {least}");
    }
}

/// Every log touches another one, if only by a corner, down to the foot.
fn assert_connected(name: &str, seed: i64, logs: &HashSet<Pos>) {
    let mut reached = HashSet::from([(8, GROUND, 8)]);
    let mut edge = vec![(8, GROUND, 8)];
    while let Some(at) = edge.pop() {
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let next = (at.0 + dx, at.1 + dy, at.2 + dz);
                    if logs.contains(&next) && reached.insert(next) {
                        edge.push(next);
                    }
                }
            }
        }
    }
    assert_eq!(reached.len(), logs.len(), "{name} {seed}: floating logs");
}

#[test]
fn leaf_distances_count_steps_through_leaves() {
    let table = table();
    let (_, blocks) = grow(&table, &oak(), 3);
    let cells: std::collections::HashMap<Pos, State> = blocks.iter().copied().collect();
    let distance = |at: Pos| -> i32 {
        match cells.get(&at) {
            Some(state) if table.is_log(*state) => 0,
            Some(state) => table
                .property(*state, "distance")
                .expect("leaf")
                .parse()
                .expect("number"),
            None => 7,
        }
    };
    for (at, state) in &blocks {
        if table.is_leaves(*state) {
            let nearest = growth::NEIGHBOURS
                .iter()
                .map(|(dx, dy, dz)| distance((at.0 + dx, at.1 + dy, at.2 + dz)))
                .min()
                .expect("neighbours");
            assert_eq!(distance(*at), (nearest + 1).min(7), "{at:?}");
        }
    }
}

#[test]
fn equal_seeds_grow_equal_trees() {
    let table = table();
    for (name, recipe, _) in species() {
        assert_eq!(grow(&table, &recipe, 9), grow(&table, &recipe, 9), "{name}");
    }
}

#[test]
fn branches_lie_along_their_axis() {
    let table = table();
    let cherry = &species()[10].1;
    let lying = (0..20)
        .flat_map(|seed| grow(&table, cherry, seed).1)
        .filter(|(_, state)| matches!(table.property(*state, "axis"), Some("x" | "z")))
        .count();
    assert!(lying > 40, "{lying}");
}

#[test]
fn the_ground_under_a_trunk_turns_to_soil() {
    let table = table();
    let loader = Loader::new(&table, "/nonexistent");
    let tree = Tree::parse(&oak(), &loader).expect("oak");
    let chunks = flat(&table);
    let mut region = Region::new(&table, refs(&chunks));
    assert!(tree.place(&mut region, &mut DecorationRandom::new(1), 8, GROUND, 8));
    assert_eq!(region.get(8, GROUND - 1, 8), state(&table, "dirt"));
    assert_eq!(region.get(9, GROUND - 1, 8), state(&table, "grass_block"));
}

#[test]
fn blocked_trees_leave_the_world_alone() {
    let table = table();
    let loader = Loader::new(&table, "/nonexistent");
    let chunks = flat(&table);
    for (name, recipe, _) in species() {
        let tree = Tree::parse(&recipe, &loader).expect("recipe");
        let mut region = Region::new(&table, refs(&chunks));
        let stone = state(&table, "stone");
        region.set(8, GROUND + 1, 8, stone);
        let before = grown(&region);
        // The bush is one log tall and fits under nothing either.
        assert!(
            !tree.place(&mut region, &mut DecorationRandom::new(1), 8, GROUND, 8),
            "{name}"
        );
        assert_eq!(grown(&region), before, "{name}");
        // Nothing grows out of the top or the bottom of the world.
        for y in [MIN_Y, MAX_Y - 1] {
            assert!(!tree.place(&mut region, &mut DecorationRandom::new(1), 8, y, 8));
        }
    }
}

#[test]
fn low_ceilings_clip_fancy_oaks_only() {
    let table = table();
    let loader = Loader::new(&table, "/nonexistent");
    let chunks = flat(&table);
    let fancy = Tree::parse(&species()[4].1, &loader).expect("fancy");
    let mut clipped = 0;
    for seed in 0..20 {
        let mut region = Region::new(&table, refs(&chunks));
        region.set(8, GROUND + 8, 8, state(&table, "stone"));
        if fancy.place(&mut region, &mut DecorationRandom::new(seed), 8, GROUND, 8) {
            clipped += 1;
            assert_eq!(region.get(8, GROUND + 8, 8), state(&table, "stone"));
        }
    }
    assert!(clipped > 5, "{clipped}");
}

#[test]
fn leaves_in_water_hold_water() {
    let table = table();
    let loader = Loader::new(&table, "/nonexistent");
    let tree = Tree::parse(&oak(), &loader).expect("oak");
    let chunks = flat(&table);
    let mut region = Region::new(&table, refs(&chunks));
    for x in 0..16 {
        for z in 0..16 {
            for y in GROUND..GROUND + 4 {
                region.set(x, y, z, state(&table, "water"));
            }
        }
    }
    assert!(tree.place(&mut region, &mut DecorationRandom::new(2), 8, GROUND, 8));
    let mut wet = 0;
    for (at, state) in grown(&region) {
        if table.is_leaves(state) {
            let under = at.1 < GROUND + 4;
            let held = table.property(state, "waterlogged") == Some("true");
            assert_eq!(held, under, "{at:?}");
            wet += usize::from(under);
        }
    }
    assert!(wet > 0);
}

#[test]
fn decorators_place_their_blocks() {
    let table = table();
    let count = |decorator: Value, name: &str| {
        let name = format!("minecraft:{name}");
        let tree = with_decorator(oak(), decorator);
        (0..30)
            .flat_map(|seed| grow(&table, &tree, seed).1)
            .filter(|(_, state)| table.name(*state) == name)
            .count()
    };
    // Low oaks have leaves all around the one height a nest fits.
    let hive = json!({"type": "minecraft:beehive", "probability": 1.0});
    let nests = count(hive, "bee_nest");
    assert!((10..=30).contains(&nests), "{nests}");
    assert_eq!(
        count(
            json!({"type": "minecraft:beehive", "probability": 0.0}),
            "bee_nest"
        ),
        0
    );
    assert!(count(json!({"type": "minecraft:trunk_vine"}), "vine") > 100);
    assert!(
        count(
            json!({"type": "minecraft:leave_vine", "probability": 0.25}),
            "vine"
        ) > 100
    );
    assert!(
        count(
            json!({"type": "minecraft:cocoa", "probability": 1.0}),
            "cocoa"
        ) > 20
    );
    assert!(
        count(
            json!({"type": "minecraft:shelf_mushroom", "probability": 0.4}),
            "shelf_mushroom"
        ) > 20
    );
    let litter = json!({"type": "minecraft:place_on_ground", "tries": 96, "radius": 4, "height": 2,
                        "block_state_provider": {"id": "minecraft:leaf_litter"}});
    assert!(count(litter, "leaf_litter") > 300);
    let mushrooms = json!({"type": "minecraft:attached_to_leaves", "probability": 0.5,
        "directions": ["down"], "required_empty_blocks": 2,
        "block_provider": {"id": "minecraft:brown_mushroom"}});
    assert!(count(mushrooms, "brown_mushroom") > 50);
    assert_eq!(
        count(json!({"type": "other:unknown"}), "vine"),
        0,
        "unknown ones are skipped"
    );
}

#[test]
fn wall_blocks_attach_to_the_block_beside_them() {
    let table = table();
    for (decorator, name) in [
        (json!({"type": "minecraft:trunk_vine"}), "vine"),
        (
            json!({"type": "minecraft:cocoa", "probability": 1.0}),
            "cocoa",
        ),
        (
            json!({"type": "minecraft:shelf_mushroom", "probability": 1.0}),
            "shelf_mushroom",
        ),
    ] {
        let mut seen = 0;
        for seed in 0..10 {
            let (_, blocks) = grow(&table, &with_decorator(oak(), decorator.clone()), seed);
            for (at, state) in &blocks {
                if table.name(*state) != format!("minecraft:{name}") {
                    continue;
                }
                seen += 1;
                for side in growth::SIDES {
                    let towards = match name {
                        "vine" => table.property(*state, side.name) == Some("true"),
                        "cocoa" => table.property(*state, "facing") == Some(side.name),
                        _ => table.property(*state, "facing") == Some(side.name),
                    };
                    let sign = if name == "shelf_mushroom" { -1 } else { 1 };
                    let log = (at.0 + side.dx * sign, at.1, at.2 + side.dz * sign);
                    let there = blocks.iter().any(|(p, s)| *p == log && table.is_log(*s));
                    assert!(!towards || there, "{name} at {at:?} facing {}", side.name);
                }
            }
        }
        assert!(seen > 5, "{name}");
    }
}

#[test]
fn mangrove_roots_reach_the_ground_or_nothing_grows() {
    let table = table();
    let mut mangrove = species()[12].1.clone();
    mangrove["root_placer"] = json!({
        "type": "minecraft:mangrove_root_placer",
        "root_provider": {"id": "minecraft:roots"},
        "trunk_offset_y": uniform(1, 3),
        "above_root_placement": {"above_root_placement_chance": 0.5,
                                 "above_root_provider": {"id": "minecraft:carpet"}},
        "mangrove_root_placement": {"can_grow_through": ["minecraft:mud", "minecraft:carpet"],
            "max_root_length": 15, "max_root_width": 8,
            "muddy_roots_in": ["minecraft:mud"],
            "muddy_roots_provider": {"id": "minecraft:muddy_roots"},
            "random_skew_chance": 0.2}
    });
    let mut placed = 0;
    for seed in 0..40 {
        let (ok, blocks) = grow(&table, &mangrove, seed);
        assert_eq!(ok, !blocks.is_empty(), "{seed}: half a tree");
        placed += usize::from(ok);
        let is_root = |state: State| table.name(state) == "minecraft:roots";
        let roots: HashSet<Pos> = blocks
            .iter()
            .filter(|b| is_root(b.1))
            .map(|b| b.0)
            .collect();
        // The block under the trunk hangs between the four roots beside it.
        for at in &roots {
            let near = |o: &Pos| {
                o != at
                    && [o.0 - at.0, o.1 - at.1, o.2 - at.2]
                        .iter()
                        .all(|d| d.abs() <= 1)
            };
            assert!(roots.iter().any(near), "{seed}: loose root at {at:?}");
        }
        if ok {
            let feet = roots.iter().filter(|at| at.1 == GROUND).count();
            assert!(feet >= 3, "{seed}: {feet} roots on the ground");
        }
    }
    assert!(placed > 30, "{placed}");
}

#[test]
fn fallen_logs_lie_on_the_ground_beside_their_stump() {
    let table = table();
    let loader = Loader::new(&table, "/nonexistent");
    let recipe = json!({"type": "minecraft:fallen_tree", "trunk_provider": {"id": "minecraft:log"},
        "log_length": uniform(4, 7), "stump_decorators": [], "log_decorators": []});
    let fallen = FallenTree::parse(&recipe, &loader).expect("fallen");
    let chunks = flat(&table);
    let mut lengths = HashSet::new();
    for seed in 0..40 {
        let mut region = Region::new(&table, refs(&chunks));
        assert!(fallen.place(&mut region, &mut DecorationRandom::new(seed), 8, GROUND, 8));
        let blocks = grown(&region);
        assert!(blocks.iter().all(|(at, _)| at.1 == GROUND));
        let lying: Vec<Pos> = blocks
            .iter()
            .filter(|(_, state)| table.property(*state, "axis") != Some("y"))
            .map(|(at, _)| *at)
            .collect();
        assert_eq!(lying.len() + 1, blocks.len(), "one stump");
        let nearest = lying
            .iter()
            .map(|at| (at.0 - 8).abs() + (at.2 - 8).abs())
            .min();
        assert!(matches!(nearest, Some(2 | 3)), "{nearest:?}");
        lengths.insert(lying.len());
    }
    assert_eq!(lengths, HashSet::from([2, 3, 4, 5]));
    // Over a hole only the stump stands.
    let mut region = Region::new(&table, refs(&chunks));
    for x in -16..32 {
        for z in -16..32 {
            for y in GROUND - 12..GROUND {
                if (x, z) != (8, 8) {
                    region.set(x, y, z, 0);
                }
            }
        }
    }
    assert!(fallen.place(&mut region, &mut DecorationRandom::new(1), 8, GROUND, 8));
    assert_eq!(grown(&region).len(), 1);
}

#[test]
fn bad_recipes_are_refused() {
    let table = table();
    let loader = Loader::new(&table, "/nonexistent");
    for (key, value) in [
        ("trunk_placer", json!({"type": "minecraft:other"})),
        ("foliage_placer", json!({"type": "minecraft:other"})),
        ("minimum_size", json!({"type": "minecraft:other"})),
        ("trunk_provider", json!({"id": "minecraft:nope"})),
        ("trunk_placer", trunk("straight", (-1, 0, 0))),
    ] {
        let mut recipe = oak();
        recipe[key] = value;
        assert!(Tree::parse(&recipe, &loader).is_err(), "{key}");
    }
}
