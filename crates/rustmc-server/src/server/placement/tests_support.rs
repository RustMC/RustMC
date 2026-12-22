//! Tests for what holds an attached block, and what falls without it.
//!
//! Why: a wrong answer here takes away what players built, or leaves torches
//! hanging in the air.
//! Sources: the expected answers were measured on the official 26.3 server
//! (docs/provenance/block-support.md).

use std::collections::HashMap;

use super::support::stays;
use super::surfaces::{Grip, holds, is_solid};
use super::*;
use crate::chunk_adapter::{SUPPORTED_PROTOCOL, SUPPORTED_VERSION};

const HERE: BlockPos = (0, 64, 0);
const DOOR_LOWER: &str = "minecraft:oak_door[facing=north,half=lower,hinge=left,open=false]";
const DOOR_UPPER: &str = "minecraft:oak_door[facing=north,half=upper,hinge=left,open=false]";

fn tags() -> BlockTags {
    BlockTags::from_pairs(&[
        (
            "minecraft:causes_suffocation",
            &["minecraft:stone", "minecraft:dirt"],
        ),
        ("minecraft:supports_vegetation", &["minecraft:dirt"]),
        ("minecraft:flowers", &["minecraft:poppy"]),
        ("minecraft:walls", &["minecraft:cobblestone_wall"]),
        ("minecraft:fences", &["minecraft:oak_fence"]),
        ("minecraft:stairs", &["minecraft:oak_stairs"]),
        ("minecraft:slabs", &["minecraft:oak_slab"]),
        ("minecraft:doors", &["minecraft:oak_door"]),
        ("minecraft:rails", &["minecraft:rail"]),
        ("minecraft:wool_carpets", &["minecraft:white_carpet"]),
        ("minecraft:standing_signs", &["minecraft:oak_sign"]),
    ])
}

/// Whether `block` stays with `around` next to it and air everywhere else.
fn stays_with(block: &str, around: &[(BlockPos, &str)]) -> bool {
    let mut keys = vec!["minecraft:air", block];
    for (_, key) in around {
        if !keys.contains(key) {
            keys.push(key);
        }
    }
    let ids: HashMap<&str, u32> = keys.iter().copied().zip(0..).collect();
    let tables = RegistryTables::new(
        SUPPORTED_VERSION,
        SUPPORTED_PROTOCOL,
        keys.len() as u32 + 1,
        1,
        ids.iter().map(|(key, id)| ((*key).to_owned(), *id)),
        [("minecraft:plains".to_owned(), 0)],
    )
    .expect("tables");
    let block_at = |at| {
        let found = around.iter().find(|(pos, _)| *pos == at);
        Some(found.map_or(0, |(_, key)| ids[key]))
    };
    stays(block, HERE, &tables, &tags(), &block_at)
}

#[test]
fn things_fall_without_what_holds_them() {
    let below = (0, 63, 0);
    let north = (0, 64, -1);
    for (block, at, support) in [
        ("minecraft:torch", below, "minecraft:stone"),
        (
            "minecraft:rail[shape=north_south]",
            below,
            "minecraft:stone",
        ),
        ("minecraft:oak_sign[rotation=0]", below, "minecraft:stone"),
        ("minecraft:white_carpet", below, "minecraft:torch"),
        ("minecraft:poppy", below, "minecraft:dirt"),
        ("minecraft:snow[layers=1]", below, "minecraft:stone"),
        (DOOR_LOWER, below, "minecraft:stone"),
        (DOOR_UPPER, below, DOOR_LOWER),
        (
            "minecraft:wall_torch[facing=south]",
            north,
            "minecraft:stone",
        ),
        ("minecraft:ladder[facing=south]", north, "minecraft:stone"),
        (
            "minecraft:lantern[hanging=true]",
            (0, 65, 0),
            "minecraft:oak_fence",
        ),
    ] {
        assert!(stays_with(block, &[(at, support)]), "{block} on {support}");
        assert!(!stays_with(block, &[]), "{block} in the air");
    }
    // A flower needs soil, and a wall torch the wall it leans on.
    assert!(!stays_with(
        "minecraft:poppy",
        &[(below, "minecraft:stone")]
    ));
    assert!(!stays_with(
        "minecraft:wall_torch[facing=south]",
        &[(below, "minecraft:stone")]
    ));
    // What needs nothing stays anywhere.
    assert!(stays_with("minecraft:stone", &[]));
}

