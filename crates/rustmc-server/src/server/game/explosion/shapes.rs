//! The room blocks fill, for the lines an explosion reaches a body along.
//!
//! Why: a fence or an open door shields less than a wall, and a cell is not
//! simply open or closed.
//! Done: slabs, stairs, fences, walls, panes, bars, doors, trapdoors, gates and
//! ladders as they are; a few narrow blocks; any other block over its whole
//! width up to the height it has at rest.
//! TODO: the exact shape of rarer narrow blocks, such as flower pots, candles,
//! chains and extended pistons, which shield a little too much.
//!
//! Sources: `shielded.txt`, recorded on the official 26.3 server
//! (docs/provenance/explosions.md).

use std::collections::HashMap;

use super::super::falling::heights::resting_height;
use super::super::falling::{property, split_state};
use crate::vanilla::feature::BlockTags;

/// A box in a cell, from its least corner to its greatest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::server::game) struct Cuboid {
    from: [f64; 3],
    to: [f64; 3],
}

/// Parts of a block in its length.
const PARTS: f64 = 16.0;
/// Thickness of doors, trapdoors and ladders, in parts.
const THIN: f64 = 3.0;
/// How high fences, walls and gates keep bodies from passing, in parts.
const TALL: f64 = 24.0;
/// Blocks that stay a part from the sides of their cell.
const NARROW: [&str; 4] = ["chest", "trapped_chest", "ender_chest", "cactus"];

impl Cuboid {
    /// A whole cell.
    pub(in crate::server::game) const WHOLE: Self = Self {
        from: [0.0; 3],
        to: [1.0; 3],
    };

    /// A box from its corners in parts of a block.
    fn new(from: [f64; 3], to: [f64; 3]) -> Self {
        Self {
            from: from.map(|part| part / PARTS),
            to: to.map(|part| part / PARTS),
        }
    }

    /// This box, drawn for a block that faces north, in one that faces `facing`.
    fn turned(self, facing: &str) -> Self {
        let turns = match facing {
            "east" => 1,
            "south" => 2,
            "west" => 3,
            _ => 0,
        };
        (0..turns).fold(self, |Self { from, to }, _| Self {
            from: [1.0 - to[2], from[1], from[0]],
            to: [1.0 - from[2], to[1], to[0]],
        })
    }

    /// The least and the greatest corner, seen from the corner of the cell.
    pub(in crate::server::game) fn corners(&self) -> ([f64; 3], [f64; 3]) {
        (self.from, self.to)
    }

    /// Whether the box from `from` to `to`, seen from the corner of the cell,
    /// reaches into this one.
    pub(in crate::server::game) fn overlaps(&self, from: [f64; 3], to: [f64; 3]) -> bool {
        (0..3).all(|axis| from[axis] < self.to[axis] && to[axis] > self.from[axis])
    }

