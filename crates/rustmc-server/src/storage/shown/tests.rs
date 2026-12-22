//! What of a saved block entity reaches a client, and what a replaced block
//! leaves behind.
//!
//! Why: sending too little shows a bare world, and keeping a stale entry would
//! dress a new block in the old one's pattern.
//! Done: the filter, leftovers and replaced blocks.
//! Sources: docs/provenance/chunk-engine.md.

use super::*;
use crate::storage::nbt::compound;

fn entity(id: &str, x: i32, extra: &[(&str, Tag)]) -> Tag {
    let mut pairs = vec![
        ("id", Tag::String(format!("minecraft:{id}"))),
        ("x", Tag::Int(x)),
        ("y", Tag::Int(64)),
        ("z", Tag::Int(0)),
    ];
    pairs.extend(extra.iter().cloned());
    compound(&pairs)
}

fn blocks((x, _, _): (i32, i32, i32)) -> Option<&'static str> {
    [
        "minecraft:spawner",
        "minecraft:red_wall_banner",
        "minecraft:skeleton_skull",
        "minecraft:chest",
        "minecraft:stone",
    ]
    .get(usize::try_from(x).ok()?)
    .copied()
}

#[test]
fn only_what_a_client_is_told_passes() {
    let spawner = entity(
        "mob_spawner",
        0,
        &[("Delay", Tag::Short(20)), ("SpawnPotentials", Tag::Int(1))],
    );
    let banner = entity("banner", 1, &[("patterns", Tag::Int(2))]);
    let skull = entity("skull", 2, &[]);
    let chest = entity("chest", 3, &[("Items", Tag::Int(3))]);
    let leftover = entity("banner", 4, &[("patterns", Tag::Int(4))]);
    let shown = Shown::read(&[spawner, banner, skull, chest, leftover], blocks);
    assert_eq!(
        shown.tag((0, 64, 0)),
        Some(compound(&[("Delay", Tag::Short(20))]))
    );
    assert_eq!(
        shown.tag((1, 64, 0)),
        Some(compound(&[("patterns", Tag::Int(2))]))
    );
    for bare in 2..5 {
        assert_eq!(shown.tag((bare, 64, 0)), None);
    }
}

#[test]
fn a_replaced_block_takes_its_entry_with_it() {
    let banner = entity("banner", 1, &[("patterns", Tag::Int(2))]);
    let chest = entity("chest", 3, &[]);
    let mut shown = Shown::read(&[banner.clone(), chest.clone()], blocks);
    shown.forget((1, 64, 0));
    assert_eq!(shown.tag((1, 64, 0)), None);
    let mut stored = BTreeMap::from([(
        "block_entities".to_owned(),
        Tag::List(vec![banner, chest.clone()]),
    )]);
    shown.drop_replaced(&mut stored);
    assert_eq!(stored["block_entities"], Tag::List(vec![chest]));
}