#[test]
fn nothing_falls_next_to_a_chunk_that_is_not_loaded() {
    let tables = RegistryTables::new(
        SUPPORTED_VERSION,
        SUPPORTED_PROTOCOL,
        2,
        1,
        [("minecraft:air".to_owned(), 0)],
        [("minecraft:plains".to_owned(), 0)],
    )
    .expect("tables");
    for block in ["minecraft:torch", "minecraft:wall_torch[facing=south]"] {
        assert!(stays(block, HERE, &tables, &tags(), &|_| None));
    }
    // Nor does anything where the official tags are missing.
    let none = BlockTags::from_pairs(&[]);
    assert!(stays("minecraft:torch", HERE, &tables, &none, &|_| Some(0)));
}

#[test]
fn part_blocks_hold_on_some_faces_only() {
    let tags = tags();
    let hold = |key: &str, face, grip| holds(key, face, grip, &tags);
    let wall = |up: &str, north: &str| {
        format!("minecraft:cobblestone_wall[east=none,north={north},south=none,up={up},west=none]")
    };
    for (key, middle) in [
        (wall("true", "none"), true),
        (wall("false", "low"), true),
        (wall("false", "none"), false),
    ] {
        assert_eq!(hold(&key, Face::Up, Grip::Middle), middle, "{key}");
        assert!(!hold(&key, Face::Up, Grip::Whole), "{key}");
    }
    assert!(hold("minecraft:oak_fence", Face::Up, Grip::Middle));
    assert!(!hold("minecraft:oak_fence", Face::Up, Grip::Rim));
    assert!(hold("minecraft:hopper[facing=down]", Face::Up, Grip::Rim));

    let stairs = "minecraft:oak_stairs[facing=north,half=bottom,shape=straight]";
    assert!(hold(stairs, Face::North, Grip::Whole));
    assert!(hold(stairs, Face::Down, Grip::Whole));
    assert!(!hold(stairs, Face::South, Grip::Whole));
    assert!(!hold(stairs, Face::Up, Grip::Whole));
    assert!(hold("minecraft:oak_slab[type=top]", Face::Up, Grip::Whole));
    assert!(!hold(
        "minecraft:oak_slab[type=bottom]",
        Face::Up,
        Grip::Whole
    ));

    let piston = "minecraft:piston[extended=true,facing=down]";
    assert!(hold(piston, Face::Up, Grip::Whole));
    assert!(!hold(piston, Face::Down, Grip::Whole));

    assert!(is_solid(stairs, &tags));
    assert!(!is_solid("minecraft:poppy", &tags));
    assert!(!is_solid("minecraft:air", &tags));
}

#[test]
fn an_attached_block_looks_for_another_side() {
    let keys = [
        "minecraft:air",
        "minecraft:stone",
        "minecraft:oak_fence",
        "minecraft:torch",
        "minecraft:wall_torch[facing=east]",
        "minecraft:wall_torch[facing=north]",
        "minecraft:wall_torch[facing=south]",
        "minecraft:wall_torch[facing=west]",
    ];
    let mut entries: Vec<(String, u32)> =
        keys.iter().map(|key| (*key).to_owned()).zip(0..).collect();
    entries.push(("minecraft:wall_torch".to_owned(), 5));
    let tables = RegistryTables::new(
        SUPPORTED_VERSION,
        SUPPORTED_PROTOCOL,
        keys.len() as u32 + 1,
        1,
        entries,
        [("minecraft:plains".to_owned(), 0)],
    )
    .expect("tables");
    // A click on the north side of a fence, which holds no wall torch.
    let place = |stones: &[BlockPos], pitch: f32| {
        let request = PlacementRequest {
            item: "minecraft:torch",
            clicked_pos: (0, 64, 1),
            face: Face::North,
            cursor: [0.5; 3],
            yaw: 0.0,
            pitch,
            sneaking: false,
        };
        let edits = plan(&request, &tables, &tags(), |at| {
            Some(if at == (0, 64, 1) {
                2
            } else {
                u32::from(stones.contains(&at))
            })
        })?;
        assert_eq!(edits.len(), 1);
        tables.state_name(edits[0].1)
    };
    let (floor, west) = ((0, 63, 0), (-1, 64, 0));
    assert_eq!(place(&[], 0.0), None);
    assert_eq!(place(&[floor], 0.0), Some("minecraft:torch"));
    assert_eq!(
        place(&[west], 0.0),
        Some("minecraft:wall_torch[facing=east]")
    );
    // After a click on a side the walls come before the floor, even for a
    // player who looks down.
    assert_eq!(
        place(&[floor, west], 60.0),
        Some("minecraft:wall_torch[facing=east]")
    );
}
