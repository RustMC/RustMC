//! Tests of joining and splitting chests against the official server.
//!
//! Why: every mirrored or turned case is easy to get wrong, so all recorded
//! placements are replayed.

use std::collections::{BTreeSet, HashMap};

use super::super::plan;
use super::*;
use crate::chunk_adapter::{SUPPORTED_PROTOCOL, SUPPORTED_VERSION};

/// Item, view, sneaking and clicked side; the chests around; what came of it.
const RECORDED: &str = include_str!("recorded.txt");
const FACINGS: [&str; 4] = ["north", "south", "west", "east"];
/// Where the chest is placed.
const TARGET: BlockPos = (0, 1, 0);

fn recorded() -> impl Iterator<Item = [&'static str; 4]> {
    let lines = RECORDED.lines().filter(|line| !line.starts_with('#'));
    lines.map(|line| {
        let parts: Vec<&str> = line.split(';').collect();
        parts.try_into().expect("four parts")
    })
}

fn state(block: &str, facing: &str, kind: &str) -> String {
    format!("minecraft:{block}[facing={facing},type={kind},waterlogged=false]")
}

/// The state words of `text` name, its last three.
fn state_of(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let [.., block, facing, kind] = words[..] else {
        panic!("{text}")
    };
    state(block, facing, kind)
}

fn tables() -> RegistryTables {
    let mut states = serde_json::Map::new();
    let mut next = 0;
    let mut add = |names: &[String]| {
        for name in names {
            states.insert(name.clone(), next.into());
        }
        next += 1;
    };
    add(&["minecraft:air".to_owned()]);
    add(&["minecraft:stone".to_owned()]);
    let kinds: BTreeSet<&str> = recorded()
        .map(|[case, ..]| case.split(' ').next().expect("item"))
        .collect();
    for kind in kinds {
        for facing in FACINGS {
            for half in [SINGLE, LEFT, RIGHT] {
                let name = state(kind, facing, half);
                if facing == "north" && half == SINGLE {
                    add(&[name, format!("minecraft:{kind}")]);
                } else {
                    add(&[name]);
                }
            }
        }
    }
    let table = serde_json::json!({
        "version": SUPPORTED_VERSION,
        "protocol": SUPPORTED_PROTOCOL,
        "block_state_count": next,
        "block_states": states,
        "biome_count": 1,
        "biomes": { "minecraft:plains": 0 },
    });
    RegistryTables::from_provisioned(&table.to_string()).expect("tables")
}

fn tags() -> BlockTags {
    let items = recorded().filter_map(|[case, ..]| case.split(' ').next());
    let copper: BTreeSet<String> = items
        .filter(|item| item.ends_with("copper_chest"))
        .map(|item| format!("{NAMESPACE}{item}"))
        .collect();
    let copper: Vec<&str> = copper.iter().map(String::as_str).collect();
    BlockTags::from_pairs(&[(COPPER_CHESTS, &copper)])
}

/// Sets a block and lets the chest next to it follow, as the server does.
fn set(
    world: &mut HashMap<BlockPos, u32>,
    tables: &RegistryTables,
    tags: &BlockTags,
    pos: BlockPos,
    new: u32,
) {
    let old = world.insert(pos, new).expect("a known block");
    let name = |state| tables.state_name(state).expect("a known state");
    let chests = Chests {
        tables,
        tags,
        block_at: |pos| world.get(&pos).copied(),
    };
    if let Some((beside, state)) = chests.beside_changed(pos, name(old), name(new)) {
        set(world, tables, tags, beside, state);
    }
}

#[test]
fn placed_chests_join_as_on_the_official_server() {
    let (tables, tags) = (tables(), tags());
    let id = |name: &str| tables.state(name).expect("a known state").id;
    let mut cases = 0;
    for [case, around, placed, after] in recorded() {
        let words: Vec<&str> = case.split(' ').collect();
        let [item, look, sneaking, clicked] = words[..] else {
            panic!("{case}")
        };
        let mut world = HashMap::from([(TARGET, id("minecraft:air"))]);
        world.insert(Face::Down.step(TARGET), id("minecraft:stone"));
        world.insert(Face::Up.step(TARGET), id("minecraft:air"));
        for facing in FACINGS {
            let side = Face::from_name(facing).expect("a side");
            world.insert(side.step(TARGET), id("minecraft:air"));
        }
        let side_of = |text: &str| Face::from_name(text.split(' ').next()?);
        let mut sides = Vec::new();
        for chest in around.split(',') {
            let side = side_of(chest).expect("a side").step(TARGET);
            world.insert(side, id(&state_of(chest)));
            sides.push(side);
        }
        let side = Face::from_name(clicked);
        let request = PlacementRequest {
            item: &format!("minecraft:{item}"),
            clicked_pos: side.unwrap_or(Face::Down).step(TARGET),
            face: side.map_or(Face::Up, Face::opposite),
            cursor: [0.5; 3],
            yaw: if look == "south" { 0.0 } else { 90.0 },
            pitch: 0.0,
            sneaking: sneaking == "1",
        };
        let planned = plan(&request, &tables, &tags, |pos| world.get(&pos).copied());
        for (pos, state) in planned.expect(case) {
            set(&mut world, &tables, &tags, pos, state);
        }
        let name = |pos| tables.state_name(world[&pos]).expect("a known state");
        assert_eq!(name(TARGET), state_of(placed), "{case};{around}");
        for (pos, chest) in sides.into_iter().zip(after.split(',')) {
            assert_eq!(name(pos), state_of(chest), "{case};{around}");
        }
        cases += 1;
    }
    assert_eq!(cases, 620);
}

#[test]
fn the_half_that_stays_is_single_again() {
    let (tables, tags) = (tables(), tags());
    let id = |name: &str| tables.state(name).expect("a known state").id;
    for facing in FACINGS {
        let left = TARGET;
        let clockwise = Face::from_name(facing).expect("a side").clockwise();
        let right = clockwise.step(left);
        for (gone, kept) in [(left, right), (right, left)] {
            for instead in ["minecraft:air", "minecraft:stone", "minecraft:chest"] {
                let mut world = HashMap::from([
                    (left, id(&state("copper_chest", facing, LEFT))),
                    (right, id(&state("copper_chest", facing, RIGHT))),
                ]);
                set(&mut world, &tables, &tags, gone, id(instead));
                assert_eq!(world[&gone], id(instead));
                assert_eq!(world[&kept], id(&state("copper_chest", facing, SINGLE)));
            }
        }
    }
}
