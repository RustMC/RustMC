//! Whether blocks are in the way of a move.
//!
//! Why: a changed client can walk through walls; the server has to know which
//! moves the blocks allow.
//! Done: the two checks of the official server. A player may not end a move in
//! a block they were not in before, nor beyond one that stops them on the way,
//! for whole blocks, stairs, slabs, fences, walls, panes, doors, trapdoors and
//! gates.
//! TODO: blocks with a shape of their own (chests, pots, candles, beds and so
//! on) are open here until each shape is measured: a box that is too big would
//! hold back players who did nothing wrong. Falling through a floor or a
//! ceiling to a free place is allowed, as on the official server.
//!
//! Sources: moves sent to the official 26.3 server
//! (docs/provenance/movement-checks.md).

use std::collections::HashMap;

use super::super::animals::physics::is_passable_block;
use super::super::explosion::shapes::{Cuboid, cuboids};
use super::super::falling::split_state;
use super::room::{Blocks, Room, walls_in};
use crate::server::placement::double::is_full_block;
use crate::server::placement::surfaces::is_air;
use crate::vanilla::feature::BlockTags;

const HALF_WIDTH: f64 = super::super::blocks::PLAYER_WIDTH / 2.0;
/// Height players and mobs walk up without a jump.
pub(in crate::server::game) const STEP: f64 = 0.6;
/// How far from the place the server expects a move may end, sideways.
const DRIFT: f64 = 0.25;
/// Kinds of blocks whose shape is known exactly, besides whole blocks.
const KNOWN: [&str; 8] = [
    "stairs",
    "slabs",
    "fences",
    "walls",
    "bars",
    "fence_gates",
    "trapdoors",
    "doors",
];

/// The boxes blocks stop a body with, by block-state id. They cannot change while
/// the server runs.
#[derive(Debug)]
pub struct Shapes {
    known: HashMap<u32, Vec<Cuboid>>,
    shape: fn(&str, &BlockTags) -> Vec<Cuboid>,
}

impl Shapes {
    /// What stops players: only blocks whose shape is known exactly.
    pub fn of_players() -> Self {
        Self {
            known: HashMap::new(),
            shape: known_shape,
        }
    }

    /// What stops mobs, which the server moves: every block that is not open.
    pub fn of_mobs() -> Self {
        Self {
            known: HashMap::new(),
            shape: any_shape,
        }
    }

    /// The boxes of block state `id`, whose key is `state`.
    pub(super) fn of(&mut self, id: u32, state: &str, tags: &BlockTags) -> &[Cuboid] {
        self.known
            .entry(id)
            .or_insert_with(|| (self.shape)(state, tags))
    }
}

/// The boxes of any block that is not open, the whole cell if nothing better is
/// known.
fn any_shape(state: &str, tags: &BlockTags) -> Vec<Cuboid> {
    if is_passable_block(state) {
        return Vec::new();
    }
    let boxes = cuboids(state, tags);
    if boxes.is_empty() {
        vec![Cuboid::WHOLE]
    } else {
        boxes
    }
}

/// The boxes of a block whose shape is known exactly; none for any other.
fn known_shape(state: &str, tags: &BlockTags) -> Vec<Cuboid> {
    let (base, _) = split_state(state);
    let known = is_full_block(state, tags)
        || base.ends_with("glass_pane")
        || KNOWN
            .iter()
            .any(|tag| tags.contains(&format!("minecraft:{tag}"), base));
    if known && !is_passable_block(state) {
        cuboids(state, tags)
    } else {
        Vec::new()
    }
}

/// A player on the way from one place to another.
struct Way<'a, B> {
    start: Room,
    blocks: &'a mut B,
}

impl<B: Blocks> Way<'_, B> {
    fn walls_in(&mut self, room: &Room) -> Vec<Room> {
        walls_in(room, &self.start, self.blocks)
    }

    fn reach(&mut self, room: Room, axis: usize, by: f64) -> f64 {
        if by == 0.0 {
            return 0.0;
        }
        let walls = self.walls_in(&room.swept(axis, by));
        room.reach(axis, by, &walls)
    }

    /// Moves `room` up or down first and then along the longer side, and gives
    /// how far short of `by` it ends, sideways. Only the way itself is searched:
    /// a client picks the distance, and the whole space between two corners of
    /// a long move is too much to look through.
    fn missing(&mut self, mut room: Room, by: [f64; 3]) -> f64 {
        let sides = if by[0].abs() < by[2].abs() {
            [1, 2, 0]
        } else {
            [1, 0, 2]
        };
        let mut done = [0.0; 3];
        for axis in sides {
            done[axis] = self.reach(room, axis, by[axis]);
            room = room.moved(axis, done[axis]);
        }
        (by[0] - done[0]).hypot(by[2] - done[2])
    }
}

/// Whether `blocks` forbid a player of `height` the move from `from` to `to`.
/// `crosses` players may pass through a wall if there is room behind it, as in
/// Creative.
pub(super) fn is_blocked(
    from: [f64; 3],
    to: [f64; 3],
    height: f64,
    crosses: bool,
    blocks: &mut impl Blocks,
) -> bool {
    let start = Room::of_body(from, HALF_WIDTH, height);
    let end = Room::of_body(to, HALF_WIDTH, height);
    let mut way = Way { start, blocks };
    if way.walls_in(&end).iter().any(|wall| wall.overlaps(&end)) {
        return true;
    }
    if crosses {
        return false;
    }
    let by: [f64; 3] = std::array::from_fn(|axis| to[axis] - from[axis]);
    if way.missing(start, by) <= DRIFT {
        return false;
    }
    let up = way.reach(start, 1, STEP);
    way.missing(start.moved(1, up), [by[0], 0.0, by[2]]) > DRIFT
}

/// Whether the player at `position` has any block around, which may hold them.
pub(super) fn is_near_block<'a>(
    position: [f64; 3],
    height: f64,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> bool {
    /// How far around and below the official server looks.
    const AROUND: f64 = 0.0625;
    const BELOW: f64 = 0.55;
    let room = Room::of_body(position, HALF_WIDTH, height);
    let cells = |axis: usize, less: f64| {
        ((room.from[axis] - less).floor() as i32)..=((room.to[axis] + AROUND).floor() as i32)
    };
    cells(1, AROUND + BELOW).any(|y| {
        cells(0, AROUND).any(|x| {
            cells(2, AROUND).any(|z| {
                // A place that is not loaded says nothing against the player.
                state_at(x, y, z).is_none_or(|state| !is_air(state))
            })
        })
    })
}

#[cfg(test)]
mod tests;