    /// Whether the line from `start` to `end`, both seen from the corner of the
    /// cell, meets this box.
    pub(super) fn meets(&self, start: [f64; 3], end: [f64; 3]) -> bool {
        let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
        for axis in 0..3 {
            let (from, to) = (self.from[axis], self.to[axis]);
            let length = end[axis] - start[axis];
            if length.abs() < f64::EPSILON {
                if start[axis] < from || start[axis] > to {
                    return false;
                }
                continue;
            }
            let a = (from - start[axis]) / length;
            let b = (to - start[axis]) / length;
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        enter <= leave
    }
}

/// The shapes looked up so far, by block-state id. They cannot change while the
/// server runs.
#[derive(Debug, Default)]
pub(in crate::server::game) struct Shapes(HashMap<u32, Vec<Cuboid>>);

impl Shapes {
    /// The boxes of block state `id`, whose key is `key`.
    pub(super) fn of(&mut self, id: u32, key: &str, tags: &BlockTags) -> &[Cuboid] {
        self.0.entry(id).or_insert_with(|| cuboids(key, tags))
    }
}

/// The boxes that the block state `key` fills.
pub(in crate::server::game) fn cuboids(key: &str, tags: &BlockTags) -> Vec<Cuboid> {
    let (base, properties) = split_state(key);
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    let is = |tag: &str| tags.contains(&format!("minecraft:{tag}"), base);
    let value = |name: &str| property(properties, name).unwrap_or_default();
    let facing = value("facing");
    let upright = || Cuboid::new([0.0, 0.0, PARTS - THIN], [PARTS; 3]).turned(facing);
    if is("stairs") {
        stairs(facing, value("half"), value("shape"))
    } else if is("slabs") && value("type") == "top" {
        vec![Cuboid::new([0.0, 8.0, 0.0], [PARTS; 3])]
    } else if is("fences") {
        arms(properties, 6.0, TALL, 6.0)
    } else if is("walls") {
        let post = if value("up") == "false" { 8.0 } else { 4.0 };
        arms(properties, post, TALL, 5.0)
    } else if is("bars") || name.ends_with("glass_pane") {
        arms(properties, 7.0, PARTS, 7.0)
    } else if is("fence_gates") {
        if value("open") == "true" {
            return Vec::new();
        }
        vec![Cuboid::new([0.0, 0.0, 6.0], [PARTS, TALL, 10.0]).turned(facing)]
    } else if is("trapdoors") {
        vec![match (value("open"), value("half")) {
            ("true", _) => upright(),
            (_, "top") => Cuboid::new([0.0, PARTS - THIN, 0.0], [PARTS; 3]),
            _ => Cuboid::new([0.0; 3], [PARTS, THIN, PARTS]),
        }]
    } else if is("doors") {
        // An open door stands along the side it hangs from.
        let turned = match (value("open"), value("hinge")) {
            ("true", "right") => upright().turned("west"),
            ("true", _) => upright().turned("east"),
            _ => upright(),
        };
        vec![turned]
    } else if name == "ladder" {
        vec![upright()]
    } else if is("lanterns") {
        // A body and a cap; a hanging one is a part higher.
        let floor = if value("hanging") == "true" { 1.0 } else { 0.0 };
        vec![
            Cuboid::new([5.0, floor, 5.0], [11.0, floor + 7.0, 11.0]),
            Cuboid::new([6.0, floor + 7.0, 6.0], [10.0, floor + 9.0, 10.0]),
        ]
    } else {
        let Some(height) = resting_height(key, tags) else {
            return Vec::new();
        };
        let narrow = NARROW.contains(&name) || is("copper_chests");
        let inset = if narrow { 1.0 } else { 0.0 };
        let far = PARTS - inset;
        vec![Cuboid::new([inset, 0.0, inset], [far, height * PARTS, far])]
    }
}

/// The boxes of a post that stays `post` parts from the sides, and of the arms
/// that stay `arm` parts from them, all `height` parts high.
fn arms(properties: &str, post: f64, height: f64, arm: f64) -> Vec<Cuboid> {
    let middle = PARTS / 2.0;
    let mut boxes = Vec::new();
    if post < middle {
        let far = PARTS - post;
        boxes.push(Cuboid::new([post, 0.0, post], [far, height, far]));
    }
    for side in ["north", "east", "south", "west"] {
        if property(properties, side).is_some_and(|value| !matches!(value, "false" | "none")) {
            let toward_north = Cuboid::new([arm, 0.0, 0.0], [PARTS - arm, height, middle]);
            boxes.push(toward_north.turned(side));
        }
    }
    boxes
}

/// The boxes of stairs: the lower half and what stands on it, or upside down.
fn stairs(facing: &str, half: &str, shape: &str) -> Vec<Cuboid> {
    let (slab, step) = if half == "top" {
        ([8.0, PARTS], [0.0, 8.0])
    } else {
        ([0.0, 8.0], [8.0, PARTS])
    };
    // Quarters of the step, seen with the back of the stairs to the north.
    let quarter =
        |x: f64, z: f64| Cuboid::new([x, step[0], z], [x + 8.0, step[1], z + 8.0]).turned(facing);
    let mut boxes = vec![Cuboid::new([0.0, slab[0], 0.0], [PARTS, slab[1], PARTS])];
    if shape != "outer_right" {
        boxes.push(quarter(0.0, 0.0));
    }
    if shape != "outer_left" {
        boxes.push(quarter(8.0, 0.0));
    }
    match shape {
        "inner_left" => boxes.push(quarter(0.0, 8.0)),
        "inner_right" => boxes.push(quarter(8.0, 8.0)),
        _ => {}
    }
    boxes
}
